package tools

import (
	"encoding/json"

	"github.com/yaofeng/ego-lite-mcp/internal/policy"
)

// frpAccessInfo serves the read-scope frp_access_info tool. It re-reads the
// fresh key permission (so revoked scopes or removed frp_credentials take
// effect immediately) and only includes the frps auth token when the key has
// the frp_credentials advanced capability.
func (r *Registry) frpAccessInfo(call Call) Result {
	_, perm, terr := r.deps.Sessions.FreshKey(call.KeyID)
	if terr != nil {
		return errorResult(terr)
	}
	if err := policy.CheckTool("frp_access_info", perm); err != nil {
		if te, ok := err.(*policy.ToolError); ok {
			return errorResult(te)
		}
		return ErrorResult("permission_denied", err.Error())
	}
	if r.deps.FRP == nil {
		return ErrorResult("frp_unavailable", "frps integration is not available in this sidecar")
	}
	info := r.deps.FRP.AccessInfo(perm.Advanced.FRPCredentials)
	raw, err := json.Marshal(info)
	if err != nil {
		return ErrorResult("internal_error", "failed to encode frp access info")
	}
	var fields map[string]any
	if err := json.Unmarshal(raw, &fields); err != nil {
		return ErrorResult("internal_error", "failed to encode frp access info")
	}
	res := OKResult(fields)
	// Preserve the structured ok=false for the not-configured case (OKResult
	// would otherwise overwrite it with true).
	res.StructuredContent["ok"] = info.OK
	data, _ := json.Marshal(res.StructuredContent)
	res.Content = []Content{{Type: "text", Text: string(data)}}
	return res
}
