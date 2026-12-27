//go:build unix

package tools

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/audit"
	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/session"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

type harnessCtl struct {
	env       *testEnv
	adapter   *ego.Adapter
	logFile   string
	stateFile string
	pngPath   string
	dir       string
}

func newHarnessEnv(t *testing.T, profilesJSON string) *harnessCtl {
	t.Helper()
	if runtime.GOOS == "windows" {
		t.Skip("harness uses a POSIX shell wrapper")
	}
	// Probe for a runnable Node. A node binary that exists but cannot start
	// (e.g. broken dyld library permissions on a host) is an environment
	// limitation and is reported as a skip instead of failing the Go suite.
	node := strings.TrimSpace(os.Getenv("EGOMCP_NODE"))
	if node == "" {
		found, err := exec.LookPath("node")
		if err != nil {
			t.Skip("environment skip: runnable node not found (set EGOMCP_NODE to override); generated-script execution test skipped")
		}
		node = found
	}
	probeCtx, probeCancel := context.WithTimeout(context.Background(), 5*time.Second)
	probeOut, probeErr := exec.CommandContext(probeCtx, node, "--version").CombinedOutput()
	probeCancel()
	if probeErr != nil {
		t.Skipf("environment skip: node at %s is not runnable (%v: %s); set EGOMCP_NODE to a working node; generated-script execution test skipped",
			node, probeErr, strings.TrimSpace(string(probeOut)))
	}
	harnessPath, err := filepath.Abs("../../testdata/egoruntime/harness.js")
	if err != nil {
		t.Fatal(err)
	}
	pngPath, err := filepath.Abs("../../testdata/egoruntime/sample.png")
	if err != nil {
		t.Fatal(err)
	}
	dir := t.TempDir()
	workdir := filepath.Join(dir, "shots")
	if err := os.MkdirAll(workdir, 0o700); err != nil {
		t.Fatal(err)
	}
	dataDir := filepath.Join(dir, "data")
	if err := os.MkdirAll(filepath.Join(dataDir, "uploads"), 0o700); err != nil {
		t.Fatal(err)
	}
	wrapper := filepath.Join(dir, "ego-browser-mock")
	wrapperSrc := fmt.Sprintf("#!/bin/sh\nexec %q %q \"$@\"\n", node, harnessPath)
	if err := os.WriteFile(wrapper, []byte(wrapperSrc), 0o700); err != nil {
		t.Fatal(err)
	}
	stateFile := filepath.Join(dir, "state.json")
	logFile := filepath.Join(dir, "log.json")
	t.Setenv("HARNESS_STATE_FILE", stateFile)
	t.Setenv("HARNESS_LOG", logFile)
	t.Setenv("HARNESS_WORKDIR", workdir)
	t.Setenv("HARNESS_PNG", pngPath)
	t.Setenv("HARNESS_DOWNLOAD_NAME", "sample.txt")
	t.Setenv("HARNESS_DOWNLOAD_CONTENT", "download-payload-123\n")
	if profilesJSON != "" {
		t.Setenv("HARNESS_PROFILES_JSON", profilesJSON)
	} else {
		t.Setenv("HARNESS_PROFILES_JSON", "")
	}

	st, err := store.Open(filepath.Join(dataDir, "state.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { st.Close() })
	now := time.Date(2026, 12, 18, 12, 0, 0, 0, time.UTC)
	clock := func() time.Time { return now }
	rec := audit.NewRecorder(st, 30, clock)
	shots := audit.NewScreenshotStore("session_cache", st, dataDir, clock)
	adapter := ego.NewAdapter(ego.NewExecRunner(wrapper))
	mgr := session.NewManager(session.Options{Store: st, Ego: adapter, Audit: rec, Now: clock})
	reg := NewRegistry(Deps{
		Sessions: mgr, Audit: rec, Screenshots: shots,
		DataDir: dataDir, UploadRoots: []string{filepath.Join(dataDir, "uploads")},
		DownloadRoot:   filepath.Join(dataDir, "downloads"),
		MaxUploadBytes: 1 << 20, MaxDownloadFileBytes: 1 << 20, MaxDownloadSessionBytes: 1 << 20,
		Now: clock, CleanupDelay: 100 * time.Millisecond,
	})
	env := &testEnv{t: t, st: st, dataDir: dataDir, now: now, rec: rec, shots: shots, mgr: mgr, reg: reg}
	perm := policy.DefaultPermission("Default")
	perm.Advanced = policy.Advanced{PageScript: true, CDP: true, FileUpload: true, FileDownload: true}
	keyID, keyName, perm := env.addKey("harness-key", perm)
	env.keyID, env.keyName, env.perm = keyID, keyName, perm
	env.call = Call{KeyID: keyID, KeyName: keyName, RequestID: toolNewID("req_"), Permission: perm}
	return &harnessCtl{env: env, adapter: adapter, logFile: logFile, stateFile: stateFile, pngPath: pngPath, dir: dir}
}

func (h *harnessCtl) call(tool string, args any) Result {
	h.env.t.Helper()
	h.env.call.RequestID = toolNewID("req_")
	return h.env.callTool(tool, args)
}

type harnessLog struct {
	Calls []map[string]any `json:"calls"`
	State map[string]any   `json:"state"`
}

func (h *harnessCtl) readLog(t *testing.T) harnessLog {
	t.Helper()
	b, err := os.ReadFile(h.logFile)
	if err != nil {
		t.Fatalf("read harness log: %v", err)
	}
	var out harnessLog
	if err := json.Unmarshal(b, &out); err != nil {
		t.Fatalf("parse harness log: %v\n%s", err, b)
	}
	return out
}

func callsByAPI(log harnessLog, api string) []map[string]any {
	var out []map[string]any
	for _, c := range log.Calls {
		if c["api"] == api {
			out = append(out, c)
		}
	}
	return out
}

func lastByAPI(t *testing.T, log harnessLog, api string) map[string]any {
	t.Helper()
	calls := callsByAPI(log, api)
	if len(calls) == 0 {
		t.Fatalf("harness log has no %s call: %+v", api, log.Calls)
	}
	return calls[len(calls)-1]
}

func TestGeneratedScriptsAgainstSanitizedRuntimeSamples(t *testing.T) {
	h := newHarnessEnv(t, "")
	ctx := context.Background()

	// Direct adapter: profiles() real shape {id, name, isDefault}.
	res, opErr := h.adapter.RunOp(ctx, "profiles", map[string]any{}, 15*time.Second, nil)
	if opErr != nil {
		t.Fatalf("profiles op: %v", opErr)
	}
	profiles, err := session.ParseProfiles(res.Data)
	if err != nil {
		t.Fatalf("ParseProfiles: %v (%s)", err, res.Data)
	}
	if len(profiles) != 1 || profiles[0].ID != "Default" || profiles[0].Name != "Sanitized Display Name" || !profiles[0].IsDefault {
		t.Fatalf("profiles = %+v", profiles)
	}
	if got := lastByAPI(t, h.readLog(t), "profiles"); got == nil {
		t.Fatal("profiles() not called")
	}

	// Direct adapter: session_create sends {profileId} (never legacy profile).
	res, opErr = h.adapter.RunOp(ctx, "session_create", map[string]any{
		"space_name": "direct-space", "profile_id": "Default", "space_id": "direct-sid",
	}, 15*time.Second, nil)
	if opErr != nil {
		t.Fatalf("session_create op: %v", opErr)
	}
	var createData map[string]any
	if err := json.Unmarshal(res.Data, &createData); err != nil {
		t.Fatalf("session_create data: %v (%s)", err, res.Data)
	}
	if fmt.Sprint(createData["space_id"]) != "101" {
		t.Errorf("session_create space_id = %v, want 101", createData["space_id"])
	}
	log := h.readLog(t)
	cc := lastByAPI(t, log, "createTaskSpace")
	if cc["name"] != "direct-space" {
		t.Errorf("createTaskSpace name = %v", cc["name"])
	}
	opts, _ := cc["options"].(map[string]any)
	if opts == nil || opts["profileId"] != "Default" {
		t.Errorf("createTaskSpace options = %+v, want profileId Default", cc["options"])
	}
	if _, hasLegacy := opts["profile"]; hasLegacy {
		t.Errorf("createTaskSpace must not receive legacy profile option: %+v", opts)
	}

	// Full tool flow through the real adapter + generated scripts.
	// 1. session_create validates live Profile ID and creates the space.
	sessRes := h.call("session_create", nil)
	if sessRes.IsError {
		t.Fatalf("session_create: %+v", sessRes.StructuredContent)
	}
	sid, _ := sessRes.StructuredContent["session_id"].(string)
	sess, _ := h.env.st.GetSession(sid)
	if sess.Profile != "Default" {
		t.Errorf("session profile = %q", sess.Profile)
	}
	cc = lastByAPI(t, h.readLog(t), "createTaskSpace")
	opts, _ = cc["options"].(map[string]any)
	if opts == nil || opts["profileId"] != "Default" || opts["profile"] != nil {
		t.Errorf("session_create createTaskSpace options = %+v", cc["options"])
	}

	// 2. navigate + page_info (task.pages() and page.url() must be awaited).
	url := "http://127.0.0.1:18080/index.html?title=EgoLiteTest"
	if r := h.call("navigate", map[string]any{"browser_session_id": sid, "url": url}); r.IsError {
		t.Fatalf("navigate: %+v", r.StructuredContent)
	}
	info := h.call("page_info", map[string]any{"browser_session_id": sid})
	if info.IsError {
		t.Fatalf("page_info: %+v", info.StructuredContent)
	}
	if info.StructuredContent["url"] != url || info.StructuredContent["title"] != "EgoLiteTest" {
		t.Errorf("page_info = %+v, want url=%q title=EgoLiteTest", info.StructuredContent, url)
	}

	// 3. snapshot (real string tree with [ref=N, loc=...]) and click variants.
	snap := h.call("snapshot", map[string]any{"browser_session_id": sid})
	if snap.IsError {
		t.Fatalf("snapshot: %+v", snap.StructuredContent)
	}
	snapText, _ := snap.StructuredContent["snapshot"].(string)
	if !strings.Contains(snapText, `[ref=1, loc=role:button[name="运行测试"]]`) {
		t.Errorf("snapshot text unexpected: %q", snapText)
	}
	snapID, _ := snap.StructuredContent["snapshot_id"].(string)

	// selector click, default timeout_ms=0 must omit options entirely.
	if r := h.call("click", map[string]any{"browser_session_id": sid, "selector": "#start-btn", "snapshot_id": snapID}); r.IsError {
		t.Fatalf("click selector: %+v", r.StructuredContent)
	}
	clk := lastByAPI(t, h.readLog(t), "page.click")
	if clk["target"] != "#start-btn" || clk["options"] != nil {
		t.Errorf("click selector call = %+v (want no options/timeout)", clk)
	}
	// ref "@1" resolves through the snapshot's [ref=N, loc=...] format.
	snap2 := h.call("snapshot", map[string]any{"browser_session_id": sid})
	snap2ID, _ := snap2.StructuredContent["snapshot_id"].(string)
	if r := h.call("click", map[string]any{"browser_session_id": sid, "ref": "@1", "snapshot_id": snap2ID}); r.IsError {
		t.Fatalf("click ref: %+v", r.StructuredContent)
	}
	log = h.readLog(t)
	refClick := lastByAPI(t, log, "page.click")
	if refClick["target"] != `role:button[name="运行测试"]` {
		t.Errorf("ref click target = %v, want resolved loc", refClick["target"])
	}
	// positive timeout is passed through.
	snap3 := h.call("snapshot", map[string]any{"browser_session_id": sid})
	snap3ID, _ := snap3.StructuredContent["snapshot_id"].(string)
	if r := h.call("click", map[string]any{"browser_session_id": sid, "selector": "#start-btn", "snapshot_id": snap3ID, "timeout_ms": 5000}); r.IsError {
		t.Fatalf("click timeout: %+v", r.StructuredContent)
	}
	clk = lastByAPI(t, h.readLog(t), "page.click")
	optsMap, _ := clk["options"].(map[string]any)
	if optsMap == nil || optsMap["timeout"] != float64(5000) {
		t.Errorf("click timeout options = %+v", clk["options"])
	}

	// 4. fill: page.fill(target, value) exactly 2 args, no submit option.
	snap4 := h.call("snapshot", map[string]any{"browser_session_id": sid})
	snap4ID, _ := snap4.StructuredContent["snapshot_id"].(string)
	if r := h.call("fill", map[string]any{"browser_session_id": sid, "selector": "#name-input", "value": "测试员", "snapshot_id": snap4ID}); r.IsError {
		t.Fatalf("fill: %+v", r.StructuredContent)
	}
	fillCall := lastByAPI(t, h.readLog(t), "page.fill")
	if fillCall["argCount"] != float64(2) || fillCall["target"] != "#name-input" || fillCall["value"] != "测试员" {
		t.Errorf("fill call = %+v", fillCall)
	}
	// submit=true uses press Enter (not the rejected fill submit option).
	snap5 := h.call("snapshot", map[string]any{"browser_session_id": sid})
	snap5ID, _ := snap5.StructuredContent["snapshot_id"].(string)
	if r := h.call("fill", map[string]any{"browser_session_id": sid, "selector": "#name-input", "value": "测试员", "submit": true, "snapshot_id": snap5ID}); r.IsError {
		t.Fatalf("fill submit: %+v", r.StructuredContent)
	}
	log = h.readLog(t)
	if fc := lastByAPI(t, log, "page.fill"); fc["argCount"] != float64(2) {
		t.Errorf("submit fill call = %+v", fc)
	}
	if pc := lastByAPI(t, log, "page.press"); pc["target"] != "#name-input" || pc["key"] != "Enter" {
		t.Errorf("submit press call = %+v", pc)
	}

	// 5. screenshot: runtime returns PNG path; stored bytes equal the real fixture.
	shotRes := h.call("screenshot", map[string]any{"browser_session_id": sid})
	if shotRes.IsError {
		t.Fatalf("screenshot: %+v", shotRes.StructuredContent)
	}
	shotID, _ := shotRes.StructuredContent["screenshot_id"].(string)
	stored, _, err := h.env.shots.Get(shotID)
	if err != nil {
		t.Fatalf("screenshot Get: %v", err)
	}
	wantPNG, err := os.ReadFile(h.pngPath)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(stored, wantPNG) {
		t.Errorf("stored screenshot (%d bytes) does not match runtime PNG fixture (%d bytes)", len(stored), len(wantPNG))
	}
	if !bytes.HasPrefix(stored, []byte("\x89PNG\r\n\x1a\n")) {
		t.Errorf("stored screenshot lacks PNG signature")
	}
	if sc := lastByAPI(t, h.readLog(t), "page.screenshot"); sc["returnedPath"] == nil {
		t.Errorf("page.screenshot was not invoked")
	}

	// 6. page_evaluate: string expression called without a second argument.
	ev := h.call("page_evaluate", map[string]any{"browser_session_id": sid, "expression": "1+2", "await_promise": true})
	if ev.IsError {
		t.Fatalf("page_evaluate: %+v", ev.StructuredContent)
	}
	if ev.StructuredContent["result"] != float64(3) {
		t.Errorf("page_evaluate result = %+v, want 3", ev.StructuredContent)
	}
	ec := lastByAPI(t, h.readLog(t), "page.evaluate")
	if ec["argType"] != "string" || ec["restCount"] != float64(0) || ec["value"] != "1+2" {
		t.Errorf("page.evaluate call = %+v", ec)
	}

	// 7. cdp_command: enable steps, DOM traversal selector resolution, no
	// DOM.querySelector, and real-ish return payloads.
	cdpCases := []struct {
		method string
		params map[string]any
		check  func(result map[string]any, log harnessLog, t *testing.T)
	}{
		{"Browser.getVersion", map[string]any{}, func(r map[string]any, log harnessLog, t *testing.T) {
			if r["product"] != "HeadlessChrome/158.0.0.0" {
				t.Errorf("Browser.getVersion result = %+v", r)
			}
		}},
		{"Page.getLayoutMetrics", map[string]any{}, func(r map[string]any, log harnessLog, t *testing.T) {
			if r["cssLayoutViewport"] == nil {
				t.Errorf("Page.getLayoutMetrics result = %+v", r)
			}
		}},
		{"Page.getNavigationHistory", map[string]any{}, func(r map[string]any, log harnessLog, t *testing.T) {
			if r["currentIndex"] != float64(0) {
				t.Errorf("Page.getNavigationHistory result = %+v", r)
			}
		}},
		{"DOM.getDocument", map[string]any{"depth": 4}, func(r map[string]any, log harnessLog, t *testing.T) {
			root, _ := r["root"].(map[string]any)
			if root == nil || root["nodeId"] != float64(1) {
				t.Errorf("DOM.getDocument result = %+v", r)
			}
			// DOM.enable must precede DOM.getDocument.
			var methods []string
			for _, c := range callsByAPI(log, "page.cdp") {
				methods = append(methods, fmt.Sprint(c["method"]))
			}
			joined := strings.Join(methods, ",")
			if !strings.HasPrefix(joined, "DOM.enable,DOM.getDocument") {
				t.Errorf("DOM cdp method order = %s", joined)
			}
		}},
		{"DOM.describeNode", map[string]any{"selector": "#first", "depth": 2}, func(r map[string]any, log harnessLog, t *testing.T) {
			node, _ := r["node"].(map[string]any)
			if node == nil || node["nodeId"] != float64(6) {
				t.Errorf("DOM.describeNode result = %+v", r)
			}
			c := lastByAPI(t, log, "page.cdp")
			params, _ := c["params"].(map[string]any)
			if c["method"] != "DOM.describeNode" || params["nodeId"] != float64(6) {
				t.Errorf("DOM.describeNode cdp call = %+v", c)
			}
			for _, call := range callsByAPI(log, "page.cdp") {
				if call["method"] == "DOM.querySelector" {
					t.Errorf("template must not call DOM.querySelector: %+v", call)
				}
			}
		}},
		{"DOM.getBoxModel", map[string]any{"selector": ".box"}, func(r map[string]any, log harnessLog, t *testing.T) {
			if r["model"] == nil {
				t.Errorf("DOM.getBoxModel result = %+v", r)
			}
			c := lastByAPI(t, log, "page.cdp")
			params, _ := c["params"].(map[string]any)
			if params["nodeId"] != float64(6) {
				t.Errorf("DOM.getBoxModel nodeId = %+v, want first .box node 6", c)
			}
		}},
		{"CSS.getComputedStyleForNode", map[string]any{"selector": "#styled"}, func(r map[string]any, log harnessLog, t *testing.T) {
			styles, _ := r["computedStyle"].([]any)
			if len(styles) == 0 {
				t.Errorf("CSS.getComputedStyleForNode result = %+v", r)
			}
			var methods []string
			for _, c := range callsByAPI(log, "page.cdp") {
				methods = append(methods, fmt.Sprint(c["method"]))
			}
			joined := strings.Join(methods, ",")
			if !strings.Contains(joined, "DOM.enable,CSS.enable,DOM.getDocument,CSS.getComputedStyleForNode") {
				t.Errorf("CSS cdp method order = %s", joined)
			}
		}},
		{"Performance.getMetrics", map[string]any{}, func(r map[string]any, log harnessLog, t *testing.T) {
			metrics, _ := r["metrics"].([]any)
			if len(metrics) == 0 {
				t.Errorf("Performance.getMetrics result = %+v", r)
			}
			var methods []string
			for _, c := range callsByAPI(log, "page.cdp") {
				methods = append(methods, fmt.Sprint(c["method"]))
			}
			if strings.Join(methods, ",") != "Performance.enable,Performance.getMetrics" {
				t.Errorf("Performance cdp method order = %v", methods)
			}
		}},
		{"Runtime.getHeapUsage", map[string]any{}, func(r map[string]any, log harnessLog, t *testing.T) {
			if r["usedSize"] != float64(1024) {
				t.Errorf("Runtime.getHeapUsage result = %+v", r)
			}
		}},
		{policy.CDPMethodSetDeviceMetrics, map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true}, func(r map[string]any, log harnessLog, t *testing.T) {
			c := lastByAPI(t, log, "page.cdp")
			params, _ := c["params"].(map[string]any)
			if c["method"] != policy.CDPMethodSetDeviceMetrics ||
				params["width"] != float64(390) || params["height"] != float64(844) ||
				params["deviceScaleFactor"] != float64(3) || params["mobile"] != true {
				t.Errorf("set device metrics page.cdp call = %+v", c)
			}
		}},
		{policy.CDPMethodClearDeviceMetrics, map[string]any{}, func(r map[string]any, log harnessLog, t *testing.T) {
			c := lastByAPI(t, log, "page.cdp")
			params, _ := c["params"].(map[string]any)
			if c["method"] != policy.CDPMethodClearDeviceMetrics || len(params) != 0 {
				t.Errorf("clear device metrics page.cdp call = %+v", c)
			}
		}},
	}
	for _, tc := range cdpCases {
		t.Run("cdp_"+tc.method, func(t *testing.T) {
			args := map[string]any{"browser_session_id": sid, "method": tc.method}
			if tc.params != nil {
				args["params"] = tc.params
			}
			r := h.call("cdp_command", args)
			if r.IsError {
				t.Fatalf("cdp_command %s: %+v", tc.method, r.StructuredContent)
			}
			resMap, _ := r.StructuredContent["result"].(map[string]any)
			steps, _ := resMap["steps"].([]any)
			if len(steps) == 0 {
				t.Fatalf("cdp_command %s missing steps: %+v", tc.method, resMap)
			}
			lastStep, _ := steps[len(steps)-1].(map[string]any)
			tc.check(lastStep, h.readLog(t), t)
		})
	}

	// 8. file_upload: staged copy passed to setInputFiles as an array.
	uploadSrc := filepath.Join(h.env.dataDir, "uploads", "upload-sample.txt")
	if err := os.WriteFile(uploadSrc, []byte("hello-upload"), 0o600); err != nil {
		t.Fatal(err)
	}
	snapU := h.call("snapshot", map[string]any{"browser_session_id": sid})
	snapUID, _ := snapU.StructuredContent["snapshot_id"].(string)
	up := h.call("file_upload", map[string]any{"browser_session_id": sid, "local_path": uploadSrc, "selector": "#file-input", "snapshot_id": snapUID})
	if up.IsError {
		t.Fatalf("file_upload: %+v", up.StructuredContent)
	}
	if up.StructuredContent["name"] != "upload-sample.txt" || fmt.Sprint(up.StructuredContent["size_bytes"]) != "12" {
		t.Errorf("file_upload result = %+v", up.StructuredContent)
	}
	upCall := lastByAPI(t, h.readLog(t), "page.setInputFiles")
	files, _ := upCall["files"].([]any)
	if upCall["selector"] != "#file-input" || len(files) != 1 {
		t.Errorf("setInputFiles call = %+v", upCall)
	}
	stagedUpload, _ := files[0].(string)
	if !strings.Contains(stagedUpload, string(filepath.Separator)+"tmp"+string(filepath.Separator)) || stagedUpload == uploadSrc {
		t.Errorf("upload staged path = %q, want dataDir/tmp staging copy", stagedUpload)
	}

	// 9. file_download: waitForEvent('download') + saveAs(staging), delivered file.
	snapD := h.call("snapshot", map[string]any{"browser_session_id": sid})
	snapDID, _ := snapD.StructuredContent["snapshot_id"].(string)
	dl := h.call("file_download", map[string]any{"browser_session_id": sid, "selector": "#download-link", "snapshot_id": snapDID})
	if dl.IsError {
		t.Fatalf("file_download: %+v", dl.StructuredContent)
	}
	if dl.StructuredContent["delivered"] != true || dl.StructuredContent["name"] != "sample.txt" {
		t.Errorf("file_download result = %+v", dl.StructuredContent)
	}
	deliveredPath := filepath.Join(h.env.dataDir, "downloads", sid, "sample.txt")
	delivered, err := os.ReadFile(deliveredPath)
	if err != nil || string(delivered) != "download-payload-123\n" {
		t.Errorf("delivered download = %q err=%v", delivered, err)
	}
	log = h.readLog(t)
	if we := lastByAPI(t, log, "page.waitForEvent"); we["event"] != "download" {
		t.Errorf("waitForEvent call = %+v", we)
	}
	dc := lastByAPI(t, log, "page.click")
	if dc["target"] != "#download-link" {
		t.Errorf("download click target = %+v", dc)
	}
	sa := lastByAPI(t, log, "download.saveAs")
	dest, _ := sa["destination"].(string)
	if !strings.Contains(dest, string(filepath.Separator)+"tmp"+string(filepath.Separator)) {
		t.Errorf("download saveAs destination = %q, want staging path", dest)
	}

	// 10. handoff -> resume_request -> approval takeover -> fresh snapshot ->
	// close (finish task space).
	if r := h.call("handoff", map[string]any{"browser_session_id": sid, "reason": "user"}); r.IsError || r.StructuredContent["state"] != session.StateWaitingUser {
		t.Fatalf("handoff: %+v", r.StructuredContent)
	}
	if hc := lastByAPI(t, h.readLog(t), "task.handOff"); hc == nil {
		t.Fatal("task.handOff not called")
	}
	if r := h.call("navigate", map[string]any{"browser_session_id": sid, "url": url}); !r.IsError || errCode(r) != "session_handed_off" {
		t.Errorf("navigate while handed off = %+v", r.StructuredContent)
	}
	rr := h.call("resume_request", map[string]any{"browser_session_id": sid, "reason": "please resume"})
	if rr.IsError {
		t.Fatalf("resume_request: %+v", rr.StructuredContent)
	}
	approvalID, _ := rr.StructuredContent["approval_id"].(string)
	dec, resumed, terr := h.env.mgr.DecideApproval(ctx, approvalID, true)
	if terr != nil || dec.Status != "approved" || resumed.State != session.StateActive || !resumed.FreshReadRequired {
		t.Fatalf("approve: approval=%+v session=%+v err=%v", dec, resumed, terr)
	}
	log = h.readLog(t)
	spacesMap, _ := log.State["spaces"].(map[string]any)
	spaceState, _ := spacesMap[resumed.SpaceName].(map[string]any)
	if spaceState == nil || spaceState["ownership"] != "agent" {
		t.Errorf("space ownership after takeover = %+v, want agent", spaceState)
	}
	if len(callsByAPI(log, "listTaskSpaces")) == 0 {
		t.Errorf("takeover/ownership verification did not query listTaskSpaces: %+v", log.Calls)
	}
	if r := h.call("navigate", map[string]any{"browser_session_id": sid, "url": url}); !r.IsError || errCode(r) != "snapshot_required" {
		t.Errorf("navigate after takeover = %+v", r.StructuredContent)
	}
	snapR := h.call("snapshot", map[string]any{"browser_session_id": sid})
	if snapR.IsError {
		t.Fatalf("snapshot after takeover: %+v", snapR.StructuredContent)
	}
	snapRID, _ := snapR.StructuredContent["snapshot_id"].(string)
	if r := h.call("click", map[string]any{"browser_session_id": sid, "ref": "@1", "snapshot_id": snapRID}); r.IsError {
		t.Errorf("click after takeover: %+v", r.StructuredContent)
	}
	if r := h.call("session_close", map[string]any{"browser_session_id": sid}); r.IsError {
		t.Fatalf("session_close: %+v", r.StructuredContent)
	}
	log = h.readLog(t)
	fin := lastByAPI(t, log, "task.finish")
	if fin["space"] != resumed.SpaceName {
		t.Errorf("task.finish space = %v, want %q", fin["space"], resumed.SpaceName)
	}
	optsF, _ := fin["options"].(map[string]any)
	if keep, _ := optsF["keep"].([]any); keep == nil || len(keep) != 0 {
		t.Errorf("task.finish options = %+v, want keep=[]", fin["options"])
	}
	_ = ctx
}

func (h *harnessCtl) callOK(t *testing.T, tool string, args any) map[string]any {
	t.Helper()
	r := h.call(tool, args)
	if r.IsError {
		t.Fatalf("%s failed: %+v", tool, r.StructuredContent)
	}
	return r.StructuredContent
}

func (h *harnessCtl) tabs(t *testing.T, sid string) []any {
	t.Helper()
	sc := h.callOK(t, "tabs_list", map[string]any{"browser_session_id": sid})
	tabs, _ := sc["tabs"].([]any)
	return tabs
}

func TestGeneratedScriptsMultiTabSwitchReadWriteAndTargetClose(t *testing.T) {
	const val1 = "TAB1-UNIQUE-VALUE-8c1f"
	const val2 = "TAB2-UNIQUE-VALUE-4e7b"
	const val3 = "TAB3-UNIQUE-VALUE-9a2d"

	t.Run("switch_read_write_close_non_selected_tab", func(t *testing.T) {
		h := newHarnessEnv(t, "")
		sid := h.callOK(t, "session_create", nil)["session_id"].(string)
		url1 := "http://127.0.0.1:18080/multi.html?title=TAB1"
		url2 := "http://127.0.0.1:18080/tab2.html?title=TAB2"

		h.callOK(t, "navigate", map[string]any{"browser_session_id": sid, "url": url1})
		info := h.callOK(t, "page_info", map[string]any{"browser_session_id": sid})
		if info["url"] != url1 || info["title"] != "TAB1" {
			t.Fatalf("initial page_info = %+v", info)
		}
		// Write/read state on tab 1 before creating tab 2.
		h.callOK(t, "fill", map[string]any{"browser_session_id": sid, "selector": "#name-input", "value": val1})
		h.callOK(t, "click", map[string]any{"browser_session_id": sid, "selector": "#start-btn"})

		// tab_new: real task.newPage() takes no arguments, then navigate.
		tn := h.callOK(t, "tab_new", map[string]any{"browser_session_id": sid, "url": url2})
		if tn["tab_id"] != "T2" {
			t.Errorf("tab_new tab_id = %v, want T2", tn["tab_id"])
		}
		log := h.readLog(t)
		np := lastByAPI(t, log, "task.newPage")
		if np["argCount"] != float64(0) {
			t.Errorf("task.newPage argCount = %v, want 0 (no arguments)", np["argCount"])
		}
		gotoCall := lastByAPI(t, log, "page.goto")
		if gotoCall["tab"] != "p2" || gotoCall["url"] != url2 {
			t.Errorf("new tab goto = %+v", gotoCall)
		}
		tabs := h.tabs(t, sid)
		if len(tabs) != 2 {
			t.Fatalf("tabs after new = %+v", tabs)
		}
		t2, _ := tabs[1].(map[string]any)
		if t2["targetId"] != "T2" || t2["label"] != "p2" || t2["active"] != true || t2["title"] != "TAB2" {
			t.Errorf("tab2 metadata = %+v", t2)
		}
		// New tab is selected and persisted across calls.
		sess, _ := h.env.st.GetSession(sid)
		if sess.SelectedTab != "T2" {
			t.Errorf("SelectedTab after tab_new = %q, want T2", sess.SelectedTab)
		}
		info = h.callOK(t, "page_info", map[string]any{"browser_session_id": sid})
		if info["url"] != url2 || info["title"] != "TAB2" {
			t.Errorf("page_info on selected tab2 = %+v", info)
		}

		// Write/read tab 2.
		h.callOK(t, "fill", map[string]any{"browser_session_id": sid, "selector": "#name-input", "value": val2})
		h.callOK(t, "click", map[string]any{"browser_session_id": sid, "selector": "#start-btn"})
		snap := h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		snapText, _ := snap["snapshot"].(string)
		if !strings.Contains(snapText, "tab p2") || !strings.Contains(snapText, "title=TAB2") || !strings.Contains(snapText, "clicks=1") || !strings.Contains(snapText, "value="+val2) {
			t.Errorf("tab2 snapshot = %q", snapText)
		}
		eval := h.callOK(t, "page_evaluate", map[string]any{"browser_session_id": sid, "expression": "document.body.innerText"})
		if body, _ := eval["result"].(string); !strings.Contains(body, "tab p2") || !strings.Contains(body, val2) || !strings.Contains(body, "clicks=1") {
			t.Errorf("tab2 evaluate = %+v", eval)
		}

		// Select tab 1 by its targetId; selection must survive subsequent calls.
		sel := h.callOK(t, "tab_select", map[string]any{"browser_session_id": sid, "tab_id": "T1"})
		if sel["target_id"] != "T1" || sel["label"] != "p1" {
			t.Errorf("tab_select result = %+v", sel)
		}
		sess, _ = h.env.st.GetSession(sid)
		if sess.SelectedTab != "T1" {
			t.Errorf("SelectedTab after select T1 = %q", sess.SelectedTab)
		}
		info = h.callOK(t, "page_info", map[string]any{"browser_session_id": sid})
		if info["url"] != url1 || info["title"] != "TAB1" {
			t.Errorf("page_info on selected tab1 = %+v", info)
		}
		snap1 := h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		s1, _ := snap1["snapshot"].(string)
		if !strings.Contains(s1, "tab p1") || !strings.Contains(s1, "title=TAB1") || !strings.Contains(s1, "clicks=1") || !strings.Contains(s1, "value="+val1) || strings.Contains(s1, val2) {
			t.Errorf("tab1 snapshot after switching back = %q", s1)
		}
		h.callOK(t, "fill", map[string]any{"browser_session_id": sid, "selector": "#name-input", "value": val1 + "-2"})
		h.callOK(t, "click", map[string]any{"browser_session_id": sid, "selector": "#start-btn"})

		// Switch back to tab 2: its state is unchanged by tab1 writes, then
		// write tab 2 again to confirm the actual target follows selection.
		h.callOK(t, "tab_select", map[string]any{"browser_session_id": sid, "tab_id": "T1"})
		h.callOK(t, "tab_select", map[string]any{"browser_session_id": sid, "tab_id": "T2"})
		info = h.callOK(t, "page_info", map[string]any{"browser_session_id": sid})
		if info["url"] != url2 || info["title"] != "TAB2" {
			t.Errorf("page_info tab2 after reselect = %+v", info)
		}
		snap2 := h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		s2, _ := snap2["snapshot"].(string)
		if !strings.Contains(s2, "tab p2") || !strings.Contains(s2, "clicks=1") || !strings.Contains(s2, "value="+val2) || strings.Contains(s2, val1) {
			t.Errorf("tab2 snapshot after tab1 writes = %q", s2)
		}
		h.callOK(t, "click", map[string]any{"browser_session_id": sid, "selector": "#start-btn"})
		ev2 := h.callOK(t, "page_evaluate", map[string]any{"browser_session_id": sid, "expression": "document.body.innerText"})
		if body, _ := ev2["result"].(string); !strings.Contains(body, "clicks=2") || !strings.Contains(body, val2) || strings.Contains(body, val1) {
			t.Errorf("tab2 evaluate after click = %+v", ev2)
		}

		// Targeted close of tab 1 while tab 2 is selected: tab 2 content/state
		// must remain intact and selection stays on T2.
		cl := h.callOK(t, "tab_close", map[string]any{"browser_session_id": sid, "tab_id": "T1"})
		if cl["closed_tab_id"] != "T1" {
			t.Errorf("tab_close result = %+v", cl)
		}
		if c := lastByAPI(t, h.readLog(t), "page.close"); c["tab"] != "p1" {
			t.Errorf("page.close closed %+v, want p1", c)
		}
		sess, _ = h.env.st.GetSession(sid)
		if sess.SelectedTab != "T2" {
			t.Errorf("SelectedTab after closing non-selected tab = %q, want T2", sess.SelectedTab)
		}
		info = h.callOK(t, "page_info", map[string]any{"browser_session_id": sid})
		if info["url"] != url2 || info["title"] != "TAB2" {
			t.Errorf("page_info tab2 after closing tab1 = %+v", info)
		}
		snapAfter := h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		sa, _ := snapAfter["snapshot"].(string)
		if !strings.Contains(sa, "tab p2") || !strings.Contains(sa, "clicks=2") || !strings.Contains(sa, "value="+val2) {
			t.Errorf("tab2 state after closing tab1 = %q", sa)
		}
		if tabs := h.tabs(t, sid); len(tabs) != 1 {
			t.Errorf("tabs after closing tab1 = %+v", tabs)
		}
		// Closed target is rejected explicitly, with no runtime page operation.
		r := h.call("tab_select", map[string]any{"browser_session_id": sid, "tab_id": "T1"})
		if !r.IsError || r.ErrorCode != "tab_target_invalid" {
			t.Errorf("select closed tab = %+v, want tab_target_invalid", r.StructuredContent)
		}
		if log := h.readLog(t); len(callsByAPI(log, "page.goto")) != 0 || len(callsByAPI(log, "page.url")) != 0 || len(callsByAPI(log, "page.snapshot")) != 0 {
			t.Errorf("select closed tab must not touch any page: %+v", log.Calls)
		}

		// Create tab 3, write it, then close the currently selected tab 2;
		// remaining tab 3 state must stay intact and become the active target.
		tn3 := h.callOK(t, "tab_new", map[string]any{"browser_session_id": sid, "url": "http://127.0.0.1:18080/tab3.html?title=TAB3"})
		if tn3["tab_id"] != "T3" {
			t.Errorf("tab_new third tab tab_id = %v", tn3["tab_id"])
		}
		h.callOK(t, "fill", map[string]any{"browser_session_id": sid, "selector": "#name-input", "value": val3})
		h.callOK(t, "click", map[string]any{"browser_session_id": sid, "selector": "#start-btn"})
		h.callOK(t, "tab_select", map[string]any{"browser_session_id": sid, "tab_id": "T2"})
		h.callOK(t, "tab_close", map[string]any{"browser_session_id": sid, "tab_id": "T2"})
		sess, _ = h.env.st.GetSession(sid)
		if sess.SelectedTab != "" {
			t.Errorf("SelectedTab after closing selected tab = %q, want cleared", sess.SelectedTab)
		}
		info = h.callOK(t, "page_info", map[string]any{"browser_session_id": sid})
		if info["title"] != "TAB3" {
			t.Errorf("page_info after closing selected tab should follow remaining active tab: %+v", info)
		}
		snap3 := h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		s3, _ := snap3["snapshot"].(string)
		if !strings.Contains(s3, "tab p3") || !strings.Contains(s3, "clicks=1") || !strings.Contains(s3, "value="+val3) {
			t.Errorf("remaining tab3 state after closing selected tab = %q", s3)
		}
		if r := h.call("page_info", map[string]any{"browser_session_id": sid}); r.IsError {
			t.Errorf("page_info after closing selected tab failed: %+v", r.StructuredContent)
		}
	})

	t.Run("selected_target_invalid_is_explicit_error", func(t *testing.T) {
		h := newHarnessEnv(t, "")
		sid := h.callOK(t, "session_create", nil)["session_id"].(string)
		h.callOK(t, "navigate", map[string]any{"browser_session_id": sid, "url": "http://127.0.0.1:18080/index.html?title=ONLY"})
		h.callOK(t, "fill", map[string]any{"browser_session_id": sid, "selector": "#name-input", "value": "KEEP-STATE"})
		// Simulate a stored selection whose target disappeared externally.
		sess, _ := h.env.st.GetSession(sid)
		sess.SelectedTab = "T-gone"
		if err := h.env.st.UpdateSession(sess); err != nil {
			t.Fatal(err)
		}
		for _, call := range []struct {
			tool string
			args map[string]any
		}{
			{"page_info", map[string]any{"browser_session_id": sid}},
			{"snapshot", map[string]any{"browser_session_id": sid}},
			{"fill", map[string]any{"browser_session_id": sid, "selector": "#name-input", "value": "SHOULD-NOT-APPLY"}},
			{"click", map[string]any{"browser_session_id": sid, "selector": "#start-btn"}},
		} {
			r := h.call(call.tool, call.args)
			if !r.IsError || r.ErrorCode != "tab_target_invalid" {
				t.Errorf("%s with stale target = %+v, want tab_target_invalid", call.tool, r.StructuredContent)
			}
		}
		// No page action was performed on any tab; existing state is intact.
		log := h.readLog(t)
		for _, api := range []string{"page.url", "page.title", "page.snapshot", "page.fill", "page.click", "page.goto"} {
			if n := len(callsByAPI(log, api)); n != 0 {
				t.Errorf("stale target call touched %s (%d calls): %+v", api, n, log.Calls)
			}
		}
		// Explicit rebind via tab_select recovers; original state preserved.
		h.callOK(t, "tab_select", map[string]any{"browser_session_id": sid, "tab_id": "T1"})
		snap := h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		st, _ := snap["snapshot"].(string)
		if !strings.Contains(st, "value=KEEP-STATE") || !strings.Contains(st, "clicks=0") {
			t.Errorf("state after recovering selection = %q", st)
		}
		// Unknown tab ids for select/close are explicit errors and do not
		// mutate session selection or close anything.
		for _, tool := range []string{"tab_select", "tab_close"} {
			r := h.call(tool, map[string]any{"browser_session_id": sid, "tab_id": "T-unknown"})
			if !r.IsError || r.ErrorCode != "tab_target_invalid" {
				t.Errorf("%s unknown tab = %+v, want tab_target_invalid", tool, r.StructuredContent)
			}
		}
		sess, _ = h.env.st.GetSession(sid)
		if sess.SelectedTab != "T1" {
			t.Errorf("selection changed after invalid tab ops: %q", sess.SelectedTab)
		}
		if tabs := h.tabs(t, sid); len(tabs) != 1 {
			t.Errorf("tabs mutated by invalid close: %+v", tabs)
		}
	})
}

func harnessTabField(t *testing.T, h *harnessCtl, label, field string) any {
	t.Helper()
	b, err := os.ReadFile(h.stateFile)
	if err != nil {
		t.Fatalf("read harness state: %v", err)
	}
	var st struct {
		Spaces map[string]map[string]any `json:"spaces"`
	}
	if err := json.Unmarshal(b, &st); err != nil {
		t.Fatalf("parse harness state: %v", err)
	}
	for _, sp := range st.Spaces {
		tabs, _ := sp["tabs"].([]any)
		for _, raw := range tabs {
			tm, _ := raw.(map[string]any)
			if tm != nil && tm["label"] == label {
				return tm[field]
			}
		}
	}
	t.Fatalf("tab %q not found in harness state", label)
	return nil
}

func harnessEmulationByLabel(t *testing.T, h *harnessCtl, label string) any {
	t.Helper()
	return harnessTabField(t, h, label, "emulation")
}

func harnessIndex(log harnessLog, api string, match func(map[string]any) bool) int {
	for i, c := range log.Calls {
		if c["api"] == api && (match == nil || match(c)) {
			return i
		}
	}
	return -1
}

func harnessCdpLog(t *testing.T, h *harnessCtl) []map[string]any {
	t.Helper()
	b, err := os.ReadFile(h.stateFile)
	if err != nil {
		t.Fatalf("read harness state: %v", err)
	}
	var st struct {
		CdpLog []map[string]any `json:"cdpLog"`
	}
	if err := json.Unmarshal(b, &st); err != nil {
		t.Fatalf("parse harness state: %v", err)
	}
	return st.CdpLog
}

func cdpLogMethodsForTab(entries []map[string]any, tab string) []string {
	var out []string
	for _, c := range entries {
		if tab != "" && c["tab"] != tab {
			continue
		}
		if m, _ := c["method"].(string); m != "" {
			out = append(out, m)
		}
	}
	return out
}

func TestGeneratedScriptsEmulationHandoffAndTabScope(t *testing.T) {
	t.Run("handoff_clears_emulation_set_on_current_tab", func(t *testing.T) {
		h := newHarnessEnv(t, "")
		sid := h.callOK(t, "session_create", nil)["session_id"].(string)
		h.callOK(t, "cdp_command", map[string]any{
			"browser_session_id": sid,
			"method":             policy.CDPMethodSetDeviceMetrics,
			"params":             map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true},
		})
		if em := harnessEmulationByLabel(t, h, "p1"); em == nil {
			t.Fatalf("set did not reach the runtime: emulation state is nil")
		}
		h.callOK(t, "handoff", map[string]any{"browser_session_id": sid, "reason": "user"})
		cdpLog := harnessCdpLog(t, h)
		if len(cdpLog) < 2 {
			t.Fatalf("expected set and handoff clear cdp calls, got %+v", cdpLog)
		}
		last := cdpLog[len(cdpLog)-1]
		if last["method"] != policy.CDPMethodClearDeviceMetrics || last["tab"] != "p1" {
			t.Errorf("last cdp call before handoff = %+v, want clear on p1", last)
		}
		if em := harnessEmulationByLabel(t, h, "p1"); em != nil {
			t.Errorf("handoff did not clear emulation on the current tab: %+v", em)
		}
	})

	t.Run("handoff_skips_clear_when_current_tab_was_not_emulated", func(t *testing.T) {
		h := newHarnessEnv(t, "")
		sid := h.callOK(t, "session_create", nil)["session_id"].(string)
		h.callOK(t, "cdp_command", map[string]any{
			"browser_session_id": sid,
			"method":             policy.CDPMethodSetDeviceMetrics,
			"params":             map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true},
		})
		h.callOK(t, "tab_new", map[string]any{"browser_session_id": sid, "url": "http://127.0.0.1:18080/tab2.html?title=TAB2"})
		h.callOK(t, "handoff", map[string]any{"browser_session_id": sid, "reason": "user"})
		for _, c := range harnessCdpLog(t, h) {
			if c["method"] == policy.CDPMethodClearDeviceMetrics {
				t.Errorf("handoff cleared emulation on a non-current tab: %+v", c)
			}
		}
		if handoffIdx := harnessIndex(h.readLog(t), "task.handOff", nil); handoffIdx < 0 {
			t.Errorf("handoff did not call task.handOff: %+v", h.readLog(t).Calls)
		}
	})

	t.Run("reapplies_across_rounds_and_respects_tab_scope", func(t *testing.T) {
		h := newHarnessEnv(t, "")
		sid := h.callOK(t, "session_create", nil)["session_id"].(string)
		h.callOK(t, "cdp_command", map[string]any{
			"browser_session_id": sid,
			"method":             policy.CDPMethodSetDeviceMetrics,
			"params":             map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true},
		})
		// Each ego-browser invocation resets Emulation overrides. The next
		// snapshot round must re-apply the stored metrics before reading state.
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		log := h.readLog(t)
		setIdx := harnessIndex(log, "page.cdp", func(c map[string]any) bool {
			return c["method"] == policy.CDPMethodSetDeviceMetrics
		})
		snapIdx := harnessIndex(log, "page.snapshot", nil)
		if setIdx < 0 || snapIdx < 0 || setIdx > snapIdx {
			t.Fatalf("snapshot round missing re-applied emulation (set=%d snapshot=%d): %+v", setIdx, snapIdx, log.Calls)
		}
		params, _ := log.Calls[setIdx]["params"].(map[string]any)
		if params["width"] != float64(390) || params["height"] != float64(844) ||
			params["deviceScaleFactor"] != float64(3) || params["mobile"] != true {
			t.Errorf("re-applied emulation params = %+v", params)
		}

		// A read-only cdp query also runs under the active emulation.
		h.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid, "method": "Page.getLayoutMetrics", "params": map[string]any{}})
		log = h.readLog(t)
		setIdx = harnessIndex(log, "page.cdp", func(c map[string]any) bool {
			return c["method"] == policy.CDPMethodSetDeviceMetrics
		})
		queryIdx := harnessIndex(log, "page.cdp", func(c map[string]any) bool {
			return c["method"] == "Page.getLayoutMetrics"
		})
		if setIdx < 0 || queryIdx < 0 || setIdx > queryIdx {
			t.Errorf("read-only cdp did not run under emulation (set=%d query=%d): %+v", setIdx, queryIdx, log.Calls)
		}

		// Explicit clear drops the stored override; later rounds do not re-apply.
		h.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid, "method": policy.CDPMethodClearDeviceMetrics, "params": map[string]any{}})
		log = h.readLog(t)
		if setIdx = harnessIndex(log, "page.cdp", func(c map[string]any) bool {
			return c["method"] == policy.CDPMethodSetDeviceMetrics
		}); setIdx >= 0 {
			t.Errorf("clear round unexpectedly re-applied emulation: %+v", log.Calls)
		}
		if em := harnessEmulationByLabel(t, h, "p1"); em != nil {
			t.Errorf("explicit clear left emulation active: %+v", em)
		}
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		if cdpCalls := callsByAPI(h.readLog(t), "page.cdp"); len(cdpCalls) != 0 {
			t.Errorf("snapshot after clear still applied emulation: %+v", cdpCalls)
		}

		// Emulation is re-applied only on the tab where it was set.
		h.callOK(t, "tab_select", map[string]any{"browser_session_id": sid, "tab_id": "T1"})
		h.callOK(t, "cdp_command", map[string]any{
			"browser_session_id": sid,
			"method":             policy.CDPMethodSetDeviceMetrics,
			"params":             map[string]any{"width": 412, "height": 915, "deviceScaleFactor": 1.5, "mobile": true},
		})
		h.callOK(t, "tab_new", map[string]any{"browser_session_id": sid, "url": "http://127.0.0.1:18080/tab2.html?title=TAB2"})
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		if cdpCalls := callsByAPI(h.readLog(t), "page.cdp"); len(cdpCalls) != 0 {
			t.Errorf("snapshot on non-emulated tab applied emulation: %+v", cdpCalls)
		}
		h.callOK(t, "tab_select", map[string]any{"browser_session_id": sid, "tab_id": "T1"})
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		log = h.readLog(t)
		setIdx = harnessIndex(log, "page.cdp", func(c map[string]any) bool {
			return c["method"] == policy.CDPMethodSetDeviceMetrics
		})
		snapIdx = harnessIndex(log, "page.snapshot", nil)
		if setIdx < 0 || snapIdx < 0 || setIdx > snapIdx {
			t.Errorf("switching back to emulated tab did not re-apply before snapshot (set=%d snapshot=%d): %+v", setIdx, snapIdx, log.Calls)
		}
	})

	t.Run("default_tab_emulation_follows_actual_target", func(t *testing.T) {
		h := newHarnessEnv(t, "")
		sid := h.callOK(t, "session_create", nil)["session_id"].(string)
		// Set on the default tab (SelectedTab == ""), then explicitly select the
		// same physical tab (T1): replay, clear and handoff must follow target T1.
		h.callOK(t, "cdp_command", map[string]any{
			"browser_session_id": sid,
			"method":             policy.CDPMethodSetDeviceMetrics,
			"params":             map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true},
		})
		h.callOK(t, "tab_select", map[string]any{"browser_session_id": sid, "tab_id": "T1"})
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		log := h.readLog(t)
		setIdx := harnessIndex(log, "page.cdp", func(c map[string]any) bool {
			return c["method"] == policy.CDPMethodSetDeviceMetrics && c["tab"] == "p1"
		})
		snapIdx := harnessIndex(log, "page.snapshot", nil)
		if setIdx < 0 || snapIdx < 0 || setIdx > snapIdx {
			t.Fatalf("replay after default set + explicit select missing (set=%d snapshot=%d): %+v", setIdx, snapIdx, log.Calls)
		}

		// Switch to another tab: T1's emulation must not be applied to T2.
		h.callOK(t, "tab_new", map[string]any{"browser_session_id": sid, "url": "http://127.0.0.1:18080/tab2.html?title=TAB2"})
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		if cdpCalls := callsByAPI(h.readLog(t), "page.cdp"); len(cdpCalls) != 0 {
			t.Errorf("other tab inherited default-tab emulation: %+v", cdpCalls)
		}

		// Switching back to T1 restores its emulation.
		h.callOK(t, "tab_select", map[string]any{"browser_session_id": sid, "tab_id": "T1"})
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		log = h.readLog(t)
		setIdx = harnessIndex(log, "page.cdp", func(c map[string]any) bool {
			return c["method"] == policy.CDPMethodSetDeviceMetrics && c["tab"] == "p1"
		})
		snapIdx = harnessIndex(log, "page.snapshot", nil)
		if setIdx < 0 || snapIdx < 0 || setIdx > snapIdx {
			t.Errorf("switching back to T1 did not re-apply default-tab emulation: %+v", log.Calls)
		}

		// Handoff while T1 is current clears it.
		h.callOK(t, "handoff", map[string]any{"browser_session_id": sid, "reason": "user"})
		cdpLog := harnessCdpLog(t, h)
		if len(cdpLog) == 0 || cdpLog[len(cdpLog)-1]["method"] != policy.CDPMethodClearDeviceMetrics || cdpLog[len(cdpLog)-1]["tab"] != "p1" {
			t.Errorf("handoff after explicit select did not clear T1: %+v", cdpLog)
		}

		// Explicit clear on the same target after default set + select must stop replay.
		h2 := newHarnessEnv(t, "")
		sid2 := h2.callOK(t, "session_create", nil)["session_id"].(string)
		h2.callOK(t, "cdp_command", map[string]any{
			"browser_session_id": sid2,
			"method":             policy.CDPMethodSetDeviceMetrics,
			"params":             map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true},
		})
		h2.callOK(t, "tab_select", map[string]any{"browser_session_id": sid2, "tab_id": "T1"})
		h2.callOK(t, "snapshot", map[string]any{"browser_session_id": sid2})
		if cdpCalls := callsByAPI(h2.readLog(t), "page.cdp"); len(cdpCalls) == 0 || cdpCalls[0]["method"] != policy.CDPMethodSetDeviceMetrics {
			t.Errorf("snapshot after default set + select did not replay: %+v", cdpCalls)
		}
		h2.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid2, "method": policy.CDPMethodClearDeviceMetrics, "params": map[string]any{}})
		if em := harnessEmulationByLabel(t, h2, "p1"); em != nil {
			t.Errorf("explicit clear after default set + select left emulation active: %+v", em)
		}
		h2.callOK(t, "snapshot", map[string]any{"browser_session_id": sid2})
		if cdpCalls := callsByAPI(h2.readLog(t), "page.cdp"); len(cdpCalls) != 0 {
			t.Errorf("snapshot after explicit clear still replayed emulation: %+v", cdpCalls)
		}
	})
}

