package tools

import (
	"context"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"os"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
)

func enableAllAdvanced(env *testEnv) {
	perm := env.perm
	perm.Advanced = policy.Advanced{PageScript: true, CDP: true, FileUpload: true, FileDownload: true}
	env.setPerm(env.keyID, perm)
	env.perm = perm
}

func TestAdvancedEvaluation(t *testing.T) {
	env := newTestEnv(t)
	sid := env.createSession()
	// Only CDP enabled: page_evaluate stays locked.
	perm := env.perm
	perm.Advanced.CDP = true
	env.setPerm(env.keyID, perm)
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "1"}); !res.IsError || errCode(res) != "advanced_disabled" {
		t.Errorf("page_evaluate with only cdp enabled = %+v", res.StructuredContent)
	}
	// Enable page_script.
	perm.Advanced.PageScript = true
	env.setPerm(env.keyID, perm)
	env.perm = perm

	var gotArgs map[string]any
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op != "page_evaluate" {
			return ego.OpResult{}, nil, false
		}
		gotArgs = args
		return ego.OpResult{Data: json.RawMessage(`{"value":7}`)}, nil, true
	})
	res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "1+6", "await_promise": true})
	if res.IsError {
		t.Fatalf("page_evaluate: %+v", res.StructuredContent)
	}
	if gotArgs["expression"] != "1+6" || gotArgs["await_promise"] != true {
		t.Errorf("runtime args = %+v", gotArgs)
	}
	if m, _ := res.StructuredContent["result"].(map[string]any); m["value"] != float64(7) {
		t.Errorf("result = %+v", res.StructuredContent)
	}
	// Injection payload is passed as pure data (exact string arrives in args).
	payload := `"); process.exit(1);//`
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": payload}); res.IsError {
		t.Errorf("payload eval failed: %+v", res.StructuredContent)
	}
	if gotArgs["expression"] != payload {
		t.Errorf("payload not passed verbatim: %q", gotArgs["expression"])
	}
	// await_promise=false variant.
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "1", "await_promise": false}); res.IsError || gotArgs["await_promise"] != false {
		t.Errorf("await_promise=false: res=%+v args=%+v", res.StructuredContent, gotArgs)
	}
	// Structured page error passes through with its code.
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op == "page_evaluate" {
			return ego.OpResult{}, &ego.OpError{Code: "page_error", Message: "ReferenceError: x is not defined"}, true
		}
		return ego.OpResult{}, nil, false
	})
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "x"}); !res.IsError || errCode(res) != "page_error" {
		t.Errorf("page error = %+v", res.StructuredContent)
	}
	// >256 KiB result rejected.
	big := json.RawMessage(`"` + strings.Repeat("a", 262145) + `"`)
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op == "page_evaluate" {
			return ego.OpResult{Data: big}, nil, true
		}
		return ego.OpResult{}, nil, false
	})
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "big"}); !res.IsError || errCode(res) != "result_too_large" {
		t.Errorf("oversized eval = %+v", res.StructuredContent)
	}
	env.ego.setHandler(nil)

	// State gates: waiting_user and fresh-read-required.
	if res := env.callTool("handoff", map[string]any{"browser_session_id": sid}); res.IsError {
		t.Fatalf("handoff: %+v", res.StructuredContent)
	}
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "1"}); !res.IsError || errCode(res) != "session_handed_off" {
		t.Errorf("page_evaluate in waiting_user = %+v", res.StructuredContent)
	}
	rr := env.callTool("resume_request", map[string]any{"browser_session_id": sid})
	aid, _ := rr.StructuredContent["approval_id"].(string)
	if _, _, terr := env.mgr.DecideApproval(context.Background(), aid, true); terr != nil {
		t.Fatalf("approve: %v", terr)
	}
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "1"}); !res.IsError || errCode(res) != "snapshot_required" {
		t.Errorf("page_evaluate before fresh snapshot = %+v", res.StructuredContent)
	}
}

