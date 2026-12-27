// Package tools implements the 22 MCP browser tools on top of the session
// manager, ego adapter, policy rules, audit recorder and screenshot store.
package tools

import (
	"context"
	"encoding/json"
	"sync"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/audit"
	"github.com/yaofeng/ego-lite-mcp/internal/config"
	"github.com/yaofeng/ego-lite-mcp/internal/frp"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/session"
)

// Tool timeout presets (plan §2).
const (
	TimeoutDefault    = 60 * time.Second
	TimeoutNavigate   = 30 * time.Second
	TimeoutWait       = 30 * time.Second
	TimeoutBatch      = 120 * time.Second
	TimeoutAdvanced   = 10 * time.Second
	TimeoutFile       = 120 * time.Second
	TimeoutScreenshot = 20 * time.Second
)

// Content is one MCP content block.
type Content struct {
	Type     string `json:"type"`
	Text     string `json:"text,omitempty"`
	Data     string `json:"data,omitempty"`
	MimeType string `json:"mimeType,omitempty"`
}

// Result is the tool execution outcome rendered by mcpapi.
type Result struct {
	IsError           bool           `json:"isError,omitempty"`
	StructuredContent map[string]any `json:"structuredContent,omitempty"`
	Content           []Content      `json:"content,omitempty"`
	// Internal audit metadata (not serialised to MCP clients).
	Decision     string `json:"-"`
	ErrorCode    string `json:"-"`
	ScreenshotID string `json:"-"`
}

// Call carries the authenticated caller context for one tool invocation.
type Call struct {
	KeyID      string
	KeyName    string
	RequestID  string
	Permission policy.Permission
}

// Deps are the shared dependencies of the tool registry.
type Deps struct {
	Sessions                *session.Manager
	FRP                     *frp.Manager
	Audit                   *audit.Recorder
	Screenshots             *audit.ScreenshotStore
	DataDir                 string
	UploadRoots             []string
	DownloadRoot            string
	MaxUploadBytes          int64
	MaxDownloadFileBytes    int64
	MaxDownloadSessionBytes int64
	Now                     func() time.Time
	CleanupDelay            time.Duration
	// Settings, when set, supplies live file roots and limits so settings
	// updates take effect from the next tool call (the static fields above are
	// used as fallback in unit tests).
	Settings func() config.Settings

	quota *downloadQuota
}

type downloadQuota struct {
	mu    sync.Mutex
	bytes map[string]int64
}

// Registry dispatches tool calls.
type Registry struct {
	deps Deps
}

// NewRegistry builds a registry.
func NewRegistry(deps Deps) *Registry {
	if deps.Now == nil {
		deps.Now = time.Now
	}
	if deps.CleanupDelay <= 0 {
		deps.CleanupDelay = time.Second
	}
	if deps.MaxDownloadSessionBytes <= 0 {
		deps.MaxDownloadSessionBytes = 500 << 20
	}
	if deps.MaxUploadBytes <= 0 {
		deps.MaxUploadBytes = 100 << 20
	}
	if deps.quota == nil {
		deps.quota = &downloadQuota{bytes: map[string]int64{}}
	}
	return &Registry{deps: deps}
}

// Deps returns a copy of the registry dependencies.
func (r *Registry) Deps() Deps { return r.deps }

// fileSettings resolves the current upload roots / download root / limits.
func (r *Registry) fileSettings() (uploadRoots []string, downloadRoot string, maxUpload, maxDownloadFile, maxDownloadSession int64) {
	if r.deps.Settings != nil {
		s := r.deps.Settings()
		return s.UploadRoots, s.DownloadRoot, s.MaxUploadBytes, s.MaxDownloadFileBytes, s.MaxDownloadSessionBytes
	}
	return r.deps.UploadRoots, r.deps.DownloadRoot, r.deps.MaxUploadBytes, r.deps.MaxDownloadFileBytes, r.deps.MaxDownloadSessionBytes
}

// OKResult builds a successful tool result.
func OKResult(fields map[string]any) Result {
	if fields == nil {
		fields = map[string]any{}
	}
	if _, ok := fields["ok"]; !ok {
		fields["ok"] = true
	}
	data, _ := json.Marshal(fields)
	return Result{
		StructuredContent: fields,
		Content:           []Content{{Type: "text", Text: string(data)}},
		Decision:          "allow",
	}
}

func denyDecision(code string) string {
	switch code {
	case "permission_denied", "advanced_disabled", "tool_not_found", "session_forbidden",
		"session_handed_off", "domain_not_allowed", "snapshot_required", "stale_snapshot_ref",
		"key_revoked", "key_disabled", "session_revoked", "approval_expired",
		"approval_already_decided", "not_waiting_user", "session_not_active", "session_closed",
		"session_interrupted", "session_limit_reached", "cdp_command_not_allowed", "cdp_params_invalid", "invalid_params",
		"invalid_profile", "invalid_scope", "invalid_domain", "file_outside_allowed_dir",
		"file_not_found", "file_not_regular", "file_too_large", "file_roots_not_configured",
		"file_root_unavailable", "file_download_limit_exceeded":
		return "deny"
	default:
		return "allow"
	}
}

