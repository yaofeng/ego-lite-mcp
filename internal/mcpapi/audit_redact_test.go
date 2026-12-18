package mcpapi

import (
	"encoding/json"
	"net/http"
	"strings"
	"testing"

	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

func TestAuditResultSummariesNeverStorePageContent(t *testing.T) {
	const bodySentinel = "UNIQUE_PAGE_BODY_audit_9f2c"
	const evalSentinel = "UNIQUE_EVAL_VALUE_audit_7d1a"

	ts := newTestServer(t)
	perm := policy.DefaultPermission("Default")
	perm.Advanced = policy.Advanced{PageScript: true, CDP: true, FileUpload: true, FileDownload: true}
	_, _, token, _ := ts.addKey("audit-key", perm)
	hdr := map[string]string{"MCP-Protocol-Version": version20260728}

	ts.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		switch op {
		case "snapshot":
			data, _ := json.Marshal("- textbox \"value=" + bodySentinel + "\"\n- heading \"" + evalSentinel + "\"")
			return ego.OpResult{Data: data}, nil, true
		case "page_evaluate":
			data, _ := json.Marshal(map[string]any{"text": evalSentinel, "body": bodySentinel})
			return ego.OpResult{Data: data}, nil, true
		case "extract":
			data, _ := json.Marshal(map[string]any{"items": []any{
				map[string]any{"text": bodySentinel},
				map[string]any{"text": evalSentinel},
			}})
			return ego.OpResult{Data: data}, nil, true
		case "click":
			// Error path whose upstream message includes page content.
			return ego.OpResult{}, &ego.OpError{Code: "upstream_error", Message: "element not found on page containing " + bodySentinel + " / " + evalSentinel}, true
		}
		return ego.OpResult{}, nil, false
	})

	post := func(id int, name string, args map[string]any) map[string]any {
		t.Helper()
		body := ts.rpc(version20260728, id, "tools/call", map[string]any{"name": name, "arguments": args})
		rr := ts.rawDo(http.MethodPost, token, hdr, body)
		if rr.resp.StatusCode != 200 {
			t.Fatalf("%s HTTP %d: %s", name, rr.resp.StatusCode, rr.body)
		}
		frame := parseRPC(t, rr)
		res, _ := frame["result"].(map[string]any)
		if res == nil {
			t.Fatalf("%s missing result: %+v", name, frame)
		}
		return res
	}

	create := post(1, "session_create", map[string]any{})
	sc, _ := create["structuredContent"].(map[string]any)
	sid, _ := sc["session_id"].(string)
	if sid == "" {
		t.Fatalf("no session: %+v", create)
	}
	if res := post(2, "snapshot", map[string]any{"browser_session_id": sid}); res["isError"] == true {
		t.Fatalf("snapshot failed: %+v", res)
	}
	if res := post(3, "page_evaluate", map[string]any{
		"browser_session_id": sid, "expression": "document.body.innerText // " + bodySentinel,
	}); res["isError"] == true {
		t.Fatalf("page_evaluate failed: %+v", res)
	}
	if res := post(4, "extract", map[string]any{"browser_session_id": sid, "mode": "text", "selector": "#body"}); res["isError"] == true {
		t.Fatalf("extract failed: %+v", res)
	}
	if res := post(5, "click", map[string]any{"browser_session_id": sid, "selector": "#missing"}); res["isError"] != true {
		t.Fatalf("click should fail: %+v", res)
	}
	if res := post(6, "batch_steps", map[string]any{
		"browser_session_id": sid,
		"steps": []map[string]any{
			{"tool": "fill", "args": map[string]any{"browser_session_id": sid, "selector": "#name-input", "value": bodySentinel}},
			{"tool": "extract", "args": map[string]any{"browser_session_id": sid, "mode": "text", "selector": "#body"}},
			{"tool": "navigate", "args": map[string]any{"browser_session_id": sid, "url": "http://127.0.0.1:18080/x?q=" + bodySentinel}},
		},
	}); res["isError"] == true {
		t.Fatalf("batch_steps failed: %+v", res)
	}

	page, err := ts.rec.Query(store.AuditFilter{Limit: 50})
	if err != nil {
		t.Fatal(err)
	}
	byTool := map[string][]store.AuditRequest{}
	for _, it := range page.Items {
		byTool[it.Tool] = append(byTool[it.Tool], it)
	}
	// Every audit text field of every row must be free of page content.
	all, _ := json.Marshal(page.Items)
	var stepsDump []store.AuditStep
	for _, it := range page.Items {
		steps, err := ts.rec.Steps(it.ID)
		if err != nil {
			t.Fatal(err)
		}
		stepsDump = append(stepsDump, steps...)
	}
	stepsJSON, _ := json.Marshal(stepsDump)
	combined := string(all) + string(stepsJSON)
	for _, sentinel := range []string{bodySentinel, evalSentinel} {
		if strings.Contains(combined, sentinel) {
			t.Fatalf("audit leaked unique page content %q: rows=%s steps=%s", sentinel, all, stepsJSON)
		}
	}

	// Allowlisted metadata is still present.
	snapRow := byTool["snapshot"][0]
	if !strings.Contains(snapRow.ResultSummary, `"snapshot_len":`) || strings.Contains(snapRow.ResultSummary, "snapshot\":") {
		t.Errorf("snapshot summary = %s", snapRow.ResultSummary)
	}
	evalRow := byTool["page_evaluate"][0]
	if !strings.Contains(evalRow.ResultSummary, `"result_sha256":`) || !strings.Contains(evalRow.ResultSummary, `"result_bytes":`) {
		t.Errorf("page_evaluate summary = %s", evalRow.ResultSummary)
	}
	if !strings.Contains(evalRow.ParamsRedacted, `"expression_sha256":`) {
		t.Errorf("page_evaluate params = %s", evalRow.ParamsRedacted)
	}
	extractRow := byTool["extract"][0]
	if !strings.Contains(extractRow.ResultSummary, `"item_count":2`) {
		t.Errorf("extract summary = %s", extractRow.ResultSummary)
	}
	clickRow := byTool["click"][0]
	if clickRow.ResultStatus != "error" || !strings.Contains(clickRow.ResultSummary, `"error_code":"upstream_error"`) || strings.Contains(clickRow.ResultSummary, "message") {
		t.Errorf("click error summary = %s status=%s", clickRow.ResultSummary, clickRow.ResultStatus)
	}
	batchRow := byTool["batch_steps"][0]
	if !strings.Contains(batchRow.ResultSummary, `"total":3`) || strings.Contains(batchRow.ResultSummary, `"steps":`) || strings.Contains(batchRow.ParamsRedacted, "value") && !strings.Contains(batchRow.ParamsRedacted, "value_len") {
		t.Errorf("batch summary/params = summary:%s params:%s", batchRow.ResultSummary, batchRow.ParamsRedacted)
	}
	steps, _ := ts.rec.Steps(batchRow.ID)
	if len(steps) != 3 {
		t.Fatalf("batch steps = %d", len(steps))
	}
	if !strings.Contains(steps[0].ParamsRedacted, "redacted:") || strings.Contains(steps[0].ParamsRedacted, bodySentinel) {
		t.Errorf("fill step params = %s", steps[0].ParamsRedacted)
	}
	if !strings.Contains(steps[1].ParamsRedacted, `"mode":"text"`) || strings.Contains(steps[1].ParamsRedacted, bodySentinel) {
		t.Errorf("extract step params = %s", steps[1].ParamsRedacted)
	}
	if !strings.Contains(steps[1].ResultSummary, `"item_count":2`) || strings.Contains(steps[1].ResultSummary, bodySentinel) || strings.Contains(steps[1].ResultSummary, evalSentinel) {
		t.Errorf("extract step summary = %s", steps[1].ResultSummary)
	}
	if !strings.Contains(steps[2].ParamsRedacted, "redacted") || strings.Contains(steps[2].ParamsRedacted, bodySentinel) {
		t.Errorf("navigate step params = %s", steps[2].ParamsRedacted)
	}
}