func TestAdvancedCDP(t *testing.T) {
	env := newTestEnv(t)
	enableAllAdvanced(env)
	sid := env.createSession()

	var lastSteps []any
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op != "cdp" {
			return ego.OpResult{}, nil, false
		}
		rawSteps, _ := json.Marshal(args["steps"])
		_ = json.Unmarshal(rawSteps, &lastSteps)
		return ego.OpResult{Data: json.RawMessage(`{"steps":[{"ok":true}]}`)}, nil, true
	})
	cases := []struct {
		method    string
		params    map[string]any
		wantSteps []map[string]any
	}{
		{"Browser.getVersion", map[string]any{}, []map[string]any{{"method": "Browser.getVersion"}}},
		{"Page.getLayoutMetrics", map[string]any{}, []map[string]any{{"method": "Page.getLayoutMetrics"}}},
		{"Page.getNavigationHistory", map[string]any{}, []map[string]any{{"method": "Page.getNavigationHistory"}}},
		{"DOM.getDocument", map[string]any{"depth": 4}, []map[string]any{{"enable": "DOM"}, {"method": "DOM.getDocument", "depth": float64(4)}}},
		{"DOM.describeNode", map[string]any{"selector": "#first", "depth": 4}, []map[string]any{{"enable": "DOM"}, {"method": "DOM.describeNode", "selector": "#first", "depth": float64(4)}}},
		{"DOM.getBoxModel", map[string]any{"selector": ".box"}, []map[string]any{{"enable": "DOM"}, {"method": "DOM.getBoxModel", "selector": ".box"}}},
		{"CSS.getComputedStyleForNode", map[string]any{"selector": "#first"}, []map[string]any{{"enable": "DOM"}, {"enable": "CSS"}, {"method": "CSS.getComputedStyleForNode", "selector": "#first"}}},
		{"Performance.getMetrics", map[string]any{}, []map[string]any{{"enable": "Performance"}, {"method": "Performance.getMetrics"}}},
		{"Runtime.getHeapUsage", map[string]any{}, []map[string]any{{"method": "Runtime.getHeapUsage"}}},
		{policy.CDPMethodSetDeviceMetrics, map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true},
			[]map[string]any{{"method": policy.CDPMethodSetDeviceMetrics, "params": map[string]any{"width": float64(390), "height": float64(844), "deviceScaleFactor": float64(3), "mobile": true}}}},
		{policy.CDPMethodSetDeviceMetrics, map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true, "screenWidth": 390, "screenHeight": 844, "screenOrientation": map[string]any{"type": "portraitPrimary", "angle": 0}},
			[]map[string]any{{"method": policy.CDPMethodSetDeviceMetrics, "params": map[string]any{"width": float64(390), "height": float64(844), "deviceScaleFactor": float64(3), "mobile": true, "screenWidth": float64(390), "screenHeight": float64(844), "screenOrientation": map[string]any{"type": "portraitPrimary", "angle": float64(0)}}}}},
		{policy.CDPMethodClearDeviceMetrics, map[string]any{},
			[]map[string]any{{"method": policy.CDPMethodClearDeviceMetrics, "params": map[string]any{}}}},
		{policy.CDPMethodSetUserAgent, map[string]any{"userAgent": "MobileUA"},
			[]map[string]any{{"method": policy.CDPMethodSetUserAgent, "params": map[string]any{"userAgent": "MobileUA"}}}},
		{policy.CDPMethodSetUserAgent, map[string]any{"userAgent": ""},
			[]map[string]any{{"method": policy.CDPMethodSetUserAgent, "params": map[string]any{"userAgent": ""}}}},
		{policy.CDPMethodSetUserAgent, map[string]any{"userAgent": "MobileUA", "acceptLanguage": "zh-CN,zh", "platform": "iPhone", "userAgentMetadata": map[string]any{"brands": []any{map[string]any{"brand": "Chromium", "version": "158"}}, "platform": "iOS", "platformVersion": "18.0", "architecture": "arm", "model": "iPhone", "mobile": true, "formFactors": []any{"Mobile"}}},
			[]map[string]any{{"method": policy.CDPMethodSetUserAgent, "params": map[string]any{"userAgent": "MobileUA", "acceptLanguage": "zh-CN,zh", "platform": "iPhone", "userAgentMetadata": map[string]any{"brands": []any{map[string]any{"brand": "Chromium", "version": "158"}}, "platform": "iOS", "platformVersion": "18.0", "architecture": "arm", "model": "iPhone", "mobile": true, "formFactors": []any{"Mobile"}}}}}},
		{policy.CDPMethodSetTouch, map[string]any{"enabled": true, "maxTouchPoints": 5},
			[]map[string]any{{"method": policy.CDPMethodSetTouch, "params": map[string]any{"enabled": true, "maxTouchPoints": float64(5)}}}},
		{policy.CDPMethodSetTouch, map[string]any{"enabled": false},
			[]map[string]any{{"method": policy.CDPMethodSetTouch, "params": map[string]any{"enabled": false}}}},
	}
	for _, tc := range cases {
		res := env.callTool("cdp_command", map[string]any{"browser_session_id": sid, "method": tc.method, "params": tc.params})
		if res.IsError {
			t.Errorf("%s failed: %+v", tc.method, res.StructuredContent)
			continue
		}
		gotJSON, _ := json.Marshal(lastSteps)
		wantJSON, _ := json.Marshal(tc.wantSteps)
		if string(gotJSON) != string(wantJSON) {
			t.Errorf("%s steps = %s, want %s", tc.method, gotJSON, wantJSON)
		}
	}

	// Negative methods / params never reach the runtime.
	before := env.ego.count("cdp")
	for _, bad := range []map[string]any{
		{"browser_session_id": sid, "method": "Network.getCookies", "params": map[string]any{}},
		{"browser_session_id": sid, "method": "Network.setExtraHTTPHeaders", "params": map[string]any{"headers": map[string]any{"X-Test": "1"}}},
		{"browser_session_id": sid, "method": "Runtime.evaluate", "params": map[string]any{"expression": "1"}},
		{"browser_session_id": sid, "method": "Emulation.setUserAgentOverride", "params": map[string]any{"userAgent": "x"}},
		{"browser_session_id": sid, "method": "Emulation.setEmitTouchEventsForMouse", "params": map[string]any{"enabled": true, "configuration": "mobile"}},
		{"browser_session_id": sid, "method": "Input.dispatchTouchEvent", "params": map[string]any{"type": "touchStart"}},
		{"browser_session_id": sid, "method": "DOM.describeNode", "params": map[string]any{"nodeId": 1}},
		{"browser_session_id": sid, "method": "dom.describeNode", "params": map[string]any{"selector": "#a"}},
		{"browser_session_id": sid, "method": "DOM.describeNode", "params": map[string]any{"selector": "#a", "extra": 1}},
		{"browser_session_id": sid, "method": policy.CDPMethodSetDeviceMetrics, "params": map[string]any{"width": 0, "height": 844, "deviceScaleFactor": 3, "mobile": true}},
		{"browser_session_id": sid, "method": policy.CDPMethodSetDeviceMetrics, "params": map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true, "screenWidth": 390}},
		{"browser_session_id": sid, "method": policy.CDPMethodSetDeviceMetrics, "params": map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true, "screenOrientation": map[string]any{"type": "landscapePrimary", "angle": 90}}},
		{"browser_session_id": sid, "method": policy.CDPMethodClearDeviceMetrics, "params": map[string]any{"width": 390}},
		{"browser_session_id": sid, "method": policy.CDPMethodSetUserAgent, "params": map[string]any{"userAgent": "MobileUA", "acceptLanguage": "zh-CN,zh;q=0.9"}},
		{"browser_session_id": sid, "method": policy.CDPMethodSetUserAgent, "params": map[string]any{"userAgent": "MobileUA", "userAgentMetadata": map[string]any{"brands": []any{map[string]any{"brand": "Chromium", "version": "158"}}, "platform": "iOS", "platformVersion": "18", "architecture": "arm", "model": "iPhone", "mobile": true, "formFactors": []any{"Watch"}}}},
		{"browser_session_id": sid, "method": policy.CDPMethodSetTouch, "params": map[string]any{"enabled": true}},
		{"browser_session_id": sid, "method": policy.CDPMethodSetTouch, "params": map[string]any{"enabled": true, "maxTouchPoints": 11}},
	} {
		res := env.callTool("cdp_command", bad)
		if !res.IsError {
			t.Errorf("bad cdp call accepted: %+v", bad)
		}
	}
	if env.ego.count("cdp") != before {
		t.Errorf("rejected CDP calls must not reach runtime")
	}

	// >256 KiB result rejected.
	huge := json.RawMessage(`"` + strings.Repeat("b", 262145) + `"`)
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op == "cdp" {
			return ego.OpResult{Data: huge}, nil, true
		}
		return ego.OpResult{}, nil, false
	})
	if res := env.callTool("cdp_command", map[string]any{"browser_session_id": sid, "method": "Browser.getVersion"}); !res.IsError || errCode(res) != "cdp_result_too_large" {
		t.Errorf("oversized CDP result = %+v", res.StructuredContent)
	}
}

func cdpCalls(env *testEnv) []stubCall {
	env.ego.mu.Lock()
	defer env.ego.mu.Unlock()
	var out []stubCall
	for _, c := range env.ego.calls {
		if c.Op == "cdp" {
			out = append(out, c)
		}
	}
	return out
}

func emulationHandler(cdpErr *ego.OpError) func(string, map[string]any) (ego.OpResult, *ego.OpError, bool) {
	return func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		switch op {
		case "cdp":
			if cdpErr != nil {
				return ego.OpResult{}, cdpErr, true
			}
			target, _ := args["selected_tab"].(string)
			if target == "" {
				target = "T1"
			}
			if skip, _ := args["handoff_clear"].(bool); skip {
				profiles, _ := args["emulation_profiles"].(map[string]policy.EmulationProfile)
				if _, ok := profiles[target]; !ok {
					data, _ := json.Marshal(map[string]any{"steps": []any{}, "target_id": target, "skipped": true})
					return ego.OpResult{Data: data}, nil, true
				}
			}
			data, _ := json.Marshal(map[string]any{
				"steps":     []any{map[string]any{"ok": true}},
				"target_id": target,
			})
			return ego.OpResult{Data: data}, nil, true
		case "tab_select":
			id, _ := args["tab_id"].(string)
			return ego.OpResult{Data: json.RawMessage(`{"tab_id":"` + id + `","target_id":"` + id + `","selected":true}`)}, nil, true
		case "tab_close":
			id, _ := args["tab_id"].(string)
			return ego.OpResult{Data: json.RawMessage(`{"tab_id":"` + id + `","target_id":"` + id + `","closed":true}`)}, nil, true
		}
		return ego.OpResult{}, nil, false
	}
}

func selectTab(t *testing.T, env *testEnv, sid, tab string) {
	t.Helper()
	res := env.callTool("tab_select", map[string]any{"browser_session_id": sid, "tab_id": tab})
	if res.IsError {
		t.Fatalf("tab_select %s: %+v", tab, res.StructuredContent)
	}
}

func setViewportEmulation(t *testing.T, env *testEnv, sid string) {
	t.Helper()
	res := env.callTool("cdp_command", map[string]any{
		"browser_session_id": sid,
		"method":             policy.CDPMethodSetDeviceMetrics,
		"params":             map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true},
	})
	if res.IsError {
		t.Fatalf("set device metrics: %+v", res.StructuredContent)
	}
}

func emulationMap(v any) map[string]policy.EmulationProfile {
	if m, ok := v.(map[string]policy.EmulationProfile); ok {
		return m
	}
	if m, ok := v.(map[string]any); ok {
		out := map[string]policy.EmulationProfile{}
		for k, raw := range m {
			if em, ok := raw.(policy.EmulationProfile); ok {
				out[k] = em
			}
		}
		return out
	}
	return nil
}

func profileMetrics(t *testing.T, p policy.EmulationProfile) policy.DeviceMetrics {
	t.Helper()
	if p.Metrics == nil {
		t.Fatalf("profile has no metrics: %+v", p)
	}
	return *p.Metrics
}

