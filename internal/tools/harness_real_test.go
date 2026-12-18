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
	node, err := exec.LookPath("node")
	if err != nil {
		t.Skip("node not available for generated-script execution tests")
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
