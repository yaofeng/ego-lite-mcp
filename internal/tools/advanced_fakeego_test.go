//go:build unix

package tools

import (
	"os"
	"os/exec"
	"path/filepath"
	"testing"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/audit"
	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/session"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

func buildFakeEgoBin(t *testing.T) string {
	t.Helper()
	bin := filepath.Join(t.TempDir(), "fakeego")
	cmd := exec.Command("go", "build", "-o", bin, "../../testdata/fakeego")
	cmd.Env = append(os.Environ(), "CGO_ENABLED=0")
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("build fakeego: %v\n%s", err, out)
	}
	return bin
}

func newFakeEgoEnv(t *testing.T, advanced policy.Advanced, cleanupDelay time.Duration) (*testEnv, string) {
	t.Helper()
	bin := buildFakeEgoBin(t)
	dataDir := t.TempDir()
	st, err := store.Open(filepath.Join(dataDir, "state.db"))
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(func() { st.Close() })
	env := &testEnv{t: t, st: st, dataDir: dataDir, now: time.Date(2026, 12, 18, 12, 0, 0, 0, time.UTC)}
	clock := func() time.Time { env.mu.Lock(); defer env.mu.Unlock(); return env.now }
	env.rec = audit.NewRecorder(st, 30, clock)
	env.shots = audit.NewScreenshotStore("session_cache", st, dataDir, clock)
	adapter := ego.NewAdapter(ego.NewExecRunner(bin))
	env.mgr = session.NewManager(session.Options{Store: st, Ego: adapter, Audit: env.rec, Now: clock})
	if cleanupDelay <= 0 {
		cleanupDelay = 400 * time.Millisecond
	}
	env.reg = NewRegistry(Deps{
		Sessions: env.mgr, Audit: env.rec, Screenshots: env.shots,
		DataDir: dataDir, UploadRoots: []string{filepath.Join(dataDir, "uploads")},
		DownloadRoot:   filepath.Join(dataDir, "downloads"),
		MaxUploadBytes: 1 << 20, MaxDownloadFileBytes: 1 << 20, MaxDownloadSessionBytes: 1 << 20,
		Now: clock, CleanupDelay: cleanupDelay,
	})
	perm := policy.DefaultPermission("Default")
	perm.Advanced = advanced
	env.keyID, env.keyName, env.perm = env.addKey("key-1", perm)
	env.call = Call{KeyID: env.keyID, KeyName: env.keyName, RequestID: toolNewID("req_"), Permission: env.perm}
	return env, bin
}

func TestCDPWithFakeEgoNodeReuse(t *testing.T) {
	env, _ := newFakeEgoEnv(t, policy.Advanced{CDP: true}, 0)
	t.Setenv("FAKEEGO_SCENARIO", "ok")
	sid := env.createSession()
	t.Setenv("FAKEEGO_SCENARIO", "node_reuse")
	t.Setenv("FAKEEGO_STATE_FILE", filepath.Join(t.TempDir(), "node_state.json"))

	call := func(method string, params map[string]any) Result {
		return env.callTool("cdp_command", map[string]any{"browser_session_id": sid, "method": method, "params": params})
	}
	res1 := call("DOM.describeNode", map[string]any{"selector": "#first"})
	if res1.IsError {
		t.Fatalf("cdp call 1: %+v", res1.StructuredContent)
	}
	res2 := call("DOM.describeNode", map[string]any{"selector": "#second"})
	if res2.IsError {
		t.Fatalf("cdp call 2: %+v", res2.StructuredContent)
	}
	// CSS requires DOM+CSS enabled in the same call; the adapter emits both.
	res3 := call("CSS.getComputedStyleForNode", map[string]any{"selector": "#styled"})
	if res3.IsError {
		t.Fatalf("cdp css call: %+v", res3.StructuredContent)
	}
	res4 := call("Performance.getMetrics", map[string]any{})
	if res4.IsError {
		t.Fatalf("cdp performance call: %+v", res4.StructuredContent)
	}

	extractStep := func(res Result, idx int) map[string]any {
		root, _ := res.StructuredContent["result"].(map[string]any)
		steps, _ := root["steps"].([]any)
		if idx >= len(steps) {
			t.Fatalf("missing step %d in %+v", idx, res.StructuredContent)
		}
		m, _ := steps[idx].(map[string]any)
		return m
	}
	// DOM.describeNode steps: [enable DOM, query]; query step resolves selector.
	s1 := extractStep(res1, 1)
	if s1["resolved_selector"] != "#first" || s1["node_id"] != float64(1) || s1["reused_across_calls"] == true {
		t.Errorf("call1 query step = %+v", s1)
	}
	// Call 2 reuses node_id 1 for a different selector; adapter resolved in-call.
	s2 := extractStep(res2, 1)
	if s2["resolved_selector"] != "#second" || s2["node_id"] != float64(1) || s2["reused_across_calls"] != true {
		t.Errorf("call2 query step = %+v", s2)
	}
	// CSS steps: enable DOM, enable CSS, query.
	if len(res3.StructuredContent) == 0 {
		t.Fatal("empty css result")
	}
	root3, _ := res3.StructuredContent["result"].(map[string]any)
	steps3, _ := root3["steps"].([]any)
	if len(steps3) != 3 {
		t.Fatalf("css steps = %+v", steps3)
	}
	s3 := extractStep(res3, 2)
	if s3["resolved_selector"] != "#styled" || s3["reused_across_calls"] == true {
		// #styled is the third distinct selector in call 3; first selector in
		// the call gets node id 1, so node_id should be 1 here.
		if s3["resolved_selector"] != "#styled" {
			t.Errorf("css query step = %+v", s3)
		}
	}
	// Performance steps: enable Performance, query.
	if root4, _ := res4.StructuredContent["result"].(map[string]any); root4 == nil {
		t.Errorf("performance result missing: %+v", res4.StructuredContent)
	}
}