func TestEmulationIsReappliedToSubsequentPageOps(t *testing.T) {
	env := newTestEnv(t)
	enableAllAdvanced(env)
	env.ego.setHandler(emulationHandler(nil))
	sid := env.createSession()
	setViewportEmulation(t, env, sid)

	// Page ops after set carry the stored emulation keyed by the actual target
	// so the adapter can re-apply it inside each runtime round (ego-browser
	// resets CDP overrides when the round's CDP session detaches).
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "1"}); res.IsError {
		t.Fatalf("page_evaluate after set: %+v", res.StructuredContent)
	}
	call, ok := env.ego.last("page_evaluate")
	if !ok {
		t.Fatal("page_evaluate not called")
	}
	ems := emulationMap(call.Args["emulations"])
	em, ok := ems["T1"]
	if !ok {
		t.Errorf("page_evaluate emulations args = %#v, want T1 profile", call.Args["emulations"])
	} else if metrics := profileMetrics(t, em); metrics.Width != 390 || metrics.Height != 844 || metrics.DeviceScaleFactor != 3 || !metrics.Mobile {
		t.Errorf("page_evaluate emulations args = %#v, want T1 390x844@3 mobile", call.Args["emulations"])
	}

	// Read-only CDP queries also run under the active emulation.
	if res := env.callTool("cdp_command", map[string]any{"browser_session_id": sid, "method": "Page.getLayoutMetrics", "params": map[string]any{}}); res.IsError {
		t.Fatalf("Page.getLayoutMetrics after set: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("cdp")
	if _, ok := emulationMap(call.Args["emulations"])["T1"]; !ok {
		t.Errorf("read-only cdp did not carry emulation: %+v", call.Args)
	}

	// The clear command itself must not re-apply emulation before clearing.
	if res := env.callTool("cdp_command", map[string]any{"browser_session_id": sid, "method": policy.CDPMethodClearDeviceMetrics, "params": map[string]any{}}); res.IsError {
		t.Fatalf("clear device metrics: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("cdp")
	if _, ok := call.Args["emulations"]; ok {
		t.Errorf("clear cdp carried emulations: %+v", call.Args)
	}

	// Once cleared, later page ops no longer carry emulation.
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "2"}); res.IsError {
		t.Fatalf("page_evaluate after clear: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("page_evaluate")
	if len(emulationMap(call.Args["emulations"])) != 0 {
		t.Errorf("page_evaluate carried emulation after clear: %+v", call.Args)
	}

	// Emulation is scoped to the actual target on which it was set.
	selectTab(t, env, sid, "tab-a")
	setViewportEmulation(t, env, sid)
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "3"}); res.IsError {
		t.Fatalf("page_evaluate on tab-a: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("page_evaluate")
	if ems := emulationMap(call.Args["emulations"]); profileMetrics(t, ems["tab-a"]).Width != 390 || call.Args["selected_tab"] != "tab-a" {
		t.Errorf("tab-a page_evaluate args = %+v", call.Args)
	}
	selectTab(t, env, sid, "tab-b")
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "4"}); res.IsError {
		t.Fatalf("page_evaluate on tab-b: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("page_evaluate")
	ems = emulationMap(call.Args["emulations"])
	if _, hasA := ems["tab-a"]; !hasA {
		t.Errorf("stored tab-a emulation disappeared: %+v", call.Args)
	}
	if _, hasB := ems["tab-b"]; hasB {
		t.Errorf("tab-b inherited tab-a emulation: %+v", call.Args)
	}
	selectTab(t, env, sid, "tab-a")
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "5"}); res.IsError {
		t.Fatalf("page_evaluate back on tab-a: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("page_evaluate")
	if _, ok := emulationMap(call.Args["emulations"])["tab-a"]; !ok {
		t.Errorf("tab-a emulation was not restored after switching back: %+v", call.Args)
	}
}

func TestEmulationFollowsActualTargetAcrossDefaultAndExplicitSelect(t *testing.T) {
	t.Run("default_set_then_explicit_select_same_target_clear_and_handoff", func(t *testing.T) {
		env := newTestEnv(t)
		enableAllAdvanced(env)
		env.ego.setHandler(emulationHandler(nil))
		sid := env.createSession()
		if sess, err := env.st.GetSession(sid); err != nil || sess.SelectedTab != "" {
			t.Fatalf("new session selected tab = %q err=%v, want default", sess.SelectedTab, err)
		}
		setViewportEmulation(t, env, sid)
		// Replay before explicit selection: the default tab resolved to actual target T1.
		if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "1"}); res.IsError {
			t.Fatalf("page_evaluate default: %+v", res.StructuredContent)
		}
		call, _ := env.ego.last("page_evaluate")
		if _, ok := emulationMap(call.Args["emulations"])["T1"]; !ok {
			t.Fatalf("default tab emulation not keyed by actual target T1: %+v", call.Args["emulations"])
		}
		// Explicitly select the same physical tab: identity must not change.
		selectTab(t, env, sid, "T1")
		if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "2"}); res.IsError {
			t.Fatalf("page_evaluate after explicit select: %+v", res.StructuredContent)
		}
		call, _ = env.ego.last("page_evaluate")
		if _, ok := emulationMap(call.Args["emulations"])["T1"]; !ok || call.Args["selected_tab"] != "T1" {
			t.Fatalf("emulation lost after explicit select of same target: %+v", call.Args)
		}

		// Handoff on the same target must still clear it.
		before := len(cdpCalls(env))
		if res := env.callTool("handoff", map[string]any{"browser_session_id": sid, "reason": "user"}); res.IsError {
			t.Fatalf("handoff: %+v", res.StructuredContent)
		}
		if len(cdpCalls(env)) != before+1 {
			t.Fatalf("handoff cdp calls = %d, want %d", len(cdpCalls(env)), before+1)
		}
		last := cdpCalls(env)[len(cdpCalls(env))-1]
		profiles, _ := last.Args["emulation_profiles"].(map[string]policy.EmulationProfile)
		_, hasT1 := profiles["T1"]
		if skip, _ := last.Args["handoff_clear"].(bool); !skip || !hasT1 {
			t.Errorf("handoff clear did not target actual id T1: %+v", last.Args)
		}
	})

	t.Run("clear_after_default_set_and_explicit_select", func(t *testing.T) {
		env := newTestEnv(t)
		enableAllAdvanced(env)
		env.ego.setHandler(emulationHandler(nil))
		sid := env.createSession()
		setViewportEmulation(t, env, sid)
		selectTab(t, env, sid, "T1")
		if res := env.callTool("cdp_command", map[string]any{
			"browser_session_id": sid,
			"method":             policy.CDPMethodClearDeviceMetrics,
			"params":             map[string]any{},
		}); res.IsError {
			t.Fatalf("clear device metrics: %+v", res.StructuredContent)
		}
		if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "3"}); res.IsError {
			t.Fatalf("page_evaluate after clear: %+v", res.StructuredContent)
		}
		call, _ := env.ego.last("page_evaluate")
		if len(emulationMap(call.Args["emulations"])) != 0 {
			t.Errorf("emulation remained after explicit clear on same target: %+v", call.Args)
		}
	})

	t.Run("switch_to_other_tab_and_back", func(t *testing.T) {
		env := newTestEnv(t)
		enableAllAdvanced(env)
		env.ego.setHandler(emulationHandler(nil))
		sid := env.createSession()
		setViewportEmulation(t, env, sid)
		// Switch away: target T2 must not inherit T1's emulation.
		selectTab(t, env, sid, "T2")
		if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "4"}); res.IsError {
			t.Fatalf("page_evaluate on T2: %+v", res.StructuredContent)
		}
		call, _ := env.ego.last("page_evaluate")
		ems := emulationMap(call.Args["emulations"])
		if _, ok := ems["T1"]; !ok {
			t.Errorf("T1 emulation lost after switching to T2: %+v", ems)
		}
		if _, ok := ems["T2"]; ok {
			t.Errorf("T2 inherited T1 emulation: %+v", ems)
		}
		// Clearing while on T2 must not drop T1's stored emulation.
		if res := env.callTool("cdp_command", map[string]any{
			"browser_session_id": sid,
			"method":             policy.CDPMethodClearDeviceMetrics,
			"params":             map[string]any{},
		}); res.IsError {
			t.Fatalf("clear on T2: %+v", res.StructuredContent)
		}
		// Handoff while on T2 must not attempt to clear T1.
		before := len(cdpCalls(env))
		if res := env.callTool("handoff", map[string]any{"browser_session_id": sid, "reason": "user"}); res.IsError {
			t.Fatalf("handoff on T2: %+v", res.StructuredContent)
		}
		if len(cdpCalls(env)) != before {
			t.Errorf("handoff on non-emulated T2 sent clear cdp call")
		}

		// Separately, switch back to T1 restores its emulation and handoff clears it.
		env2 := newTestEnv(t)
		enableAllAdvanced(env2)
		env2.ego.setHandler(emulationHandler(nil))
		sid2 := env2.createSession()
		setViewportEmulation(t, env2, sid2)
		selectTab(t, env2, sid2, "T2")
		selectTab(t, env2, sid2, "T1")
		if res := env2.callTool("page_evaluate", map[string]any{"browser_session_id": sid2, "expression": "5"}); res.IsError {
			t.Fatalf("page_evaluate back on T1: %+v", res.StructuredContent)
		}
		call, _ = env2.ego.last("page_evaluate")
		if _, ok := emulationMap(call.Args["emulations"])["T1"]; !ok {
			t.Errorf("T1 emulation not restored after switching back: %+v", call.Args)
		}
		before2 := len(cdpCalls(env2))
		if res := env2.callTool("handoff", map[string]any{"browser_session_id": sid2, "reason": "user"}); res.IsError {
			t.Fatalf("handoff on T1: %+v", res.StructuredContent)
		}
		if len(cdpCalls(env2)) != before2+1 {
			t.Errorf("handoff on restored T1 did not clear emulation")
		}
	})
}

