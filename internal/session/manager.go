// Package session owns browser task-space sessions: limits, per-session
// serialisation, handoff/approval state machine, domain blocking and
// cancellation (R-TAKEOVER / R-KEY / R-DOMAIN).
package session

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"errors"
	"fmt"
	"regexp"
	"strings"
	"sync"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/audit"
	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

// States of the session state machine.
const (
	StateCreating      = "creating"
	StateActive        = "active"
	StateWaitingUser   = "waiting_user"
	StateDomainBlocked = "domain_blocked"
	StateInterrupted   = "interrupted"
	StateClosed        = "closed"
	StateRevoked       = "revoked"
)

// EgoRunner is the adapter surface required by the session manager.
type EgoRunner interface {
	RunOp(ctx context.Context, op string, args map[string]any, timeout time.Duration, env []string) (ego.OpResult, *ego.OpError)
	TakeOverTaskSpace(ctx context.Context, spaceName string, timeout time.Duration) (ego.OpResult, *ego.OpError)
}

// Options configures a Manager.
type Options struct {
	Store       *store.Store
	Ego         EgoRunner
	Audit       *audit.Recorder
	Now         func() time.Time
	MaxPerKey   int
	MaxTotal    int
	ApprovalTTL time.Duration
	EgoTimeout  time.Duration
	// OnEvent receives local IPC events for session/approval lifecycle changes
	// from every entry point (MCP tools and IPC methods alike).
	OnEvent func(name string, data any)
}

// Manager coordinates sessions over the store and ego adapter.
type Manager struct {
	st          *store.Store
	ego         EgoRunner
	audit       *audit.Recorder
	now         func() time.Time
	maxPerKey   int
	maxTotal    int
	approvalTTL time.Duration
	egoTimeout  time.Duration
	onEvent     func(name string, data any)

	locksMu sync.Mutex
	locks   map[string]*ctxLock

	callsMu sync.Mutex
	active  map[string]map[*callToken]struct{}

	// emulation tracks, per session, the mobile-emulation profile (UA, touch,
	// device metrics) this session set on each runtime-resolved target id.
	// ego-browser resets CDP overrides when a nodejs round ends, so the adapter
	// re-applies the stored components at the start of each later runtime round
	// whose actual target matches.
	emulationMu sync.Mutex
	emulation   map[string]map[string]policy.EmulationProfile

	// OnSessionClosed is an optional hook (e.g. clear screenshot cache).
	OnSessionClosed func(sessionID string)
}

type callToken struct {
	cancel    context.CancelFunc
	sessionID string
}

type ctxLock struct {
	ch chan struct{}
}

func newCtxLock() *ctxLock { return &ctxLock{ch: make(chan struct{}, 1)} }

func (l *ctxLock) acquire(ctx context.Context) error {
	select {
	case l.ch <- struct{}{}:
		return nil
	case <-ctx.Done():
		return ctx.Err()
	}
}

func (l *ctxLock) release() { <-l.ch }

// NewManager builds a Manager with defaults.
func NewManager(opts Options) *Manager {
	if opts.Now == nil {
		opts.Now = time.Now
	}
	if opts.MaxPerKey <= 0 {
		opts.MaxPerKey = 4
	}
	if opts.MaxTotal <= 0 {
		opts.MaxTotal = 8
	}
	if opts.ApprovalTTL <= 0 {
		opts.ApprovalTTL = 120 * time.Second
	}
	if opts.EgoTimeout <= 0 {
		opts.EgoTimeout = 60 * time.Second
	}
	return &Manager{
		st:          opts.Store,
		ego:         opts.Ego,
		audit:       opts.Audit,
		now:         opts.Now,
		maxPerKey:   opts.MaxPerKey,
		maxTotal:    opts.MaxTotal,
		approvalTTL: opts.ApprovalTTL,
		egoTimeout:  opts.EgoTimeout,
		onEvent:     opts.OnEvent,
		locks:       map[string]*ctxLock{},
		active:      map[string]map[*callToken]struct{}{},
		emulation:   map[string]map[string]policy.EmulationProfile{},
	}
}

// Now returns the manager clock.
func (m *Manager) Now() time.Time { return m.now() }

// Store exposes the store.
func (m *Manager) Store() *store.Store { return m.st }

func newID(prefix string) string {
	b := make([]byte, 8)
	_, _ = rand.Read(b)
	return prefix + hex.EncodeToString(b)
}

func (m *Manager) lockFor(sessionID string) *ctxLock {
	m.locksMu.Lock()
	defer m.locksMu.Unlock()
	l, ok := m.locks[sessionID]
	if !ok {
		l = newCtxLock()
		m.locks[sessionID] = l
	}
	return l
}

