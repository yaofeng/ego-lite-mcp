package tools

import (
	"context"
	"encoding/json"

	"github.com/yaofeng/ego-lite-mcp/internal/session"
)

const maxEvaluateResultBytes = 256 * 1024

// toolPageEvaluate implements the gated page_script capability. The
// expression is passed purely as JSON data (RenderScript never concatenates
// it into code). Other advanced capabilities do not unlock this tool.
func (r *Registry) toolPageEvaluate(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		Expression   string `json:"expression"`
		AwaitPromise bool   `json:"await_promise"`
	}
	if err := json.Unmarshal(raw, &a); err != nil {
		return ErrorResult("invalid_params", "invalid page_evaluate arguments")
	}
	res, terr := lease.RunOp(ctx, "page_evaluate", map[string]any{
		"expression":    a.Expression,
		"await_promise": a.AwaitPromise,
	}, TimeoutAdvanced)
	if terr != nil {
		return errorResult(terr)
	}
	// The evaluated script may have navigated/redirected the page; re-check
	// domains before returning any evaluation result.
	if terr := lease.VerifyDomainsAfterAction(ctx); terr != nil {
		return errorResult(terr)
	}
	if len(res.Data) > maxEvaluateResultBytes {
		return ErrorResult("result_too_large", "evaluation result exceeds 256 KiB limit")
	}
	var value any
	if len(res.Data) > 0 {
		if err := json.Unmarshal(res.Data, &value); err != nil {
			return ErrorResult("upstream_protocol_error", "evaluation result was not valid JSON")
		}
	}
	return OKResult(map[string]any{
		"session_id":    lease.Session.ID,
		"result":        value,
		"size_bytes":    len(res.Data),
		"await_promise": a.AwaitPromise,
	})
}