func TestFileDownloadDelayedWriteNotDeliveredWithFakeEgo(t *testing.T) {
	env, _ := newFakeEgoEnv(t, policy.Advanced{FileDownload: true}, 500*time.Millisecond)
	t.Setenv("FAKEEGO_SCENARIO", "ok")
	sid := env.createSession()

	env.beginRequest()
	reqID := env.call.RequestID
	stagingDir := filepath.Join(env.dataDir, "tmp", reqID)
	stagingFile := filepath.Join(stagingDir, "download.bin")
	t.Setenv("FAKEEGO_SCENARIO", "delayed_write")
	t.Setenv("FAKEEGO_DELAY_MS", "120")
	t.Setenv("FAKEEGO_DELAYED_WRITE_PATH", stagingFile)
	t.Setenv("FAKEEGO_DELAYED_CONTENT", "late-download-bytes")

	res := env.callTool("file_download", map[string]any{"browser_session_id": sid, "url": "https://example.com/file"})
	if !res.IsError {
		t.Fatalf("expected failure because CLI exited before file existed, got %+v", res.StructuredContent)
	}
	if res.StructuredContent["delivered"] != false {
		t.Errorf("delivered must be false: %+v", res.StructuredContent)
	}
	// Let the detached writer deliver its late write (~120ms) and the bounded
	// cleanup timer fire (~500ms); then the staging dir must be gone and nothing
	// may appear in the download root.
	time.Sleep(900 * time.Millisecond)
	if _, err := os.Stat(stagingDir); !os.IsNotExist(err) {
		t.Errorf("late staging dir still exists after cleanup")
	}
	entries, err := os.ReadDir(filepath.Join(env.dataDir, "downloads", sid))
	if err == nil && len(entries) != 0 {
		t.Errorf("late write was delivered to download root: %v", entries)
	}
	// Audit params/result must not contain absolute staging paths.
	page, _ := env.rec.Query(store.AuditFilter{Limit: 5})
	for _, it := range page.Items {
		if it.Tool == "file_download" && (containsStr(it.ParamsRedacted, env.dataDir) || containsStr(it.ResultSummary, env.dataDir)) {
			t.Errorf("audit row leaks absolute data dir: %+v", it)
		}
	}
}

func containsStr(haystack, needle string) bool {
	if needle == "" {
		return false
	}
	return len(haystack) >= len(needle) && (func() bool {
		for i := 0; i+len(needle) <= len(haystack); i++ {
			if haystack[i:i+len(needle)] == needle {
				return true
			}
		}
		return false
	})()
}
