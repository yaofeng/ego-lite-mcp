package policy

import "encoding/json"

// ToolSpec describes one MCP tool.
type ToolSpec struct {
	Name        string
	Kind        string
	Scope       string
	Capability  string
	InputSchema json.RawMessage
	Advanced    bool
}

const schemaEmpty = `{"type":"object","additionalProperties":false,"properties":{}}`

const schemaSessionRef = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1}},"required":["browser_session_id"]}`

const schemaNavigate = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"url":{"type":"string","minLength":1}},"required":["browser_session_id","url"]}`

const schemaSnapshot = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"scope":{"type":"string","enum":["full_page","viewport","subtree"]},"root":{"type":"string"}},"required":["browser_session_id"]}`

const schemaTabNew = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"url":{"type":"string"}},"required":["browser_session_id"]}`

const schemaTabSelect = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"tab_id":{"type":"string","minLength":1}},"required":["browser_session_id","tab_id"]}`

const schemaTabClose = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"tab_id":{"type":"string"}},"required":["browser_session_id"]}`

const schemaClick = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"ref":{"type":"string","minLength":1},"selector":{"type":"string","minLength":1},"snapshot_id":{"type":"string"},"timeout_ms":{"type":"integer","minimum":0,"maximum":60000}},"required":["browser_session_id"]}`

const schemaFill = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"ref":{"type":"string","minLength":1},"selector":{"type":"string","minLength":1},"snapshot_id":{"type":"string"},"value":{"type":"string"},"submit":{"type":"boolean"},"timeout_ms":{"type":"integer","minimum":0,"maximum":60000}},"required":["browser_session_id","value"]}`

const schemaWaitFor = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"selector":{"type":"string"},"text":{"type":"string"},"url_contains":{"type":"string"},"load_state":{"type":"string","enum":["load","domcontentloaded","networkidle"]},"timeout_ms":{"type":"integer","minimum":0,"maximum":30000}},"required":["browser_session_id"]}`

const schemaExtract = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"mode":{"type":"string","enum":["text","links","table"]},"selector":{"type":"string"},"cursor":{"type":"string"},"limit":{"type":"integer","minimum":1,"maximum":200}},"required":["browser_session_id","mode"]}`

const schemaScreenshot = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"full_page":{"type":"boolean"},"selector":{"type":"string"}},"required":["browser_session_id"]}`

const schemaBatchSteps = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"stop_on_error":{"type":"boolean"},"steps":{"type":"array","minItems":1,"maxItems":20,"items":{"type":"object","additionalProperties":false,"properties":{"tool":{"type":"string","enum":["navigate","click","fill","wait_for","extract","screenshot"]},"args":{"type":"object"}},"required":["tool"]}}},"required":["browser_session_id","steps"]}`

const schemaHandoff = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"reason":{"type":"string"}},"required":["browser_session_id"]}`

const schemaPageEvaluate = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"expression":{"type":"string","minLength":1},"await_promise":{"type":"boolean"}},"required":["browser_session_id","expression"]}`

const schemaCDPCommand = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"method":{"type":"string","minLength":1},"params":{"type":"object"}},"required":["browser_session_id","method"]}`

const schemaFileUpload = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"local_path":{"type":"string","minLength":1},"selector":{"type":"string"},"ref":{"type":"string"},"snapshot_id":{"type":"string"}},"required":["browser_session_id","local_path"]}`

const schemaFileDownload = `{"type":"object","additionalProperties":false,"properties":{"browser_session_id":{"type":"string","minLength":1},"url":{"type":"string"},"selector":{"type":"string"},"ref":{"type":"string"},"snapshot_id":{"type":"string"},"timeout_ms":{"type":"integer","minimum":0,"maximum":120000}},"required":["browser_session_id"]}`

