package mcpapi

import (
	"bytes"
	"encoding/json"
	"strings"
)

// jsonRPCInfo summarizes the single JSON-RPC frame in a POST body.
type jsonRPCInfo struct {
	Method             string
	ID                 json.RawMessage
	Tool               string
	Arguments          json.RawMessage
	InitializeProtocol string
	IsBatch            bool
	Malformed          bool
}

func parseJSONRPC(body []byte) jsonRPCInfo {
	info := jsonRPCInfo{}
	trimmed := bytes.TrimSpace(body)
	if len(trimmed) == 0 {
		return info
	}
	if trimmed[0] == '[' {
		info.IsBatch = true
		return info
	}
	var frame struct {
		Method string          `json:"method"`
		ID     json.RawMessage `json:"id"`
		Params json.RawMessage `json:"params"`
	}
	if err := json.Unmarshal(trimmed, &frame); err != nil {
		info.Malformed = true
		return info
	}
	info.Method = frame.Method
	info.ID = frame.ID
	if frame.Method == "initialize" {
		var ip struct {
			ProtocolVersion string `json:"protocolVersion"`
		}
		if json.Unmarshal(frame.Params, &ip) == nil {
			info.InitializeProtocol = ip.ProtocolVersion
		}
	}
	if frame.Method == "tools/call" {
		var params struct {
			Name      string          `json:"name"`
			Arguments json.RawMessage `json:"arguments"`
		}
		if err := json.Unmarshal(frame.Params, &params); err == nil {
			info.Tool = params.Name
			info.Arguments = params.Arguments
		}
	}
	return info
}

// protocolRoute decides stateless vs stateful handling per the plan contract.
type protocolMode int

const (
	modeStateful protocolMode = iota
	modeStateless
)

const (
	version20260728 = "2026-07-28"
	version20251125 = "2025-11-25"
	version20250618 = "2025-06-18"
	version20250326 = "2025-03-26"
)

var legacyVersions = map[string]bool{
	version20251125: true,
	version20250618: true,
	version20250326: true,
}

type routeError struct {
	Code    string
	Message string
	Status  int
}

// decideRoute implements the MCP protocol routing contract.
func decideRoute(versionHeader, sessionHeader string, info jsonRPCInfo) (protocolMode, string, *routeError) {
	ver := strings.TrimSpace(versionHeader)
	switch ver {
	case version20260728:
		if info.Method == "initialize" {
			return modeStateless, "stateless", &routeError{Code: "initialize_not_supported", Message: "initialize is not supported with protocol 2026-07-28", Status: 400}
		}
		return modeStateless, "stateless", nil
	case version20251125, version20250618, version20250326:
		if info.Method != "initialize" && strings.TrimSpace(sessionHeader) == "" {
			return modeStateful, "stateful", &routeError{Code: "missing_session_id", Message: "Mcp-Session-Id header is required for established stateful sessions", Status: 400}
		}
		return modeStateful, "stateful", nil
	case "":
		if info.Method == "initialize" || strings.TrimSpace(sessionHeader) != "" {
			return modeStateful, "stateful", nil
		}
		return modeStateful, "unknown", &routeError{Code: "missing_protocol_version", Message: "MCP-Protocol-Version header is required for non-initialize requests", Status: 400}
	default:
		return modeStateful, "unknown", &routeError{Code: "unsupported_protocol_version", Message: "unsupported MCP-Protocol-Version " + ver, Status: 400}
	}
}

// acceptPlan describes how to satisfy a client's Accept header with the SDK
// (which requires both application/json and text/event-stream) and which
// response mode to use.
func acceptPlan(acceptValues []string) (chooseJSON bool) {
	jsonOK, streamOK := false, false
	for _, value := range acceptValues {
		for _, raw := range strings.Split(value, ",") {
			base, _, _ := strings.Cut(strings.TrimSpace(raw), ";")
			switch strings.ToLower(strings.TrimSpace(base)) {
			case "application/json", "application/*":
				jsonOK = true
			case "text/event-stream", "text/*":
				streamOK = true
			case "*/*":
				jsonOK = true
				streamOK = true
			}
		}
	}
	// Clients explicitly accepting SSE get SSE; JSON-only clients get JSON.
	if streamOK {
		return false
	}
	if jsonOK {
		return true
	}
	return false
}

// normalizeAccept ensures the SDK's requirement (both media types) is met
// while preserving the client's preference through acceptPlan.
func normalizeAccept(header string) string {
	if strings.TrimSpace(header) == "" {
		return "application/json, text/event-stream"
	}
	lower := strings.ToLower(header)
	hasJSON := strings.Contains(lower, "application/json") || strings.Contains(lower, "application/*") || strings.Contains(lower, "*/*")
	hasStream := strings.Contains(lower, "text/event-stream") || strings.Contains(lower, "text/*") || strings.Contains(lower, "*/*")
	out := header
	if !hasJSON {
		out += ", application/json"
	}
	if !hasStream {
		out += ", text/event-stream"
	}
	return out
}