func mobileHarnessParams(full bool) map[string]any {
	p := map[string]any{
		"userAgent":      "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) Mobile/15E148",
		"acceptLanguage": "zh-CN,zh",
		"platform":       "iPhone",
	}
	if full {
		p["userAgentMetadata"] = map[string]any{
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
	}
	return p
}

func cdpMethodsInLog(log harnessLog, tab string) []string {
	var out []string
	for _, c := range callsByAPI(log, "page.cdp") {
		if tab != "" && c["tab"] != tab {
			continue
		}
		if m, _ := c["method"].(string); m != "" {
			out = append(out, m)
		}
	}
	return out
}

func TestGeneratedScriptsMobileEmulationComponents(t *testing.T) {
	t.Run("replay_order_new_tab_scope_clear_and_handoff", func(t *testing.T) {
		h := newHarnessEnv(t, "")
		sid := h.callOK(t, "session_create", nil)["session_id"].(string)
		h.callOK(t, "cdp_command", map[string]any{
			"browser_session_id": sid,
			"method":             policy.CDPMethodSetUserAgent,
			"params":             mobileHarnessParams(true),
		})
		h.callOK(t, "cdp_command", map[string]any{
			"browser_session_id": sid,
			"method":             policy.CDPMethodSetTouch,
			"params":             map[string]any{"enabled": true, "maxTouchPoints": 5},
		})
		h.callOK(t, "cdp_command", map[string]any{
			"browser_session_id": sid,
			"method":             policy.CDPMethodSetDeviceMetrics,
			"params": map[string]any{
				"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true,
				"screenWidth": 390, "screenHeight": 844,
				"screenOrientation": map[string]any{"type": "portraitPrimary", "angle": 0},
			},
		})

		// Next round replays UA -> touch -> metrics before the page op.
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		log := h.readLog(t)
		got := cdpMethodsInLog(log, "p1")
		want := []string{policy.CDPMethodSetUserAgent, policy.CDPMethodSetTouch, policy.CDPMethodSetDeviceMetrics}
		if strings.Join(got, ",") != strings.Join(want, ",") {
			t.Fatalf("replay order on p1 = %v, want %v", got, want)
		}
		cdpCalls := callsByAPI(log, "page.cdp")
		if cdpCalls[0]["params"] == nil {
			t.Fatalf("user agent replay params missing: %+v", cdpCalls[0])
		}
		uaParams, _ := cdpCalls[0]["params"].(map[string]any)
		if uaParams["userAgent"] == "" || uaParams["acceptLanguage"] != "zh-CN,zh" || uaParams["userAgentMetadata"] == nil {
			t.Errorf("replayed UA params = %+v", uaParams)
		}
		touchParams, _ := cdpCalls[1]["params"].(map[string]any)
		if touchParams["enabled"] != true || touchParams["maxTouchPoints"] != float64(5) {
			t.Errorf("replayed touch params = %+v", touchParams)
		}
		metricsParams, _ := cdpCalls[2]["params"].(map[string]any)
		ori, _ := metricsParams["screenOrientation"].(map[string]any)
		if metricsParams["width"] != float64(390) || metricsParams["height"] != float64(844) ||
			metricsParams["screenWidth"] != float64(390) || metricsParams["screenHeight"] != float64(844) ||
			ori == nil || ori["type"] != "portraitPrimary" || ori["angle"] != float64(0) {
			t.Errorf("replayed metrics params = %+v", metricsParams)
		}

		// A new tab starts from defaults; nothing is replayed on it.
		h.callOK(t, "tab_new", map[string]any{"browser_session_id": sid, "url": "http://127.0.0.1:18080/tab2.html?title=TAB2"})
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		if got := cdpMethodsInLog(h.readLog(t), "p2"); len(got) != 0 {
			t.Errorf("new tab inherited emulation: %v", got)
		}

		// Switching back to T1 restores all components.
		h.callOK(t, "tab_select", map[string]any{"browser_session_id": sid, "tab_id": "T1"})
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		if got := cdpMethodsInLog(h.readLog(t), "p1"); strings.Join(got, ",") != strings.Join(want, ",") {
			t.Errorf("replay after switching back = %v, want %v", got, want)
		}

		// Handoff clears all components on the current target in order. The
		// handoff tool performs its clear in a separate runtime round before the
		// task.handOff round, so inspect the accumulated per-round cdpLog delta.
		beforeHandoff := len(harnessCdpLog(t, h))
		h.callOK(t, "handoff", map[string]any{"browser_session_id": sid, "reason": "user"})
		handoffCdp := harnessCdpLog(t, h)[beforeHandoff:]
		gotClear := cdpLogMethodsForTab(handoffCdp, "p1")
		wantClear := []string{policy.CDPMethodSetUserAgent, policy.CDPMethodSetTouch, policy.CDPMethodClearDeviceMetrics}
		if strings.Join(gotClear, ",") != strings.Join(wantClear, ",") {
			t.Fatalf("handoff clear order = %v, want %v; entries=%+v", gotClear, wantClear, handoffCdp)
		}
		clearUAParams, _ := handoffCdp[0]["params"].(map[string]any)
		clearTouchParams, _ := handoffCdp[1]["params"].(map[string]any)
		if clearUAParams["userAgent"] != "" || clearTouchParams["enabled"] != false {
			t.Errorf("handoff clear params unexpected: %+v / %+v", clearUAParams, clearTouchParams)
		}
		if harnessTabField(t, h, "p1", "userAgent") != nil || harnessTabField(t, h, "p1", "touch") != nil || harnessTabField(t, h, "p1", "emulation") != nil {
			t.Errorf("handoff did not clear runtime state on p1")
		}
	})

	t.Run("ua_only_and_independent_component_clear", func(t *testing.T) {
		h := newHarnessEnv(t, "")
		sid := h.callOK(t, "session_create", nil)["session_id"].(string)
		h.callOK(t, "cdp_command", map[string]any{
			"browser_session_id": sid,
			"method":             policy.CDPMethodSetUserAgent,
			"params":             map[string]any{"userAgent": "SimpleMobileUA"},
		})
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		log := h.readLog(t)
		calls := callsByAPI(log, "page.cdp")
		if len(calls) != 1 || calls[0]["method"] != policy.CDPMethodSetUserAgent {
			t.Fatalf("UA-only replay calls = %+v", calls)
		}
		params, _ := calls[0]["params"].(map[string]any)
		if params["userAgent"] != "SimpleMobileUA" || params["userAgentMetadata"] != nil {
			t.Errorf("UA-only replay params = %+v", params)
		}

		// Add touch and metrics, then reset only UA: remaining two replay.
		h.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid, "method": policy.CDPMethodSetTouch, "params": map[string]any{"enabled": true, "maxTouchPoints": 3}})
		h.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid, "method": policy.CDPMethodSetDeviceMetrics, "params": map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true}})
		h.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid, "method": policy.CDPMethodSetUserAgent, "params": map[string]any{"userAgent": ""}})
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		got := cdpMethodsInLog(h.readLog(t), "p1")
		want := []string{policy.CDPMethodSetTouch, policy.CDPMethodSetDeviceMetrics}
		if strings.Join(got, ",") != strings.Join(want, ",") {
			t.Errorf("replay after UA reset = %v, want %v", got, want)
		}

		// Clear metrics: touch remains. Disable touch: nothing remains.
		h.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid, "method": policy.CDPMethodClearDeviceMetrics, "params": map[string]any{}})
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		if got := cdpMethodsInLog(h.readLog(t), "p1"); strings.Join(got, ",") != policy.CDPMethodSetTouch {
			t.Errorf("replay after metrics clear = %v, want touch only", got)
		}
		h.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid, "method": policy.CDPMethodSetTouch, "params": map[string]any{"enabled": false}})
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		if got := cdpMethodsInLog(h.readLog(t), "p1"); len(got) != 0 {
			t.Errorf("replay after all components cleared = %v, want none", got)
		}
	})

	t.Run("per_tab_profiles_are_replayed_and_cleared_separately", func(t *testing.T) {
		h := newHarnessEnv(t, "")
		sid := h.callOK(t, "session_create", nil)["session_id"].(string)
		h.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid, "method": policy.CDPMethodSetUserAgent, "params": map[string]any{"userAgent": "UA-A"}})
		h.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid, "method": policy.CDPMethodSetDeviceMetrics, "params": map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true}})
		h.callOK(t, "tab_new", map[string]any{"browser_session_id": sid, "url": "http://127.0.0.1:18080/tab2.html?title=TAB2"})
		h.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid, "method": policy.CDPMethodSetUserAgent, "params": map[string]any{"userAgent": "UA-B"}})
		h.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid, "method": policy.CDPMethodSetDeviceMetrics, "params": map[string]any{"width": 844, "height": 390, "deviceScaleFactor": 2, "mobile": true, "screenOrientation": map[string]any{"type": "landscapePrimary", "angle": 90}}})

		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		log := h.readLog(t)
		if got := cdpMethodsInLog(log, "p2"); strings.Join(got, ",") != policy.CDPMethodSetUserAgent+","+policy.CDPMethodSetDeviceMetrics {
			t.Errorf("p2 replay = %v", got)
		}
		calls := callsByAPI(log, "page.cdp")
		if len(calls) != 2 || calls[0]["tab"] != "p2" {
			t.Fatalf("p2 replay calls = %+v", calls)
		}
		uaB, _ := calls[0]["params"].(map[string]any)
		metricsB, _ := calls[1]["params"].(map[string]any)
		if uaB["userAgent"] != "UA-B" || metricsB["width"] != float64(844) || metricsB["height"] != float64(390) {
			t.Errorf("p2 replay used wrong profile: UA=%+v metrics=%+v", uaB, metricsB)
		}

		h.callOK(t, "tab_select", map[string]any{"browser_session_id": sid, "tab_id": "T1"})
		h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
		calls = callsByAPI(h.readLog(t), "page.cdp")
		if len(calls) != 2 || calls[0]["tab"] != "p1" {
			t.Fatalf("p1 replay calls = %+v", calls)
		}
		uaA, _ := calls[0]["params"].(map[string]any)
		metricsA, _ := calls[1]["params"].(map[string]any)
		if uaA["userAgent"] != "UA-A" || metricsA["width"] != float64(390) || metricsA["height"] != float64(844) {
			t.Errorf("p1 replay used wrong profile: UA=%+v metrics=%+v", uaA, metricsA)
		}

		// Handoff on p1 clears only p1's profile; p2's record remains stored.
		beforeHandoff := len(harnessCdpLog(t, h))
		h.callOK(t, "handoff", map[string]any{"browser_session_id": sid, "reason": "user"})
		handoffCdp := harnessCdpLog(t, h)[beforeHandoff:]
		if len(handoffCdp) != 2 || handoffCdp[0]["tab"] != "p1" || handoffCdp[0]["method"] != policy.CDPMethodSetUserAgent || handoffCdp[1]["method"] != policy.CDPMethodClearDeviceMetrics {
			t.Errorf("p1 handoff clear calls = %+v", handoffCdp)
		}
		if harnessTabField(t, h, "p1", "userAgent") != nil || harnessTabField(t, h, "p1", "emulation") != nil {
			t.Errorf("p1 state not cleared by handoff")
		}
	})
}

