package session

import (
	"context"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/audit"
	"github.com/yaofeng/ego-lite-mcp/internal/auth"
	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

type recordedCall struct {
	Op   string
	Args map[string]any
}

type stubEgo struct {
	mu            sync.Mutex
	calls         []recordedCall
	handler       func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool)
	takeoverCount int32
	takeoverErr   *ego.OpError
	ownership     string // default "agent"
	finishCount   int32
	profilesData  json.RawMessage
}

func (s *stubEgo) RunOp(ctx context.Context, op string, args map[string]any, timeout time.Duration, env []string) (ego.OpResult, *ego.OpError) {
	cp := map[string]any{}
	for k, v := range args {
		cp[k] = v
	}
	s.mu.Lock()
	s.calls = append(s.calls, recordedCall{Op: op, Args: cp})
	h := s.handler
	s.mu.Unlock()
	if ctx != nil && ctx.Err() != nil {
		return ego.OpResult{}, &ego.OpError{Code: "canceled", Message: "canceled"}
	}
	if h != nil {
		if res, err, handled := h(op, cp); handled {
			return res, err
		}
	}
	switch op {
	case "profiles":
		if len(s.profilesData) > 0 {
			return ego.OpResult{Data: s.profilesData}, nil
		}
		return ego.OpResult{Data: json.RawMessage(`{"profiles":[{"name":"Default","is_default":true},{"name":"ProfileB","is_default":false}]}`)}, nil
	case "session_create":
		return ego.OpResult{Data: json.RawMessage(`{"space_id":"space_from_runtime"}`)}, nil
	case "ownership":
		own := s.ownership
		if own == "" {
			own = "agent"
		}
		return ego.OpResult{Ownership: own}, nil
	case "handoff":
		return ego.OpResult{Ownership: "agentDelegatedToUser"}, nil
	case "finish":
		atomic.AddInt32(&s.finishCount, 1)
		return ego.OpResult{Data: json.RawMessage(`{"closedSpace":true}`)}, nil
	default:
		return ego.OpResult{}, nil
	}
}

func (s *stubEgo) TakeOverTaskSpace(ctx context.Context, spaceName string, timeout time.Duration) (ego.OpResult, *ego.OpError) {
	atomic.AddInt32(&s.takeoverCount, 1)
	if s.takeoverErr != nil {
		return ego.OpResult{}, s.takeoverErr
	}
	return ego.OpResult{Ownership: "agent"}, nil
}

func (s *stubEgo) callCount(op string) int {
	s.mu.Lock()
	defer s.mu.Unlock()
	n := 0
	for _, c := range s.calls {
		if op == "" || c.Op == op {
			n++
		}
	}
	return n
}

func (s *stubEgo) lastCall(op string) (recordedCall, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	for i := len(s.calls) - 1; i >= 0; i-- {
		if s.calls[i].Op == op {
			return s.calls[i], true
		}
	}
	return recordedCall{}, false
}

type testEnv struct {
	st      *store.Store
	rec     *audit.Recorder
	ego     *stubEgo
	mgr     *Manager
	now     time.Time
	mu      sync.Mutex
	keyID   string
	keyName string
	perm    policy.Permission
}

func newTestEnv(t *testing.T) *testEnv {
	t.Helper()
	dir := t.TempDir()
	st, err := store.Open(filepath.Join(dir, "state.db"))
	if err != nil {
		t.Fatalf("store.Open: %v", err)
	}
	t.Cleanup(func() { st.Close() })
	now := time.Date(2026, 12, 18, 12, 0, 0, 0, time.UTC)
	env := &testEnv{st: st, now: now, ego: &stubEgo{}}
	env.rec = audit.NewRecorder(st, 30, func() time.Time { env.mu.Lock(); defer env.mu.Unlock(); return env.now })
	env.mgr = NewManager(Options{
		Store: st, Ego: env.ego, Audit: env.rec,
		Now: func() time.Time { env.mu.Lock(); defer env.mu.Unlock(); return env.now },
	})
	perm := policy.DefaultPermission("Default")
	env.keyID, env.keyName, env.perm = env.addKey(t, "key-1", perm)
	return env
}

func (e *testEnv) addKey(t *testing.T, name string, perm policy.Permission) (keyID, keyName string, out policy.Permission) {
	t.Helper()
	id, _, _, hash := auth.NewToken()
	scopes, adv, domains, err := policy.MarshalPermission(perm)
	if err != nil {
		t.Fatal(err)
	}
	e.mu.Lock()
	now := e.now
	e.mu.Unlock()
	if err := e.st.CreateKey(store.Key{
		ID: id, Name: name, SecretHash: hash, Profile: perm.Profile,
		ScopesJSON: scopes, AdvancedJSON: adv, AllowedDomainsJSON: domains,
		CreatedAt: now, UpdatedAt: now,
	}); err != nil {
		t.Fatalf("CreateKey: %v", err)
	}
	return id, name, perm
}