func (m *Manager) registerCall(parent context.Context, keyID, sessionID string) (context.Context, *callToken) {
	ctx, cancel := context.WithCancel(parent)
	tok := &callToken{cancel: cancel, sessionID: sessionID}
	m.callsMu.Lock()
	if m.active[keyID] == nil {
		m.active[keyID] = map[*callToken]struct{}{}
	}
	m.active[keyID][tok] = struct{}{}
	m.callsMu.Unlock()
	return ctx, tok
}

func (m *Manager) unregisterCall(keyID string, tok *callToken) {
	m.callsMu.Lock()
	if set, ok := m.active[keyID]; ok {
		delete(set, tok)
		if len(set) == 0 {
			delete(m.active, keyID)
		}
	}
	m.callsMu.Unlock()
	tok.cancel()
}

// cancelKeyLocked cancels all queued and in-flight calls for keyID.
func (m *Manager) cancelKey(keyID string) int {
	m.callsMu.Lock()
	defer m.callsMu.Unlock()
	set := m.active[keyID]
	for tok := range set {
		tok.cancel()
	}
	return len(set)
}

// CancelKey cancels in-flight and queued calls for a key (pause/revoke/disable).
func (m *Manager) CancelKey(keyID string) int { return m.cancelKey(keyID) }

// CancelSession cancels in-flight and queued calls for one browser session.
func (m *Manager) CancelSession(sessionID string) int {
	m.callsMu.Lock()
	defer m.callsMu.Unlock()
	n := 0
	for _, set := range m.active {
		for tok := range set {
			if tok.sessionID == sessionID {
				tok.cancel()
				n++
			}
		}
	}
	return n
}

// CancelAll cancels all in-flight and queued calls (global pause).
func (m *Manager) CancelAll() int {
	m.callsMu.Lock()
	defer m.callsMu.Unlock()
	n := 0
	for _, set := range m.active {
		for tok := range set {
			tok.cancel()
			n++
		}
	}
	return n
}

// FreshKey loads the key and validates its status, returning the name and
// effective permission.
func (m *Manager) FreshKey(keyID string) (string, policy.Permission, *policy.ToolError) {
	k, err := m.st.GetKey(keyID)
	if err != nil {
		return "", policy.Permission{}, policy.ToolErr("key_revoked", "API key does not exist")
	}
	if k.Revoked {
		return "", policy.Permission{}, policy.ToolErr("key_revoked", "API key has been revoked")
	}
	if k.Disabled {
		return "", policy.Permission{}, policy.ToolErr("key_disabled", "API key is disabled")
	}
	perm, err := policy.ParseStoredPermission(k.ScopesJSON, k.AdvancedJSON, k.AllowedDomainsJSON, k.Profile)
	if err != nil {
		return "", policy.Permission{}, policy.ToolErr("internal_error", "key permission data is corrupt")
	}
	return k.Name, perm, nil
}

// Lease is the exclusive execution context for one tool call on a session. It
// is acquired after waiting in the per-session queue and carries freshly
// reloaded key permissions.
type Lease struct {
	m          *Manager
	Session    *store.Session
	Permission policy.Permission
	KeyName    string
	KeyID      string
	ctx        context.Context
	lock       *ctxLock
	token      *callToken
	initial    store.Session
	released   bool
	mu         sync.Mutex
}

// Acquire waits for the per-session lock (respecting ctx and key revocation),
// then reloads key status/permission and returns a lease. Queued calls whose
// key was revoked/disabled while waiting are rejected here.
func (m *Manager) Acquire(ctx context.Context, keyID, sessionID string) (*Lease, *policy.ToolError) {
	if ctx == nil {
		ctx = context.Background()
	}
	lock := m.lockFor(sessionID)
	callCtx, tok := m.registerCall(ctx, keyID, sessionID)
	if err := lock.acquire(callCtx); err != nil {
		m.unregisterCall(keyID, tok)
		if _, _, kerr := m.FreshKey(keyID); kerr != nil {
			return nil, kerr
		}
		if errors.Is(ctx.Err(), context.Canceled) || errors.Is(ctx.Err(), context.DeadlineExceeded) {
			return nil, policy.ToolErr("canceled", "call was canceled while queued")
		}
		return nil, policy.ToolErr("canceled", "call was canceled while queued")
	}
	fail := func(terr *policy.ToolError) (*Lease, *policy.ToolError) {
		lock.release()
		m.unregisterCall(keyID, tok)
		return nil, terr
	}
	sess, err := m.st.GetSession(sessionID)
	if err != nil {
		if errors.Is(err, store.ErrNotFound) {
			return fail(policy.ToolErr("session_not_found", "browser session not found"))
		}
		return fail(policy.ToolErr("internal_error", "failed to load session"))
	}
	if sess.KeyID != keyID {
		return fail(policy.ToolErr("session_forbidden", "browser session belongs to another API key"))
	}
	keyName, perm, terr := m.FreshKey(keyID)
	if terr != nil {
		return fail(terr)
	}
	switch sess.State {
	case StateClosed:
		return fail(policy.ToolErr("session_closed", "browser session is closed"))
	case StateRevoked:
		return fail(policy.ToolErr("session_revoked", "browser session was revoked"))
	}
	return &Lease{
		m:          m,
		Session:    &sess,
		Permission: perm,
		KeyName:    keyName,
		KeyID:      keyID,
		ctx:        callCtx,
		lock:       lock,
		token:      tok,
		initial:    sess,
	}, nil
}