// ErrorResult builds a structured tool error result (MCP isError=true).
func ErrorResult(code, message string) Result {
	return Result{
		IsError: true,
		StructuredContent: map[string]any{
			"error_code": code,
			"message":    message,
		},
		Content:   []Content{{Type: "text", Text: code + ": " + message}},
		Decision:  denyDecision(code),
		ErrorCode: code,
	}
}

func errorResult(terr *policy.ToolError) Result {
	if terr == nil {
		return ErrorResult("internal_error", "unknown error")
	}
	return ErrorResult(terr.Code, terr.Message)
}

func toolErr(code, msg string) *policy.ToolError { return policy.ToolErr(code, msg) }

// CallTool validates arguments, acquires the session lease if needed and
// dispatches to the tool handler.
func (r *Registry) CallTool(ctx context.Context, call Call, tool string, rawArgs json.RawMessage) Result {
	if ctx == nil {
		ctx = context.Background()
	}
	spec, ok := policy.ToolByName(tool)
	if !ok {
		return ErrorResult("tool_not_found", "unknown tool "+tool)
	}
	if terr := policy.ValidateArgs(spec, rawArgs); terr != nil {
		return errorResult(terr)
	}
	switch tool {
	case "session_create":
		return r.sessionCreate(ctx, call)
	case "session_list":
		return r.sessionList(call)
	case "frp_access_info":
		return r.frpAccessInfo(call)
	}
	var base struct {
		BrowserSessionID string `json:"browser_session_id"`
	}
	if err := json.Unmarshal(rawArgs, &base); err != nil || base.BrowserSessionID == "" {
		return ErrorResult("invalid_params", "browser_session_id is required")
	}
	lease, terr := r.deps.Sessions.Acquire(ctx, call.KeyID, base.BrowserSessionID)
	if terr != nil {
		return errorResult(terr)
	}
	defer lease.Release()
	// Fresh key/permission check after queueing: revoked keys or removed
	// scopes are rejected here (including calls that waited behind the lock).
	if terr := lease.CheckToolFresh(tool); terr != nil {
		return errorResult(terr)
	}
	switch tool {
	case "session_close":
		return r.sessionClose(ctx, call, lease)
	case "handoff":
		return r.handoffTool(ctx, call, lease, rawArgs)
	case "resume_request":
		return r.resumeRequestTool(ctx, call, lease, rawArgs)
	}
	return r.browserTool(ctx, call, lease, tool, rawArgs)
}

// browserTool is the generic browser-tool entry: state machine check, advanced
// domain re-check, then dispatch.
func (r *Registry) browserTool(ctx context.Context, call Call, lease *session.Lease, tool string, rawArgs json.RawMessage) Result {
	if terr := lease.CheckState(tool); terr != nil {
		return errorResult(terr)
	}
	// Verify the current top-level tab domains before every browser tool,
	// including reads: a page may have redirected (including delayed JS/meta
	// redirects) since the last action. This blocks page_info/snapshot/extract/
	// screenshot/tabs_list etc. before any runtime read and prevents page
	// content leakage once a disallowed URL is observed.
	if terr := lease.VerifyDomainsAfterAction(ctx); terr != nil {
		return errorResult(terr)
	}
	switch tool {
	case "navigate":
		return r.toolNavigate(ctx, call, lease, rawArgs)
	case "page_info":
		return r.toolPageInfo(ctx, call, lease, rawArgs)
	case "snapshot":
		return r.toolSnapshot(ctx, call, lease, rawArgs)
	case "tabs_list":
		return r.toolTabsList(ctx, call, lease, rawArgs)
	case "tab_new":
		return r.toolTabNew(ctx, call, lease, rawArgs)
	case "tab_select":
		return r.toolTabSelect(ctx, call, lease, rawArgs)
	case "tab_close":
		return r.toolTabClose(ctx, call, lease, rawArgs)
	case "click":
		return r.toolClick(ctx, call, lease, rawArgs)
	case "fill":
		return r.toolFill(ctx, call, lease, rawArgs)
	case "wait_for":
		return r.toolWaitFor(ctx, call, lease, rawArgs)
	case "extract":
		return r.toolExtract(ctx, call, lease, rawArgs)
	case "screenshot":
		return r.toolScreenshot(ctx, call, lease, rawArgs)
	case "batch_steps":
		return r.toolBatchSteps(ctx, call, lease, rawArgs)
	case "page_evaluate":
		return r.toolPageEvaluate(ctx, call, lease, rawArgs)
	case "cdp_command":
		return r.toolCDPCommand(ctx, call, lease, rawArgs)
	case "file_upload":
		return r.toolFileUpload(ctx, call, lease, rawArgs)
	case "file_download":
		return r.toolFileDownload(ctx, call, lease, rawArgs)
	default:
		return ErrorResult("tool_not_found", "unknown tool "+tool)
	}
}
