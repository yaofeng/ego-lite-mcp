package mcpapi

import (
	"encoding/json"
	"net/http"
	"strings"
	"sync/atomic"
	"testing"

	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/session"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

func TestDomainRedirectAuditNoLeakAndSafeClose(t *testing.T) {
	const sentinel = "UNIQUE_REDIRECT_PAGE_BODY_9f1c"
	ts := newTestServer(t)
	perm := policy.DefaultPermission("Default")
	perm.AllowedDomains = []string{"allowed.test"}
	_, _, token, _ := ts.addKey("domain-key", perm)
	hdr := map[string]string{"MCP-Protocol-Version": version20260728}

	var navigated atomic.Bool
	var tabsCalls atomic.Int64
	var pageReadCalls atomic.Int64
	ts.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		switch op {
		case "tabs_list":
			tabsCalls.Add(1)
			if navigated.Load() {
				data, _ := json.Marshal(map[string]any{"tabs": []map[string]any{{
					"url": "http://localhost:47391/secret?q=" + sentinel, "title": sentinel,
				}}})
				return ego.OpResult{Data: data}, nil, true
			}
			return ego.OpResult{Data: json.RawMessage(`{"tabs":[{"url":"https://allowed.test/start"}]}`)}, nil, true
		case "navigate":
			navigated.Store(true)
			return ego.OpResult{Data: json.RawMessage(`{"url":"http://localhost:47391/secret"}`)}, nil, true
		case "page_info":
			pageReadCalls.Add(1)
			data, _ := json.Marshal(map[string]any{"url": "http://localhost:47391/secret", "title": sentinel})
			return ego.OpResult{Data: data}, nil, true
		case "snapshot":
			pageReadCalls.Add(1)
			data, _ := json.Marshal("- heading \"" + sentinel + "\"")
			return ego.OpResult{Data: data}, nil, true
		case "extract":
			pageReadCalls.Add(1)
			data, _ := json.Marshal(map[string]any{"items": []any{map[string]any{"text": sentinel}}})
			return ego.OpResult{Data: data}, nil, true
		case "screenshot":
			pageReadCalls.Add(1)
			return ego.OpResult{Data: json.RawMessage(`{"data_base64":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=="}`)}, nil, true
		}
		return ego.OpResult{}, nil, false
	})

	postTool := func(id int, name string, args map[string]any) (map[string]any, string) {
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
		sc, _ := res["structuredContent"].(map[string]any)
		return sc, string(rr.body)
	}

	sc, _ := postTool(1, "session_create", map[string]any{})
	sid, _ := sc["session_id"].(string)
	if sid == "" {
		t.Fatalf("no session: %+v", sc)
	}

	// Allowed URL 302 -> localhost: navigate itself must fail domain_not_allowed
	// and block the session; raw HTTP response must not contain page content.
	navSC, navBody := postTool(2, "navigate", map[string]any{
		"browser_session_id": sid, "url": "https://allowed.test/redirect",
	})
	if navSC["error_code"] != "domain_not_allowed" {
		t.Fatalf("navigate redirect result = %+v, want domain_not_allowed", navSC)
	}
	if strings.Contains(navBody, sentinel) {
		t.Fatalf("navigate response leaked page content: %s", navBody)
	}
	if got := tabsCalls.Load(); got != 2 {
		t.Errorf("tabs_list calls around navigate = %d, want 2 (pre + post check)", got)
	}
	sess, _ := ts.st.GetSession(sid)
	if sess.State != session.StateDomainBlocked {
		t.Fatalf("session state = %q, want domain_blocked", sess.State)
	}

	// Reads/actions after the block are rejected with no runtime call and no
	// content in the MCP response.
	blocked := []struct {
		name string
		args map[string]any
	}{
		{"page_info", map[string]any{"browser_session_id": sid}},
		{"snapshot", map[string]any{"browser_session_id": sid}},
		{"extract", map[string]any{"browser_session_id": sid, "mode": "text"}},
		{"tabs_list", map[string]any{"browser_session_id": sid}},
		{"click", map[string]any{"browser_session_id": sid, "selector": "#x"}},
	}
	for i, bc := range blocked {
		sc, body := postTool(3+i, bc.name, bc.args)
		if sc["error_code"] != "domain_not_allowed" {
			t.Errorf("%s after domain block = %+v, want domain_not_allowed", bc.name, sc)
		}
		if strings.Contains(body, sentinel) {
			t.Errorf("%s response leaked page content: %s", bc.name, body)
		}
		for _, contentKey := range []string{"snapshot", "items", "tabs", "url", "title"} {
			if _, ok := sc[contentKey]; ok {
				t.Errorf("%s error structuredContent unexpectedly has %q: %+v", bc.name, contentKey, sc)
			}
		}
	}
	if pageReadCalls.Load() != 0 {
		t.Errorf("blocked page reads reached runtime %d times", pageReadCalls.Load())
	}
	if tabsCalls.Load() != 2 {
		t.Errorf("blocked calls invoked runtime tabs_list (calls=%d)", tabsCalls.Load())
	}

	// Safe close succeeds (finish once) and is audited as success.
	closeSC, _ := postTool(10, "session_close", map[string]any{"browser_session_id": sid})
	if isErr, _ := closeSC["state"]; isErr != session.StateClosed {
		t.Errorf("session_close result = %+v, want closed", closeSC)
	}
	if ts.ego.count("finish") != 1 {
		t.Errorf("finish runtime calls = %d, want 1", ts.ego.count("finish"))
	}
	sess, _ = ts.st.GetSession(sid)
	if sess.State != session.StateClosed {
		t.Errorf("state after close = %q, want closed", sess.State)
	}
	// After close, reads are rejected with session_closed and no content.
	afterSC, afterBody := postTool(11, "snapshot", map[string]any{"browser_session_id": sid})
	if afterSC["error_code"] != "session_closed" || strings.Contains(afterBody, sentinel) {
		t.Errorf("snapshot after close = %+v body=%s", afterSC, afterBody)
	}

	// Audit: navigate + blocked reads are denied/error with domain_not_allowed,
	// close is success, and no audit row contains page content sentinel.
	page, err := ts.rec.Query(store.AuditFilter{Limit: 50})
	if err != nil {
		t.Fatal(err)
	}
	byTool := map[string]store.AuditRequest{}
	for _, it := range page.Items {
		byTool[it.Tool] = it
	}
	navRow, ok := byTool["navigate"]
	if !ok {
		t.Fatal("missing navigate audit row")
	}
	if navRow.Decision != "deny" || navRow.ResultStatus != "denied" || navRow.ErrorCode != "domain_not_allowed" {
		t.Errorf("navigate audit = %+v", navRow)
	}
	if strings.Contains(navRow.ResultSummary, sentinel) || strings.Contains(navRow.ParamsRedacted, sentinel) {
		t.Errorf("navigate audit leaked page content: %+v", navRow)
	}
	for _, tool := range []string{"page_info", "snapshot", "extract", "tabs_list", "click"} {
		row, ok := byTool[tool]
		if !ok {
			t.Errorf("missing audit row for blocked %s", tool)
			continue
		}
		if row.Decision != "deny" || row.ResultStatus != "denied" || row.ErrorCode != "domain_not_allowed" {
			t.Errorf("%s audit = %+v", tool, row)
		}
		if strings.Contains(row.ResultSummary, sentinel) || strings.Contains(row.ParamsRedacted, sentinel) {
			t.Errorf("%s audit leaked content: %+v", tool, row)
		}
	}
	closeRow, ok := byTool["session_close"]
	if !ok || closeRow.ResultStatus != "success" || closeRow.Decision != "allow" || closeRow.ErrorCode != "" {
		t.Errorf("session_close audit = %+v", closeRow)
	}
	allJSON, _ := json.Marshal(page.Items)
	if strings.Contains(string(allJSON), sentinel) {
		t.Errorf("audit contains redirect page content: %s", allJSON)
	}
}

