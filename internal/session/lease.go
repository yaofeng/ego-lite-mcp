package session

import (
	"context"
	"encoding/json"
	"errors"
	"strings"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

// CheckState enforces the session state machine for a browser tool before it
// executes any runtime command.
func (l *Lease) CheckState(tool string) *policy.ToolError {
	s := l.Session
	if tool == "session_close" {
		if s.State == StateClosed {
			return policy.ToolErr("session_closed", "browser session is already closed")
		}
		if s.State == StateRevoked {
			return policy.ToolErr("session_revoked", "browser session was revoked")
		}
		return nil
	}
	switch s.State {
	case StateWaitingUser:
		return policy.ToolErr("session_handed_off", "control of this task space is with the user; call resume_request and wait for explicit approval")
	case StateDomainBlocked:
		return policy.ToolErr("domain_not_allowed", "session is domain-blocked; only session_close is allowed")
	case StateClosed:
		return policy.ToolErr("session_closed", "browser session is closed")
	case StateRevoked:
		return policy.ToolErr("session_revoked", "browser session was revoked")
	case StateInterrupted:
		return policy.ToolErr("session_interrupted", "browser session is interrupted; recover it from the desktop app")
	case StateCreating:
		return policy.ToolErr("session_not_ready", "browser session is still being created")
	}
	if s.FreshReadRequired && tool != "page_info" && tool != "snapshot" {
		return policy.ToolErr("snapshot_required", "call snapshot after resume before using other browser tools")
	}
	return nil
}

// CheckSnapshotRef enforces the snapshot/ref rules: ref-based operations must
// carry the current snapshot_id; after writes/navigation/tabs/handoff/resume
// the old id is invalid.
func (l *Lease) CheckSnapshotRef(ref, snapshotID string) *policy.ToolError {
	if ref == "" {
		return nil
	}
	s := l.Session
	if s.FreshReadRequired {
		return policy.ToolErr("snapshot_required", "call snapshot after resume before ref-based operations")
	}
	if snapshotID == "" {
		return policy.ToolErr("snapshot_required", "ref-based operations require the current snapshot_id")
	}
	if s.SnapshotID == "" || snapshotID != s.SnapshotID {
		return policy.ToolErr("stale_snapshot_ref", "snapshot_id is stale; call snapshot again")
	}
	return nil
}

// InvalidateSnapshot makes the current snapshot id unusable after a write,
// navigation, tab switch or handoff/resume.
func (l *Lease) InvalidateSnapshot() {
	l.Session.SnapshotID = ""
}

// MarkHandedOff moves the session to waiting_user (never auto-takeover).
func (l *Lease) MarkHandedOff() {
	l.Session.State = StateWaitingUser
	l.Session.Ownership = "agentDelegatedToUser"
	l.Session.SnapshotID = ""
}

// MarkDomainBlocked locks the session to session_close only.
func (l *Lease) MarkDomainBlocked() {
	l.Session.State = StateDomainBlocked
	l.Session.SnapshotID = ""
}

// opContext combines the caller context with the lease cancellation context so
// that key revocation, pause, session cancel and shutdown cancel in-flight
// runtime operations.
func (l *Lease) opContext(ctx context.Context) (context.Context, context.CancelFunc) {
	if ctx == nil {
		ctx = context.Background()
	}
	if l.ctx == nil {
		return ctx, func() {}
	}
	combined, cancel := context.WithCancel(ctx)
	stop := context.AfterFunc(l.ctx, cancel)
	return combined, func() {
		stop()
		cancel()
	}
}

// RunOp executes a runtime op and maps handoff/ownership signals to
// session_handed_off plus waiting_user state.
func (l *Lease) RunOp(ctx context.Context, op string, args map[string]any, timeout time.Duration) (ego.OpResult, *policy.ToolError) {
	if ctx == nil {
		ctx = context.Background()
	}
	if timeout <= 0 {
		timeout = l.m.egoTimeout
	}
	if args == nil {
		args = map[string]any{}
	}
	if _, ok := args["space_name"]; !ok && l.Session.SpaceName != "" {
		args["space_name"] = l.Session.SpaceName
	}
	if _, ok := args["selected_tab"]; !ok && l.Session.SelectedTab != "" {
		args["selected_tab"] = l.Session.SelectedTab
	}
	if _, ok := args["emulations"]; !ok && l.emulationAppliesToOp(op, args) {
		if ems := l.emulationSnapshot(); len(ems) > 0 {
			args["emulations"] = ems
		}
	}
	opCtx, cancel := l.opContext(ctx)
	defer cancel()
	res, opErr := l.m.ego.RunOp(opCtx, op, args, timeout, nil)
	if opErr != nil {
		return res, MapUpstreamError(opErr)
	}
	if res.HandedOff() {
		l.MarkHandedOff()
		return res, policy.ToolErr("session_handed_off", "control of this task space is with the user; call resume_request and wait for explicit approval")
	}
	return res, nil
}

// pageOps resolve or act on the session's current page and therefore need the
// stored device-metrics override re-applied inside the runtime round.
var pageOps = map[string]bool{
	"navigate":      true,
	"page_info":     true,
	"snapshot":      true,
	"click":         true,
	"fill":          true,
	"wait_for":      true,
	"extract":       true,
	"screenshot":    true,
	"page_evaluate": true,
	"cdp":           true,
	"upload":        true,
	"download":      true,
}

func (l *Lease) emulationAppliesToOp(op string, args map[string]any) bool {
	if !pageOps[op] {
		return false
	}
	if op == "cdp" {
		// Handoff clear manages its own per-component cleanup. Explicit
		// emulation set/clear commands establish the round's final components;
		// pre-replaying the previous profile before a clear or replace is
		// pointless and could make a clear into extra CDP calls.
		if hc, _ := args["handoff_clear"].(bool); hc {
			return false
		}
		if method, _ := args["method"].(string); policy.IsCDPEmulationMutation(method) {
			return false
		}
	}
	return true
}

func (l *Lease) updateEmulation(targetID string, update func(policy.EmulationProfile) policy.EmulationProfile) {
	if l == nil || l.m == nil || l.Session == nil {
		return
	}
	if targetID == "" {
		targetID = l.Session.SelectedTab
	}
	l.m.emulationMu.Lock()
	defer l.m.emulationMu.Unlock()
	tabs := l.m.emulation[l.Session.ID]
	if tabs == nil {
		tabs = map[string]policy.EmulationProfile{}
		l.m.emulation[l.Session.ID] = tabs
	}
	profile := update(tabs[targetID])
	if profile.Empty() {
		delete(tabs, targetID)
		if len(tabs) == 0 {
			delete(l.m.emulation, l.Session.ID)
		}
		return
	}
	tabs[targetID] = profile
}

// MarkUserAgentActive records that this session applied a user-agent override
// on the runtime target identified by targetID.
func (l *Lease) MarkUserAgentActive(targetID string, ua policy.UserAgentOverride) {
	l.updateEmulation(targetID, func(p policy.EmulationProfile) policy.EmulationProfile {
		cp := ua
		p.UserAgent = &cp
		return p
	})
}

// MarkUserAgentCleared records that this session reset the user-agent override
// on the runtime target identified by targetID.
func (l *Lease) MarkUserAgentCleared(targetID string) {
	l.updateEmulation(targetID, func(p policy.EmulationProfile) policy.EmulationProfile {
		p.UserAgent = nil
		return p
	})
}

// MarkTouchActive records that this session enabled touch emulation on the
// runtime target identified by targetID.
func (l *Lease) MarkTouchActive(targetID string, touch policy.TouchEmulation) {
	l.updateEmulation(targetID, func(p policy.EmulationProfile) policy.EmulationProfile {
		cp := touch
		p.Touch = &cp
		return p
	})
}

// MarkTouchCleared records that this session disabled touch emulation on the
// runtime target identified by targetID.
func (l *Lease) MarkTouchCleared(targetID string) {
	l.updateEmulation(targetID, func(p policy.EmulationProfile) policy.EmulationProfile {
		p.Touch = nil
		return p
	})
}

// MarkDeviceMetricsActive records that this session applied a device-metrics
// override on the runtime target identified by targetID.
func (l *Lease) MarkDeviceMetricsActive(targetID string, metrics policy.DeviceMetrics) {
	l.updateEmulation(targetID, func(p policy.EmulationProfile) policy.EmulationProfile {
		cp := metrics
		p.Metrics = &cp
		return p
	})
}

// MarkDeviceMetricsCleared records that this session cleared a device-metrics
// override on the runtime target identified by targetID.
func (l *Lease) MarkDeviceMetricsCleared(targetID string) {
	l.updateEmulation(targetID, func(p policy.EmulationProfile) policy.EmulationProfile {
		p.Metrics = nil
		return p
	})
}

func (l *Lease) removeEmulationTarget(targetID string) {
	if l == nil || l.m == nil || l.Session == nil {
		return
	}
	if targetID == "" {
		targetID = l.Session.SelectedTab
	}
	if targetID == "" {
		l.forgetAllEmulation()
		return
	}
	l.m.emulationMu.Lock()
	defer l.m.emulationMu.Unlock()
	tabs := l.m.emulation[l.Session.ID]
	if tabs == nil {
		return
	}
	delete(tabs, targetID)
	if len(tabs) == 0 {
		delete(l.m.emulation, l.Session.ID)
	}
}

func cloneEmulationProfile(p policy.EmulationProfile) policy.EmulationProfile {
	out := p
	if p.UserAgent != nil {
		ua := *p.UserAgent
		if p.UserAgent.UserAgentMetadata != nil {
			md := *p.UserAgent.UserAgentMetadata
			md.Brands = append([]policy.UserAgentBrand(nil), p.UserAgent.UserAgentMetadata.Brands...)
			md.FullVersionList = append([]policy.UserAgentBrand(nil), p.UserAgent.UserAgentMetadata.FullVersionList...)
			md.FormFactors = append([]string(nil), p.UserAgent.UserAgentMetadata.FormFactors...)
			ua.UserAgentMetadata = &md
		}
		out.UserAgent = &ua
	}
	if p.Touch != nil {
		touch := *p.Touch
		out.Touch = &touch
	}
	if p.Metrics != nil {
		metrics := *p.Metrics
		if p.Metrics.ScreenOrientation != nil {
			orientation := *p.Metrics.ScreenOrientation
			metrics.ScreenOrientation = &orientation
		}
		out.Metrics = &metrics
	}
	return out
}

// emulationSnapshot returns a copy of the session's target-keyed emulation
// profiles for injection into a runtime round.
func (l *Lease) emulationSnapshot() map[string]policy.EmulationProfile {
	if l == nil || l.m == nil || l.Session == nil {
		return nil
	}
	l.m.emulationMu.Lock()
	defer l.m.emulationMu.Unlock()
	tabs := l.m.emulation[l.Session.ID]
	if len(tabs) == 0 {
		return nil
	}
	out := make(map[string]policy.EmulationProfile, len(tabs))
	for id, profile := range tabs {
		out[id] = cloneEmulationProfile(profile)
	}
	return out
}

// EmulationActiveOnCurrentTab reports whether this session has any stored
// emulation profile that could apply to the current tab. With an explicit
// selected tab the target id is checked directly; on the default tab the
// runtime resolves the actual target per round.
func (l *Lease) EmulationActiveOnCurrentTab() bool {
	ems := l.emulationSnapshot()
	if len(ems) == 0 {
		return false
	}
	if sel := l.Session.SelectedTab; sel != "" {
		_, ok := ems[sel]
		return ok
	}
	return true
}

// NoteTabClosed removes emulation tracking for the closed tab (and for the
// previously selected/default tab when it was the one closed).
func (l *Lease) NoteTabClosed(prevSelected, closedID, requestedID, label string, closingCurrent bool) {
	if l == nil || l.m == nil || l.Session == nil {
		return
	}
	l.m.emulationMu.Lock()
	defer l.m.emulationMu.Unlock()
	tabs := l.m.emulation[l.Session.ID]
	if len(tabs) == 0 {
		return
	}
	for key := range tabs {
		switch {
		case key != "" && key == closedID:
			delete(tabs, key)
		case requestedID != "" && key == requestedID:
			delete(tabs, key)
		case label != "" && key == label:
			delete(tabs, key)
		case closingCurrent && key == prevSelected:
			delete(tabs, key)
		}
	}
	if len(tabs) == 0 {
		delete(l.m.emulation, l.Session.ID)
	}
}

func (m *Manager) forgetEmulation(sessionID string) {
	m.emulationMu.Lock()
	delete(m.emulation, sessionID)
	m.emulationMu.Unlock()
}

func (l *Lease) forgetAllEmulation() {
	if l == nil || l.m == nil || l.Session == nil {
		return
	}
	l.m.forgetEmulation(l.Session.ID)
}

// clearEmulationBeforeHandoff best-effort clears every active emulation
// component when this session set them on the runtime target that is actually
// current. The script only clears when the resolved target is in
// emulation_profiles so a default-tab setting is never applied to a different
// tab. Each component is attempted even if another component fails; failures
// never block handoff. The target's replay record is discarded either way so
// a later resume cannot resurrect the old state; records for other targets
// stay intact.
func (l *Lease) clearEmulationBeforeHandoff(ctx context.Context) {
	ems := l.emulationSnapshot()
	if len(ems) == 0 {
		return
	}
	if sel := l.Session.SelectedTab; sel != "" {
		if _, ok := ems[sel]; !ok {
			return
		}
	}
	profiles := make(map[string]policy.EmulationProfile, len(ems))
	for id, profile := range ems {
		profiles[id] = profile
	}
	res, terr := l.RunOp(ctx, "cdp", map[string]any{
		"emulation_profiles": profiles,
		"handoff_clear":      true,
	}, l.m.egoTimeout)
	if terr != nil {
		l.forgetAllEmulation()
		return
	}
	var out struct {
		TargetID string `json:"target_id"`
		Skipped  bool   `json:"skipped"`
	}
	if len(res.Data) > 0 {
		_ = json.Unmarshal(res.Data, &out)
	}
	if out.Skipped {
		return
	}
	target := out.TargetID
	if target == "" {
		target = l.Session.SelectedTab
	}
	if target != "" {
		l.removeEmulationTarget(target)
	} else {
		l.forgetAllEmulation()
	}
}

// Handoff implements the handoff tool. Repeated calls in waiting_user are
// idempotent.
func (l *Lease) Handoff(ctx context.Context, reason string) *policy.ToolError {
	switch l.Session.State {
	case StateWaitingUser:
		l.Session.Ownership = "agentDelegatedToUser"
		return nil
	case StateActive:
	default:
		return policy.ToolErr("session_not_active", "handoff requires an active session")
	}
	// Restore the viewport for the user when this session set emulation on the
	// current tab. Best effort: clear errors are ignored and handoff continues.
	l.clearEmulationBeforeHandoff(ctx)
	opCtx, cancel := l.opContext(ctx)
	defer cancel()
	res, opErr := l.m.ego.RunOp(opCtx, "handoff", map[string]any{
		"space_name": l.Session.SpaceName,
		"reason":     reason,
	}, l.m.egoTimeout, nil)
	if opErr != nil {
		return MapUpstreamError(opErr)
	}
	_ = res
	// After handoff the user controls the space. Never check ownership to take
	// control back here.
	l.MarkHandedOff()
	return nil
}

// RequestResume creates (or returns the existing pending) approval for a
// waiting session. It never changes ownership or calls takeover.
func (l *Lease) RequestResume(ctx context.Context, reason string) (store.Approval, *policy.ToolError) {
	if l.Session.State != StateWaitingUser {
		return store.Approval{}, policy.ToolErr("not_waiting_user", "session is not waiting for the user")
	}
	now := l.m.now()
	if existing, err := l.m.st.FindPendingApproval(l.Session.ID); err == nil {
		if now.Before(existing.ExpiresAt) {
			l.m.emitApprovalEvent("approval.updated", existing)
			return existing, nil
		}
		existing.Status = "expired"
		existing.DecidedAt = &now
		if err := l.m.st.UpdateApproval(existing); err != nil {
			return store.Approval{}, policy.ToolErr("internal_error", "failed to expire old approval")
		}
		l.m.emitApprovalEvent("approval.updated", existing)
	}
	approval := store.Approval{
		ID:        newID("appr_"),
		SessionID: l.Session.ID,
		KeyID:     l.KeyID,
		Reason:    reason,
		Status:    "awaiting_user_approval",
		CreatedAt: now,
		ExpiresAt: now.Add(l.m.approvalTTL),
	}
	if err := l.m.st.CreateApproval(approval); err != nil {
		if errors.Is(err, store.ErrPendingApprovalExists) {
			if existing, e := l.m.st.FindPendingApproval(l.Session.ID); e == nil {
				l.m.emitApprovalEvent("approval.updated", existing)
				return existing, nil
			}
		}
		return store.Approval{}, policy.ToolErr("internal_error", "failed to create approval")
	}
	l.m.emitApprovalEvent("approval.created", approval)
	return approval, nil
}

// Close implements session_close. In waiting_user it only closes the local
// record without calling finish or taking control back.
func (l *Lease) Close(ctx context.Context) *policy.ToolError {
	now := l.m.now()
	switch l.Session.State {
	case StateWaitingUser:
		l.Session.State = StateClosed
		l.Session.SnapshotID = ""
		l.Session.ClosedAt = &now
		l.Session.UpdatedAt = now
		l.m.forgetEmulation(l.Session.ID)
		return nil
	case StateActive, StateDomainBlocked:
		opCtx, cancel := l.opContext(ctx)
		defer cancel()
		res, opErr := l.m.ego.RunOp(opCtx, "finish", map[string]any{
			"space_name": l.Session.SpaceName,
			"keep":       []any{},
		}, l.m.egoTimeout, nil)
		if opErr != nil {
			return MapUpstreamError(opErr)
		}
		if res.HandedOff() {
			// Control is with the user: never take over; close locally only.
			l.MarkHandedOff()
		}
	case StateClosed:
		return policy.ToolErr("session_closed", "browser session is already closed")
	case StateRevoked:
		return policy.ToolErr("session_revoked", "browser session was revoked")
	default:
		// interrupted / creating / waiting states without active runtime control
	}
	l.Session.State = StateClosed
	l.Session.SnapshotID = ""
	l.Session.ClosedAt = &now
	l.Session.UpdatedAt = now
	l.m.forgetEmulation(l.Session.ID)
	return nil
}

// VerifyDomainsAfterAction reads all top-level tab URLs after an action and
// blocks the session if any URL is outside the key's allowed domains. With no
// domain rules configured this is a no-op.
func (l *Lease) VerifyDomainsAfterAction(ctx context.Context) *policy.ToolError {
	if len(l.Permission.AllowedDomains) == 0 {
		return nil
	}
	res, opErr := l.m.ego.RunOp(ctx, "tabs_list", map[string]any{
		"space_name": l.Session.SpaceName,
	}, l.m.egoTimeout, nil)
	if opErr != nil {
		return MapUpstreamError(opErr)
	}
	if res.HandedOff() {
		l.MarkHandedOff()
		return policy.ToolErr("session_handed_off", "control of this task space is with the user")
	}
	for _, rawURL := range extractTabURLs(res.Data) {
		// A freshly created tab/space may report about:blank or the exact
		// browser new-tab placeholder chrome://newtab/ before the first
		// navigation. Recognize only that exact internal placeholder when
		// inspecting existing tabs (explicit navigation targets are validated
		// separately and internal schemes remain rejected); all other tabs are
		// still checked.
		if u := strings.TrimSpace(rawURL); u == "" || strings.EqualFold(u, "about:blank") || u == "chrome://newtab/" {
			continue
		}
		if _, terr := policy.ValidateURL(rawURL, l.Permission.AllowedDomains); terr != nil {
			l.MarkDomainBlocked()
			return policy.ToolErr("domain_not_allowed", "navigation reached a disallowed URL: "+terr.Message)
		}
	}
	return nil
}

func extractTabURLs(data json.RawMessage) []string {
	if len(data) == 0 {
		return nil
	}
	var asStrings []string
	if json.Unmarshal(data, &asStrings) == nil {
		return asStrings
	}
	var wrapped struct {
		Tabs []struct {
			URL string `json:"url"`
		} `json:"tabs"`
	}
	if json.Unmarshal(data, &wrapped) == nil && len(wrapped.Tabs) > 0 {
		out := make([]string, 0, len(wrapped.Tabs))
		for _, t := range wrapped.Tabs {
			if t.URL != "" {
				out = append(out, t.URL)
			}
		}
		return out
	}
	var list []struct {
		URL string `json:"url"`
	}
	if json.Unmarshal(data, &list) == nil {
		out := make([]string, 0, len(list))
		for _, t := range list {
			if t.URL != "" {
				out = append(out, t.URL)
			}
		}
		return out
	}
	return nil
}