// Release persists session changes (if any), releases the lock and cancels the
// call context.
func (l *Lease) Release() {
	if l == nil || l.released {
		return
	}
	l.released = true
	var changed *store.Session
	if l.Session != nil && *l.Session != l.initial {
		l.Session.UpdatedAt = l.m.now()
		if err := l.m.st.UpdateSession(*l.Session); err == nil && lifecycleChanged(l.initial, *l.Session) {
			snap := *l.Session
			changed = &snap
		}
	}
	l.lock.release()
	l.m.unregisterCall(l.KeyID, l.token)
	if changed != nil {
		if changed.State == StateClosed {
			l.m.expirePendingApprovals(changed.ID, l.m.now())
		}
		l.m.emitSessionUpdated(*changed)
	}
}

// CheckToolFresh reloads the key from the store and re-checks tool permission
// against the latest scopes/advanced switches. This also enforces revocation
// or permission removal for calls that were queued behind the session lock and
// for each step of a batch.
func (l *Lease) CheckToolFresh(name string) *policy.ToolError {
	keyName, perm, terr := l.m.FreshKey(l.KeyID)
	if terr != nil {
		return terr
	}
	l.KeyName = keyName
	l.Permission = perm
	if err := policy.CheckTool(name, perm); err != nil {
		if te, ok := err.(*policy.ToolError); ok {
			return te
		}
		return policy.ToolErr("permission_denied", err.Error())
	}
	return nil
}

var safeUpstreamCode = regexp.MustCompile(`^[a-z][a-z0-9_]{1,40}$`)

// MapUpstreamError converts adapter errors into structured tool errors.
func MapUpstreamError(opErr *ego.OpError) *policy.ToolError {
	if opErr == nil {
		return nil
	}
	switch opErr.Code {
	case "canceled", "upstream_timeout", "upstream_unavailable", "upstream_protocol_error", "upstream_error", "invalid_params", "session_handed_off":
		return policy.ToolErr(opErr.Code, opErr.Message)
	default:
		if safeUpstreamCode.MatchString(opErr.Code) {
			return policy.ToolErr(opErr.Code, opErr.Message)
		}
		return policy.ToolErr("upstream_error", opErr.Code+": "+opErr.Message)
	}
}

