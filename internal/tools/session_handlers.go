package tools

import (
	"context"
	"encoding/json"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/session"
)

func (r *Registry) sessionCreate(ctx context.Context, call Call) Result {
	keyName, perm, terr := r.deps.Sessions.FreshKey(call.KeyID)
	if terr != nil {
		return errorResult(terr)
	}
	if err := policy.CheckTool("session_create", perm); err != nil {
		if te, ok := err.(*policy.ToolError); ok {
			return errorResult(te)
		}
		return ErrorResult("permission_denied", err.Error())
	}
	sess, terr := r.deps.Sessions.Create(ctx, call.KeyID, keyName, perm)
	if terr != nil {
		return errorResult(terr)
	}
	return OKResult(map[string]any{
		"session_id": sess.ID,
		"space_id":   sess.SpaceID,
		"space_name": sess.SpaceName,
		"profile":    sess.Profile,
		"state":      sess.State,
	})
}

func (r *Registry) sessionList(call Call) Result {
	if _, _, terr := r.deps.Sessions.FreshKey(call.KeyID); terr != nil {
		return errorResult(terr)
	}
	sessions, err := r.deps.Sessions.ListForKey(call.KeyID)
	if err != nil {
		return ErrorResult("internal_error", "failed to list sessions")
	}
	items := make([]map[string]any, 0, len(sessions))
	for _, s := range sessions {
		items = append(items, map[string]any{
			"session_id": s.ID,
			"space_id":   s.SpaceID,
			"space_name": s.SpaceName,
			"profile":    s.Profile,
			"state":      s.State,
		})
	}
	return OKResult(map[string]any{"sessions": items})
}

func (r *Registry) sessionClose(ctx context.Context, call Call, lease *session.Lease) Result {
	id := lease.Session.ID
	if terr := lease.Close(ctx); terr != nil {
		return errorResult(terr)
	}
	if r.deps.Screenshots != nil {
		r.deps.Screenshots.RemoveSession(id)
	}
	if r.deps.Sessions.OnSessionClosed != nil {
		r.deps.Sessions.OnSessionClosed(id)
	}
	return OKResult(map[string]any{
		"session_id": id,
		"state":      session.StateClosed,
	})
}

func (r *Registry) handoffTool(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var args struct {
		Reason string `json:"reason"`
	}
	_ = json.Unmarshal(raw, &args)
	// Re-check state manually: handoff is idempotent in waiting_user and only
	// otherwise allowed from active.
	switch lease.Session.State {
	case session.StateWaitingUser, session.StateActive:
	default:
		return errorResult(toolErr("session_not_active", "handoff requires an active or waiting_user session"))
	}
	if terr := lease.Handoff(ctx, args.Reason); terr != nil {
		return errorResult(terr)
	}
	return OKResult(map[string]any{
		"session_id": lease.Session.ID,
		"state":      lease.Session.State,
		"ownership":  lease.Session.Ownership,
	})
}

func (r *Registry) resumeRequestTool(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var args struct {
		Reason string `json:"reason"`
	}
	_ = json.Unmarshal(raw, &args)
	approval, terr := lease.RequestResume(ctx, args.Reason)
	if terr != nil {
		return errorResult(terr)
	}
	expiresIn := approval.ExpiresAt.Sub(r.deps.Sessions.Now())
	if expiresIn < 0 {
		expiresIn = 0
	}
	return OKResult(map[string]any{
		"approval_id":        approval.ID,
		"session_id":         approval.SessionID,
		"status":             approval.Status,
		"expires_at":         approval.ExpiresAt.UTC().Format(time.RFC3339),
		"expires_in_seconds": int(expiresIn / time.Second),
	})
}
