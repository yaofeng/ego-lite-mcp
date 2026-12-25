package mcpapi

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"net/http"
	"strings"
	"sync"

	"github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/yaofeng/ego-lite-mcp/internal/audit"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/tools"
)

const internalCallHeader = "X-Egomcp-Call-Nonce"

type callInfo struct {
	Call      tools.Call
	AuditID   string
	Principal struct {
		KeyID   string
		KeyName string
		Profile string
	}

	mu             sync.Mutex
	method         string
	tool           string
	transportMode  string
	protocolVer    string
	decision       string
	resultStatus   string
	errorCode      string
	resultSummary  string
	sessionID      string
	spaceID        string
	profile        string
	screenshotID   string
	resultRecorded bool
}

type callRegistry struct {
	mu    sync.Mutex
	calls map[string]*callInfo
}

func newCallRegistry() *callRegistry {
	return &callRegistry{calls: map[string]*callInfo{}}
}

func (r *callRegistry) register(info *callInfo) string {
	nonce := audit.NewID("call_")
	r.mu.Lock()
	r.calls[nonce] = info
	r.mu.Unlock()
	return nonce
}

func (r *callRegistry) unregister(nonce string) {
	r.mu.Lock()
	delete(r.calls, nonce)
	r.mu.Unlock()
}

func (r *callRegistry) lookup(header http.Header) *callInfo {
	if header == nil {
		return nil
	}
	nonce := header.Get(internalCallHeader)
	if nonce == "" {
		return nil
	}
	r.mu.Lock()
	defer r.mu.Unlock()
	return r.calls[nonce]
}

// buildSDKServer registers all 22 tools on a single shared mcp.Server. Tool
// visibility per key is enforced by filtering tools/list responses and by the
// fresh permission checks inside the tool registry (so hidden tools return
// structured advanced_disabled/permission_denied errors).
func (s *Server) buildSDKServer() *mcp.Server {
	srv := mcp.NewServer(&mcp.Implementation{
		Name:    "ego-lite-mcp",
		Version: s.deps.Version,
	}, &mcp.ServerOptions{
		SupportedProtocolVersions: []string{version20260728, version20251125, version20250618, version20250326},
	})
	for _, spec := range policy.AllTools() {
		tool := &mcp.Tool{
			Name:        spec.Name,
			Description: describeTool(spec),
			InputSchema: spec.InputSchema,
		}
		srv.AddTool(tool, s.toolHandler(spec.Name))
	}
	return srv
}

func describeTool(spec policy.ToolSpec) string {
	if spec.Advanced {
		return fmt.Sprintf("Advanced capability (%s, default disabled, per-key opt-in)", spec.Capability)
	}
	if spec.Name == "frp_access_info" {
		return "Return the effective frps remote-access endpoints, auth method, TLS requirement and ready-to-use frpc TOML configs needed to connect an frpc client; auth.token/auth_token and the token line are only included for keys with the frp_credentials advanced capability, otherwise they are null."
	}
	return fmt.Sprintf("EgoLite %s tool (%s)", spec.Kind, spec.Name)
}

func (s *Server) toolHandler(toolName string) mcp.ToolHandler {
	return func(ctx context.Context, req *mcp.CallToolRequest) (*mcp.CallToolResult, error) {
		info := s.calls.lookup(req.Extra.Header)
		if info == nil {
			res := tools.ErrorResult("unauthorized", "missing tool call context")
			return toSDKResult(res), nil
		}
		raw := json.RawMessage(nil)
		if req.Params != nil {
			raw = req.Params.Arguments
		}
		res := s.deps.Tools.CallTool(ctx, info.Call, toolName, raw)
		info.recordResult(toolName, res)
		return toSDKResult(res), nil
	}
}