// Create creates a new task space for keyID and persists an active session.
func (m *Manager) Create(ctx context.Context, keyID, keyName string, perm policy.Permission) (store.Session, *policy.ToolError) {
	sessions, err := m.st.ListSessions()
	if err != nil {
		return store.Session{}, policy.ToolErr("internal_error", "failed to list sessions")
	}
	perKey, total := 0, 0
	for _, s := range sessions {
		if s.State == StateClosed || s.State == StateRevoked {
			continue
		}
		total++
		if s.KeyID == keyID {
			perKey++
		}
	}
	if perKey >= m.maxPerKey || total >= m.maxTotal {
		return store.Session{}, policy.ToolErr("session_limit_reached", "browser session limit reached")
	}
	// Verify the key's Profile binding against the live runtime profile list
	// before creating any task space. Runtime IDs (e.g. "Default") are the
	// binding identity; a legacy display-name binding is migrated only when it
	// maps uniquely to one runtime profile. Ambiguous/stale bindings are
	// rejected explicitly and no runtime session is created.
	profiles, terr := m.Profiles(ctx)
	if terr != nil {
		return store.Session{}, terr
	}
	resolvedProfile, migrated, ambiguous := ResolveProfile(profiles, perm.Profile)
	if ambiguous {
		return store.Session{}, policy.ToolErr("profile_ambiguous", fmt.Sprintf("profile binding %q matches multiple runtime profiles; update the key binding explicitly", perm.Profile))
	}
	if resolvedProfile == "" {
		return store.Session{}, policy.ToolErr("profile_not_found", fmt.Sprintf("profile %q is not available in the ego-lite runtime", perm.Profile))
	}
	if migrated {
		// Persist the uniquely verified migration (display name -> runtime id).
		if k, err := m.st.GetKey(keyID); err == nil && k.Profile != resolvedProfile {
			before := k.Profile
			k.Profile = resolvedProfile
			k.UpdatedAt = m.now()
			if err := m.st.UpdateKey(k); err == nil && m.audit != nil {
				_ = m.audit.RecordEvent("key.profile_migrated", keyID, k.Name, "allow", "",
					fmt.Sprintf(`{"actor":"local_user","before":%q,"after":%q}`, before, resolvedProfile))
			}
		}
		perm.Profile = resolvedProfile
	}
	sid := newID("sess_")
	spaceName := "egomcp-" + sid
	now := m.now()
	sess := store.Session{
		ID: sid, KeyID: keyID, SpaceName: spaceName, Profile: perm.Profile,
		State: StateCreating, CreatedAt: now, UpdatedAt: now,
	}
	if err := m.st.CreateSession(sess); err != nil {
		return store.Session{}, policy.ToolErr("internal_error", "failed to persist session")
	}
	res, opErr := m.ego.RunOp(ctx, "session_create", map[string]any{
		"space_name": spaceName,
		"space_id":   sid,
		"profile_id": perm.Profile,
	}, m.egoTimeout, nil)
	if opErr != nil {
		sess.State = StateClosed
		closed := m.now()
		sess.ClosedAt = &closed
		sess.UpdatedAt = closed
		_ = m.st.UpdateSession(sess)
		return store.Session{}, MapUpstreamError(opErr)
	}
	if res.HandedOff() {
		sess.State = StateWaitingUser
		sess.Ownership = "agentDelegatedToUser"
	} else {
		sess.State = StateActive
		sess.Ownership = "agent"
	}
	spaceID := sid
	if len(res.Data) > 0 {
		var data struct {
			SpaceID string `json:"space_id"`
		}
		if json.Unmarshal(res.Data, &data) == nil && data.SpaceID != "" {
			spaceID = data.SpaceID
		}
	}
	sess.SpaceID = spaceID
	sess.UpdatedAt = m.now()
	if err := m.st.UpdateSession(sess); err != nil {
		return store.Session{}, policy.ToolErr("internal_error", "failed to persist session")
	}
	m.emitSessionUpdated(sess)
	return sess, nil
}

// ListForKey returns non-closed sessions owned by keyID.
func (m *Manager) ListForKey(keyID string) ([]store.Session, error) {
	all, err := m.st.ListSessionsByKey(keyID)
	if err != nil {
		return nil, err
	}
	out := make([]store.Session, 0, len(all))
	for _, s := range all {
		if s.State == StateClosed || s.State == StateRevoked {
			continue
		}
		out = append(out, s)
	}
	return out, nil
}

// RevokeKeySessions cancels queued/in-flight calls and revokes the key's
// sessions: active sessions are finished with keep:[]; waiting_user sessions
// are only marked revoked (never taken over).
func (m *Manager) RevokeKeySessions(ctx context.Context, keyID string) {
	m.cancelKey(keyID)
	sessions, err := m.st.ListSessionsByKey(keyID)
	if err != nil {
		return
	}
	for _, s := range sessions {
		m.forgetEmulation(s.ID)
		switch s.State {
		case StateClosed, StateRevoked:
			continue
		case StateWaitingUser, StateInterrupted:
			s.State = StateRevoked
			s.SnapshotID = ""
			s.UpdatedAt = m.now()
			if err := m.st.UpdateSession(s); err == nil {
				m.expirePendingApprovals(s.ID, m.now())
				m.emitSessionUpdated(s)
			}
		default:
			if s.SpaceName != "" && m.ego != nil {
				cctx, cancel := context.WithTimeout(ctx, 5*time.Second)
				_, _ = m.ego.RunOp(cctx, "finish", map[string]any{"space_name": s.SpaceName, "keep": []any{}}, 5*time.Second, nil)
				cancel()
			}
			s.State = StateRevoked
			s.SnapshotID = ""
			s.UpdatedAt = m.now()
			if err := m.st.UpdateSession(s); err == nil {
				m.expirePendingApprovals(s.ID, m.now())
				m.emitSessionUpdated(s)
			}
		}
	}
}