func TestHandoffSkipsEmulationClearWhenNotSetBySession(t *testing.T) {
	env := newTestEnv(t)
	enableAllAdvanced(env)
	sid := env.createSession()
	if res := env.callTool("handoff", map[string]any{"browser_session_id": sid}); res.IsError {
		t.Fatalf("handoff: %+v", res.StructuredContent)
	}
	if n := len(cdpCalls(env)); n != 0 {
		t.Errorf("handoff sent %d cdp calls without session emulation, want 0", n)
	}
}

func TestHandoffClearsEmulationSetOnCurrentTab(t *testing.T) {
	env := newTestEnv(t)
	enableAllAdvanced(env)
	env.ego.setHandler(emulationHandler(nil))
	sid := env.createSession()
	setViewportEmulation(t, env, sid)
	before := len(cdpCalls(env))

	if res := env.callTool("handoff", map[string]any{"browser_session_id": sid}); res.IsError {
		t.Fatalf("handoff: %+v", res.StructuredContent)
	}
	calls := cdpCalls(env)
	if len(calls) != before+1 {
		t.Fatalf("handoff cdp calls = %d, want %d", len(calls), before+1)
	}
	env.ego.mu.Lock()
	tail := env.ego.calls[len(env.ego.calls)-2:]
	env.ego.mu.Unlock()
	if len(tail) != 2 || tail[0].Op != "cdp" || tail[1].Op != "handoff" {
		t.Errorf("handoff sequence = %+v, want cdp clear before handoff", tail)
	}
	profiles, _ := calls[len(calls)-1].Args["emulation_profiles"].(map[string]policy.EmulationProfile)
	if p, ok := profiles["T1"]; !ok || p.Metrics == nil {
		t.Errorf("handoff clear profiles = %#v, want T1 metrics profile", calls[len(calls)-1].Args["emulation_profiles"])
	}
	if _, hasSteps := calls[len(calls)-1].Args["steps"]; hasSteps {
		t.Errorf("handoff clear should use emulation_profiles, got steps: %+v", calls[len(calls)-1].Args)
	}
	sess, err := env.st.GetSession(sid)
	if err != nil {
		t.Fatal(err)
	}
	if sess.State != "waiting_user" {
		t.Errorf("session state = %q, want waiting_user", sess.State)
	}
	// Repeated handoff in waiting_user is idempotent and must not call cdp again.
	if res := env.callTool("handoff", map[string]any{"browser_session_id": sid}); res.IsError {
		t.Fatalf("idempotent handoff: %+v", res.StructuredContent)
	}
	if len(cdpCalls(env)) != len(calls) {
		t.Errorf("idempotent handoff sent extra cdp calls")
	}
}

func TestHandoffOnlyClearsCurrentTabEmulation(t *testing.T) {
	env := newTestEnv(t)
	enableAllAdvanced(env)
	env.ego.setHandler(emulationHandler(nil))
	sid := env.createSession()
	selectTab(t, env, sid, "tab-a")
	setViewportEmulation(t, env, sid)
	selectTab(t, env, sid, "tab-b")
	before := len(cdpCalls(env))
	if res := env.callTool("handoff", map[string]any{"browser_session_id": sid}); res.IsError {
		t.Fatalf("handoff: %+v", res.StructuredContent)
	}
	if len(cdpCalls(env)) != before {
		t.Errorf("handoff cleared emulation while current tab was not the emulated tab")
	}

	// Switching back to the emulated tab makes it current again: handoff clears it.
	env2 := newTestEnv(t)
	enableAllAdvanced(env2)
	env2.ego.setHandler(emulationHandler(nil))
	sid2 := env2.createSession()
	selectTab(t, env2, sid2, "tab-a")
	setViewportEmulation(t, env2, sid2)
	selectTab(t, env2, sid2, "tab-b")
	selectTab(t, env2, sid2, "tab-a")
	before2 := len(cdpCalls(env2))
	if res := env2.callTool("handoff", map[string]any{"browser_session_id": sid2}); res.IsError {
		t.Fatalf("handoff after switching back: %+v", res.StructuredContent)
	}
	if len(cdpCalls(env2)) != before2+1 {
		t.Errorf("handoff after switching back to tab-a did not clear emulation")
	}
}

func TestHandoffSkipsClearAfterExplicitClearOrTabClose(t *testing.T) {
	env := newTestEnv(t)
	enableAllAdvanced(env)
	env.ego.setHandler(emulationHandler(nil))
	sid := env.createSession()
	setViewportEmulation(t, env, sid)
	if res := env.callTool("cdp_command", map[string]any{
		"browser_session_id": sid,
		"method":             policy.CDPMethodClearDeviceMetrics,
		"params":             map[string]any{},
	}); res.IsError {
		t.Fatalf("clear device metrics: %+v", res.StructuredContent)
	}
	before := len(cdpCalls(env))
	if res := env.callTool("handoff", map[string]any{"browser_session_id": sid}); res.IsError {
		t.Fatalf("handoff: %+v", res.StructuredContent)
	}
	if len(cdpCalls(env)) != before {
		t.Errorf("handoff sent clear after explicit clear")
	}

	env2 := newTestEnv(t)
	enableAllAdvanced(env2)
	env2.ego.setHandler(emulationHandler(nil))
	sid2 := env2.createSession()
	selectTab(t, env2, sid2, "tab-a")
	setViewportEmulation(t, env2, sid2)
	if res := env2.callTool("tab_close", map[string]any{"browser_session_id": sid2, "tab_id": "tab-a"}); res.IsError {
		t.Fatalf("tab_close: %+v", res.StructuredContent)
	}
	before2 := len(cdpCalls(env2))
	if res := env2.callTool("handoff", map[string]any{"browser_session_id": sid2}); res.IsError {
		t.Fatalf("handoff after tab close: %+v", res.StructuredContent)
	}
	if len(cdpCalls(env2)) != before2 {
		t.Errorf("handoff sent clear after emulated tab was closed")
	}
}

