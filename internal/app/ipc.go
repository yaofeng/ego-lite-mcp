package app

import (
	"context"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"os"
	"runtime"
	"sort"
	"strings"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/auth"
	"github.com/yaofeng/ego-lite-mcp/internal/buildinfo"
	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/frp"
	"github.com/yaofeng/ego-lite-mcp/internal/ipc"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/session"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

func ipcError(code, msg string) *ipc.Error { return &ipc.Error{Code: code, Message: msg} }

func toolErrToIPC(terr *policy.ToolError) *ipc.Error {
	if terr == nil {
		return ipcError("internal_error", "unknown error")
	}
	return ipcError(terr.Code, terr.Message)
}

func frpErrToIPC(ferr *frp.Error) *ipc.Error {
	if ferr == nil {
		return ipcError("internal_error", "unknown error")
	}
	return &ipc.Error{Code: ferr.Code, Message: ferr.Message, Field: ferr.Field}
}

// parseFRPDraftParams accepts either a bare draft payload, {"draft": {...}} or
// nil (when the caller wants to act on the already saved draft).
func parseFRPDraftParams(params json.RawMessage) (*frp.DraftInput, *ipc.Error) {
	trimmed := strings.TrimSpace(string(params))
	if trimmed == "" || trimmed == "null" || trimmed == "{}" {
		return nil, nil
	}
	var raw map[string]json.RawMessage
	if err := json.Unmarshal(params, &raw); err != nil {
		return nil, ipcError("invalid_params", "invalid frp config payload")
	}
	if draftRaw, ok := raw["draft"]; ok && strings.TrimSpace(string(draftRaw)) != "null" {
		var in frp.DraftInput
		if err := json.Unmarshal(draftRaw, &in); err != nil {
			return nil, ipcError("invalid_params", "invalid frp draft payload")
		}
		return &in, nil
	}
	for _, k := range []string{"listen_host", "listen_port", "proxy_bind_host", "tls_force", "allowed_ports", "http_port", "https_port", "external_addresses"} {
		if _, ok := raw[k]; ok {
			var in frp.DraftInput
			if err := json.Unmarshal(params, &in); err != nil {
				return nil, ipcError("invalid_params", "invalid frp draft payload")
			}
			return &in, nil
		}
	}
	return nil, nil
}

func frpApplyStart(params json.RawMessage) bool {
	var p struct {
		Start *bool `json:"start"`
	}
	if err := json.Unmarshal(params, &p); err == nil && p.Start != nil {
		return *p.Start
	}
	return false
}

// DispatchIPC implements every local IPC method (v=1).
func (a *App) DispatchIPC(ctx context.Context, method string, params json.RawMessage) (any, *ipc.Error) {
	if ctx == nil {
		ctx = context.Background()
	}
	switch method {
	case "system.status":
		return a.ipcStatus(), nil
	case "system.echo":
		if len(strings.TrimSpace(string(params))) == 0 {
			return map[string]any{}, nil
		}
		return json.RawMessage(params), nil
	case "system.probe_child":
		return a.ipcProbeChild(ctx, params)
	case "system.cancel_children":
		killed := 0
		if a.runner != nil {
			killed = a.runner.KillAll()
		}
		return map[string]any{"killed": killed}, nil
	case "system.pause":
		var p struct {
			Paused *bool `json:"paused"`
		}
		_ = json.Unmarshal(params, &p)
		paused := true
		if p.Paused != nil {
			paused = *p.Paused
		}
		a.SetPaused(paused)
		return a.ipcStatus(), nil
	case "system.doctor":
		report := ego.Doctor(ctx, a.runner, a.runner.Path)
		return report, nil
	case "system.shutdown":
		return map[string]any{"stopping": true}, nil
	case "settings.get":
		cur := a.CurrentSettings()
		return map[string]any{"settings": cur, "url": a.URL(), "local_url": a.LocalURL(), "listen_addr": cur.ListenAddr()}, nil
	case "settings.update":
		next, err := a.ApplySettingsPatch(params)
		if err != nil {
			return nil, err
		}
		return map[string]any{"settings": next, "url": accessURL(next), "local_url": localServiceURL(next), "listen_addr": next.ListenAddr()}, nil
	case "keys.list":
		keys, err := a.st.ListKeys()
		if err != nil {
			return nil, ipcError("store_unavailable", err.Error())
		}
		out := make([]map[string]any, 0, len(keys))
		for _, k := range keys {
			out = append(out, keyMetadata(k))
		}
		return map[string]any{"keys": out}, nil
	case "keys.create":
		return a.ipcKeyCreate(ctx, params)
	case "keys.update":
		return a.ipcKeyUpdate(ctx, params)
	case "keys.rotate":
		return a.ipcKeyRotate(params)
	case "keys.revoke":
		return a.ipcKeyRevoke(ctx, params)
	case "profiles.list":
		return a.ipcProfilesList(ctx)
	case "profiles.create":
		return a.ipcProfilesCreate(ctx, params)
	case "sessions.list":
		sessions, err := a.st.ListSessions()
		if err != nil {
			return nil, ipcError("store_unavailable", err.Error())
		}
		out := make([]map[string]any, 0, len(sessions))
		for _, s := range sessions {
			out = append(out, sessionMetadata(s))
		}
		return map[string]any{"sessions": out}, nil
	case "sessions.get":
		var p struct {
			ID string `json:"id"`
		}
		_ = json.Unmarshal(params, &p)
		s, err := a.st.GetSession(p.ID)
		if err != nil {
			return nil, ipcError("session_not_found", "browser session not found")
		}
		return map[string]any{"session": sessionMetadata(s)}, nil
	case "sessions.cancel":
		var p struct {
			ID string `json:"id"`
		}
		_ = json.Unmarshal(params, &p)
		n := a.sessions.CancelSession(p.ID)
		return map[string]any{"session_id": p.ID, "canceled": n}, nil
	case "sessions.close":
		var p struct {
			ID string `json:"id"`
		}
		_ = json.Unmarshal(params, &p)
		s, terr := a.sessions.CloseSession(ctx, p.ID)
		if terr != nil {
			return nil, toolErrToIPC(terr)
		}
		return map[string]any{"session": sessionMetadata(s)}, nil
	case "sessions.recover":
		var p struct {
			ID string `json:"id"`
		}
		_ = json.Unmarshal(params, &p)
		s, terr := a.sessions.Recover(ctx, p.ID)
		if terr != nil {
			return nil, toolErrToIPC(terr)
		}
		return map[string]any{"session": sessionMetadata(s)}, nil
	case "approvals.list":
		list, err := a.st.ListApprovals()
		if err != nil {
			return nil, ipcError("store_unavailable", err.Error())
		}
		out := make([]map[string]any, 0, len(list))
		for _, ap := range list {
			out = append(out, approvalMetadata(ap))
		}
		return map[string]any{"approvals": out}, nil
	case "approvals.decide":
		var p struct {
			ID       string `json:"id"`
			Decision string `json:"decision"`
		}
		if err := json.Unmarshal(params, &p); err != nil || p.ID == "" {
			return nil, ipcError("invalid_params", "approval id is required")
		}
		var approve bool
		switch strings.ToLower(strings.TrimSpace(p.Decision)) {
		case "approve", "approved", "allow":
			approve = true
		case "reject", "rejected", "deny":
			approve = false
		default:
			return nil, ipcError("invalid_params", "decision must be approve or reject")
		}
		ap, sess, terr := a.sessions.DecideApproval(ctx, p.ID, approve)
		if terr != nil {
			return nil, toolErrToIPC(terr)
		}
		return map[string]any{"approval": approvalMetadata(ap), "session": sessionMetadata(sess)}, nil
	case "frp.get":
		return map[string]any{"state": a.frp.Get()}, nil
	case "frp.refresh":
		return map[string]any{"state": a.frp.Refresh()}, nil
	case "frp.save_draft":
		in, perr := parseFRPDraftParams(params)
		if perr != nil {
			return nil, perr
		}
		if in == nil {
			return nil, ipcError("invalid_params", "frp draft fields are required")
		}
		state, ferr := a.frp.SaveDraft(*in)
		if ferr != nil {
			return nil, frpErrToIPC(ferr)
		}
		return map[string]any{"state": state}, nil
	case "frp.discard_draft":
		state, ferr := a.frp.DiscardDraft()
		if ferr != nil {
			return nil, frpErrToIPC(ferr)
		}
		return map[string]any{"state": state}, nil
	case "frp.generate_token":
		state, token, ferr := a.frp.GenerateToken()
		if ferr != nil {
			return nil, frpErrToIPC(ferr)
		}
		return map[string]any{"state": state, "token": token}, nil
	case "frp.apply":
		in, perr := parseFRPDraftParams(params)
		if perr != nil {
			return nil, perr
		}
		var state frp.StateView
		var ferr *frp.Error
		if in == nil {
			state, ferr = a.frp.ApplyDraft(frpApplyStart(params))
		} else {
			state, ferr = a.frp.Apply(*in, frpApplyStart(params))
		}
		if ferr != nil {
			return nil, frpErrToIPC(ferr)
		}
		return map[string]any{"state": state}, nil
	case "frp.start":
		state, ferr := a.frp.Start()
		if ferr != nil {
			return nil, frpErrToIPC(ferr)
		}
		return map[string]any{"state": state}, nil
	case "frp.stop":
		state, ferr := a.frp.Stop()
		if ferr != nil {
			return nil, frpErrToIPC(ferr)
		}
		return map[string]any{"state": state}, nil
	case "frp.restart":
		state, ferr := a.frp.Restart()
		if ferr != nil {
			return nil, frpErrToIPC(ferr)
		}
		return map[string]any{"state": state}, nil
	case "frp.restore_and_start":
		state, ferr := a.frp.RestoreAndStart()
		if ferr != nil {
			return nil, frpErrToIPC(ferr)
		}
		return map[string]any{"state": state}, nil
	case "audit.query":
		var f store.AuditFilter
		if err := json.Unmarshal(params, &f); err != nil {
			return nil, ipcError("invalid_params", "invalid audit query")
		}
		page, err := a.recorder.Query(f)
		if err != nil {
			return nil, ipcError("invalid_params", err.Error())
		}
		return page, nil
	case "audit.stats":
		var f store.AuditFilter
		if err := json.Unmarshal(params, &f); err != nil {
			return nil, ipcError("invalid_params", "invalid audit stats query")
		}
		stats, err := a.recorder.Stats(f)
		if err != nil {
			return nil, ipcError("store_unavailable", err.Error())
		}
		return stats, nil
	case "audit.session":
		var p struct {
			SessionID string `json:"session_id"`
			Limit     int    `json:"limit"`
			Cursor    string `json:"cursor"`
		}
		if err := json.Unmarshal(params, &p); err != nil || p.SessionID == "" {
			return nil, ipcError("invalid_params", "session_id is required")
		}
		page, err := a.recorder.Query(store.AuditFilter{SessionID: p.SessionID, Limit: p.Limit, Cursor: p.Cursor})
		if err != nil {
			return nil, ipcError("invalid_params", err.Error())
		}
		return page, nil
	case "screenshots.get":
		var p struct {
			ID string `json:"id"`
		}
		_ = json.Unmarshal(params, &p)
		data, mime, err := a.screenshots.Get(p.ID)
		if err != nil {
			return nil, ipcError("screenshot_not_found", "screenshot not found")
		}
		return map[string]any{
			"id": p.ID, "mime": mime, "size_bytes": len(data),
			"data_base64": base64.StdEncoding.EncodeToString(data),
		}, nil
	default:
		return nil, ipcError("method_not_found", "unknown method: "+method)
	}
}

func (a *App) ipcStatus() map[string]any {
	info := buildinfo.Current()
	children := make([]ego.ActiveChild, 0)
	if a.runner != nil {
		children = a.runner.Active()
		sort.Slice(children, func(i, j int) bool { return children[i].PID < children[j].PID })
	}
	cur := a.CurrentSettings()
	return map[string]any{
		"version":          info.Version,
		"commit":           info.Commit,
		"build_time":       info.BuildTime,
		"pid":              os.Getpid(),
		"uptime_ms":        a.now().Sub(a.started).Milliseconds(),
		"ego_browser_path": a.runner.Path,
		"active_children":  len(children),
		"children":         children,
		"go_version":       runtime.Version(),
		"url":              a.URL(),
		"local_url":        localServiceURL(cur),
		"listen_addr":      cur.ListenAddr(),
		"network_mode":     cur.NetworkMode,
		"paused":           a.Paused(),
		"data_dir":         a.dataDir,
	}
}

type probeParams struct {
	Op        string            `json:"op"`
	Args      json.RawMessage   `json:"args"`
	Env       map[string]string `json:"env"`
	TimeoutMs int               `json:"timeout_ms"`
}

const probeMarker = "__EGOMCP_RESULT__:probe"

func (a *App) ipcProbeChild(ctx context.Context, raw json.RawMessage) (any, *ipc.Error) {
	if a.runner == nil || a.runner.Path == "" {
		return nil, ipcError("ego_unavailable", "EGOMCP_EGO_BROWSER_PATH is not configured")
	}
	var params probeParams
	if len(strings.TrimSpace(string(raw))) > 0 {
		if err := json.Unmarshal(raw, &params); err != nil {
			return nil, ipcError("invalid_params", "invalid probe params: "+err.Error())
		}
	}
	args := bytesTrim(params.Args)
	if len(args) == 0 {
		args = []byte("{}")
	}
	if !json.Valid(args) {
		return nil, ipcError("invalid_params", "args must be valid JSON")
	}
	timeout := 10 * time.Second
	if params.TimeoutMs > 0 {
		timeout = time.Duration(params.TimeoutMs) * time.Millisecond
	}
	keys := make([]string, 0, len(params.Env))
	for k := range params.Env {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	env := make([]string, 0, len(keys))
	for _, k := range keys {
		env = append(env, k+"="+params.Env[k])
	}
	op := params.Op
	if op == "" {
		op = "probe"
	}
	opJSON, _ := json.Marshal(op)
	script := fmt.Sprintf("const __EGOMCP_OP = %s;\nconst __EGOMCP_ARGS = %s;\nconst __EGOMCP_MARKER = %s;\n",
		opJSON, string(args), mustJSONString(probeMarker))
	res, err := a.runner.Run(ctx, script, ego.RunOptions{Timeout: timeout, Env: env, Label: op})
	if err != nil {
		return nil, ipcError("ego_run_failed", err.Error())
	}
	stderrText := string(res.Stderr)
	return map[string]any{
		"exit_code":   res.ExitCode,
		"duration_ms": res.DurationMs,
		"paused":      res.PauseDetected,
		"timed_out":   res.TimedOut,
		"canceled":    res.Canceled,
		"stdout":      string(res.Stdout),
		"stderr":      stderrText,
		"child_pid":   res.PID,
		"marker_hit":  strings.Contains(stderrText, probeMarker),
	}, nil
}

func mustJSONString(s string) string {
	b, _ := json.Marshal(s)
	return string(b)
}

func bytesTrim(b json.RawMessage) json.RawMessage {
	return json.RawMessage(strings.TrimSpace(string(b)))
}

func keyMetadata(k store.Key) map[string]any {
	perm, err := policy.ParseStoredPermission(k.ScopesJSON, k.AdvancedJSON, k.AllowedDomainsJSON, k.Profile)
	if err != nil {
		perm = policy.Permission{Scopes: []string{}, AllowedDomains: []string{}, Profile: k.Profile}
	}
	return map[string]any{
		"id":              k.ID,
		"name":            k.Name,
		"profile":         k.Profile,
		"scopes":          perm.Scopes,
		"advanced":        perm.Advanced,
		"allowed_domains": perm.AllowedDomains,
		"disabled":        k.Disabled,
		"revoked":         k.Revoked,
		"created_at":      k.CreatedAt.UTC().Format(time.RFC3339),
		"updated_at":      k.UpdatedAt.UTC().Format(time.RFC3339),
	}
}

func sessionMetadata(s store.Session) map[string]any {
	m := map[string]any{
		"id": s.ID, "key_id": s.KeyID, "space_id": s.SpaceID, "space_name": s.SpaceName,
		"profile": s.Profile, "state": s.State, "ownership": s.Ownership,
		"fresh_read_required": s.FreshReadRequired, "snapshot_id": s.SnapshotID,
		"current_url": s.CurrentURL, "title": s.Title,
		"created_at": s.CreatedAt.UTC().Format(time.RFC3339),
		"updated_at": s.UpdatedAt.UTC().Format(time.RFC3339),
	}
	if s.ClosedAt != nil {
		m["closed_at"] = s.ClosedAt.UTC().Format(time.RFC3339)
	}
	return m
}

func approvalMetadata(ap store.Approval) map[string]any {
	m := map[string]any{
		"id": ap.ID, "session_id": ap.SessionID, "key_id": ap.KeyID, "reason": ap.Reason,
		"status": ap.Status, "created_at": ap.CreatedAt.UTC().Format(time.RFC3339),
		"expires_at": ap.ExpiresAt.UTC().Format(time.RFC3339),
	}
	if ap.DecidedAt != nil {
		m["decided_at"] = ap.DecidedAt.UTC().Format(time.RFC3339)
	}
	return m
}

func (a *App) ipcKeyCreate(ctx context.Context, params json.RawMessage) (any, *ipc.Error) {
	var p struct {
		Name           string          `json:"name"`
		Profile        string          `json:"profile"`
		Scopes         []string        `json:"scopes"`
		Advanced       policy.Advanced `json:"advanced"`
		AllowedDomains []string        `json:"allowed_domains"`
		AdvancedAck    bool            `json:"advanced_ack"`
	}
	if err := json.Unmarshal(params, &p); err != nil {
		return nil, ipcError("invalid_params", "invalid keys.create params")
	}
	if strings.TrimSpace(p.Name) == "" {
		return nil, ipcError("invalid_params", "key name is required")
	}
	if p.Scopes == nil {
		p.Scopes = policy.StandardScopes()
	}
	if p.Profile == "" {
		p.Profile = "Default"
	}
	if (p.Advanced.PageScript || p.Advanced.CDP || p.Advanced.FileUpload || p.Advanced.FileDownload || p.Advanced.FRPCredentials) && !p.AdvancedAck {
		return nil, ipcError("advanced_ack_required", "enabling advanced capabilities requires advanced_ack=true after risk confirmation")
	}
	perm := policy.Permission{Scopes: p.Scopes, Advanced: p.Advanced, AllowedDomains: p.AllowedDomains, Profile: p.Profile}
	if err := policy.ValidatePermission(perm); err != nil {
		if te, ok := err.(*policy.ToolError); ok {
			return nil, ipcError(te.Code, te.Message)
		}
		return nil, ipcError("invalid_params", err.Error())
	}
	resolvedProfile, rerr := a.resolveRuntimeProfile(ctx, perm.Profile)
	if rerr != nil {
		return nil, rerr
	}
	perm.Profile = resolvedProfile
	id, _, token, hash := auth.NewToken()
	scopesJSON, advJSON, domainsJSON, err := policy.MarshalPermission(perm)
	if err != nil {
		return nil, ipcError("internal_error", err.Error())
	}
	now := a.now()
	k := store.Key{
		ID: id, Name: p.Name, SecretHash: hash, Profile: perm.Profile,
		ScopesJSON: scopesJSON, AdvancedJSON: advJSON, AllowedDomainsJSON: domainsJSON,
		CreatedAt: now, UpdatedAt: now,
	}
	if err := a.st.CreateKey(k); err != nil {
		return nil, ipcError("store_unavailable", err.Error())
	}
	_ = a.recorder.RecordEvent("key.created", k.ID, k.Name, "allow", "", fmt.Sprintf(`{"actor":"local_user","profile":%q}`, k.Profile))
	a.emitEvent("keys.updated", map[string]any{"id": k.ID, "action": "create"})
	return map[string]any{"key": keyMetadata(k), "token": token}, nil
}

func (a *App) ipcKeyUpdate(ctx context.Context, params json.RawMessage) (any, *ipc.Error) {
	var p struct {
		ID             string           `json:"id"`
		Name           *string          `json:"name"`
		Profile        *string          `json:"profile"`
		Scopes         *[]string        `json:"scopes"`
		Advanced       *policy.Advanced `json:"advanced"`
		AllowedDomains *[]string        `json:"allowed_domains"`
		Disabled       *bool            `json:"disabled"`
		AdvancedAck    bool             `json:"advanced_ack"`
	}
	if err := json.Unmarshal(params, &p); err != nil || p.ID == "" {
		return nil, ipcError("invalid_params", "key id is required")
	}
	k, err := a.st.GetKey(p.ID)
	if err != nil {
		return nil, ipcError("key_not_found", "API key not found")
	}
	oldPerm, err := policy.ParseStoredPermission(k.ScopesJSON, k.AdvancedJSON, k.AllowedDomainsJSON, k.Profile)
	if err != nil {
		return nil, ipcError("internal_error", "key permission data is corrupt")
	}
	newPerm := oldPerm
	if p.Profile != nil {
		newPerm.Profile = *p.Profile
	}
	if p.Scopes != nil {
		newPerm.Scopes = *p.Scopes
	}
	if p.AllowedDomains != nil {
		newPerm.AllowedDomains = *p.AllowedDomains
	}
	if p.Advanced != nil {
		enabling := (!oldPerm.Advanced.PageScript && p.Advanced.PageScript) ||
			(!oldPerm.Advanced.CDP && p.Advanced.CDP) ||
			(!oldPerm.Advanced.FileUpload && p.Advanced.FileUpload) ||
			(!oldPerm.Advanced.FileDownload && p.Advanced.FileDownload) ||
			(!oldPerm.Advanced.FRPCredentials && p.Advanced.FRPCredentials)
		if enabling && !p.AdvancedAck {
			return nil, ipcError("advanced_ack_required", "enabling advanced capabilities requires advanced_ack=true after risk confirmation")
		}
		newPerm.Advanced = *p.Advanced
	}
	if err := policy.ValidatePermission(newPerm); err != nil {
		if te, ok := err.(*policy.ToolError); ok {
			return nil, ipcError(te.Code, te.Message)
		}
		return nil, ipcError("invalid_params", err.Error())
	}
	if p.Profile != nil {
		resolvedProfile, rerr := a.resolveRuntimeProfile(ctx, newPerm.Profile)
		if rerr != nil {
			return nil, rerr
		}
		newPerm.Profile = resolvedProfile
	}
	beforeJSON, _ := json.Marshal(oldPerm)
	afterJSON, _ := json.Marshal(newPerm)
	changed := string(beforeJSON) != string(afterJSON)
	if p.Name != nil {
		k.Name = *p.Name
	}
	if p.Disabled != nil {
		k.Disabled = *p.Disabled
	}
	scopesJSON, advJSON, domainsJSON, _ := policy.MarshalPermission(newPerm)
	k.Profile = newPerm.Profile
	k.ScopesJSON, k.AdvancedJSON, k.AllowedDomainsJSON = scopesJSON, advJSON, domainsJSON
	k.UpdatedAt = a.now()
	if err := a.st.UpdateKey(k); err != nil {
		return nil, ipcError("store_unavailable", err.Error())
	}
	if p.Disabled != nil && *p.Disabled {
		a.sessions.CancelKey(k.ID)
	}
	if changed {
		paramsJSON := fmt.Sprintf(`{"actor":"local_user","before":%s,"after":%s}`, beforeJSON, afterJSON)
		_ = a.recorder.RecordEvent("key.permissions_changed", k.ID, k.Name, "allow", "", paramsJSON)
	}
	a.emitEvent("keys.updated", map[string]any{"id": k.ID, "action": "update"})
	return map[string]any{"key": keyMetadata(k)}, nil
}

func (a *App) ipcKeyRotate(params json.RawMessage) (any, *ipc.Error) {
	var p struct {
		ID string `json:"id"`
	}
	if err := json.Unmarshal(params, &p); err != nil || p.ID == "" {
		return nil, ipcError("invalid_params", "key id is required")
	}
	k, err := a.st.GetKey(p.ID)
	if err != nil {
		return nil, ipcError("key_not_found", "API key not found")
	}
	raw := make([]byte, auth.SecretBytes)
	if _, err := rand.Read(raw); err != nil {
		return nil, ipcError("internal_error", "failed to generate secret")
	}
	secret := base64.RawURLEncoding.EncodeToString(raw)
	now := a.now()
	if err := a.st.UpdateKeySecret(k.ID, auth.HashSecret(secret), now); err != nil {
		return nil, ipcError("store_unavailable", err.Error())
	}
	k.UpdatedAt = now
	token := auth.FormatToken(k.ID, secret)
	_ = a.recorder.RecordEvent("key.rotated", k.ID, k.Name, "allow", "", `{"actor":"local_user"}`)
	a.emitEvent("keys.updated", map[string]any{"id": k.ID, "action": "rotate"})
	return map[string]any{"key": keyMetadata(k), "token": token}, nil
}

func (a *App) ipcKeyRevoke(ctx context.Context, params json.RawMessage) (any, *ipc.Error) {
	var p struct {
		ID string `json:"id"`
	}
	if err := json.Unmarshal(params, &p); err != nil || p.ID == "" {
		return nil, ipcError("invalid_params", "key id is required")
	}
	k, err := a.st.GetKey(p.ID)
	if err != nil {
		return nil, ipcError("key_not_found", "API key not found")
	}
	if err := a.st.SetKeyStatus(k.ID, k.Disabled, true, a.now()); err != nil {
		return nil, ipcError("store_unavailable", err.Error())
	}
	a.sessions.RevokeKeySessions(ctx, k.ID)
	k.Revoked = true
	_ = a.recorder.RecordEvent("key.revoked", k.ID, k.Name, "allow", "", `{"actor":"local_user"}`)
	a.emitEvent("keys.updated", map[string]any{"id": k.ID, "action": "revoke"})
	return map[string]any{"key": keyMetadata(k)}, nil
}

// resolveRuntimeProfile reads the live runtime profile list and resolves a
// binding to its runtime profile ID. An exact ID always matches; a display
// name is accepted only when it maps uniquely to one runtime profile (and the
// resolved ID is what gets stored). Ambiguous display names are rejected.
func (a *App) resolveRuntimeProfile(ctx context.Context, binding string) (string, *ipc.Error) {
	if strings.TrimSpace(binding) == "" {
		return "", ipcError("invalid_profile", "profile must not be empty")
	}
	if a.egoOps == nil {
		return "", ipcError("upstream_unavailable", "ego runtime is not configured")
	}
	cctx, cancel := context.WithTimeout(ctx, 15*time.Second)
	defer cancel()
	res, opErr := a.egoOps.RunOp(cctx, "profiles", map[string]any{}, 15*time.Second, nil)
	if opErr != nil {
		terr := session.MapUpstreamError(opErr)
		return "", ipcError(terr.Code, terr.Message)
	}
	if res.HandedOff() {
		return "", ipcError("profile_unavailable", "runtime profiles are unavailable while control is with the user")
	}
	profiles, err := session.ParseProfiles(res.Data)
	if err != nil {
		return "", ipcError("upstream_protocol_error", "runtime profiles payload invalid: "+err.Error())
	}
	resolved, _, ambiguous := session.ResolveProfile(profiles, binding)
	if ambiguous {
		return "", ipcError("profile_ambiguous", fmt.Sprintf("profile binding %q matches multiple runtime profiles; update the key binding explicitly", binding))
	}
	if resolved == "" {
		return "", ipcError("profile_not_found", fmt.Sprintf("profile %q is not available in the ego-lite runtime", binding))
	}
	return resolved, nil
}

func (a *App) ipcProfilesList(ctx context.Context) (any, *ipc.Error) {
	if a.egoOps == nil {
		return nil, ipcError("upstream_unavailable", "ego runtime is not configured")
	}
	cctx, cancel := context.WithTimeout(ctx, 15*time.Second)
	defer cancel()
	res, opErr := a.egoOps.RunOp(cctx, "profiles", map[string]any{}, 15*time.Second, nil)
	if opErr != nil {
		terr := session.MapUpstreamError(opErr)
		return nil, ipcError(terr.Code, terr.Message)
	}
	if res.HandedOff() {
		return nil, ipcError("profile_unavailable", "runtime profiles are unavailable while control is with the user")
	}
	parsed, err := session.ParseProfiles(res.Data)
	if err != nil {
		return nil, ipcError("upstream_protocol_error", "runtime profiles payload invalid: "+err.Error())
	}
	profiles := make([]map[string]any, 0, len(parsed))
	for _, p := range parsed {
		profiles = append(profiles, map[string]any{"id": p.ID, "name": p.Name, "is_default": p.IsDefault})
	}
	return map[string]any{"profiles": profiles}, nil
}

// ipcProfilesCreate creates an empty local Profile in the ego-lite runtime
// through the createProfile(name) API and returns its runtime {id, name}.
// Runtimes older than 0.6.4.22 lack createProfile and report
// profile_create_unsupported so the desktop can show upgrade guidance.
func (a *App) ipcProfilesCreate(ctx context.Context, params json.RawMessage) (any, *ipc.Error) {
	var p struct {
		Name string `json:"name"`
	}
	if len(strings.TrimSpace(string(params))) > 0 {
		if err := json.Unmarshal(params, &p); err != nil {
			return nil, ipcError("invalid_params", "invalid profiles.create params")
		}
	}
	name := strings.TrimSpace(p.Name)
	if name == "" {
		return nil, ipcError("invalid_params", "profile name is required")
	}
	if a.egoOps == nil {
		return nil, ipcError("upstream_unavailable", "ego runtime is not configured")
	}
	cctx, cancel := context.WithTimeout(ctx, 15*time.Second)
	defer cancel()
	res, opErr := a.egoOps.RunOp(cctx, "profile_create", map[string]any{"name": name}, 15*time.Second, nil)
	if opErr != nil {
		if opErr.Code == "profile_create_unsupported" {
			return nil, ipcError("profile_create_unsupported", "current ego-lite runtime does not support createProfile; upgrade to 0.6.4.22 or later or create the profile manually")
		}
		terr := session.MapUpstreamError(opErr)
		return nil, ipcError(terr.Code, terr.Message)
	}
	if res.HandedOff() {
		return nil, ipcError("profile_unavailable", "runtime profiles are unavailable while control is with the user")
	}
	created, err := session.ParseCreatedProfile(res.Data)
	if err != nil {
		return nil, ipcError("upstream_protocol_error", "runtime created profile payload invalid: "+err.Error())
	}
	return map[string]any{"id": created.ID, "name": created.Name}, nil
}
