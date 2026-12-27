package tools

import (
	"context"
	"encoding/json"
	"strings"

	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/session"
)

// toolCDPCommand implements the gated cdp capability.
//
// External surface stays the eleven whitelisted methods (nine read-only CDP
// queries plus Emulation set/clear device metrics). Internally the adapter
// uses page.cdp(), enables DOM/CSS/Performance on demand inside the same CLI
// call, and passes selector-based node queries so the runtime re-resolves the
// node in that call (node ids are never reused across calls).
func (r *Registry) toolCDPCommand(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		Method string          `json:"method"`
		Params json.RawMessage `json:"params"`
	}
	if err := json.Unmarshal(raw, &a); err != nil {
		return ErrorResult("invalid_params", "invalid cdp_command arguments")
	}
	cmd, terr := policy.ValidateCDP(a.Method, a.Params)
	if terr != nil {
		return errorResult(terr)
	}

	// On-demand domain enables inside the same CLI call.
	var domains []string
	switch {
	case strings.HasPrefix(cmd.Method, "DOM."):
		domains = []string{"DOM"}
	case strings.HasPrefix(cmd.Method, "CSS."):
		domains = []string{"DOM", "CSS"}
	case strings.HasPrefix(cmd.Method, "Performance."):
		domains = []string{"Performance"}
	}
	steps := make([]map[string]any, 0, len(domains)+1)
	for _, d := range domains {
		steps = append(steps, map[string]any{"enable": d})
	}
	queryStep := map[string]any{"method": cmd.Method}
	if sel, ok := cmd.Params["selector"].(string); ok {
		queryStep["selector"] = sel
	}
	if depth, ok := cmd.Params["depth"]; ok {
		queryStep["depth"] = depth
	}
	if policy.ShouldForwardCDPParams(cmd.Method) {
		queryStep["params"] = cmd.Params
	}
	steps = append(steps, queryStep)

	res, terr := lease.RunOp(ctx, "cdp", map[string]any{
		"space_name": lease.Session.SpaceName,
		"steps":      steps,
		"method":     cmd.Method,
		"params":     cmd.Params,
	}, TimeoutAdvanced)
	if terr != nil {
		return errorResult(terr)
	}
	targetID := cdpResultTargetID(res.Data)
	switch cmd.Method {
	case policy.CDPMethodSetDeviceMetrics:
		if cmd.DeviceMetrics != nil {
			lease.MarkEmulationActive(targetID, *cmd.DeviceMetrics)
		}
	case policy.CDPMethodClearDeviceMetrics:
		lease.MarkEmulationCleared(targetID)
	}
	if terr := lease.VerifyDomainsAfterAction(ctx); terr != nil {
		return errorResult(terr)
	}
	if terr := policy.ValidateCDPResultSize(res.Data); terr != nil {
		return errorResult(terr)
	}
	var result any
	if len(res.Data) > 0 {
		if err := json.Unmarshal(res.Data, &result); err != nil {
			return ErrorResult("upstream_protocol_error", "CDP result was not valid JSON")
		}
		if m, ok := result.(map[string]any); ok {
			delete(m, "target_id")
		}
	} else {
		result = map[string]any{}
	}
	return OKResult(map[string]any{
		"session_id": lease.Session.ID,
		"method":     cmd.Method,
		"result":     result,
		"size_bytes": len(res.Data),
	})
}

func cdpResultTargetID(raw json.RawMessage) string {
	if len(raw) == 0 {
		return ""
	}
	var out struct {
		TargetID string `json:"target_id"`
	}
	if err := json.Unmarshal(raw, &out); err != nil {
		return ""
	}
	return out.TargetID
}