func TestGeneratedScriptsHandoffContinuesAfterComponentFailure(t *testing.T) {
	h := newHarnessEnv(t, "")
	sid := h.callOK(t, "session_create", nil)["session_id"].(string)
	h.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid, "method": policy.CDPMethodSetUserAgent, "params": map[string]any{"userAgent": "UA"}})
	h.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid, "method": policy.CDPMethodSetTouch, "params": map[string]any{"enabled": true, "maxTouchPoints": 5}})
	h.callOK(t, "cdp_command", map[string]any{"browser_session_id": sid, "method": policy.CDPMethodSetDeviceMetrics, "params": map[string]any{"width": 390, "height": 844, "deviceScaleFactor": 3, "mobile": true}})
	// Make only the UA reset fail; touch and metrics clears must still run.
	t.Setenv("HARNESS_FAIL_CDP_METHODS", policy.CDPMethodSetUserAgent)
	beforeHandoff := len(harnessCdpLog(t, h))
	res := h.call("handoff", map[string]any{"browser_session_id": sid, "reason": "user"})
	if res.IsError {
		t.Fatalf("handoff must continue after a component clear failure: %+v", res.StructuredContent)
	}
	handoffCdp := harnessCdpLog(t, h)[beforeHandoff:]
	got := cdpLogMethodsForTab(handoffCdp, "p1")
	want := []string{policy.CDPMethodSetUserAgent, policy.CDPMethodSetTouch, policy.CDPMethodClearDeviceMetrics}
	if strings.Join(got, ",") != strings.Join(want, ",") {
		t.Fatalf("clear attempts after UA failure = %v, want %v; entries=%+v", got, want, handoffCdp)
	}
	for _, call := range handoffCdp {
		if call["tab"] != "p1" {
			t.Errorf("handoff clear touched wrong tab: %+v", call)
		}
	}
	if handoffIdx := harnessIndex(h.readLog(t), "task.handOff", nil); handoffIdx < 0 {
		t.Errorf("handoff did not call task.handOff after partial clear failure")
	}

	// The target's replay record is discarded on partial failure: after resume,
	// the snapshot round must not replay any component.
	t.Setenv("HARNESS_FAIL_CDP_METHODS", "")
	rr := h.call("resume_request", map[string]any{"browser_session_id": sid, "reason": "continue"})
	aid, _ := rr.StructuredContent["approval_id"].(string)
	if aid == "" {
		t.Fatalf("resume_request: %+v", rr.StructuredContent)
	}
	if _, _, terr := h.env.mgr.DecideApproval(context.Background(), aid, true); terr != nil {
		t.Fatalf("approve: %v", terr)
	}
	h.callOK(t, "snapshot", map[string]any{"browser_session_id": sid})
	if got := cdpMethodsInLog(h.readLog(t), ""); len(got) != 0 {
		t.Errorf("emulation replayed after partial handoff clear failure: %v", got)
	}
}

