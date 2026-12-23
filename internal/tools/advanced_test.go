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
		{"browser_session_id": sid, "method": "Runtime.evaluate", "params": map[string]any{"expression": "1"}},
		{"browser_session_id": sid, "method": "DOM.describeNode", "params": map[string]any{"nodeId": 1}},
		{"browser_session_id": sid, "method": "dom.describeNode", "params": map[string]any{"selector": "#a"}},
		{"browser_session_id": sid, "method": "DOM.describeNode", "params": map[string]any{"selector": "#a", "extra": 1}},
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