func TestHandoffContinuesWhenEmulationClearFails(t *testing.T) {
	env := newTestEnv(t)
	enableAllAdvanced(env)
	env.ego.setHandler(emulationHandler(nil))
	sid := env.createSession()
	setViewportEmulation(t, env, sid)
	before := len(cdpCalls(env))
	env.ego.setHandler(emulationHandler(&ego.OpError{Code: "upstream_error", Message: "clear failed"}))

	res := env.callTool("handoff", map[string]any{"browser_session_id": sid})
	if res.IsError {
		t.Fatalf("handoff must continue when clear fails: %+v", res.StructuredContent)
	}
	if len(cdpCalls(env)) != before+1 {
		t.Errorf("handoff should attempt clear exactly once, got %d cdp calls", len(cdpCalls(env))-before)
	}
	if env.ego.count("handoff") != 1 {
		t.Errorf("handoff op count = %d, want 1", env.ego.count("handoff"))
	}
	sess, err := env.st.GetSession(sid)
	if err != nil {
		t.Fatal(err)
	}
	if sess.State != "waiting_user" {
		t.Errorf("session state = %q, want waiting_user", sess.State)
	}
	if res.StructuredContent["state"] != "waiting_user" {
		t.Errorf("handoff result = %+v", res.StructuredContent)
	}

	// After handoff the old emulation must not be resurrected on resume.
	env.ego.setHandler(emulationHandler(nil))
	rr := env.callTool("resume_request", map[string]any{"browser_session_id": sid, "reason": "continue"})
	aid, _ := rr.StructuredContent["approval_id"].(string)
	if aid == "" {
		t.Fatalf("resume_request: %+v", rr.StructuredContent)
	}
	if _, _, terr := env.mgr.DecideApproval(context.Background(), aid, true); terr != nil {
		t.Fatalf("approve: %v", terr)
	}
	if res := env.callTool("snapshot", map[string]any{"browser_session_id": sid}); res.IsError {
		t.Fatalf("snapshot after resume: %+v", res.StructuredContent)
	}
	call, ok := env.ego.last("snapshot")
	if !ok {
		t.Fatal("snapshot op not called")
	}
	if len(emulationMap(call.Args["emulations"])) != 0 {
		t.Errorf("emulation reapplied after failed handoff clear: %+v", call.Args)
	}
}

func mobileCDPCall(t *testing.T, env *testEnv, sid, method string, params map[string]any) Result {
	t.Helper()
	return env.callTool("cdp_command", map[string]any{
		"browser_session_id": sid,
		"method":             method,
		"params":             params,
	})
}

