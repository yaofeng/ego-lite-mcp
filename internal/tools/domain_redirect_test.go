package tools

import (
	"encoding/json"
	"strings"
	"testing"

	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/session"
)

const redirectPageSentinel = "UNIQUE_REDIRECT_PAGE_CONTENT_7c91"

func setDomainPerm(env *testEnv, domains []string, adv policy.Advanced) {
	perm := env.perm
	perm.AllowedDomains = domains
	perm.Advanced = adv
	env.setPerm(env.keyID, perm)
	env.perm = perm
}

func resultText(res Result) string {
	b, _ := json.Marshal(res.StructuredContent)
	out := string(b)
	for _, c := range res.Content {
		out += "\n" + c.Text
	}
	return out
}

func allowedTabs() ego.OpResult {
	return ego.OpResult{Data: json.RawMessage(`{"tabs":[{"url":"https://allowed.test/final"}]}`)}
}

func disallowedTabs() ego.OpResult {
	return ego.OpResult{Data: json.RawMessage(`{"tabs":[{"url":"http://localhost:47391/secret?q=` + redirectPageSentinel + `","title":"` + redirectPageSentinel + `"}]}`)}
}

func TestDomainNavigateSameDomainAndCrossDomainRedirect(t *testing.T) {
	t.Run("same_domain_redirect_succeeds", func(t *testing.T) {
		env := newTestEnv(t)
		sid := env.createSession()
		setDomainPerm(env, []string{"allowed.test", "*.allowed.test"}, policy.Advanced{})
		env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
			switch op {
			case "tabs_list":
				return allowedTabs(), nil, true
			case "navigate":
				return ego.OpResult{Data: json.RawMessage(`{"url":"https://allowed.test/final"}`)}, nil, true
			case "page_info":
				return ego.OpResult{Data: json.RawMessage(`{"url":"https://allowed.test/final","title":"Allowed Final"}`)}, nil, true
			case "snapshot":
				return ego.OpResult{Data: json.RawMessage(`"- heading \"Allowed content\""`)}, nil, true
			}
			return ego.OpResult{}, nil, false
		})
		res := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://allowed.test/start"})
		if res.IsError {
			t.Fatalf("same-domain navigate failed: %+v", res.StructuredContent)
		}
		sess, _ := env.st.GetSession(sid)
		if sess.State != session.StateActive {
			t.Errorf("state = %q, want active", sess.State)
		}
		info := env.callTool("page_info", map[string]any{"browser_session_id": sid})
		if info.IsError || info.StructuredContent["url"] != "https://allowed.test/final" || info.StructuredContent["title"] != "Allowed Final" {
			t.Errorf("page_info after same-domain redirect = %+v", info.StructuredContent)
		}
		snap := env.callTool("snapshot", map[string]any{"browser_session_id": sid})
		if snap.IsError {
			t.Errorf("snapshot after same-domain redirect failed: %+v", snap.StructuredContent)
		}
	})

	t.Run("initial_about_blank_does_not_block_navigate", func(t *testing.T) {
		env := newTestEnv(t)
		sid := env.createSession()
		setDomainPerm(env, []string{"allowed.test"}, policy.Advanced{})
		navigated := false
		env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
			switch op {
			case "tabs_list":
				if !navigated {
					// Real runtime reports about:blank for the fresh tab before navigation.
					return ego.OpResult{Data: json.RawMessage(`{"tabs":[{"url":"about:blank"}]}`)}, nil, true
				}
				return ego.OpResult{Data: json.RawMessage(`{"tabs":[{"url":"https://allowed.test/ok"}]}`)}, nil, true
			case "navigate":
				navigated = true
				return ego.OpResult{Data: json.RawMessage(`{"url":"https://allowed.test/ok"}`)}, nil, true
			}
			return ego.OpResult{}, nil, false
		})
		res := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://allowed.test/ok"})
		if res.IsError {
			t.Fatalf("navigate from initial about:blank failed: %+v", res.StructuredContent)
		}
		sess, _ := env.st.GetSession(sid)
		if sess.State != session.StateActive {
			t.Errorf("state = %q, want active", sess.State)
		}
	})

	t.Run("cross_domain_302_blocked_on_navigate_and_reads_leak_nothing", func(t *testing.T) {
		env := newTestEnv(t)
		sid := env.createSession()
		setDomainPerm(env, []string{"allowed.test"}, policy.Advanced{PageScript: true, CDP: true})
		navigated := false
		pageReads := map[string]int{}
		env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
			switch op {
			case "tabs_list":
				if navigated {
					return disallowedTabs(), nil, true
				}
				return allowedTabs(), nil, true
			case "navigate":
				navigated = true
				return ego.OpResult{Data: json.RawMessage(`{"url":"http://localhost:47391/secret"}`)}, nil, true
			case "page_info":
				pageReads[op]++
				return ego.OpResult{Data: json.RawMessage(`{"url":"http://localhost:47391/secret","title":"` + redirectPageSentinel + `"}`)}, nil, true
			case "snapshot":
				pageReads[op]++
				return ego.OpResult{Data: json.RawMessage(`"- heading \"` + redirectPageSentinel + `\""`)}, nil, true
			case "extract":
				pageReads[op]++
				return ego.OpResult{Data: json.RawMessage(`{"items":["` + redirectPageSentinel + `"]}`)}, nil, true
			case "screenshot":
				pageReads[op]++
				return ego.OpResult{Data: json.RawMessage(`{"data_base64":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=="}`)}, nil, true
			case "page_evaluate":
				pageReads[op]++
				return ego.OpResult{Data: json.RawMessage(`"` + redirectPageSentinel + `"`)}, nil, true
			case "click":
				pageReads[op]++
				return ego.OpResult{}, nil, true
			case "wait_for":
				pageReads[op]++
				return ego.OpResult{}, nil, true
			case "finish":
				return ego.OpResult{}, nil, true
			}
			return ego.OpResult{}, nil, false
		})
		res := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://allowed.test/start"})
		if !res.IsError || errCode(res) != "domain_not_allowed" {
			t.Fatalf("cross-domain redirect navigate = %+v, want domain_not_allowed", res.StructuredContent)
		}
		if res.Decision != "deny" {
			t.Errorf("navigate decision = %q, want deny", res.Decision)
		}
		if strings.Contains(resultText(res), redirectPageSentinel) {
			t.Errorf("navigate error leaked page content: %s", resultText(res))
		}
		sess, _ := env.st.GetSession(sid)
		if sess.State != session.StateDomainBlocked {
			t.Fatalf("session state = %q, want domain_blocked", sess.State)
		}
		if strings.Contains(sess.CurrentURL, "localhost") {
			t.Errorf("blocked redirect URL persisted in CurrentURL: %q", sess.CurrentURL)
		}
		if env.ego.count("navigate") != 1 {
			t.Errorf("navigate runtime calls = %d, want 1", env.ego.count("navigate"))
		}
		tabsBefore := env.ego.count("tabs_list")
		if tabsBefore != 2 { // pre-check + post-check around navigate
			t.Errorf("tabs_list calls around navigate = %d, want 2", tabsBefore)
		}

		// Subsequent reads and actions are blocked before any runtime call and
		// never return page content.
		blockedCalls := []struct {
			tool string
			args map[string]any
		}{
			{"page_info", map[string]any{"browser_session_id": sid}},
			{"snapshot", map[string]any{"browser_session_id": sid}},
			{"extract", map[string]any{"browser_session_id": sid, "mode": "text"}},
			{"screenshot", map[string]any{"browser_session_id": sid}},
			{"tabs_list", map[string]any{"browser_session_id": sid}},
			{"page_evaluate", map[string]any{"browser_session_id": sid, "expression": "document.body.innerText"}},
			{"cdp_command", map[string]any{"browser_session_id": sid, "method": "DOM.getDocument"}},
			{"click", map[string]any{"browser_session_id": sid, "selector": "#x"}},
			{"wait_for", map[string]any{"browser_session_id": sid, "selector": "#x"}},
		}
		for _, bc := range blockedCalls {
			r := env.callTool(bc.tool, bc.args)
			if !r.IsError || errCode(r) != "domain_not_allowed" {
				t.Errorf("%s after blocked redirect = %+v, want domain_not_allowed", bc.tool, r.StructuredContent)
			}
			if strings.Contains(resultText(r), redirectPageSentinel) {
				t.Errorf("%s leaked blocked page content: %s", bc.tool, resultText(r))
			}
			for _, forbidden := range []string{"snapshot", "items", "tabs", "result"} {
				if _, ok := r.StructuredContent[forbidden]; ok {
					t.Errorf("%s error result contains content field %q: %+v", bc.tool, forbidden, r.StructuredContent)
				}
			}
		}
		if env.ego.count("tabs_list") != tabsBefore {
			t.Errorf("blocked reads called runtime tabs_list")
		}
		for op, n := range pageReads {
			if n != 0 {
				t.Errorf("blocked page read %s reached runtime %d times", op, n)
			}
		}

		// Safe close remains available in domain_blocked and finishes exactly once.
		finishBefore := env.ego.count("finish")
		closeRes := env.callTool("session_close", map[string]any{"browser_session_id": sid})
		if closeRes.IsError {
			t.Fatalf("session_close in domain_blocked failed: %+v", closeRes.StructuredContent)
		}
		if env.ego.count("finish")-finishBefore != 1 {
			t.Errorf("finish calls = %d, want 1", env.ego.count("finish")-finishBefore)
		}
		sess, _ = env.st.GetSession(sid)
		if sess.State != session.StateClosed {
			t.Errorf("state after close = %q, want closed", sess.State)
		}
		if r := env.callTool("snapshot", map[string]any{"browser_session_id": sid}); !r.IsError || errCode(r) != "session_closed" {
			t.Errorf("snapshot after close = %+v", r.StructuredContent)
		}
	})
}