func (e *testEnv) setPerm(t *testing.T, keyID string, perm policy.Permission) {
	t.Helper()
	k, err := e.st.GetKey(keyID)
	if err != nil {
		t.Fatal(err)
	}
	scopes, adv, domains, err := policy.MarshalPermission(perm)
	if err != nil {
		t.Fatal(err)
	}
	k.ScopesJSON, k.AdvancedJSON, k.AllowedDomainsJSON = scopes, adv, domains
	e.mu.Lock()
	k.UpdatedAt = e.now
	e.mu.Unlock()
	if err := e.st.UpdateKey(k); err != nil {
		t.Fatal(err)
	}
}

func (e *testEnv) advance(d time.Duration) {
	e.mu.Lock()
	e.now = e.now.Add(d)
	e.mu.Unlock()
}

func (e *testEnv) acquire(t *testing.T, keyID, sessionID string) *Lease {
	t.Helper()
	lease, terr := e.mgr.Acquire(context.Background(), keyID, sessionID)
	if terr != nil {
		t.Fatalf("Acquire(%s): %v", sessionID, terr)
	}
	return lease
}

func TestSessionLifecycleAndIsolation(t *testing.T) {
	env := newTestEnv(t)
	ctx := context.Background()
	var sessions []store.Session
	for i := 0; i < 4; i++ {
		s, terr := env.mgr.Create(ctx, env.keyID, env.keyName, env.perm)
		if terr != nil {
			t.Fatalf("Create %d: %v", i, terr)
		}
		sessions = append(sessions, s)
		if !strings.HasPrefix(s.SpaceName, "egomcp-") {
			t.Errorf("space name = %q, want egomcp- prefix", s.SpaceName)
		}
		if s.Profile != "Default" || s.State != StateActive || s.SpaceID != "space_from_runtime" {
			t.Errorf("unexpected session: %+v", s)
		}
	}
	if _, terr := env.mgr.Create(ctx, env.keyID, env.keyName, env.perm); terr == nil || terr.Code != "session_limit_reached" {
		t.Errorf("5th session err = %v, want session_limit_reached", terr)
	}
	if call, ok := env.ego.lastCall("session_create"); !ok || call.Args["space_name"] != sessions[len(sessions)-1].SpaceName || call.Args["profile_id"] != "Default" {
		t.Errorf("session_create call = %+v", call)
	}

	key2, name2, perm2 := env.addKey(t, "key-2", policy.Permission{Scopes: policy.StandardScopes(), Profile: "ProfileB"})
	s2, terr := env.mgr.Create(ctx, key2, name2, perm2)
	if terr != nil {
		t.Fatalf("create for key2: %v", terr)
	}
	listed1, _ := env.mgr.ListForKey(env.keyID)
	listed2, _ := env.mgr.ListForKey(key2)
	if len(listed1) != 4 || len(listed2) != 1 {
		t.Errorf("list counts: key1=%d key2=%d", len(listed1), len(listed2))
	}
	if _, terr := env.mgr.Acquire(ctx, key2, sessions[0].ID); terr == nil || terr.Code != "session_forbidden" {
		t.Errorf("cross-key err = %v, want session_forbidden", terr)
	}

	// close calls finish({keep:[]}) for the own space only.
	lease := env.acquire(t, env.keyID, sessions[0].ID)
	if terr := lease.Close(ctx); terr != nil {
		t.Fatalf("Close: %v", terr)
	}
	lease.Release()
	call, ok := env.ego.lastCall("finish")
	if !ok {
		t.Fatal("finish not called on close")
	}
	if call.Args["space_name"] != sessions[0].SpaceName {
		t.Errorf("finish space_name = %v, want %s", call.Args["space_name"], sessions[0].SpaceName)
	}
	if keep, ok := call.Args["keep"].([]any); !ok || len(keep) != 0 {
		t.Errorf("finish keep = %#v, want empty list", call.Args["keep"])
	}
	closed, _ := env.st.GetSession(sessions[0].ID)
	if closed.State != StateClosed {
		t.Errorf("closed state = %q", closed.State)
	}
	if _, terr := env.mgr.Acquire(ctx, env.keyID, sessions[0].ID); terr == nil || terr.Code != "session_closed" {
		t.Errorf("acquire closed session err = %v", terr)
	}

	// waiting_user close must NOT call finish or takeover.
	waitLease := env.acquire(t, env.keyID, sessions[1].ID)
	if terr := waitLease.Handoff(ctx, "user needs control"); terr != nil {
		t.Fatalf("Handoff: %v", terr)
	}
	waitLease.Release()
	finishBefore := atomic.LoadInt32(&env.ego.finishCount)
	waitLease2 := env.acquire(t, env.keyID, sessions[1].ID)
	if terr := waitLease2.Close(ctx); terr != nil {
		t.Fatalf("Close waiting: %v", terr)
	}
	waitLease2.Release()
	if got := atomic.LoadInt32(&env.ego.finishCount); got != finishBefore {
		t.Errorf("waiting_user close must not call finish (count %d -> %d)", finishBefore, got)
	}
	if atomic.LoadInt32(&env.ego.takeoverCount) != 0 {
		t.Errorf("no takeover allowed in close/handoff")
	}
	_ = s2
}