func TestProfileCreateOpAgainstSanitizedRuntimeSamples(t *testing.T) {
	h := newHarnessEnv(t, "")
	ctx := context.Background()

	if _, opErr := h.adapter.RunOp(ctx, "profile_create", map[string]any{"name": "   "}, 15*time.Second, nil); opErr == nil || opErr.Code != "invalid_params" {
		t.Fatalf("profile_create empty name = %v, want invalid_params", opErr)
	}

	res, opErr := h.adapter.RunOp(ctx, "profile_create", map[string]any{"name": "QA Profile"}, 15*time.Second, nil)
	if opErr != nil {
		t.Fatalf("profile_create: %v", opErr)
	}
	created, err := session.ParseCreatedProfile(res.Data)
	if err != nil {
		t.Fatalf("ParseCreatedProfile: %v (%s)", err, res.Data)
	}
	if created.Name != "QA Profile" {
		t.Errorf("created name = %q, want QA Profile", created.Name)
	}
	if created.ID == "" || created.ID == created.Name {
		t.Errorf("created id = %q, want runtime-generated id distinct from name", created.ID)
	}
	log := h.readLog(t)
	cc := lastByAPI(t, log, "createProfile")
	if cc["name"] != "QA Profile" {
		t.Errorf("createProfile call = %+v, want name QA Profile", cc)
	}

	listRes, opErr := h.adapter.RunOp(ctx, "profiles", map[string]any{}, 15*time.Second, nil)
	if opErr != nil {
		t.Fatalf("profiles after create: %v", opErr)
	}
	profiles, err := session.ParseProfiles(listRes.Data)
	if err != nil {
		t.Fatalf("ParseProfiles: %v (%s)", err, listRes.Data)
	}
	found := false
	for _, p := range profiles {
		if p.ID == created.ID && p.Name == "QA Profile" && !p.IsDefault {
			found = true
		}
	}
	if !found {
		t.Errorf("profiles after create = %+v, missing created %+v", profiles, created)
	}

	// Old runtime without createProfile reports a dedicated unsupported code.
	t.Setenv("HARNESS_NO_CREATE_PROFILE", "1")
	if _, opErr := h.adapter.RunOp(ctx, "profile_create", map[string]any{"name": "Old Runtime"}, 15*time.Second, nil); opErr == nil || opErr.Code != "profile_create_unsupported" {
		t.Errorf("missing createProfile err = %v, want profile_create_unsupported", opErr)
	}

	// A createProfile result without an id is a protocol error.
	t.Setenv("HARNESS_NO_CREATE_PROFILE", "0")
	t.Setenv("HARNESS_CREATE_PROFILE_EMPTY_ID", "1")
	if _, opErr := h.adapter.RunOp(ctx, "profile_create", map[string]any{"name": "No Id"}, 15*time.Second, nil); opErr == nil || opErr.Code != "upstream_protocol_error" {
		t.Errorf("empty createProfile id err = %v, want upstream_protocol_error", opErr)
	}
}