func TestDomainDelayedRedirectBlocksReadsAndWait(t *testing.T) {
	env := newTestEnv(t)
	sid := env.createSession()
	setDomainPerm(env, []string{"allowed.test"}, policy.Advanced{})
	redirected := false
	readCounts := map[string]int{}
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		switch op {
		case "tabs_list":
			if redirected {
				return disallowedTabs(), nil, true
			}
			return allowedTabs(), nil, true
		case "page_info":
			readCounts[op]++
			return ego.OpResult{Data: json.RawMessage(`{"url":"http://localhost:47391/secret","title":"` + redirectPageSentinel + `"}`)}, nil, true
		case "snapshot":
			readCounts[op]++
			return ego.OpResult{Data: json.RawMessage(`"- heading \"` + redirectPageSentinel + `\""`)}, nil, true
		case "extract":
			readCounts[op]++
			return ego.OpResult{Data: json.RawMessage(`{"items":["` + redirectPageSentinel + `"]}`)}, nil, true
		}
		return ego.OpResult{}, nil, false
	})
	if res := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://allowed.test/page"}); res.IsError {
		t.Fatalf("navigate same-domain failed: %+v", res.StructuredContent)
	}
	// Delayed redirect happens while idle (after the navigate call returned).
	redirected = true
	tabsBefore := env.ego.count("tabs_list")
	for _, tc := range []struct {
		tool string
		args map[string]any
	}{
		{"page_info", map[string]any{"browser_session_id": sid}},
		{"snapshot", map[string]any{"browser_session_id": sid}},
		{"extract", map[string]any{"browser_session_id": sid, "mode": "text"}},
	} {
		r := env.callTool(tc.tool, tc.args)
		if !r.IsError || errCode(r) != "domain_not_allowed" {
			t.Errorf("delayed redirect %s = %+v, want domain_not_allowed", tc.tool, r.StructuredContent)
		}
		if strings.Contains(resultText(r), redirectPageSentinel) {
			t.Errorf("delayed redirect %s leaked content: %s", tc.tool, resultText(r))
		}
	}
	// The first read detected the redirect via tabs_list and blocked the session;
	// later reads are rejected by state without touching the runtime.
	if env.ego.count("tabs_list") != tabsBefore+1 {
		t.Errorf("tabs_list calls = %d, want exactly one pre-read check (%d)", env.ego.count("tabs_list"), tabsBefore+1)
	}
	for op, n := range readCounts {
		if n != 0 {
			t.Errorf("blocked read %s reached runtime %d times", op, n)
		}
	}
	sess, _ := env.st.GetSession(sid)
	if sess.State != session.StateDomainBlocked {
		t.Errorf("state = %q, want domain_blocked", sess.State)
	}

	// wait_for: a redirect that completes while waiting must fail the wait.
	env2 := newTestEnv(t)
	sid2 := env2.createSession()
	setDomainPerm(env2, []string{"allowed.test"}, policy.Advanced{})
	waitRedirect := false
	env2.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		switch op {
		case "tabs_list":
			if waitRedirect {
				return disallowedTabs(), nil, true
			}
			return allowedTabs(), nil, true
		case "wait_for":
			waitRedirect = true
			return ego.OpResult{}, nil, true
		case "snapshot":
			readCounts["wait_snapshot"]++
			return ego.OpResult{Data: json.RawMessage(`"- heading \"` + redirectPageSentinel + `\""`)}, nil, true
		}
		return ego.OpResult{}, nil, false
	})
	if r := env2.callTool("navigate", map[string]any{"browser_session_id": sid2, "url": "https://allowed.test/wait"}); r.IsError {
		t.Fatalf("navigate before wait failed: %+v", r.StructuredContent)
	}
	wr := env2.callTool("wait_for", map[string]any{"browser_session_id": sid2, "text": "done"})
	if !wr.IsError || errCode(wr) != "domain_not_allowed" {
		t.Errorf("wait_for with delayed redirect = %+v, want domain_not_allowed", wr.StructuredContent)
	}
	if strings.Contains(resultText(wr), redirectPageSentinel) {
		t.Errorf("wait_for error leaked content")
	}
	if readCounts["wait_snapshot"] != 0 {
		t.Errorf("snapshot reached runtime after delayed redirect")
	}
	sess2, _ := env2.st.GetSession(sid2)
	if sess2.State != session.StateDomainBlocked {
		t.Errorf("state after wait redirect = %q, want domain_blocked", sess2.State)
	}
	if r := env2.callTool("snapshot", map[string]any{"browser_session_id": sid2}); !r.IsError || errCode(r) != "domain_not_allowed" || strings.Contains(resultText(r), redirectPageSentinel) {
		t.Errorf("snapshot after wait redirect = %+v", r.StructuredContent)
	}
}