// Profiles reads the live profile list from the ego-lite runtime (no cache).
func (m *Manager) Profiles(ctx context.Context) ([]Profile, *policy.ToolError) {
	if ctx == nil {
		ctx = context.Background()
	}
	cctx, cancel := context.WithTimeout(ctx, 15*time.Second)
	defer cancel()
	res, opErr := m.ego.RunOp(cctx, "profiles", map[string]any{}, 15*time.Second, nil)
	if opErr != nil {
		return nil, MapUpstreamError(opErr)
	}
	if res.HandedOff() {
		return nil, policy.ToolErr("session_handed_off", "control of this task space is with the user")
	}
	profiles, err := ParseProfiles(res.Data)
	if err != nil {
		return nil, policy.ToolErr("upstream_protocol_error", "runtime profiles payload invalid: "+err.Error())
	}
	return profiles, nil
}

// SetOnEvent registers the IPC event callback after construction (tests and
// embedders that build a Manager directly).
func (m *Manager) SetOnEvent(fn func(name string, data any)) {
	m.onEvent = fn
}

func (m *Manager) emitEvent(name string, data any) {
	if m.onEvent != nil {
		m.onEvent(name, data)
	}
}

func (m *Manager) emitSessionUpdated(s store.Session) {
	m.emitEvent("session.updated", map[string]any{
		"id":                  s.ID,
		"state":               s.State,
		"ownership":           s.Ownership,
		"fresh_read_required": s.FreshReadRequired,
	})
}

func (m *Manager) emitApprovalEvent(name string, a store.Approval) {
	m.emitEvent(name, map[string]any{
		"id":         a.ID,
		"session_id": a.SessionID,
		"status":     a.Status,
	})
}

// expirePendingApprovals cancels any pending resume approval for a session
// that is being closed/revoked so the GUI never shows an actionable approval
// for a dead session.
func (m *Manager) expirePendingApprovals(sessionID string, now time.Time) {
	a, err := m.st.FindPendingApproval(sessionID)
	if err != nil {
		return
	}
	a.Status = "canceled"
	a.DecidedAt = &now
	if err := m.st.UpdateApproval(a); err == nil {
		m.emitApprovalEvent("approval.updated", a)
	}
}

func lifecycleChanged(before, after store.Session) bool {
	if before.State != after.State || before.Ownership != after.Ownership || before.FreshReadRequired != after.FreshReadRequired {
		return true
	}
	return (before.ClosedAt == nil) != (after.ClosedAt == nil)
}

func containsFold(s, sub string) bool {
	return strings.Contains(strings.ToLower(s), strings.ToLower(sub))
}

// CloseSession closes a session from the local IPC control path (no API key
// auth). It uses the same state rules as the session_close tool.
func (m *Manager) CloseSession(ctx context.Context, sessionID string) (store.Session, *policy.ToolError) {
	if ctx == nil {
		ctx = context.Background()
	}
	lock := m.lockFor(sessionID)
	if err := lock.acquire(ctx); err != nil {
		return store.Session{}, policy.ToolErr("canceled", "close canceled while queued")
	}
	defer lock.release()
	sess, err := m.st.GetSession(sessionID)
	if err != nil {
		if errors.Is(err, store.ErrNotFound) {
			return store.Session{}, policy.ToolErr("session_not_found", "browser session not found")
		}
		return store.Session{}, policy.ToolErr("internal_error", "failed to load session")
	}
	now := m.now()
	switch sess.State {
	case StateClosed:
		return sess, nil
	case StateWaitingUser:
		// Local close only: no finish, no takeover.
	case StateActive, StateDomainBlocked:
		if sess.SpaceName != "" {
			res, opErr := m.ego.RunOp(ctx, "finish", map[string]any{"space_name": sess.SpaceName, "keep": []any{}}, 5*time.Second, nil)
			if opErr != nil {
				return sess, MapUpstreamError(opErr)
			}
			if res.HandedOff() {
				sess.State = StateWaitingUser
				sess.Ownership = "agentDelegatedToUser"
			}
		}
	case StateRevoked:
		return sess, policy.ToolErr("session_revoked", "browser session was revoked")
	}
	sess.State = StateClosed
	sess.SnapshotID = ""
	sess.ClosedAt = &now
	sess.UpdatedAt = now
	if err := m.st.UpdateSession(sess); err != nil {
		return sess, policy.ToolErr("internal_error", "failed to persist closed session")
	}
	m.expirePendingApprovals(sess.ID, now)
	m.emitSessionUpdated(sess)
	if m.OnSessionClosed != nil {
		m.OnSessionClosed(sess.ID)
	}
	return sess, nil
}
