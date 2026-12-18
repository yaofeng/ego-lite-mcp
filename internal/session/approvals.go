package session

import (
	"context"
	"encoding/json"
	"errors"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

func (m *Manager) auditEvent(eventName, keyID, decision, summary string, params map[string]any) {
	if m.audit == nil {
		return
	}
	keyName := ""
	if k, err := m.st.GetKey(keyID); err == nil {
		keyName = k.Name
	}
	paramsJSON := "{}"
	if len(params) > 0 {
		if b, err := json.Marshal(params); err == nil {
			paramsJSON = string(b)
		}
	}
	_ = m.audit.RecordEvent(eventName, keyID, keyName, decision, summary, paramsJSON)
}

// DecideApproval is the only business entry point that may call
// TakeOverTaskSpace, and only when approving a still-pending, unexpired
// approval. On any runtime/ownership failure the session stays waiting_user.
func (m *Manager) DecideApproval(ctx context.Context, approvalID string, approve bool) (store.Approval, store.Session, *policy.ToolError) {
	if ctx == nil {
		ctx = context.Background()
	}
	approval, err := m.st.GetApproval(approvalID)
	if err != nil {
		if errors.Is(err, store.ErrNotFound) {
			return store.Approval{}, store.Session{}, policy.ToolErr("approval_not_found", "approval not found")
		}
		return store.Approval{}, store.Session{}, policy.ToolErr("internal_error", "failed to load approval")
	}
	sess, err := m.st.GetSession(approval.SessionID)
	if err != nil {
		return approval, store.Session{}, policy.ToolErr("session_not_found", "browser session not found")
	}
	now := m.now()
	if approval.Status == "expired" {
		return approval, sess, policy.ToolErr("approval_expired", "approval has expired")
	}
	if approval.Status != "awaiting_user_approval" {
		return approval, sess, policy.ToolErr("approval_already_decided", "approval was already decided")
	}
	if !now.Before(approval.ExpiresAt) {
		approval.Status = "expired"
		approval.DecidedAt = &now
		if err := m.st.UpdateApproval(approval); err == nil {
			m.emitApprovalEvent("approval.decided", approval)
		}
		return approval, sess, policy.ToolErr("approval_expired", "approval has expired")
	}

	if !approve {
		approval.Status = "rejected"
		approval.DecidedAt = &now
		if err := m.st.UpdateApproval(approval); err != nil {
			return approval, sess, policy.ToolErr("internal_error", "failed to persist approval decision")
		}
		m.auditEvent("session.resume_rejected", approval.KeyID, "deny", "user rejected resume", map[string]any{
			"approval_id": approval.ID, "session_id": sess.ID, "actor": "local_user",
		})
		m.emitApprovalEvent("approval.decided", approval)
		return approval, sess, nil
	}

	// Lock the session while deciding so concurrent tool calls cannot observe
	// an inconsistent transition.
	lock := m.lockFor(sess.ID)
	if err := lock.acquire(ctx); err != nil {
		return approval, sess, policy.ToolErr("canceled", "approval decision canceled")
	}
	defer lock.release()
	// Re-read under the lock.
	approval, err = m.st.GetApproval(approvalID)
	if err != nil || approval.Status != "awaiting_user_approval" {
		return approval, sess, policy.ToolErr("approval_already_decided", "approval is no longer pending")
	}
	sess, err = m.st.GetSession(approval.SessionID)
	if err != nil {
		return approval, store.Session{}, policy.ToolErr("session_not_found", "browser session not found")
	}
	if sess.State != StateWaitingUser {
		approval.Status = "failed"
		approval.DecidedAt = &now
		if err := m.st.UpdateApproval(approval); err == nil {
			m.emitApprovalEvent("approval.decided", approval)
		}
		return approval, sess, policy.ToolErr("not_waiting_user", "session is not waiting for the user")
	}

	// 1) takeOverTaskSpace - the sole takeover call site in business code.
	if _, opErr := m.ego.TakeOverTaskSpace(ctx, sess.SpaceName, m.egoTimeout); opErr != nil {
		approval.Status = "failed"
		approval.DecidedAt = &now
		if err := m.st.UpdateApproval(approval); err == nil {
			m.emitApprovalEvent("approval.decided", approval)
		}
		m.auditEvent("session.resume_failed", approval.KeyID, "deny", opErr.Message, map[string]any{
			"approval_id": approval.ID, "session_id": sess.ID, "actor": "local_user",
		})
		return approval, sess, MapUpstreamError(opErr)
	}
	// 2) confirm ownership == agent via listTaskSpaces.
	ownership, opErr := m.ego.RunOp(ctx, "ownership", map[string]any{"space_name": sess.SpaceName}, m.egoTimeout, nil)
	if opErr != nil || ownership.HandedOff() || !isAgentOwnership(ownership.Ownership) {
		approval.Status = "failed"
		approval.DecidedAt = &now
		if err := m.st.UpdateApproval(approval); err == nil {
			m.emitApprovalEvent("approval.decided", approval)
		}
		m.auditEvent("session.resume_failed", approval.KeyID, "deny", "ownership not confirmed as agent", map[string]any{
			"approval_id": approval.ID, "session_id": sess.ID, "actor": "local_user",
		})
		return approval, sess, policy.ToolErr("takeover_failed", "runtime did not confirm agent ownership; session stays waiting_user")
	}
	// 3) approve (single use) and activate with fresh_read_required.
	approval.Status = "approved"
	approval.DecidedAt = &now
	if err := m.st.UpdateApproval(approval); err != nil {
		return approval, sess, policy.ToolErr("internal_error", "failed to persist approval")
	}
	sess.State = StateActive
	sess.Ownership = "agent"
	sess.FreshReadRequired = true
	sess.SnapshotID = ""
	sess.UpdatedAt = now
	if err := m.st.UpdateSession(sess); err != nil {
		return approval, sess, policy.ToolErr("internal_error", "failed to persist resumed session")
	}
	m.auditEvent("session.resumed", approval.KeyID, "allow", "user approved resume", map[string]any{
		"approval_id": approval.ID, "session_id": sess.ID, "actor": "local_user",
		"before": StateWaitingUser, "after": StateActive,
	})
	m.emitApprovalEvent("approval.decided", approval)
	m.emitSessionUpdated(sess)
	return approval, sess, nil
}

func isAgentOwnership(ownership string) bool {
	return ownership == "" || (len(ownership) >= 5 && equalFoldASCII(ownership, "agent"))
}

func equalFoldASCII(a, b string) bool {
	if len(a) != len(b) {
		return false
	}
	for i := 0; i < len(a); i++ {
		ca, cb := a[i], b[i]
		if ca >= 'A' && ca <= 'Z' {
			ca += 'a' - 'A'
		}
		if cb >= 'A' && cb <= 'Z' {
			cb += 'a' - 'A'
		}
		if ca != cb {
			return false
		}
	}
	return true
}

// Recover re-attaches an interrupted session to its Space during IPC recovery.
// It never calls takeover: if ownership is with the user the session becomes
// waiting_user; old calls are never replayed.
func (m *Manager) Recover(ctx context.Context, sessionID string) (store.Session, *policy.ToolError) {
	if ctx == nil {
		ctx = context.Background()
	}
	lock := m.lockFor(sessionID)
	if err := lock.acquire(ctx); err != nil {
		return store.Session{}, policy.ToolErr("canceled", "recover canceled")
	}
	defer lock.release()
	sess, err := m.st.GetSession(sessionID)
	if err != nil {
		return store.Session{}, policy.ToolErr("session_not_found", "browser session not found")
	}
	switch sess.State {
	case StateClosed:
		return sess, policy.ToolErr("session_closed", "browser session is closed")
	case StateRevoked:
		return sess, policy.ToolErr("session_revoked", "browser session was revoked")
	case StateInterrupted:
		// proceed
	default:
		return sess, nil
	}
	cctx, cancel := context.WithTimeout(ctx, 10*time.Second)
	defer cancel()
	res, opErr := m.ego.RunOp(cctx, "ownership", map[string]any{"space_name": sess.SpaceName}, 10*time.Second, nil)
	if opErr != nil {
		return sess, MapUpstreamError(opErr)
	}
	now := m.now()
	sess.SnapshotID = ""
	sess.UpdatedAt = now
	if res.HandedOff() || !isAgentOwnership(res.Ownership) {
		sess.State = StateWaitingUser
		sess.Ownership = "agentDelegatedToUser"
	} else {
		sess.State = StateActive
		if res.Ownership != "" {
			sess.Ownership = res.Ownership
		} else {
			sess.Ownership = "agent"
		}
	}
	if err := m.st.UpdateSession(sess); err != nil {
		return sess, policy.ToolErr("internal_error", "failed to persist recovered session")
	}
	m.emitSessionUpdated(sess)
	return sess, nil
}