func TestDomainNewTabAndBatchNavigationRedirects(t *testing.T) {
	t.Run("tab_new_cross_domain_redirect_blocked", func(t *testing.T) {
		env := newTestEnv(t)
		sid := env.createSession()
		setDomainPerm(env, []string{"allowed.test"}, policy.Advanced{})
		redirected := false
		env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
			switch op {
			case "tabs_list":
				if redirected {
					return disallowedTabs(), nil, true
				}
				return allowedTabs(), nil, true
			case "tab_new":
				redirected = true
				return ego.OpResult{Data: json.RawMessage(`{"tab_id":"T2","target_id":"T2","label":"p2"}`)}, nil, true
			case "snapshot":
				return ego.OpResult{Data: json.RawMessage(`"- heading \"` + redirectPageSentinel + `\""`)}, nil, true
			}
			return ego.OpResult{}, nil, false
		})
		res := env.callTool("tab_new", map[string]any{"browser_session_id": sid, "url": "https://allowed.test/new"})
		if !res.IsError || errCode(res) != "domain_not_allowed" {
			t.Fatalf("tab_new redirect = %+v, want domain_not_allowed", res.StructuredContent)
		}
		if _, ok := res.StructuredContent["tab_id"]; ok {
			t.Errorf("blocked tab_new returned tab_id: %+v", res.StructuredContent)
		}
		sess, _ := env.st.GetSession(sid)
		if sess.State != session.StateDomainBlocked {
			t.Errorf("state = %q, want domain_blocked", sess.State)
		}
		if sess.SelectedTab != "" {
			t.Errorf("blocked tab_new persisted SelectedTab=%q", sess.SelectedTab)
		}
		if r := env.callTool("snapshot", map[string]any{"browser_session_id": sid}); !r.IsError || errCode(r) != "domain_not_allowed" || strings.Contains(resultText(r), redirectPageSentinel) {
			t.Errorf("snapshot after tab_new redirect = %+v", r.StructuredContent)
		}
	})

	t.Run("tab_new_same_domain_succeeds", func(t *testing.T) {
		env := newTestEnv(t)
		sid := env.createSession()
		setDomainPerm(env, []string{"allowed.test"}, policy.Advanced{})
		env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
			switch op {
			case "tabs_list":
				return allowedTabs(), nil, true
			case "tab_new":
				return ego.OpResult{Data: json.RawMessage(`{"tab_id":"T2","target_id":"T2","label":"p2"}`)}, nil, true
			}
			return ego.OpResult{}, nil, false
		})
		res := env.callTool("tab_new", map[string]any{"browser_session_id": sid, "url": "https://allowed.test/new"})
		if res.IsError {
			t.Fatalf("same-domain tab_new failed: %+v", res.StructuredContent)
		}
		if res.StructuredContent["tab_id"] != "T2" {
			t.Errorf("tab_new result = %+v", res.StructuredContent)
		}
		sess, _ := env.st.GetSession(sid)
		if sess.State != session.StateActive || sess.SelectedTab != "T2" {
			t.Errorf("session state=%q selected=%q", sess.State, sess.SelectedTab)
		}
	})

	t.Run("batch_navigate_redirect_blocks_and_skips_remaining_steps", func(t *testing.T) {
		env := newTestEnv(t)
		sid := env.createSession()
		setDomainPerm(env, []string{"allowed.test"}, policy.Advanced{})
		redirected := false
		extractCalls := 0
		env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
			switch op {
			case "tabs_list":
				if redirected {
					return disallowedTabs(), nil, true
				}
				return allowedTabs(), nil, true
			case "navigate":
				redirected = true
				return ego.OpResult{Data: json.RawMessage(`{"url":"http://localhost:47391/secret"}`)}, nil, true
			case "extract":
				extractCalls++
				return ego.OpResult{Data: json.RawMessage(`{"items":["` + redirectPageSentinel + `"]}`)}, nil, true
			}
			return ego.OpResult{}, nil, false
		})
		reqID := env.beginRequest()
		res := env.callTool("batch_steps", map[string]any{
			"browser_session_id": sid,
			"stop_on_error":      true,
			"steps": []map[string]any{
				{"tool": "navigate", "args": map[string]any{"url": "https://allowed.test/start"}},
				{"tool": "extract", "args": map[string]any{"mode": "text", "selector": "#body"}},
			},
		})
		if !res.IsError || errCode(res) != "domain_not_allowed" {
			t.Fatalf("batch redirect = %+v, want domain_not_allowed", res.StructuredContent)
		}
		if res.StructuredContent["failed"] != 1 || res.StructuredContent["skipped"] != 1 || res.StructuredContent["stopped_early"] != true {
			t.Errorf("batch counts = %+v", res.StructuredContent)
		}
		if strings.Contains(resultText(res), redirectPageSentinel) {
			t.Errorf("batch error leaked page content: %s", resultText(res))
		}
		if extractCalls != 0 {
			t.Errorf("extract step reached runtime after blocked navigate: %d", extractCalls)
		}
		steps, _ := env.rec.Steps(reqID)
		if len(steps) != 2 || steps[0].ResultStatus != "denied" || steps[0].ErrorCode != "domain_not_allowed" || steps[1].ResultStatus != "skipped" {
			t.Errorf("batch audit steps = %+v", steps)
		}
		sess, _ := env.st.GetSession(sid)
		if sess.State != session.StateDomainBlocked {
			t.Errorf("state = %q, want domain_blocked", sess.State)
		}
		if r := env.callTool("session_close", map[string]any{"browser_session_id": sid}); r.IsError {
			t.Errorf("session_close after batch redirect failed: %+v", r.StructuredContent)
		}
	})

	t.Run("batch_navigate_same_domain_succeeds", func(t *testing.T) {
		env := newTestEnv(t)
		sid := env.createSession()
		setDomainPerm(env, []string{"allowed.test"}, policy.Advanced{})
		env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
			switch op {
			case "tabs_list":
				return allowedTabs(), nil, true
			case "navigate":
				return ego.OpResult{Data: json.RawMessage(`{"url":"https://allowed.test/final"}`)}, nil, true
			case "extract":
				return ego.OpResult{Data: json.RawMessage(`{"items":["ok"]}`)}, nil, true
			}
			return ego.OpResult{}, nil, false
		})
		_ = env.beginRequest()
		res := env.callTool("batch_steps", map[string]any{
			"browser_session_id": sid,
			"steps": []map[string]any{
				{"tool": "navigate", "args": map[string]any{"url": "https://allowed.test/start"}},
				{"tool": "extract", "args": map[string]any{"mode": "text", "selector": "#body"}},
			},
		})
		if res.IsError {
			t.Fatalf("same-domain batch failed: %+v", res.StructuredContent)
		}
		if res.StructuredContent["succeeded"] != 2 {
			t.Errorf("batch succeeded = %v, want 2", res.StructuredContent["succeeded"])
		}
		sess, _ := env.st.GetSession(sid)
		if sess.State != session.StateActive {
			t.Errorf("state = %q, want active", sess.State)
		}
	})
}