func TestMobileEmulationReplayAndIndependentClear(t *testing.T) {
	env := newTestEnv(t)
	enableAllAdvanced(env)
	env.ego.setHandler(emulationHandler(nil))
	sid := env.createSession()

	// UA-only call is accepted and stored without synthesising Client Hints.
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetUserAgent, map[string]any{"userAgent": "MobileUA"}); res.IsError {
		t.Fatalf("UA-only set: %+v", res.StructuredContent)
	}
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetTouch, map[string]any{"enabled": true, "maxTouchPoints": 5}); res.IsError {
		t.Fatalf("set touch: %+v", res.StructuredContent)
	}
	call, _ := env.ego.last("cdp")
	if _, ok := call.Args["emulations"]; ok {
		t.Errorf("explicit set touch replayed previous emulation: %+v", call.Args)
	}
	fullMetadata := map[string]any{
		"brands":          []any{map[string]any{"brand": "Chromium", "version": "158"}},
		"fullVersionList": []any{map[string]any{"brand": "Chromium", "version": "158.0.0.0"}},
		"platform":        "iOS",
		"platformVersion": "18.0",
		"architecture":    "arm",
		"model":           "iPhone",
		"mobile":          true,
		"bitness":         "64",
		"wow64":           false,
		"formFactors":     []any{"Mobile"},
	}
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetUserAgent, map[string]any{
		"userAgent":         "MobileUA",
		"acceptLanguage":    "zh-CN,zh",
		"platform":          "iPhone",
		"userAgentMetadata": fullMetadata,
	}); res.IsError {
		t.Fatalf("full UA set: %+v", res.StructuredContent)
	}
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetDeviceMetrics, map[string]any{
		"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true,
		"screenWidth": 390, "screenHeight": 844,
		"screenOrientation": map[string]any{"type": "portraitPrimary", "angle": 0},
	}); res.IsError {
		t.Fatalf("set metrics: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("cdp")
	if _, ok := call.Args["emulations"]; ok {
		t.Errorf("explicit set metrics replayed previous emulation: %+v", call.Args)
	}

	// Every subsequent page op replays all stored components keyed by the
	// runtime-resolved target id.
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "1"}); res.IsError {
		t.Fatalf("page_evaluate: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("page_evaluate")
	profile, ok := emulationMap(call.Args["emulations"])["T1"]
	if !ok {
		t.Fatalf("page_evaluate missing T1 profile: %+v", call.Args["emulations"])
	}
	if profile.UserAgent == nil || profile.UserAgent.UserAgent != "MobileUA" || profile.UserAgent.AcceptLanguage != "zh-CN,zh" ||
		profile.UserAgent.Platform != "iPhone" || profile.UserAgent.UserAgentMetadata == nil ||
		profile.UserAgent.UserAgentMetadata.Model != "iPhone" || !profile.UserAgent.UserAgentMetadata.Mobile {
		t.Errorf("replayed user agent = %+v", profile.UserAgent)
	}
	if profile.Touch == nil || !profile.Touch.Enabled || profile.Touch.MaxTouchPoints != 5 {
		t.Errorf("replayed touch = %+v", profile.Touch)
	}
	metrics := profileMetrics(t, profile)
	if metrics.Width != 390 || metrics.Height != 844 || metrics.ScreenWidth != 390 || metrics.ScreenHeight != 844 ||
		metrics.ScreenOrientation == nil || metrics.ScreenOrientation.Type != "portraitPrimary" || metrics.ScreenOrientation.Angle != 0 {
		t.Errorf("replayed metrics = %+v", metrics)
	}

	// Read-only CDP queries run under the full mobile profile.
	if res := mobileCDPCall(t, env, sid, "Page.getLayoutMetrics", map[string]any{}); res.IsError {
		t.Fatalf("layout metrics query: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("cdp")
	if p, ok := emulationMap(call.Args["emulations"])["T1"]; !ok || p.UserAgent == nil || p.Touch == nil || p.Metrics == nil {
		t.Errorf("read-only cdp did not carry full profile: %+v", call.Args["emulations"])
	}

	// Clear metrics only: UA and touch remain, metrics stop replaying.
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodClearDeviceMetrics, map[string]any{}); res.IsError {
		t.Fatalf("clear metrics: %+v", res.StructuredContent)
	}
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "2"}); res.IsError {
		t.Fatalf("page_evaluate after metrics clear: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("page_evaluate")
	profile = emulationMap(call.Args["emulations"])["T1"]
	if profile.UserAgent == nil || profile.Touch == nil || profile.Metrics != nil {
		t.Errorf("after metrics clear profile = %+v", profile)
	}

	// Empty UA alone resets only UA; touch remains.
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetUserAgent, map[string]any{"userAgent": ""}); res.IsError {
		t.Fatalf("reset UA: %+v", res.StructuredContent)
	}
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "3"}); res.IsError {
		t.Fatalf("page_evaluate after UA reset: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("page_evaluate")
	profile = emulationMap(call.Args["emulations"])["T1"]
	if profile.UserAgent != nil || profile.Touch == nil || profile.Metrics != nil {
		t.Errorf("after UA reset profile = %+v", profile)
	}

	// Disabling touch clears the last component; no emulation is injected.
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetTouch, map[string]any{"enabled": false}); res.IsError {
		t.Fatalf("disable touch: %+v", res.StructuredContent)
	}
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "4"}); res.IsError {
		t.Fatalf("page_evaluate after touch disable: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("page_evaluate")
	if len(emulationMap(call.Args["emulations"])) != 0 {
		t.Errorf("emulation injected after all components cleared: %+v", call.Args)
	}

	// Invalid params are rejected before the runtime and recorded as deny.
	before := env.ego.count("cdp")
	bad := mobileCDPCall(t, env, sid, policy.CDPMethodSetUserAgent, map[string]any{"userAgent": "MobileUA", "acceptLanguage": "zh-CN,zh;q=0.9"})
	if !bad.IsError || errCode(bad) != "cdp_params_invalid" {
		t.Errorf("bad acceptLanguage = %+v", bad.StructuredContent)
	}
	if bad.Decision != "deny" {
		t.Errorf("cdp_params_invalid decision = %q, want deny", bad.Decision)
	}
	if env.ego.count("cdp") != before {
		t.Errorf("rejected params reached runtime")
	}
}

func TestMobileEmulationTargetScopedClearAndHandoff(t *testing.T) {
	env := newTestEnv(t)
	enableAllAdvanced(env)
	env.ego.setHandler(emulationHandler(nil))
	sid := env.createSession()

	selectTab(t, env, sid, "tab-a")
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetUserAgent, map[string]any{"userAgent": "UA-A"}); res.IsError {
		t.Fatalf("set UA A: %+v", res.StructuredContent)
	}
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetTouch, map[string]any{"enabled": true, "maxTouchPoints": 5}); res.IsError {
		t.Fatalf("set touch A: %+v", res.StructuredContent)
	}
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetDeviceMetrics, map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true}); res.IsError {
		t.Fatalf("set metrics A: %+v", res.StructuredContent)
	}
	selectTab(t, env, sid, "tab-b")
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetUserAgent, map[string]any{"userAgent": "UA-B"}); res.IsError {
		t.Fatalf("set UA B: %+v", res.StructuredContent)
	}
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetDeviceMetrics, map[string]any{"width": 844, "height": 390, "deviceScaleFactor": 3, "mobile": true, "screenOrientation": map[string]any{"type": "landscapePrimary", "angle": 90}}); res.IsError {
		t.Fatalf("set metrics B: %+v", res.StructuredContent)
	}

	// Each tab replays its own profile; switching does not cross-apply.
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "B"}); res.IsError {
		t.Fatalf("page_evaluate B: %+v", res.StructuredContent)
	}
	call, _ := env.ego.last("page_evaluate")
	ems := emulationMap(call.Args["emulations"])
	if ems["tab-a"].UserAgent == nil || ems["tab-a"].UserAgent.UserAgent != "UA-A" ||
		ems["tab-b"].UserAgent == nil || ems["tab-b"].UserAgent.UserAgent != "UA-B" {
		t.Errorf("target profiles after T2 op = %+v", ems)
	}
	selectTab(t, env, sid, "tab-a")
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "A"}); res.IsError {
		t.Fatalf("page_evaluate A: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("page_evaluate")
	ems = emulationMap(call.Args["emulations"])
	if p := ems["tab-a"]; p.Touch == nil || p.Touch.MaxTouchPoints != 5 || p.Metrics == nil || p.Metrics.Width != 390 {
		t.Errorf("tab-a profile = %+v", p)
	}

	// Clearing UA on tab-a leaves touch/metrics and tab-b's profile intact.
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetUserAgent, map[string]any{"userAgent": ""}); res.IsError {
		t.Fatalf("reset UA A: %+v", res.StructuredContent)
	}
	if res := env.callTool("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "A2"}); res.IsError {
		t.Fatalf("page_evaluate A2: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("page_evaluate")
	ems = emulationMap(call.Args["emulations"])
	if ems["tab-a"].UserAgent != nil || ems["tab-a"].Touch == nil || ems["tab-b"].UserAgent == nil || ems["tab-b"].UserAgent.UserAgent != "UA-B" {
		t.Errorf("profiles after tab-a UA clear = %+v", ems)
	}

	// Handoff while tab-b is current clears only tab-b's record; tab-a is kept.
	selectTab(t, env, sid, "tab-b")
	before := len(cdpCalls(env))
	if res := env.callTool("handoff", map[string]any{"browser_session_id": sid, "reason": "user"}); res.IsError {
		t.Fatalf("handoff: %+v", res.StructuredContent)
	}
	if len(cdpCalls(env)) != before+1 {
		t.Fatalf("handoff cdp calls = %d, want %d", len(cdpCalls(env)), before+1)
	}
	last := cdpCalls(env)[len(cdpCalls(env))-1]
	profiles, _ := last.Args["emulation_profiles"].(map[string]policy.EmulationProfile)
	if _, ok := profiles["tab-b"]; !ok {
		t.Errorf("handoff profiles missing tab-b: %+v", profiles)
	}
	rr := env.callTool("resume_request", map[string]any{"browser_session_id": sid, "reason": "continue"})
	if rr.IsError {
		t.Fatalf("resume_request: %+v", rr.StructuredContent)
	}
	aid, _ := rr.StructuredContent["approval_id"].(string)
	if _, _, terr := env.mgr.DecideApproval(context.Background(), aid, true); terr != nil {
		t.Fatalf("approve: %v", terr)
	}
	if res := env.callTool("snapshot", map[string]any{"browser_session_id": sid}); res.IsError {
		t.Fatalf("snapshot after resume: %+v", res.StructuredContent)
	}
	call, _ = env.ego.last("snapshot")
	ems = emulationMap(call.Args["emulations"])
	if _, ok := ems["tab-b"]; ok {
		t.Errorf("tab-b record resurrected after handoff: %+v", ems)
	}
	if p, ok := ems["tab-a"]; !ok || p.Touch == nil || p.Metrics == nil {
		t.Errorf("tab-a record lost during tab-b handoff: %+v", ems)
	}
}

func TestHandoffPartialComponentClearFailureDiscardsTarget(t *testing.T) {
	env := newTestEnv(t)
	enableAllAdvanced(env)
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		switch op {
		case "cdp":
			if skip, _ := args["handoff_clear"].(bool); skip {
				data, _ := json.Marshal(map[string]any{
					"steps": []any{
						map[string]any{"ok": false, "method": policy.CDPMethodSetUserAgent, "error": map[string]any{"code": "upstream_error", "message": "clear UA failed"}},
						map[string]any{"ok": true, "method": policy.CDPMethodSetTouch},
						map[string]any{"ok": true, "method": policy.CDPMethodClearDeviceMetrics},
					},
					"target_id": "T1",
					"skipped":   false,
				})
				return ego.OpResult{Data: data}, nil, true
			}
			data, _ := json.Marshal(map[string]any{"steps": []any{map[string]any{"ok": true}}, "target_id": "T1"})
			return ego.OpResult{Data: data}, nil, true
		}
		return ego.OpResult{}, nil, false
	})
	sid := env.createSession()
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetUserAgent, map[string]any{"userAgent": "MobileUA"}); res.IsError {
		t.Fatalf("set UA: %+v", res.StructuredContent)
	}
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetTouch, map[string]any{"enabled": true, "maxTouchPoints": 5}); res.IsError {
		t.Fatalf("set touch: %+v", res.StructuredContent)
	}
	if res := mobileCDPCall(t, env, sid, policy.CDPMethodSetDeviceMetrics, map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true}); res.IsError {
		t.Fatalf("set metrics: %+v", res.StructuredContent)
	}
	before := len(cdpCalls(env))
	res := env.callTool("handoff", map[string]any{"browser_session_id": sid, "reason": "user"})
	if res.IsError {
		t.Fatalf("handoff must continue on partial clear failure: %+v", res.StructuredContent)
	}
	if len(cdpCalls(env)) != before+1 {
		t.Fatalf("handoff cdp calls = %d, want %d", len(cdpCalls(env)), before+1)
	}
	last := cdpCalls(env)[len(cdpCalls(env))-1]
	profiles, _ := last.Args["emulation_profiles"].(map[string]policy.EmulationProfile)
	p, ok := profiles["T1"]
	if !ok || p.UserAgent == nil || p.Touch == nil || p.Metrics == nil {
		t.Errorf("handoff profiles should contain all components: %+v", profiles)
	}
	if env.ego.count("handoff") != 1 {
		t.Errorf("handoff op count = %d, want 1", env.ego.count("handoff"))
	}
	// Even partial failure discards the current target's replay record.
	rr := env.callTool("resume_request", map[string]any{"browser_session_id": sid, "reason": "continue"})
	aid, _ := rr.StructuredContent["approval_id"].(string)
	if _, _, terr := env.mgr.DecideApproval(context.Background(), aid, true); terr != nil {
		t.Fatalf("approve: %v", terr)
	}
	if res := env.callTool("snapshot", map[string]any{"browser_session_id": sid}); res.IsError {
		t.Fatalf("snapshot after resume: %+v", res.StructuredContent)
	}
	call, _ := env.ego.last("snapshot")
	if len(emulationMap(call.Args["emulations"])) != 0 {
		t.Errorf("emulation resurrected after partial handoff clear: %+v", call.Args)
	}
}