var allTools = []ToolSpec{
	// Core 19
	{Name: "session_create", Kind: "session", Scope: ScopeSession, InputSchema: json.RawMessage(schemaEmpty)},
	{Name: "session_list", Kind: "session", Scope: ScopeSession, InputSchema: json.RawMessage(schemaEmpty)},
	{Name: "session_close", Kind: "session", Scope: ScopeSession, InputSchema: json.RawMessage(schemaSessionRef)},
	{Name: "navigate", Kind: "action", Scope: ScopeAction, InputSchema: json.RawMessage(schemaNavigate)},
	{Name: "page_info", Kind: "read", Scope: ScopeRead, InputSchema: json.RawMessage(schemaSessionRef)},
	{Name: "snapshot", Kind: "read", Scope: ScopeRead, InputSchema: json.RawMessage(schemaSnapshot)},
	{Name: "tabs_list", Kind: "read", Scope: ScopeRead, InputSchema: json.RawMessage(schemaSessionRef)},
	{Name: "tab_new", Kind: "action", Scope: ScopeAction, InputSchema: json.RawMessage(schemaTabNew)},
	{Name: "tab_select", Kind: "action", Scope: ScopeAction, InputSchema: json.RawMessage(schemaTabSelect)},
	{Name: "tab_close", Kind: "action", Scope: ScopeAction, InputSchema: json.RawMessage(schemaTabClose)},
	{Name: "click", Kind: "action", Scope: ScopeAction, InputSchema: json.RawMessage(schemaClick)},
	{Name: "fill", Kind: "action", Scope: ScopeAction, InputSchema: json.RawMessage(schemaFill)},
	{Name: "wait_for", Kind: "read", Scope: ScopeRead, InputSchema: json.RawMessage(schemaWaitFor)},
	{Name: "extract", Kind: "read", Scope: ScopeRead, InputSchema: json.RawMessage(schemaExtract)},
	{Name: "screenshot", Kind: "read", Scope: ScopeRead, InputSchema: json.RawMessage(schemaScreenshot)},
	{Name: "batch_steps", Kind: "batch", Scope: ScopeBatch, InputSchema: json.RawMessage(schemaBatchSteps)},
	{Name: "handoff", Kind: "handoff", Scope: ScopeHandoff, InputSchema: json.RawMessage(schemaHandoff)},
	{Name: "resume_request", Kind: "handoff", Scope: ScopeHandoff, InputSchema: json.RawMessage(schemaHandoff)},
	// Remote access (frps) info; the auth token is only included for keys with
	// the frp_credentials advanced capability.
	{Name: "frp_access_info", Kind: "read", Scope: ScopeRead, InputSchema: json.RawMessage(schemaEmpty)},
	// Advanced 4 (default disabled, per-key opt-in)
	{Name: "page_evaluate", Kind: "advanced", Capability: CapPageScript, Advanced: true, InputSchema: json.RawMessage(schemaPageEvaluate)},
	{Name: "cdp_command", Kind: "advanced", Capability: CapCDP, Advanced: true, InputSchema: json.RawMessage(schemaCDPCommand)},
	{Name: "file_upload", Kind: "advanced", Capability: CapFileUpload, Advanced: true, InputSchema: json.RawMessage(schemaFileUpload)},
	{Name: "file_download", Kind: "advanced", Capability: CapFileDownload, Advanced: true, InputSchema: json.RawMessage(schemaFileDownload)},
}

// AllTools returns the 23-tool catalog in canonical order.
func AllTools() []ToolSpec {
	out := make([]ToolSpec, len(allTools))
	copy(out, allTools)
	return out
}

// ToolByName looks up a tool spec.
func ToolByName(name string) (ToolSpec, bool) {
	for _, spec := range allTools {
		if spec.Name == name {
			return spec, true
		}
	}
	return ToolSpec{}, false
}

// CoreToolNames returns the 19 core tool names.
func CoreToolNames() []string {
	var out []string
	for _, t := range allTools {
		if !t.Advanced {
			out = append(out, t.Name)
		}
	}
	return out
}

// AdvancedToolNames returns the 4 advanced tool names.
func AdvancedToolNames() []string {
	var out []string
	for _, t := range allTools {
		if t.Advanced {
			out = append(out, t.Name)
		}
	}
	return out
}