func TestDomainInitialChromeNewTabAndFirstNavigation(t *testing.T) {
	t.Run("preset_allowlist_new_session_first_navigate_allowed_then_302_blocks", func(t *testing.T) {
		env := newTestEnv(t)
		// Preset the allowlist before creating the new session (the real
		// regression scenario: a fresh Space starts on chrome://newtab/).
		setDomainPerm(env, []string{"allowed.test"}, policy.Advanced{})
		sid := env.createSession()
		tabsURL := "chrome://newtab/"
		navigateCalls := 0
		env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
			switch op {
			case "tabs_list":
				return ego.OpResult{Data: json.RawMessage(`{"tabs":[{"url":"` + tabsURL + `"}]}`)}, nil, true
			case "navigate":
				navigateCalls++
				u, _ := args["url"].(string)
				if strings.HasSuffix(u, "/redirect") {
					tabsURL = "http://localhost:47391/secret?q=" + redirectPageSentinel
					return ego.OpResult{Data: json.RawMessage(`{"url":"http://localhost:47391/secret"}`)}, nil, true
				}
				tabsURL = u
				return ego.OpResult{Data: json.RawMessage(`{"url":"` + u + `"}`)}, nil, true
			case "snapshot":
				return ego.OpResult{Data: json.RawMessage(`"- heading \"` + redirectPageSentinel + `\""`)}, nil, true
			}
			return ego.OpResult{}, nil, false
		})
		// First allowed navigation from the chrome://newtab/ placeholder must
		// NOT be blocked.
		res := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://allowed.test/start"})
		if res.IsError {
			t.Fatalf("first allowed navigate with chrome://newtab/ placeholder failed: %+v", res.StructuredContent)
		}
		sess, _ := env.st.GetSession(sid)
		if sess.State != session.StateActive {
			t.Fatalf("state after first allowed navigate = %q, want active", sess.State)
		}
		if navigateCalls != 1 || env.ego.count("navigate") != 1 {
			t.Errorf("navigate runtime calls = %d/%d, want 1", navigateCalls, env.ego.count("navigate"))
		}
		if sess.CurrentURL != "https://allowed.test/start" {
			t.Errorf("CurrentURL = %q", sess.CurrentURL)
		}

		// Now the actual 302 to a disallowed host must fail on this call.
		res2 := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://allowed.test/redirect"})
		if !res2.IsError || errCode(res2) != "domain_not_allowed" || res2.Decision != "deny" {
			t.Fatalf("302 navigate = %+v, want domain_not_allowed/deny", res2.StructuredContent)
		}
		if strings.Contains(resultText(res2), redirectPageSentinel) {
			t.Errorf("302 error leaked content")
		}
		sess, _ = env.st.GetSession(sid)
		if sess.State != session.StateDomainBlocked {
			t.Errorf("state after 302 = %q, want domain_blocked", sess.State)
		}
		if sess.CurrentURL != "https://allowed.test/start" {
			t.Errorf("CurrentURL updated to disallowed redirect: %q", sess.CurrentURL)
		}
		before := env.ego.count("snapshot")
		if r := env.callTool("snapshot", map[string]any{"browser_session_id": sid}); !r.IsError || errCode(r) != "domain_not_allowed" || strings.Contains(resultText(r), redirectPageSentinel) {
			t.Errorf("snapshot after 302 block = %+v", r.StructuredContent)
		}
		if env.ego.count("snapshot") != before {
			t.Errorf("blocked snapshot reached runtime")
		}
		finishBefore := env.ego.count("finish")
		if r := env.callTool("session_close", map[string]any{"browser_session_id": sid}); r.IsError {
			t.Errorf("session_close failed: %+v", r.StructuredContent)
		}
		if env.ego.count("finish")-finishBefore != 1 {
			t.Errorf("finish not called exactly once")
		}
	})

	t.Run("explicit_internal_navigation_still_rejected", func(t *testing.T) {
		env := newTestEnv(t)
		setDomainPerm(env, []string{"allowed.test"}, policy.Advanced{})
		sid := env.createSession()
		env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
			switch op {
			case "tabs_list":
				return ego.OpResult{Data: json.RawMessage(`{"tabs":[{"url":"chrome://newtab/"}]}`)}, nil, true
			case "navigate":
				return ego.OpResult{}, nil, true
			}
			return ego.OpResult{}, nil, false
		})
		for _, target := range []string{"chrome://newtab/", "chrome://settings/", "chrome://newtab", "about:blank", "file:///etc/passwd", "data:text/html,hi"} {
			before := env.ego.count("navigate")
			r := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": target})
			if !r.IsError || errCode(r) != "domain_not_allowed" {
				t.Errorf("explicit navigate %q = %+v, want domain_not_allowed", target, r.StructuredContent)
			}
			if env.ego.count("navigate") != before {
				t.Errorf("explicit navigate %q reached runtime", target)
			}
		}
		sess, _ := env.st.GetSession(sid)
		if sess.State != session.StateActive {
			t.Errorf("state after rejected internal targets = %q, want active", sess.State)
		}
		// Allowed navigation still works after the rejected internal attempts.
		if r := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://allowed.test/ok"}); r.IsError {
			t.Errorf("allowed navigate after rejected internal targets failed: %+v", r.StructuredContent)
		}
	})

	t.Run("placeholder_does_not_skip_other_tabs_and_exact_match_only", func(t *testing.T) {
		for _, tabs := range []string{
			`{"tabs":[{"url":"chrome://newtab/"},{"url":"http://localhost:47391/evil"}]}`,
			`{"tabs":[{"url":"chrome://settings/"}]}`,
			`{"tabs":[{"url":"chrome://newtab"}]}`,
			`{"tabs":[{"url":"chrome://newtab/?x=1"}]}`,
		} {
			env := newTestEnv(t)
			setDomainPerm(env, []string{"allowed.test"}, policy.Advanced{})
			sid := env.createSession()
			env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
				if op == "tabs_list" {
					return ego.OpResult{Data: json.RawMessage(tabs)}, nil, true
				}
				return ego.OpResult{}, nil, false
			})
			r := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://allowed.test/start"})
			if !r.IsError || errCode(r) != "domain_not_allowed" {
				t.Errorf("tabs %s: navigate result = %+v, want domain_not_allowed", tabs, r.StructuredContent)
			}
			if env.ego.count("navigate") != 0 {
				t.Errorf("tabs %s: navigate reached runtime", tabs)
			}
			sess, _ := env.st.GetSession(sid)
			if sess.State != session.StateDomainBlocked {
				t.Errorf("tabs %s: state = %q, want domain_blocked", tabs, sess.State)
			}
		}
	})
}