func TestAdvancedFiles(t *testing.T) {
	env := newTestEnv(t)
	enableAllAdvanced(env)
	sid := env.createSession()
	uploadRoot := filepath.Join(env.dataDir, "uploads")
	if err := os.MkdirAll(uploadRoot, 0o700); err != nil {
		t.Fatal(err)
	}
	uploadFile := filepath.Join(uploadRoot, "report.txt")
	content := "hello-upload"
	if err := os.WriteFile(uploadFile, []byte(content), 0o600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(env.dataDir, "outside.txt"), []byte("outside"), 0o600); err != nil {
		t.Fatal(err)
	}
	_ = os.MkdirAll(filepath.Join(env.dataDir, "uploads-evil"), 0o700)
	evilFile := filepath.Join(env.dataDir, "uploads-evil", "evil.txt")
	_ = os.WriteFile(evilFile, []byte("evil"), 0o600)
	linkFile := filepath.Join(uploadRoot, "link.txt")
	_ = os.Symlink(filepath.Join(env.dataDir, "outside.txt"), linkFile)
	bigFile := filepath.Join(uploadRoot, "big.txt")
	_ = os.WriteFile(bigFile, make([]byte, (1<<20)+1), 0o600)

	var stagedSeen string
	uploadCalls := 0
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op != "upload" {
			return ego.OpResult{}, nil, false
		}
		uploadCalls++
		sp, _ := args["staged_path"].(string)
		stagedSeen = sp
		info, err := os.Stat(sp)
		if err != nil {
			t.Errorf("staged file missing at runtime call: %v", err)
		} else {
			// Windows does not expose POSIX mode bits (Chmod only toggles
			// read-only), so this assertion is POSIX-only; staging still
			// requests 0600 and the content check below runs everywhere.
			if runtime.GOOS != "windows" && info.Mode().Perm() != 0o600 {
				t.Errorf("staged mode = %o, want 600", info.Mode().Perm())
			}
			data, _ := os.ReadFile(sp)
			if string(data) != content {
				t.Errorf("staged content = %q", data)
			}
		}
		return ego.OpResult{}, nil, true
	})
	sum := sha256.Sum256([]byte(content))
	res := env.callTool("file_upload", map[string]any{"browser_session_id": sid, "local_path": uploadFile, "selector": "#file"})
	if res.IsError {
		t.Fatalf("file_upload: %+v", res.StructuredContent)
	}
	if res.StructuredContent["name"] != "report.txt" || res.StructuredContent["root_label"] != "uploads" || res.StructuredContent["size_bytes"] != int64(len(content)) || res.StructuredContent["sha256"] != hex.EncodeToString(sum[:]) {
		t.Errorf("upload result = %+v", res.StructuredContent)
	}
	if _, err := os.Stat(stagedSeen); !os.IsNotExist(err) {
		t.Errorf("staged file not removed after upload: %v", err)
	}
	for _, badPath := range []string{
		"relative/report.txt",
		filepath.Join(env.dataDir, "outside.txt"),
		evilFile,
		linkFile,
		uploadRoot,
		bigFile,
		filepath.Join(uploadRoot, "missing.txt"),
	} {
		r := env.callTool("file_upload", map[string]any{"browser_session_id": sid, "local_path": badPath, "selector": "#file"})
		if !r.IsError {
			t.Errorf("invalid upload path accepted: %s", badPath)
		}
	}
	if uploadCalls != 1 {
		t.Errorf("upload runtime calls = %d, want 1 (rejections must not reach runtime)", uploadCalls)
	}

	// Download success, filename sanitisation, conflict numbering and atomic
	// delivery into download_root/<session_id>/.
	downloadPayload := "downloaded-bytes"
	downloadCalls := 0
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op != "download" {
			return ego.OpResult{}, nil, false
		}
		downloadCalls++
		saveTo, _ := args["save_to"].(string)
		if err := os.MkdirAll(filepath.Dir(saveTo), 0o700); err != nil {
			t.Errorf("mkdir staging: %v", err)
		}
		if err := os.WriteFile(saveTo, []byte(downloadPayload), 0o600); err != nil {
			t.Errorf("write staging: %v", err)
		}
		return ego.OpResult{Data: json.RawMessage(`{"suggested_name":"../../evil report.txt"}`)}, nil, true
	})
	dl := env.callTool("file_download", map[string]any{"browser_session_id": sid, "url": "https://example.com/file"})
	if dl.IsError {
		t.Fatalf("file_download: %+v", dl.StructuredContent)
	}
	if dl.StructuredContent["name"] != "evil report.txt" || dl.StructuredContent["relative_path"] != sid+"/evil report.txt" || dl.StructuredContent["delivered"] != true || dl.StructuredContent["underlying_transfer"] != "completed" {
		t.Errorf("download result = %+v", dl.StructuredContent)
	}
	sumDl := sha256.Sum256([]byte(downloadPayload))
	if dl.StructuredContent["sha256"] != hex.EncodeToString(sumDl[:]) || dl.StructuredContent["size_bytes"] != int64(len(downloadPayload)) {
		t.Errorf("download hash/size = %+v", dl.StructuredContent)
	}
	finalPath := filepath.Join(env.dataDir, "downloads", sid, "evil report.txt")
	if data, err := os.ReadFile(finalPath); err != nil || string(data) != downloadPayload {
		t.Errorf("delivered file = %q err=%v", data, err)
	}
	// Conflict numbering.
	dl2 := env.callTool("file_download", map[string]any{"browser_session_id": sid, "url": "https://example.com/file"})
	if dl2.IsError || dl2.StructuredContent["name"] != "evil report (2).txt" {
		t.Errorf("conflict download = %+v", dl2.StructuredContent)
	}
	// Late write after success cannot add a delivered file; staging dir cleaned.
	stagingDir := filepath.Join(env.dataDir, "tmp", env.call.RequestID)
	_ = os.MkdirAll(stagingDir, 0o700)
	_ = os.WriteFile(filepath.Join(stagingDir, "late.bin"), []byte("late"), 0o600)
	deadline := time.Now().Add(2 * time.Second)
	for time.Now().Before(deadline) {
		if _, err := os.Stat(stagingDir); os.IsNotExist(err) {
			break
		}
		time.Sleep(20 * time.Millisecond)
	}
	if _, err := os.Stat(stagingDir); !os.IsNotExist(err) {
		t.Errorf("late staging directory was not cleaned up")
	}
	entries, _ := os.ReadDir(filepath.Join(env.dataDir, "downloads", sid))
	if len(entries) != 2 {
		t.Errorf("download root entries = %d, want 2 (late write must not deliver)", len(entries))
	}

	// Canceled download with a late writer: no delivery, cleanup eventually
	// removes the recreated staging file, audit fields say unknown/completed.
	env.beginRequest()
	cancelRequestID := env.call.RequestID
	var cancelSaveTo string
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op != "download" {
			return ego.OpResult{}, nil, false
		}
		cancelSaveTo, _ = args["save_to"].(string)
		go func(path string) {
			time.Sleep(80 * time.Millisecond)
			_ = os.MkdirAll(filepath.Dir(path), 0o700)
			_ = os.WriteFile(path, []byte("late-after-cancel"), 0o600)
		}(cancelSaveTo)
		return ego.OpResult{}, &ego.OpError{Code: "canceled", Message: "request canceled"}, true
	})
	beforeEntries, _ := os.ReadDir(filepath.Join(env.dataDir, "downloads", sid))
	dlCancel := env.callTool("file_download", map[string]any{"browser_session_id": sid, "url": "https://example.com/file"})
	if !dlCancel.IsError || errCode(dlCancel) != "canceled" {
		t.Errorf("canceled download result = %+v", dlCancel.StructuredContent)
	}
	if dlCancel.StructuredContent["request_canceled"] != true || dlCancel.StructuredContent["underlying_transfer"] != "unknown" || dlCancel.StructuredContent["delivered"] != false {
		t.Errorf("canceled download fields = %+v", dlCancel.StructuredContent)
	}
	// Wait for late write and bounded cleanup.
	time.Sleep(100 * time.Millisecond)
	cancelStagingDir := filepath.Join(env.dataDir, "tmp", cancelRequestID)
	deadline = time.Now().Add(3 * time.Second)
	for time.Now().Before(deadline) {
		if _, err := os.Stat(cancelStagingDir); os.IsNotExist(err) {
			break
		}
		time.Sleep(25 * time.Millisecond)
	}
	if _, err := os.Stat(cancelStagingDir); !os.IsNotExist(err) {
		t.Errorf("canceled download staging directory was not cleaned up after late write")
	}
	afterEntries, _ := os.ReadDir(filepath.Join(env.dataDir, "downloads", sid))
	if len(afterEntries) != len(beforeEntries) {
		t.Errorf("canceled late write was delivered (%d -> %d files)", len(beforeEntries), len(afterEntries))
	}

	// Authorization revoked before delivery: runtime completed, no delivery.
	env.beginRequest()
	var revokeSaveTo string
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op != "download" {
			return ego.OpResult{}, nil, false
		}
		revokeSaveTo, _ = args["save_to"].(string)
		_ = os.MkdirAll(filepath.Dir(revokeSaveTo), 0o700)
		_ = os.WriteFile(revokeSaveTo, []byte("should-not-deliver"), 0o600)
		perm := env.perm
		perm.Advanced.FileDownload = false
		env.setPerm(env.keyID, perm)
		return ego.OpResult{Data: json.RawMessage(`{"suggested_name":"nope.txt"}`)}, nil, true
	})
	dlRevoked := env.callTool("file_download", map[string]any{"browser_session_id": sid, "url": "https://example.com/file"})
	if !dlRevoked.IsError || errCode(dlRevoked) != "advanced_disabled" || dlRevoked.StructuredContent["delivered"] != false {
		t.Errorf("revoked-before-delivery result = %+v", dlRevoked.StructuredContent)
	}
	if _, err := os.Stat(filepath.Join(env.dataDir, "downloads", sid, "nope.txt")); !os.IsNotExist(err) {
		t.Errorf("revoked download was delivered")
	}
	// Restore file_download permission.
	enableAllAdvanced(env)

	// Per-session quota (temporarily tiny).
	env.reg.deps.MaxDownloadSessionBytes = 5
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op != "download" {
			return ego.OpResult{}, nil, false
		}
		saveTo, _ := args["save_to"].(string)
		_ = os.WriteFile(saveTo, []byte("1234567890"), 0o600)
		return ego.OpResult{Data: json.RawMessage(`{"suggested_name":"quota.txt"}`)}, nil, true
	})
	dlQuota := env.callTool("file_download", map[string]any{"browser_session_id": sid, "url": "https://example.com/file"})
	if !dlQuota.IsError || errCode(dlQuota) != "file_download_limit_exceeded" {
		t.Errorf("quota download = %+v", dlQuota.StructuredContent)
	}
	if _, err := os.Stat(filepath.Join(env.dataDir, "downloads", sid, "quota.txt")); !os.IsNotExist(err) {
		t.Errorf("quota-exceeded download was delivered")
	}

	// Disallowed download URL is rejected before runtime.
	env.ego.setHandler(nil)
	permD := env.perm
	permD.AllowedDomains = []string{"allowed.test"}
	env.setPerm(env.keyID, permD)
	env.perm = permD
	beforeDl := env.ego.count("download")
	if r := env.callTool("file_download", map[string]any{"browser_session_id": sid, "url": "https://evil.test/file"}); !r.IsError || errCode(r) != "domain_not_allowed" {
		t.Errorf("disallowed download url = %+v", r.StructuredContent)
	}
	if env.ego.count("download") != beforeDl {
		t.Errorf("disallowed download must not call runtime")
	}
	_ = downloadCalls
}