func TestDomainWaitForTimeoutAudit(t *testing.T) {
	const sentinel = "UNIQUE_WAIT_TIMEOUT_PAGE_BODY_3d7e"
	ts := newTestServer(t)
	perm := policy.DefaultPermission("Default")
	perm.AllowedDomains = []string{"allowed.test"}
	_, _, token, _ := ts.addKey("wait-domain-key", perm)
	hdr := map[string]string{"MCP-Protocol-Version": version20260728}

	var mode atomic.Value // "same" or "off"
	mode.Store("same")
	var redirected atomic.Bool
	ts.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		switch op {
		case "tabs_list":
			if redirected.Load() {
				data, _ := json.Marshal(map[string]any{"tabs": []map[string]any{{
					"url": "http://localhost:47391/secret?q=" + sentinel, "title": sentinel,
				}}})
				return ego.OpResult{Data: data}, nil, true
			}
			return ego.OpResult{Data: json.RawMessage(`{"tabs":[{"url":"https://allowed.test/page"}]}`)}, nil, true
		case "wait_for":
			if mode.Load().(string) == "off" {
				redirected.Store(true)
				return ego.OpResult{}, &ego.OpError{Code: "upstream_error", Message: "timeout on page containing " + sentinel}, true
			}
			return ego.OpResult{}, &ego.OpError{Code: "upstream_error", Message: "timeout waiting for selector"}, true
		}
		return ego.OpResult{}, nil, false
	})
	postTool := func(id int, name string, args map[string]any) (map[string]any, string) {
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
		sc, _ := res["structuredContent"].(map[string]any)
		return sc, string(rr.body)
	}
	scA, _ := postTool(1, "session_create", map[string]any{})
	sidA, _ := scA["session_id"].(string)
	scB, _ := postTool(2, "session_create", map[string]any{})
	sidB, _ := scB["session_id"].(string)
	if sidA == "" || sidB == "" || sidA == sidB {
		t.Fatalf("sessions invalid: %q %q", sidA, sidB)
	}

	// Same-domain wait_for timeout preserves the original upstream error and
	// leaves the session active.
	sc, body := postTool(3, "wait_for", map[string]any{
		"browser_session_id": sidA, "selector": "#missing", "timeout_ms": 50,
	})
	if sc["error_code"] != "upstream_error" || sc["message"] != "timeout waiting for selector" {
		t.Fatalf("same-domain wait timeout = %+v", sc)
	}
	if strings.Contains(body, sentinel) {
		t.Errorf("same-domain timeout body contains sentinel")
	}
	sessA, _ := ts.st.GetSession(sidA)
	if sessA.State != session.StateActive {
		t.Errorf("same-domain timeout state = %q, want active", sessA.State)
	}

	// Off-domain redirect during a wait_for timeout blocks on that same call;
	// the original upstream timeout message (with page text sentinel) must not
	// leak into the response or audit.
	mode.Store("off")
	sc2, body2 := postTool(4, "wait_for", map[string]any{
		"browser_session_id": sidB, "selector": "#never", "timeout_ms": 50,
	})
	if sc2["error_code"] != "domain_not_allowed" {
		t.Fatalf("off-domain wait timeout = %+v, want domain_not_allowed", sc2)
	}
	if strings.Contains(body2, sentinel) {
		t.Errorf("off-domain wait timeout response leaked page content: %s", body2)
	}
	sessB, _ := ts.st.GetSession(sidB)
	if sessB.State != session.StateDomainBlocked {
		t.Errorf("off-domain timeout state = %q, want domain_blocked", sessB.State)
	}
	sc3, body3 := postTool(5, "snapshot", map[string]any{"browser_session_id": sidB})
	if sc3["error_code"] != "domain_not_allowed" || strings.Contains(body3, sentinel) {
		t.Errorf("snapshot after blocked wait = %+v body=%s", sc3, body3)
	}
	sc4, _ := postTool(6, "session_close", map[string]any{"browser_session_id": sidB})
	if sc4["state"] != session.StateClosed {
		t.Errorf("session_close after blocked wait = %+v", sc4)
	}

	page, err := ts.rec.Query(store.AuditFilter{Tool: "wait_for", Limit: 10})
	if err != nil {
		t.Fatal(err)
	}
	if len(page.Items) != 2 {
		t.Fatalf("wait_for audit rows = %d, want 2", len(page.Items))
	}
	for _, row := range page.Items {
		if strings.Contains(row.ResultSummary, sentinel) || strings.Contains(row.ParamsRedacted, sentinel) || strings.Contains(row.ErrorCode, sentinel) {
			t.Errorf("wait_for audit row leaked page content: %+v", row)
		}
		if row.ResultStatus == "denied" {
			// Off-domain timeout row.
			if row.BrowserSessionID != sidB || row.Decision != "deny" || row.ErrorCode != "domain_not_allowed" {
				t.Errorf("off-domain wait_for audit = %+v", row)
			}
			if strings.Contains(row.ResultSummary, "timeout on page") || strings.Contains(row.ResultSummary, "message") {
				t.Errorf("off-domain wait_for result summary leaked upstream message: %s", row.ResultSummary)
			}
		} else {
			// Same-domain timeout row keeps upstream_error and is not denied.
			if row.BrowserSessionID != sidA || row.Decision != "allow" || row.ResultStatus != "error" || row.ErrorCode != "upstream_error" {
				t.Errorf("same-domain wait_for audit = %+v", row)
			}
		}
	}
	allPage, _ := ts.rec.Query(store.AuditFilter{Limit: 50})
	allJSON, _ := json.Marshal(allPage.Items)
	if strings.Contains(string(allJSON), sentinel) {
		t.Errorf("audit contains wait timeout page content: %s", allJSON)
	}
}