func TestDomainWaitForTimeoutPaths(t *testing.T) {
	t.Run("same_domain_timeout_preserves_upstream_error", func(t *testing.T) {
		env := newTestEnv(t)
		sid := env.createSession()
		setDomainPerm(env, []string{"allowed.test"}, policy.Advanced{})
		const timeoutMsg = "timeout waiting for selector \"#missing\""
		env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
			switch op {
			case "tabs_list":
				return ego.OpResult{Data: json.RawMessage(`{"tabs":[{"url":"https://allowed.test/page"}]}`)}, nil, true
			case "wait_for":
				return ego.OpResult{}, &ego.OpError{Code: "upstream_error", Message: timeoutMsg}, true
			}
			return ego.OpResult{}, nil, false
		})
		r := env.callTool("wait_for", map[string]any{"browser_session_id": sid, "selector": "#missing", "timeout_ms": 100})
		if !r.IsError || errCode(r) != "upstream_error" {
			t.Fatalf("same-domain wait timeout = %+v, want upstream_error", r.StructuredContent)
		}
		if r.StructuredContent["message"] != timeoutMsg {
			t.Errorf("timeout message = %v, want %q", r.StructuredContent["message"], timeoutMsg)
		}
		sess, _ := env.st.GetSession(sid)
		if sess.State != session.StateActive {
			t.Errorf("state = %q, want active", sess.State)
		}
	})

	t.Run("off_domain_redirect_on_timeout_blocks_and_hides_error_page_text", func(t *testing.T) {
		env := newTestEnv(t)
		sid := env.createSession()
		setDomainPerm(env, []string{"allowed.test"}, policy.Advanced{})
		redirected := false
		snapshotCalls := 0
		env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
			switch op {
			case "tabs_list":
				if redirected {
					return disallowedTabs(), nil, true
				}
				return allowedTabs(), nil, true
			case "wait_for":
				redirected = true
				return ego.OpResult{}, &ego.OpError{Code: "upstream_error", Message: "timeout on page with " + redirectPageSentinel}, true
			case "snapshot":
				snapshotCalls++
				return ego.OpResult{Data: json.RawMessage(`"- heading \"` + redirectPageSentinel + `\""`)}, nil, true
			}
			return ego.OpResult{}, nil, false
		})
		if r := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://allowed.test/wait"}); r.IsError {
			t.Fatalf("navigate allowed failed: %+v", r.StructuredContent)
		}
		r := env.callTool("wait_for", map[string]any{"browser_session_id": sid, "selector": "#never", "timeout_ms": 100})
		if !r.IsError || errCode(r) != "domain_not_allowed" || r.Decision != "deny" {
			t.Fatalf("off-domain wait timeout = %+v, want domain_not_allowed/deny", r.StructuredContent)
		}
		if strings.Contains(resultText(r), redirectPageSentinel) {
			t.Errorf("off-domain wait error leaked original page text: %s", resultText(r))
		}
		sess, _ := env.st.GetSession(sid)
		if sess.State != session.StateDomainBlocked {
			t.Errorf("state = %q, want domain_blocked", sess.State)
		}
		if snapshotCalls != 0 {
			t.Errorf("blocked snapshot reached runtime %d times", snapshotCalls)
		}
		if r2 := env.callTool("snapshot", map[string]any{"browser_session_id": sid}); !r2.IsError || errCode(r2) != "domain_not_allowed" || strings.Contains(resultText(r2), redirectPageSentinel) {
			t.Errorf("snapshot after blocked wait = %+v", r2.StructuredContent)
		}
	})
}