// Slow runtimes must not lose their staging files to a cleanup timer that was
// scheduled before the runtime op completed (CI race where node takes longer
// than CleanupDelay).
func TestFileDownloadStagingSurvivesSlowRuntime(t *testing.T) {
	env := newTestEnv(t)
	enableAllAdvanced(env)
	sid := env.createSession()
	env.reg.deps.CleanupDelay = 25 * time.Millisecond
	payload := "slow-download-payload"
	var stagingFileSeen string
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op != "download" {
			return ego.OpResult{}, nil, false
		}
		saveTo, _ := args["save_to"].(string)
		stagingFileSeen = saveTo
		if err := os.MkdirAll(filepath.Dir(saveTo), 0o700); err != nil {
			t.Errorf("mkdir staging: %v", err)
			return ego.OpResult{}, &ego.OpError{Code: "upstream_error", Message: "mkdir failed"}, true
		}
		if err := os.WriteFile(saveTo, []byte(payload), 0o600); err != nil {
			t.Errorf("write staging: %v", err)
			return ego.OpResult{}, &ego.OpError{Code: "upstream_error", Message: "write failed"}, true
		}
		// Runtime is still busy after producing the file, for much longer than
		// CleanupDelay. The cleanup timer must not run until the request ends.
		time.Sleep(150 * time.Millisecond)
		if _, err := os.Stat(saveTo); err != nil {
			t.Errorf("staging file removed while request still active: %v", err)
		}
		return ego.OpResult{Data: json.RawMessage(`{"suggested_name":"slow.bin"}`)}, nil, true
	})
	res := env.callTool("file_download", map[string]any{"browser_session_id": sid, "url": "https://example.com/slow"})
	if res.IsError {
		t.Fatalf("slow file_download failed: %+v", res.StructuredContent)
	}
	if res.StructuredContent["delivered"] != true || res.StructuredContent["name"] != "slow.bin" {
		t.Errorf("slow file_download result = %+v", res.StructuredContent)
	}
	delivered, err := os.ReadFile(filepath.Join(env.dataDir, "downloads", sid, "slow.bin"))
	if err != nil || string(delivered) != payload {
		t.Errorf("slow delivered content = %q err=%v", delivered, err)
	}
	if stagingFileSeen == "" {
		t.Error("runtime did not receive save_to staging path")
	}
	stagingDir := filepath.Join(env.dataDir, "tmp", env.call.RequestID)
	if _, err := os.Stat(stagingDir); !os.IsNotExist(err) {
		t.Errorf("staging dir still present immediately after delivery: %v", err)
	}
}

func TestFileUploadStagingSurvivesSlowRuntime(t *testing.T) {
	env := newTestEnv(t)
	enableAllAdvanced(env)
	sid := env.createSession()
	env.reg.deps.CleanupDelay = 25 * time.Millisecond
	uploadRoot := filepath.Join(env.dataDir, "uploads")
	if err := os.MkdirAll(uploadRoot, 0o700); err != nil {
		t.Fatal(err)
	}
	uploadFile := filepath.Join(uploadRoot, "slow-upload.txt")
	if err := os.WriteFile(uploadFile, []byte("slow-upload-payload"), 0o600); err != nil {
		t.Fatal(err)
	}
	var stagedSeen string
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op != "upload" {
			return ego.OpResult{}, nil, false
		}
		sp, _ := args["staged_path"].(string)
		stagedSeen = sp
		if _, err := os.Stat(sp); err != nil {
			t.Errorf("staged upload missing at runtime start: %v", err)
		}
		time.Sleep(150 * time.Millisecond)
		if _, err := os.Stat(sp); err != nil {
			t.Errorf("staged upload removed while runtime still active: %v", err)
		}
		return ego.OpResult{}, nil, true
	})
	res := env.callTool("file_upload", map[string]any{"browser_session_id": sid, "local_path": uploadFile, "selector": "#file"})
	if res.IsError {
		t.Fatalf("slow file_upload failed: %+v", res.StructuredContent)
	}
	if stagedSeen == "" {
		t.Fatal("runtime did not receive staged_path")
	}
	if _, err := os.Stat(stagedSeen); !os.IsNotExist(err) {
		t.Errorf("staged upload not removed after request completion: %v", err)
	}
}