func toSDKResult(res tools.Result) *mcp.CallToolResult {
	out := &mcp.CallToolResult{
		IsError:           res.IsError,
		StructuredContent: res.StructuredContent,
	}
	for _, c := range res.Content {
		switch c.Type {
		case "text":
			out.Content = append(out.Content, &mcp.TextContent{Text: c.Text})
		case "image":
			// tools.Content carries base64 text; mcp.ImageContent.Data is raw
			// bytes and the SDK base64-encodes it on the wire.
			raw, err := base64.StdEncoding.DecodeString(c.Data)
			if err != nil {
				out.Content = append(out.Content, &mcp.TextContent{Text: "invalid image content: " + err.Error()})
				continue
			}
			out.Content = append(out.Content, &mcp.ImageContent{Data: raw, MIMEType: c.MimeType})
		default:
			out.Content = append(out.Content, &mcp.TextContent{Text: c.Text})
		}
	}
	if len(out.Content) == 0 {
		out.Content = []mcp.Content{&mcp.TextContent{Text: ""}}
	}
	return out
}

func (c *callInfo) recordResult(tool string, res tools.Result) {
	c.mu.Lock()
	defer c.mu.Unlock()
	c.tool = tool
	c.resultRecorded = true
	c.decision = res.Decision
	if c.decision == "" {
		c.decision = "allow"
	}
	c.errorCode = res.ErrorCode
	c.resultSummary = audit.RedactResultSummary(tool, res.StructuredContent)
	c.screenshotID = res.ScreenshotID
	switch {
	case !res.IsError:
		c.resultStatus = "success"
	case res.ErrorCode == "canceled":
		c.resultStatus = "canceled"
	case res.ErrorCode == "upstream_timeout":
		c.resultStatus = "timeout"
	case res.Decision == "deny":
		c.resultStatus = "denied"
	default:
		c.resultStatus = "error"
	}
	if res.StructuredContent != nil {
		if sid, _ := res.StructuredContent["session_id"].(string); sid != "" {
			c.sessionID = sid
		}
		if space, _ := res.StructuredContent["space_id"].(string); space != "" {
			c.spaceID = space
		}
		if prof, _ := res.StructuredContent["profile"].(string); prof != "" {
			c.profile = prof
		}
	}
	if c.tool == "session_create" && res.StructuredContent != nil {
		// keep session id/space id/profile captured above
	}
}

// filterToolsList rewrites a tools/list response (JSON or SSE) to only the
// tools visible to the key's current permission.
func filterToolsList(body []byte, allowed map[string]bool) []byte {
	filtered := filterJSONRPCBody(body, allowed)
	if filtered != nil {
		return filtered
	}
	// SSE: rewrite each data: line independently while preserving framing.
	lines := strings.Split(string(body), "\n")
	changed := false
	for i, line := range lines {
		trimmed := strings.TrimRight(line, "\r")
		if !strings.HasPrefix(trimmed, "data:") {
			continue
		}
		payload := strings.TrimSpace(strings.TrimPrefix(trimmed, "data:"))
		if out := filterJSONRPCBody([]byte(payload), allowed); out != nil && string(out) != payload {
			suffix := ""
			if strings.HasSuffix(line, "\r") {
				suffix = "\r"
			}
			lines[i] = "data: " + string(out) + suffix
			changed = true
		}
	}
	if !changed {
		return body
	}
	return []byte(strings.Join(lines, "\n"))
}

func filterJSONRPCBody(body []byte, allowed map[string]bool) []byte {
	var frame map[string]any
	if err := json.Unmarshal(body, &frame); err != nil {
		return nil
	}
	result, ok := frame["result"].(map[string]any)
	if !ok {
		return nil
	}
	toolsRaw, ok := result["tools"].([]any)
	if !ok {
		return nil
	}
	out := make([]any, 0, len(toolsRaw))
	for _, rawTool := range toolsRaw {
		m, ok := rawTool.(map[string]any)
		if !ok {
			continue
		}
		name, _ := m["name"].(string)
		if allowed[name] {
			out = append(out, m)
		}
	}
	result["tools"] = out
	data, err := json.Marshal(frame)
	if err != nil {
		return nil
	}
	return data
}
