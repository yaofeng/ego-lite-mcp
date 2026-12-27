package policy

import (
	"encoding/json"
	"fmt"
	"math"
	"sort"
)

const (
	CDPMaxParamsBytes   = 16 * 1024
	CDPMaxResultBytes   = 256 * 1024
	CDPSelectorMaxLen   = 512
	CDPMaxDepth         = 10
	CDPViewportMinDim   = 1
	CDPViewportMaxDim   = 4096
	CDPViewportMinScale = 0.0 // exclusive
	CDPViewportMaxScale = 4.0

	// CDPMethodSetDeviceMetrics and CDPMethodClearDeviceMetrics are the two
	// Emulation methods that mutate the active tab's viewport emulation.
	CDPMethodSetDeviceMetrics   = "Emulation.setDeviceMetricsOverride"
	CDPMethodClearDeviceMetrics = "Emulation.clearDeviceMetricsOverride"
)

// DeviceMetrics is a validated Emulation.setDeviceMetricsOverride payload.
type DeviceMetrics struct {
	Width             int     `json:"width"`
	Height            int     `json:"height"`
	DeviceScaleFactor float64 `json:"deviceScaleFactor"`
	Mobile            bool    `json:"mobile"`
}

// CDPCommand is a validated whitelisted CDP command.
type CDPCommand struct {
	Method        string
	Params        map[string]any
	ParamKeys     []string
	ParamsBytes   int
	DeviceMetrics *DeviceMetrics
}

// cdpMethodSpec describes one whitelisted method. Externally only these
// methods are accepted (Network.getCookies was removed per Athena's approval;
// the two Emulation device-metrics methods were added later for viewport
// emulation); node queries take a selector so the adapter can enable the
// needed domains and re-resolve the node inside the same call.
type cdpMethodSpec struct {
	allowDepth    bool
	selector      bool
	depthOnly     bool
	viewportSet   bool
	viewportClear bool
	forwardParams bool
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
	CDPMethodSetDeviceMetrics:     {viewportSet: true, forwardParams: true},
	CDPMethodClearDeviceMetrics:   {viewportClear: true, forwardParams: true},
}

// CDPWhitelistMethods returns all allowed method names in sorted order.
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
//     optional depth 0..10 where allowed; pierce and nodeId are rejected);
//   - Emulation.setDeviceMetricsOverride requires exactly width/height
//     (integers 1..4096), deviceScaleFactor (0 < dpr <= 4) and mobile (bool);
//   - Emulation.clearDeviceMetricsOverride accepts only {}.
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
	if spec.viewportSet {
		allowed["width"] = true
		allowed["height"] = true
		allowed["deviceScaleFactor"] = true
		allowed["mobile"] = true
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
	var metrics *DeviceMetrics
	if spec.viewportSet {
		parsed, terr := parseViewportParams(params)
		if terr != nil {
			return CDPCommand{}, terr
		}
		metrics = &parsed
	}
	keys := make([]string, 0, len(params))
	for k := range params {
		keys = append(keys, k)
	}
	sort.Strings(keys)
	cmd := CDPCommand{Method: method, Params: params, ParamKeys: keys, ParamsBytes: len(trimmed), DeviceMetrics: metrics}
	return cmd, nil
}

func parseViewportParams(params map[string]any) (DeviceMetrics, *ToolError) {
	var m DeviceMetrics
	for _, dim := range []string{"width", "height"} {
		raw, present := params[dim]
		v, ok := intValue(raw)
		if !present || !ok || v < CDPViewportMinDim || v > CDPViewportMaxDim {
			return DeviceMetrics{}, ToolErr("cdp_params_invalid", dim+" must be an integer in 1..4096")
		}
		if dim == "width" {
			m.Width = v
		} else {
			m.Height = v
		}
	}
	scaleRaw, present := params["deviceScaleFactor"]
	scale, ok := scaleRaw.(float64)
	if !present || !ok || math.IsNaN(scale) || math.IsInf(scale, 0) || scale <= CDPViewportMinScale || scale > CDPViewportMaxScale {
		return DeviceMetrics{}, ToolErr("cdp_params_invalid", "deviceScaleFactor must be a number greater than 0 and at most 4")
	}
	mobile, ok := params["mobile"].(bool)
	if !ok {
		return DeviceMetrics{}, ToolErr("cdp_params_invalid", "mobile must be a boolean")
	}
	m.DeviceScaleFactor = scale
	m.Mobile = mobile
	return m, nil
}

// ShouldForwardCDPParams reports whether validated params must be passed to
// the runtime page.cdp() call for method (Emulation device-metrics methods).
func ShouldForwardCDPParams(method string) bool {
	return cdpWhitelist[method].forwardParams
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