func TestSameSessionSerializedAndParallelSessions(t *testing.T) {
	env := newTestEnv(t)
	ctx := context.Background()
	var sessions []store.Session
	for i := 0; i < 4; i++ {
		s, terr := env.mgr.Create(ctx, env.keyID, env.keyName, env.perm)
		if terr != nil {
			t.Fatalf("Create: %v", terr)
		}
		sessions = append(sessions, s)
	}

	// Same session: second acquire waits until first releases.
	lease1 := env.acquire(t, env.keyID, sessions[0].ID)
	acquired := make(chan *Lease, 1)
	go func() {
		l, terr := env.mgr.Acquire(ctx, env.keyID, sessions[0].ID)
		if terr != nil {
			t.Errorf("second acquire: %v", terr)
			acquired <- nil
			return
		}
		acquired <- l
	}()
	select {
	case <-acquired:
		t.Fatal("second acquire on same session did not wait")
	case <-time.After(80 * time.Millisecond):
	}
	lease1.Release()
	select {
	case l := <-acquired:
		if l == nil {
			t.Fatal("second acquire failed")
		}
		l.Release()
	case <-time.After(2 * time.Second):
		t.Fatal("second acquire did not proceed after release")
	}

	// Waiting on the lock is cancellable.
	lease1 = env.acquire(t, env.keyID, sessions[0].ID)
	wctx, cancel := context.WithCancel(context.Background())
	errCh := make(chan *policy.ToolError, 1)
	go func() {
		_, terr := env.mgr.Acquire(wctx, env.keyID, sessions[0].ID)
		errCh <- terr
	}()
	time.Sleep(50 * time.Millisecond)
	cancel()
	select {
	case terr := <-errCh:
		if terr == nil || terr.Code != "canceled" {
			t.Errorf("queued acquire after cancel = %v, want canceled", terr)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("cancelled queued acquire did not return")
	}
	lease1.Release()

	// Four different sessions can run concurrently.
	var wg sync.WaitGroup
	errs := make(chan *policy.ToolError, 4)
	for _, s := range sessions {
		wg.Add(1)
		go func(id string) {
			defer wg.Done()
			l, terr := env.mgr.Acquire(context.Background(), env.keyID, id)
			if terr != nil {
				errs <- terr
				return
			}
			time.Sleep(80 * time.Millisecond)
			l.Release()
		}(s.ID)
	}
	start := time.Now()
	wg.Wait()
	close(errs)
	for terr := range errs {
		t.Errorf("parallel acquire: %v", terr)
	}
	if elapsed := time.Since(start); elapsed > 600*time.Millisecond {
		t.Errorf("parallel sessions took %s; expected concurrency", elapsed)
	}
}

func TestQueuedCallBlockedAfterRevocationOrPermissionChange(t *testing.T) {
	env := newTestEnv(t)
	ctx := context.Background()
	s, terr := env.mgr.Create(ctx, env.keyID, env.keyName, env.perm)
	if terr != nil {
		t.Fatal(terr)
	}
	lease := env.acquire(t, env.keyID, s.ID)

	type result struct {
		lease *Lease
		terr  *policy.ToolError
	}
	ch := make(chan result, 1)
	go func() {
		l, terr := env.mgr.Acquire(ctx, env.keyID, s.ID)
		ch <- result{l, terr}
	}()
	time.Sleep(60 * time.Millisecond)

	// Revoke the key and cancel in-flight/queued calls while the queued call
	// is still waiting on the session lock.
	k, _ := env.st.GetKey(env.keyID)
	k.Revoked = true
	_ = env.st.UpdateKey(k)
	env.mgr.CancelKey(env.keyID)
	lease.Release()
	select {
	case out := <-ch:
		if out.lease != nil || out.terr == nil || out.terr.Code != "key_revoked" {
			t.Errorf("queued call after revoke = lease:%v terr:%v, want key_revoked", out.lease, out.terr)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("queued acquire did not return after revoke")
	}
}

func TestResumeRequestNeverTakesOver(t *testing.T) {
	env := newTestEnv(t)
	ctx := context.Background()
	s, terr := env.mgr.Create(ctx, env.keyID, env.keyName, env.perm)
	if terr != nil {
		t.Fatal(terr)
	}
	lease := env.acquire(t, env.keyID, s.ID)
	if terr := lease.Handoff(ctx, "handoff"); terr != nil {
		t.Fatal(terr)
	}
	lease.Release()

	wlease := env.acquire(t, env.keyID, s.ID)
	if wlease.Session.State != StateWaitingUser {
		t.Fatalf("state = %q, want waiting_user", wlease.Session.State)
	}
	a1, terr := wlease.RequestResume(ctx, "please resume")
	if terr != nil {
		t.Fatalf("RequestResume: %v", terr)
	}
	if a1.Status != "awaiting_user_approval" || !a1.ExpiresAt.After(env.now) {
		t.Errorf("unexpected approval: %+v", a1)
	}
	a2, terr := wlease.RequestResume(ctx, "again")
	if terr != nil {
		t.Fatalf("second RequestResume: %v", terr)
	}
	if a2.ID != a1.ID {
		t.Errorf("pending approval should be reused: %s vs %s", a1.ID, a2.ID)
	}
	if atomic.LoadInt32(&env.ego.takeoverCount) != 0 {
		t.Errorf("resume_request must never call takeover")
	}
	if wlease.Session.State != StateWaitingUser {
		t.Errorf("resume_request must not change session state")
	}
	wlease.Release()

	// After expiry a new request creates a new approval (old marked expired).
	env.advance(121 * time.Second)
	wlease2 := env.acquire(t, env.keyID, s.ID)
	a3, terr := wlease2.RequestResume(ctx, "after expiry")
	if terr != nil {
		t.Fatalf("RequestResume after expiry: %v", terr)
	}
	if a3.ID == a1.ID || a3.Status != "awaiting_user_approval" {
		t.Errorf("expected new approval after expiry, got %+v", a3)
	}
	old, _ := env.st.GetApproval(a1.ID)
	if old.Status != "expired" {
		t.Errorf("old approval status = %q, want expired", old.Status)
	}
	wlease2.Release()
}

func TestApproveResumeFlow(t *testing.T) {
	env := newTestEnv(t)
	ctx := context.Background()
	s, terr := env.mgr.Create(ctx, env.keyID, env.keyName, env.perm)
	if terr != nil {
		t.Fatal(terr)
	}
	lease := env.acquire(t, env.keyID, s.ID)
	if terr := lease.Handoff(ctx, "handoff"); terr != nil {
		t.Fatal(terr)
	}
	// Pretend an old snapshot existed before handoff.
	lease.Session.SnapshotID = "snap_old"
	approval, terr := lease.RequestResume(ctx, "resume")
	if terr != nil {
		t.Fatal(terr)
	}
	lease.Release()

	decided, resumed, terr := env.mgr.DecideApproval(ctx, approval.ID, true)
	if terr != nil {
		t.Fatalf("DecideApproval approve: %v", terr)
	}
	if decided.Status != "approved" || decided.DecidedAt == nil {
		t.Errorf("approval = %+v", decided)
	}
	if resumed.State != StateActive || !resumed.FreshReadRequired || resumed.SnapshotID != "" {
		t.Errorf("resumed session = %+v", resumed)
	}
	if got := atomic.LoadInt32(&env.ego.takeoverCount); got != 1 {
		t.Errorf("takeover count = %d, want 1", got)
	}
	// Audit event session.resumed recorded with approval_id and actor local_user.
	page, err := env.rec.Query(store.AuditFilter{Tool: "session.resumed", Limit: 5})
	if err != nil {
		t.Fatal(err)
	}
	if len(page.Items) != 1 {
		t.Fatalf("session.resumed audit rows = %d, want 1", len(page.Items))
	}
	if !strings.Contains(page.Items[0].ParamsRedacted, approval.ID) || !strings.Contains(page.Items[0].ParamsRedacted, "local_user") {
		t.Errorf("audit params = %s", page.Items[0].ParamsRedacted)
	}
	// Single use.
	if _, _, terr := env.mgr.DecideApproval(ctx, approval.ID, true); terr == nil || terr.Code != "approval_already_decided" {
		t.Errorf("second decision err = %v, want approval_already_decided", terr)
	}
	// After resume, only page_info/snapshot/session_close allowed.
	rl := env.acquire(t, env.keyID, s.ID)
	if terr := rl.CheckState("navigate"); terr == nil || terr.Code != "snapshot_required" {
		t.Errorf("navigate after resume = %v, want snapshot_required", terr)
	}
	if terr := rl.CheckState("page_info"); terr != nil {
		t.Errorf("page_info after resume = %v, want allowed", terr)
	}
	if terr := rl.CheckState("snapshot"); terr != nil {
		t.Errorf("snapshot after resume = %v, want allowed", terr)
	}
	rl.Release()
}

func TestDenyExpirySingleUseAndTakeoverFailure(t *testing.T) {
	env := newTestEnv(t)
	ctx := context.Background()
	s, _ := env.mgr.Create(ctx, env.keyID, env.keyName, env.perm)
	makeWaiting := func() string {
		l := env.acquire(t, env.keyID, s.ID)
		if l.Session.State == StateActive {
			if terr := l.Handoff(ctx, "h"); terr != nil {
				t.Fatal(terr)
			}
		}
		a, terr := l.RequestResume(ctx, "resume")
		if terr != nil {
			t.Fatal(terr)
		}
		l.Release()
		return a.ID
	}

	// Deny keeps waiting_user and never takes over.
	aid := makeWaiting()
	dec, sess, terr := env.mgr.DecideApproval(ctx, aid, false)
	if terr != nil || dec.Status != "rejected" || sess.State != StateWaitingUser {
		t.Errorf("deny: approval=%+v session=%+v err=%v", dec, sess, terr)
	}
	if atomic.LoadInt32(&env.ego.takeoverCount) != 0 {
		t.Errorf("deny must not call takeover")
	}

	// Expired approval fails and is marked expired.
	aid2 := makeWaiting()
	env.advance(121 * time.Second)
	dec2, sess2, terr := env.mgr.DecideApproval(ctx, aid2, true)
	if terr == nil || terr.Code != "approval_expired" || dec2.Status != "expired" || sess2.State != StateWaitingUser {
		t.Errorf("expiry: approval=%+v session=%+v err=%v", dec2, sess2, terr)
	}

	// Takeover runtime failure keeps waiting_user and marks approval failed.
	aid3 := makeWaiting()
	env.ego.takeoverErr = &ego.OpError{Code: "upstream_error", Message: "boom"}
	dec3, sess3, terr := env.mgr.DecideApproval(ctx, aid3, true)
	if terr == nil || dec3.Status != "failed" || sess3.State != StateWaitingUser {
		t.Errorf("takeover failure: approval=%+v session=%+v err=%v", dec3, sess3, terr)
	}
	env.ego.takeoverErr = nil

	// Ownership still with user after takeover keeps waiting_user.
	aid4 := makeWaiting()
	env.ego.ownership = "agentDelegatedToUser"
	dec4, sess4, terr := env.mgr.DecideApproval(ctx, aid4, true)
	if terr == nil || terr.Code != "takeover_failed" || dec4.Status != "failed" || sess4.State != StateWaitingUser {
		t.Errorf("ownership failure: approval=%+v session=%+v err=%v", dec4, sess4, terr)
	}
	env.ego.ownership = ""
}

func TestRecoverDoesNotTakeOver(t *testing.T) {
	env := newTestEnv(t)
	ctx := context.Background()
	s, _ := env.mgr.Create(ctx, env.keyID, env.keyName, env.perm)
	// Simulate restart: mark session interrupted directly.
	s.State = StateInterrupted
	s.SnapshotID = "snap_old"
	if err := env.st.UpdateSession(s); err != nil {
		t.Fatal(err)
	}
	// Ownership with user -> waiting_user, no takeover.
	env.ego.ownership = "agentDelegatedToUser"
	rec, terr := env.mgr.Recover(ctx, s.ID)
	if terr != nil {
		t.Fatalf("Recover user: %v", terr)
	}
	if rec.State != StateWaitingUser || rec.Ownership != "agentDelegatedToUser" {
		t.Errorf("recover user = %+v", rec)
	}
	if atomic.LoadInt32(&env.ego.takeoverCount) != 0 {
		t.Errorf("Recover must never call takeover")
	}
	// Ownership agent -> active; no old ops replayed (only ownership calls).
	env.ego.ownership = ""
	s.State = StateInterrupted
	_ = env.st.UpdateSession(s)
	before := env.ego.callCount("")
	rec2, terr := env.mgr.Recover(ctx, s.ID)
	if terr != nil {
		t.Fatalf("Recover agent: %v", terr)
	}
	if rec2.State != StateActive || rec2.SnapshotID != "" {
		t.Errorf("recover agent = %+v", rec2)
	}
	if env.ego.callCount("")-before != 1 {
		t.Errorf("recover should call runtime once, called %d times", env.ego.callCount("")-before)
	}
	if atomic.LoadInt32(&env.ego.takeoverCount) != 0 {
		t.Errorf("Recover must never call takeover")
	}
}

func TestOnlyDecideApprovalCallsTakeOver(t *testing.T) {
	// Static check: in non-test Go files, `.TakeOverTaskSpace(` appears only in
	// internal/session/approvals.go.
	root, err := filepath.Abs("../..")
	if err != nil {
		t.Fatal(err)
	}
	var hits []string
	err = filepath.Walk(root, func(path string, info os.FileInfo, err error) error {
		if err != nil {
			return err
		}
		if info.IsDir() {
			if info.Name() == ".git" || info.Name() == "desktop" || info.Name() == "bin" {
				return filepath.SkipDir
			}
			return nil
		}
		if !strings.HasSuffix(path, ".go") || strings.HasSuffix(path, "_test.go") {
			return nil
		}
		data, err := os.ReadFile(path)
		if err != nil {
			return err
		}
		if strings.Contains(string(data), ".TakeOverTaskSpace(") {
			rel, _ := filepath.Rel(root, path)
			hits = append(hits, filepath.ToSlash(rel))
		}
		return nil
	})
	if err != nil {
		t.Fatal(err)
	}
	if len(hits) != 1 || !strings.HasSuffix(hits[0], "internal/session/approvals.go") {
		t.Errorf("TakeOverTaskSpace call sites = %v, want only internal/session/approvals.go", hits)
	}
}

func TestParseProfilesAndResolve(t *testing.T) {
	realShape := json.RawMessage(`{"profiles":[{"id":"Default","name":"Desk User","isDefault":true},{"id":"Work","name":"Work","isDefault":false}]}`)
	profiles, err := ParseProfiles(realShape)
	if err != nil {
		t.Fatalf("ParseProfiles: %v", err)
	}
	if len(profiles) != 2 || profiles[0].ID != "Default" || profiles[0].Name != "Desk User" || !profiles[0].IsDefault || profiles[1].ID != "Work" || profiles[1].IsDefault {
		t.Errorf("profiles = %+v", profiles)
	}
	if id, migrated, amb := ResolveProfile(profiles, "Default"); id != "Default" || migrated || amb {
		t.Errorf("resolve id = %q %v %v", id, migrated, amb)
	}
	if id, migrated, amb := ResolveProfile(profiles, "Desk User"); id != "Default" || !migrated || amb {
		t.Errorf("resolve unique display name = %q %v %v", id, migrated, amb)
	}
	if id, _, amb := ResolveProfile(profiles, "Missing"); id != "" || amb {
		t.Errorf("resolve missing = %q amb=%v", id, amb)
	}
	ambProfiles := []Profile{{ID: "P1", Name: "Same", IsDefault: true}, {ID: "P2", Name: "Same"}}
	if id, migrated, amb := ResolveProfile(ambProfiles, "Same"); id != "" || migrated || !amb {
		t.Errorf("resolve ambiguous = %q %v %v", id, migrated, amb)
	}
	for _, raw := range []string{
		`{"profiles":["A","B"]}`,
		`[{"id":"A","name":"Alpha","is_default":true}]`,
		`["Solo"]`,
	} {
		if _, err := ParseProfiles(json.RawMessage(raw)); err != nil {
			t.Errorf("ParseProfiles(%s) failed: %v", raw, err)
		}
	}
}

func TestParseCreatedProfile(t *testing.T) {
	got, err := ParseCreatedProfile(json.RawMessage(`{"id":"profile-7","name":"QA Profile"}`))
	if err != nil {
		t.Fatalf("ParseCreatedProfile: %v", err)
	}
	if got.ID != "profile-7" || got.Name != "QA Profile" {
		t.Errorf("created profile = %+v", got)
	}
	wrapped, err := ParseCreatedProfile(json.RawMessage(`{"profile":{"id":" p2 ","name":" "}}`))
	if err != nil {
		t.Fatalf("ParseCreatedProfile wrapped: %v", err)
	}
	if wrapped.ID != "p2" || wrapped.Name != "p2" {
		t.Errorf("wrapped/fallback name = %+v", wrapped)
	}
	for _, raw := range []string{``, `{}`, `{"id":"  ","name":"x"}`, `{"name":"no-id"}`, `[]`} {
		if _, err := ParseCreatedProfile(json.RawMessage(raw)); err == nil {
			t.Errorf("ParseCreatedProfile(%q) accepted invalid payload", raw)
		}
	}
}

func TestProfileResolutionAndMigration(t *testing.T) {
	env := newTestEnv(t)
	ctx := context.Background()
	env.ego.profilesData = json.RawMessage(`{"profiles":[{"id":"Default","name":"Desk User","isDefault":true},{"id":"Work","name":"Work","isDefault":false}]}`)

	// Direct runtime ID binding works and passes profile_id (not display name).
	s1, terr := env.mgr.Create(ctx, env.keyID, env.keyName, env.perm)
	if terr != nil {
		t.Fatalf("Create with Default id: %v", terr)
	}
	call, _ := env.ego.lastCall("session_create")
	if call.Args["profile_id"] != "Default" {
		t.Errorf("session_create profile_id = %v, want Default", call.Args["profile_id"])
	}
	if _, hasProfileKey := call.Args["profile"]; hasProfileKey {
		t.Errorf("session_create must not send legacy profile option: %v", call.Args)
	}
	if s1.Profile != "Default" {
		t.Errorf("session profile = %q", s1.Profile)
	}

	// Legacy display-name binding that maps uniquely is migrated to the
	// runtime profile id (and audited).
	legacyID, _, _, _ := auth.NewToken()
	scopes, adv, domains, _ := policy.MarshalPermission(policy.Permission{Scopes: policy.StandardScopes(), Profile: "Desk User"})
	if err := env.st.CreateKey(store.Key{ID: legacyID, Name: "legacy", SecretHash: []byte{1}, Profile: "Desk User",
		ScopesJSON: scopes, AdvancedJSON: adv, AllowedDomainsJSON: domains, CreatedAt: env.now, UpdatedAt: env.now}); err != nil {
		t.Fatal(err)
	}
	legacyPerm := policy.Permission{Scopes: policy.StandardScopes(), Profile: "Desk User"}
	s2, terr := env.mgr.Create(ctx, legacyID, "legacy", legacyPerm)
	if terr != nil {
		t.Fatalf("Create with unique legacy display name: %v", terr)
	}
	if s2.Profile != "Default" {
		t.Errorf("legacy session profile = %q, want Default after migration", s2.Profile)
	}
	k, _ := env.st.GetKey(legacyID)
	if k.Profile != "Default" {
		t.Errorf("legacy key not migrated: %q", k.Profile)
	}
	params, auditKeyID := env.migratedAudit(t)
	if !strings.Contains(params, "Desk User") || !strings.Contains(params, "Default") || auditKeyID != legacyID {
		t.Errorf("missing/invalid key.profile_migrated audit: key=%q params=%q", auditKeyID, params)
	}
	call2, _ := env.ego.lastCall("session_create")
	if call2.Args["profile_id"] != "Default" {
		t.Errorf("migrated session_create profile_id = %v", call2.Args["profile_id"])
	}

	// Ambiguous display name is NOT migrated and is rejected explicitly.
	env.ego.profilesData = json.RawMessage(`{"profiles":[{"id":"P1","name":"Same","isDefault":true},{"id":"P2","name":"Same","isDefault":false}]}`)
	ambID, _, _, _ := auth.NewToken()
	scopesA, advA, domainsA, _ := policy.MarshalPermission(policy.Permission{Scopes: policy.StandardScopes(), Profile: "Same"})
	_ = env.st.CreateKey(store.Key{ID: ambID, Name: "amb", SecretHash: []byte{1}, Profile: "Same",
		ScopesJSON: scopesA, AdvancedJSON: advA, AllowedDomainsJSON: domainsA, CreatedAt: env.now, UpdatedAt: env.now})
	createsBefore := env.ego.callCount("session_create")
	_, terr = env.mgr.Create(ctx, ambID, "amb", policy.Permission{Scopes: policy.StandardScopes(), Profile: "Same"})
	if terr == nil || terr.Code != "profile_ambiguous" {
		t.Errorf("ambiguous binding err = %v, want profile_ambiguous", terr)
	}
	if env.ego.callCount("session_create") != createsBefore {
		t.Errorf("ambiguous binding must not call runtime session_create")
	}
	kAmb, _ := env.st.GetKey(ambID)
	if kAmb.Profile != "Same" {
		t.Errorf("ambiguous binding was migrated to %q", kAmb.Profile)
	}

	// Missing profile is rejected.
	_, terr = env.mgr.Create(ctx, legacyID, "legacy", policy.Permission{Scopes: policy.StandardScopes(), Profile: "Missing"})
	if terr == nil || terr.Code != "profile_not_found" {
		t.Errorf("missing binding err = %v, want profile_not_found", terr)
	}
}

func (e *testEnv) migratedAudit(t *testing.T) (string, string) {
	t.Helper()
	page, err := e.rec.Query(store.AuditFilter{Tool: "key.profile_migrated", Limit: 10})
	if err != nil || len(page.Items) == 0 {
		return "", ""
	}
	return page.Items[0].ParamsRedacted, page.Items[0].KeyID
}

type capturedEvent struct {
	name string
	data map[string]any
}

func TestLifecycleEventsEmittedAndPendingApprovalCanceledOnClose(t *testing.T) {
	env := newTestEnv(t)
	ctx := context.Background()
	var events []capturedEvent
	env.mgr.SetOnEvent(func(name string, data any) {
		m, _ := data.(map[string]any)
		cp := map[string]any{}
		for k, v := range m {
			cp[k] = v
		}
		events = append(events, capturedEvent{name: name, data: cp})
	})
	find := func(name, idKey, id string) []capturedEvent {
		var out []capturedEvent
		for _, ev := range events {
			if ev.name == name && ev.data[idKey] == id {
				out = append(out, ev)
			}
		}
		return out
	}

	// session_create emits session.updated.
	s1, terr := env.mgr.Create(ctx, env.keyID, env.keyName, env.perm)
	if terr != nil {
		t.Fatalf("Create: %v", terr)
	}
	if evs := find("session.updated", "id", s1.ID); len(evs) != 1 || evs[0].data["state"] != StateActive {
		t.Fatalf("create events = %+v", evs)
	}
	events = nil

	// handoff via Lease emits waiting_user after Release persists it.
	lease, terr := env.mgr.Acquire(ctx, env.keyID, s1.ID)
	if terr != nil {
		t.Fatal(terr)
	}
	if terr := lease.Handoff(ctx, "user"); terr != nil {
		t.Fatal(terr)
	}
	lease.Release()
	evs := find("session.updated", "id", s1.ID)
	if len(evs) != 1 || evs[0].data["state"] != StateWaitingUser || evs[0].data["ownership"] != "agentDelegatedToUser" {
		t.Fatalf("handoff events = %+v", evs)
	}
	events = nil

	// resume_request emits approval.created.
	lease, terr = env.mgr.Acquire(ctx, env.keyID, s1.ID)
	if terr != nil {
		t.Fatal(terr)
	}
	appr, terr := lease.RequestResume(ctx, "please")
	if terr != nil {
		t.Fatal(terr)
	}
	lease.Release()
	created := find("approval.created", "id", appr.ID)
	if len(created) != 1 || created[0].data["status"] != "awaiting_user_approval" {
		t.Fatalf("approval.created events = %+v", created)
	}
	events = nil

	// MCP-tool-style close on waiting_user cancels pending approval + emits events.
	lease, terr = env.mgr.Acquire(ctx, env.keyID, s1.ID)
	if terr != nil {
		t.Fatal(terr)
	}
	if terr := lease.Close(ctx); terr != nil {
		t.Fatal(terr)
	}
	lease.Release()
	if got, _ := env.st.FindPendingApproval(s1.ID); got.ID != "" {
		t.Errorf("pending approval not canceled after close: %+v", got)
	}
	if evs := find("approval.updated", "id", appr.ID); len(evs) != 1 || evs[0].data["status"] != "canceled" {
		t.Errorf("approval cancel events = %+v", evs)
	}
	if evs := find("session.updated", "id", s1.ID); len(evs) != 1 || evs[0].data["state"] != StateClosed {
		t.Errorf("close events = %+v", evs)
	}
	// Closing preserves the real browser ownership record (stale user ownership
	// stays in the stored row; display logic gives terminal state priority).
	if s1After, _ := env.st.GetSession(s1.ID); s1After.State != StateClosed || s1After.Ownership != "agentDelegatedToUser" {
		t.Errorf("closed session should keep ownership record: %+v", s1After)
	}
	events = nil

	// IPC-style CloseSession cancels pending approvals and emits events too.
	s2, terr := env.mgr.Create(ctx, env.keyID, env.keyName, env.perm)
	if terr != nil {
		t.Fatal(terr)
	}
	lease, _ = env.mgr.Acquire(ctx, env.keyID, s2.ID)
	_ = lease.Handoff(ctx, "user")
	lease.Release()
	lease, _ = env.mgr.Acquire(ctx, env.keyID, s2.ID)
	appr2, terr := lease.RequestResume(ctx, "again")
	if terr != nil {
		t.Fatal(terr)
	}
	lease.Release()
	events = nil
	if _, terr := env.mgr.CloseSession(ctx, s2.ID); terr != nil {
		t.Fatal(terr)
	}
	if evs := find("approval.updated", "id", appr2.ID); len(evs) != 1 || evs[0].data["status"] != "canceled" {
		t.Errorf("IPC close approval events = %+v", evs)
	}
	if evs := find("session.updated", "id", s2.ID); len(evs) != 1 || evs[0].data["state"] != StateClosed {
		t.Errorf("IPC close session events = %+v", evs)
	}
	if s2After, _ := env.st.GetSession(s2.ID); s2After.State != StateClosed || s2After.Ownership != "agentDelegatedToUser" {
		t.Errorf("IPC closed session should keep ownership record: %+v", s2After)
	}
	events = nil

	// approve/reject decisions emit approval.decided (+ session.updated on approve).
	s3, terr := env.mgr.Create(ctx, env.keyID, env.keyName, env.perm)
	if terr != nil {
		t.Fatal(terr)
	}
	lease, _ = env.mgr.Acquire(ctx, env.keyID, s3.ID)
	_ = lease.Handoff(ctx, "user")
	lease.Release()
	lease, _ = env.mgr.Acquire(ctx, env.keyID, s3.ID)
	appr3, terr := lease.RequestResume(ctx, "approve")
	if terr != nil {
		t.Fatal(terr)
	}
	lease.Release()
	events = nil
	if _, _, terr := env.mgr.DecideApproval(ctx, appr3.ID, true); terr != nil {
		t.Fatal(terr)
	}
	if evs := find("approval.decided", "id", appr3.ID); len(evs) != 1 || evs[0].data["status"] != "approved" {
		t.Errorf("approve events = %+v", evs)
	}
	if evs := find("session.updated", "id", s3.ID); len(evs) != 1 || evs[0].data["state"] != StateActive {
		t.Errorf("approve session events = %+v", evs)
	}

	// Key revocation on a waiting_user session marks it revoked, cancels its
	// pending approval and preserves the browser ownership record.
	s4, terr := env.mgr.Create(ctx, env.keyID, env.keyName, env.perm)
	if terr != nil {
		t.Fatal(terr)
	}
	lease, _ = env.mgr.Acquire(ctx, env.keyID, s4.ID)
	_ = lease.Handoff(ctx, "user")
	lease.Release()
	lease, _ = env.mgr.Acquire(ctx, env.keyID, s4.ID)
	appr4, terr := lease.RequestResume(ctx, "revoke")
	if terr != nil {
		t.Fatal(terr)
	}
	lease.Release()
	events = nil
	env.mgr.RevokeKeySessions(ctx, env.keyID)
	s4After, _ := env.st.GetSession(s4.ID)
	if s4After.State != StateRevoked || s4After.Ownership != "agentDelegatedToUser" {
		t.Errorf("revoked session should keep ownership record: %+v", s4After)
	}
	if evs := find("session.updated", "id", s4.ID); len(evs) != 1 || evs[0].data["state"] != StateRevoked {
		t.Errorf("revoke session events = %+v", evs)
	}
	if evs := find("approval.updated", "id", appr4.ID); len(evs) != 1 || evs[0].data["status"] != "canceled" {
		t.Errorf("revoke approval events = %+v", evs)
	}
}
