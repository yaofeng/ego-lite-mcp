package policy

import (
	"encoding/json"
	"fmt"
	"math"
	"sort"
)

const (
	CDPMaxParamsBytes = 16 * 1024
	CDPMaxResultBytes = 256 * 1024
	CDPSelectorMaxLen = 512
	CDPMaxDepth       = 10
)

// CDPCommand is a validated whitelisted CDP command.
type CDPCommand struct {
	Method      string
	Params      map[string]any
	ParamKeys   []string
	ParamsBytes int
}

// cdpMethodSpec describes one whitelisted method. Externally only these nine
// methods are accepted (Network.getCookies was removed per Athena's approval);
// node queries take a selector so the adapter can enable the needed domains
// and re-resolve the node inside the same call.
type cdpMethodSpec struct {
	allowDepth bool
	selector   bool
	depthOnly  bool
}

var cdpWhitelist = map[string]cdpMethodSpec{
	"Browser.getVersion":          {},
	"Page.getLayoutMetrics":       {},
	"Page.getNavigationHistory":   {},
	"DOM.getDocument":             {allowDepth: true},
	"DOM.describeNode":            {selector: true, allowDepth: true},
	"DOM.getBoxModel":             {selector: true},
	"CSS.getComputedStyleForNode": {selector: true},
	"Performance.getMetrics":      {},
	"Runtime.getHeapUsage":        {},
}

// CDPWhitelistMethods returns the nine allowed method names in sorted order.
func CDPWhitelistMethods() []string {
	out := make([]string, 0, len(cdpWhitelist))
	for m := range cdpWhitelist {
		out = append(out, m)
	}
	sort.Strings(out)
	return out
}

// IsCDPMethodAllowed reports whether method is exactly whitelisted.
func IsCDPMethodAllowed(method string) bool {
	_, ok := cdpWhitelist[method]
	return ok
}

// ValidateCDP validates a cdp_command request:
//   - exact, case-sensitive method, no surrounding whitespace;
//   - params object total size <= 16 KiB, additionalProperties forbidden per
//     method schema, selector-based node queries (selector 1..512 chars,
//     optional depth 0..10 where allowed; pierce and nodeId are rejected).
func ValidateCDP(method string, rawParams json.RawMessage) (CDPCommand, *ToolError) {
	if method != trimSpace(method) {
		return CDPCommand{}, ToolErr("cdp_command_not_allowed", "method must not contain surrounding whitespace")
	}
	spec, ok := cdpWhitelist[method]
	if !ok {
		return CDPCommand{}, ToolErr("cdp_command_not_allowed", "CDP method "+method+" is not allowed")
	}
	trimmed := trimSpaceBytes(rawParams)
	if len(trimmed) == 0 {
		trimmed = []byte("{}")
	}
	if len(trimmed) > CDPMaxParamsBytes {
		return CDPCommand{}, ToolErr("cdp_params_invalid", "params exceed 16 KiB limit")
	}
	var params map[string]any
	if err := json.Unmarshal(trimmed, &params); err != nil || params == nil {
		return CDPCommand{}, ToolErr("cdp_params_invalid", "params must be a JSON object")
	}
	allowed := map[string]bool{}
	if spec.allowDepth {
		allowed["depth"] = true
	}
	if spec.selector {
		allowed["selector"] = true
	}
	for key := range params {
		if !allowed[key] {
			return CDPCommand{}, ToolErr("cdp_params_invalid", fmt.Sprintf("unexpected param %q for %s", key, method))
		}
	}
	if spec.selector {
		selRaw, present := params["selector"]
		sel, isStr := selRaw.(string)
		if !present || !isStr || sel == "" || len([]rune(sel)) > CDPSelectorMaxLen {
			return CDPCommand{}, ToolErr("cdp_params_invalid", "selector must be a string of 1..512 characters")
		}
	}
	if depthRaw, present := params["depth"]; present {
		depth, ok := intValue(depthRaw)
		if !ok || depth < 0 || depth > CDPMaxDepth {
			return CDPCommand{}, ToolErr("cdp_params_invalid", "depth must be an integer in 0..10")
		}
	}
	keys := make([]string, 0, len(params))
	for k := range params {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	return CDPCommand{Method: method, Params: params, ParamKeys: keys, ParamsBytes: len(trimmed)}, nil
}

// ValidateCDPResultSize enforces the 256 KiB result limit.
func ValidateCDPResultSize(data []byte) *ToolError {
	if len(data) > CDPMaxResultBytes {
		return ToolErr("cdp_result_too_large", "CDP result exceeds 256 KiB limit")
	}
	return nil
}

func intValue(v any) (int, bool) {
	f, ok := v.(float64)
	if !ok || math.Trunc(f) != f {
		return 0, false
	}
	return int(f), true
}

func trimSpace(s string) string {
	start, end := 0, len(s)
	for start < end && (s[start] == ' ' || s[start] == '\t' || s[start] == '\n' || s[start] == '\r') {
		start++
	}
	for end > start && (s[end-1] == ' ' || s[end-1] == '\t' || s[end-1] == '\n' || s[end-1] == '\r') {
		end--
	}
	return s[start:end]
}

func trimSpaceBytes(b []byte) []byte {
	start, end := 0, len(b)
	for start < end && (b[start] == ' ' || b[start] == '\t' || b[start] == '\n' || b[start] == '\r') {
		start++
	}
	for end > start && (b[end-1] == ' ' || b[end-1] == '\t' || b[end-1] == '\n' || b[end-1] == '\r') {
		end--
	}
	return b[start:end]
}
