package main

import (
	"bytes"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"runtime"
	"strings"
	"testing"
	"time"
)

const sampleScript = `const __EGOMCP_OP = "click";
const __EGOMCP_ARGS = {"ref":"@1","snapshot_id":"snap_1"};
const __EGOMCP_MARKER = "__EGOMCP_RESULT__:test001";
`

func buildFakeEgo(t *testing.T) string {
	t.Helper()
	name := "fakeego"
	if runtime.GOOS == "windows" {
		name += ".exe"
	}
	bin := filepath.Join(t.TempDir(), name)
	cmd := exec.Command("go", "build", "-o", bin, ".")
	cmd.Env = append(os.Environ(), "CGO_ENABLED=0")
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("build fakeego: %v\n%s", err, out)
	}
	return bin
}

func runFakeEgo(t *testing.T, bin, script string, env ...string) (stdout, stderr string, exitCode int) {
	t.Helper()
	cmd := exec.Command(bin)
	cmd.Stdin = strings.NewReader(script)
	var outBuf, errBuf bytes.Buffer
	cmd.Stdout = &outBuf
	cmd.Stderr = &errBuf
	cmd.Env = append(os.Environ(), env...)
	err := cmd.Run()
	if err == nil {
		return outBuf.String(), errBuf.String(), 0
	}
	if ee, ok := err.(*exec.ExitError); ok {
		return outBuf.String(), errBuf.String(), ee.ExitCode()
	}
	t.Fatalf("run fakeego: %v", err)
	return "", "", -1
}

func TestFakeEgoEmitsOnStderr(t *testing.T) {
	bin := buildFakeEgo(t)

	t.Run("ok", func(t *testing.T) {
		logPath := filepath.Join(t.TempDir(), "fakeego.log")
		stdout, stderr, code := runFakeEgo(t, bin, sampleScript, "FAKEEGO_LOG="+logPath)
		if code != 0 {
			t.Fatalf("exit code = %d, want 0, stderr=%q", code, stderr)
		}
		if stdout != "" {
			t.Errorf("stdout = %q, want empty", stdout)
		}
		if !strings.Contains(stderr, "[ego-browser:notice]") {
			t.Errorf("stderr missing notice line: %q", stderr)
		}
		const marker = "__EGOMCP_RESULT__:test001"
		idx := strings.Index(stderr, marker)
		if idx < 0 {
			t.Fatalf("stderr missing marker %q: %q", marker, stderr)
		}
		line := strings.SplitN(stderr[idx+len(marker):], "\n", 2)[0]
		var got struct {
			OK   bool           `json:"ok"`
			Op   string         `json:"op"`
			Args map[string]any `json:"args"`
		}
		if err := json.Unmarshal([]byte(line), &got); err != nil {
			t.Fatalf("parse result line %q: %v", line, err)
		}
		if !got.OK || got.Op != "click" || got.Args["ref"] != "@1" || got.Args["snapshot_id"] != "snap_1" {
			t.Errorf("unexpected result: %+v", got)
		}

		logData, err := os.ReadFile(logPath)
		if err != nil {
			t.Fatalf("read FAKEEGO_LOG: %v", err)
		}
		lines := strings.Split(strings.TrimSpace(string(logData)), "\n")
		if len(lines) != 1 {
			t.Fatalf("FAKEEGO_LOG has %d lines, want 1: %q", len(lines), logData)
		}
		var entry struct {
			Op       string         `json:"op"`
			Args     map[string]any `json:"args"`
			Scenario string         `json:"scenario"`
		}
		if err := json.Unmarshal([]byte(lines[0]), &entry); err != nil {
			t.Fatalf("parse log line: %v", err)
		}
		if entry.Op != "click" || entry.Args["ref"] != "@1" || entry.Scenario != "ok" {
			t.Errorf("unexpected log entry: %+v", entry)
		}
	})

	t.Run("exit1", func(t *testing.T) {
		stdout, stderr, code := runFakeEgo(t, bin, sampleScript, "FAKEEGO_SCENARIO=exit1")
		if code != 1 {
			t.Fatalf("exit code = %d, want 1, stderr=%q", code, stderr)
		}
		if stdout != "" {
			t.Errorf("stdout = %q, want empty", stdout)
		}
		if !strings.Contains(stderr, "Error:") {
			t.Errorf("stderr missing Error: %q", stderr)
		}
		if strings.Contains(stderr, "__EGOMCP_RESULT__:test001") {
			t.Errorf("exit1 must not emit a result marker: %q", stderr)
		}
	})

	t.Run("pause", func(t *testing.T) {
		stdout, stderr, code := runFakeEgo(t, bin, sampleScript, "FAKEEGO_SCENARIO=pause")
		if code != 0 {
			t.Fatalf("exit code = %d, want 0, stderr=%q", code, stderr)
		}
		if stdout != "" {
			t.Errorf("stdout = %q, want empty", stdout)
		}
		if !strings.Contains(stderr, "Control of this task space is with the user") {
			t.Errorf("stderr missing pause text: %q", stderr)
		}
		if strings.Contains(stderr, "__EGOMCP_RESULT__:test001") {
			t.Errorf("pause must not emit a result marker: %q", stderr)
		}
	})

	t.Run("result_error", func(t *testing.T) {
		stdout, stderr, code := runFakeEgo(t, bin, sampleScript, "FAKEEGO_SCENARIO=result_error")
		if code != 0 {
			t.Fatalf("exit code = %d, want 0, stderr=%q", code, stderr)
		}
		if stdout != "" {
			t.Errorf("stdout = %q, want empty", stdout)
		}
		const marker = "__EGOMCP_RESULT__:test001"
		idx := strings.Index(stderr, marker)
		if idx < 0 {
			t.Fatalf("stderr missing marker: %q", stderr)
		}
		line := strings.SplitN(stderr[idx+len(marker):], "\n", 2)[0]
		var got struct {
			OK    bool `json:"ok"`
			Error struct {
				Code    string `json:"code"`
				Message string `json:"message"`
			} `json:"error"`
		}
		if err := json.Unmarshal([]byte(line), &got); err != nil {
			t.Fatalf("parse result line %q: %v", line, err)
		}
		if got.OK || got.Error.Code == "" || got.Error.Message == "" {
			t.Errorf("unexpected error result: %+v", got)
		}
	})

	t.Run("exit_code_override", func(t *testing.T) {
		_, _, code := runFakeEgo(t, bin, sampleScript, "FAKEEGO_SCENARIO=ok", "FAKEEGO_EXIT_CODE=7")
		if code != 7 {
			t.Fatalf("exit code = %d, want 7", code)
		}
	})

	t.Run("missing_op", func(t *testing.T) {
		_, stderr, code := runFakeEgo(t, bin, "const __EGOMCP_ARGS = {};\n")
		if code != 2 {
			t.Fatalf("exit code = %d, want 2, stderr=%q", code, stderr)
		}
		if !strings.Contains(stderr, "__EGOMCP_OP") {
			t.Errorf("stderr should explain missing __EGOMCP_OP: %q", stderr)
		}
	})
}

func waitFileContent(t *testing.T, path, want string, timeout time.Duration) {
	t.Helper()
	deadline := time.Now().Add(timeout)
	for time.Now().Before(deadline) {
		if data, err := os.ReadFile(path); err == nil && string(data) == want {
			return
		}
		time.Sleep(20 * time.Millisecond)
	}
	t.Fatalf("timed out waiting for %s to contain %q", path, want)
}

func TestFakeEgoDelayedWriteAfterExit(t *testing.T) {
	bin := buildFakeEgo(t)
	dir := t.TempDir()
	target := filepath.Join(dir, "staging", "late.bin")
	pidFile := filepath.Join(dir, "writer.pid")
	logFile := filepath.Join(dir, "writer.log")
	const script = `const __EGOMCP_OP = "download";
const __EGOMCP_ARGS = {"name":"late.bin"};
const __EGOMCP_MARKER = "__EGOMCP_RESULT__:late";
`
	// Operation under test starts once the CLI process has exited: the CLI
	// must not block on the detached writer, and the late file must not exist
	// at exit. Process cold start is intentionally outside this assertion.
	stdout, stderr, code := runFakeEgo(t, bin, script,
		"FAKEEGO_SCENARIO=delayed_write",
		"FAKEEGO_DELAY_MS=1500",
		"FAKEEGO_DELAYED_WRITE_PATH="+target,
		"FAKEEGO_DELAYED_PIDFILE="+pidFile,
		"FAKEEGO_DELAYED_LOG="+logFile,
		"FAKEEGO_DELAYED_CONTENT=late-bytes",
	)
	if code != 0 {
		t.Fatalf("exit code = %d, want 0, stderr=%q", code, stderr)
	}
	if stdout != "" {
		t.Errorf("stdout = %q, want empty", stdout)
	}
	if _, err := os.Stat(target); !os.IsNotExist(err) {
		t.Fatalf("late file already exists right after CLI exit (err=%v)", err)
	}
	if !strings.Contains(stderr, "[fakeego] delayed writer pid=") {
		t.Errorf("stderr missing delayed writer line: %q", stderr)
	}
	if _, err := os.Stat(pidFile); err != nil {
		t.Errorf("writer pid file missing: %v", err)
	}
	// Confirm the target file and the writer log independently, each within
	// its own bounded wait: the writer writes target first and the log line
	// afterwards, so observing target content does not imply the log is complete.
	waitFileContent(t, target, "late-bytes", 6*time.Second)
	entry := waitDelayedWriteLog(t, logFile, 6*time.Second)
	if !entry.OK || entry.WriterPID <= 0 || entry.Path != target || entry.Bytes != len("late-bytes") {
		t.Errorf("unexpected delayed writer log: %+v", entry)
	}
}

type delayedWriteLogEntry struct {
	WriterPID int    `json:"writer_pid"`
	Path      string `json:"path"`
	Bytes     int    `json:"bytes"`
	OK        bool   `json:"ok"`
}

// waitDelayedWriteLog waits (bounded) until the writer log contains a complete,
// parseable JSON line, returning the last successfully parsed entry.
func waitDelayedWriteLog(t *testing.T, path string, timeout time.Duration) delayedWriteLogEntry {
	t.Helper()
	deadline := time.Now().Add(timeout)
	var last []byte
	for time.Now().Before(deadline) {
		data, err := os.ReadFile(path)
		if err == nil && len(bytes.TrimSpace(data)) > 0 {
			last = data
			var entry delayedWriteLogEntry
			if json.Unmarshal([]byte(strings.TrimSpace(string(data))), &entry) == nil && entry.WriterPID > 0 {
				return entry
			}
		}
		time.Sleep(20 * time.Millisecond)
	}
	t.Fatalf("timed out waiting for complete delayed writer log %s; last=%q", path, last)
	return delayedWriteLogEntry{}
}

func TestFakeEgoLingeringChildAfterExit(t *testing.T) {
	bin := buildFakeEgo(t)
	dir := t.TempDir()
	target := filepath.Join(dir, "linger", "done.txt")
	pidFile := filepath.Join(dir, "linger.pid")
	stdout, stderr, code := runFakeEgo(t, bin, sampleScript,
		"FAKEEGO_SCENARIO=lingering_child",
		"FAKEEGO_LINGER_MS=300",
		"FAKEEGO_LINGER_PIDFILE="+pidFile,
		"FAKEEGO_LINGER_WRITE_PATH="+target,
		"FAKEEGO_LINGER_CONTENT=linger-bytes",
	)
	if code != 0 {
		t.Fatalf("exit code = %d, want 0, stderr=%q", code, stderr)
	}
	if stdout != "" {
		t.Errorf("stdout = %q, want empty", stdout)
	}
	if _, err := os.Stat(pidFile); err != nil {
		t.Errorf("lingering pid file missing: %v", err)
	}
	if !strings.Contains(stderr, "[fakeego] lingering child pid=") {
		t.Errorf("stderr missing lingering child line: %q", stderr)
	}
	waitFileContent(t, target, "linger-bytes", 4*time.Second)
}

func TestFakeEgoDelayedWriteStillWritesWhenCLIExitFails(t *testing.T) {
	bin := buildFakeEgo(t)
	dir := t.TempDir()
	target := filepath.Join(dir, "staging", "late.bin")
	const script = `const __EGOMCP_OP = "download";
const __EGOMCP_ARGS = {"name":"late.bin"};
const __EGOMCP_MARKER = "__EGOMCP_RESULT__:late";
`
	_, stderr, code := runFakeEgo(t, bin, script,
		"FAKEEGO_SCENARIO=delayed_write",
		"FAKEEGO_DELAY_MS=300",
		"FAKEEGO_EXIT_CODE=1",
		"FAKEEGO_DELAYED_WRITE_PATH="+target,
		"FAKEEGO_DELAYED_CONTENT=late-after-failure",
	)
	if code != 1 {
		t.Fatalf("exit code = %d, want 1, stderr=%q", code, stderr)
	}
	if _, err := os.Stat(target); !os.IsNotExist(err) {
		t.Fatalf("late file should not exist at CLI exit (err=%v)", err)
	}
	waitFileContent(t, target, "late-after-failure", 4*time.Second)
}

type nodeReuseTestStep struct {
	OK                bool     `json:"ok"`
	Method            string   `json:"method"`
	Selector          string   `json:"selector"`
	NodeID            *int     `json:"node_id"`
	ResolvedSelector  string   `json:"resolved_selector"`
	ReusedAcrossCalls bool     `json:"reused_across_calls"`
	EnabledDomains    []string `json:"enabled_domains"`
	Error             *struct {
		Code    string `json:"code"`
		Message string `json:"message"`
	} `json:"error"`
}

type nodeReuseTestResult struct {
	OK        bool                `json:"ok"`
	Op        string              `json:"op"`
	CallIndex int                 `json:"call_index"`
	Steps     []nodeReuseTestStep `json:"steps"`
	Error     *struct {
		Code    string `json:"code"`
		Message string `json:"message"`
	} `json:"error"`
}

func runNodeReuse(t *testing.T, bin, stateFile, argsJSON string) nodeReuseTestResult {
	t.Helper()
	script := "const __EGOMCP_OP = \"cdp\";\nconst __EGOMCP_ARGS = " + argsJSON + ";\nconst __EGOMCP_MARKER = \"__EGOMCP_RESULT__:node\";\n"
	stdout, stderr, code := runFakeEgo(t, bin, script,
		"FAKEEGO_SCENARIO=node_reuse",
		"FAKEEGO_STATE_FILE="+stateFile,
	)
	if code != 0 {
		t.Fatalf("node_reuse exit code = %d, want 0, stderr=%q", code, stderr)
	}
	if stdout != "" {
		t.Errorf("stdout = %q, want empty", stdout)
	}
	const marker = "__EGOMCP_RESULT__:node"
	idx := strings.Index(stderr, marker)
	if idx < 0 {
		t.Fatalf("stderr missing node_reuse marker: %q", stderr)
	}
	line := strings.SplitN(stderr[idx+len(marker):], "\n", 2)[0]
	var out nodeReuseTestResult
	if err := json.Unmarshal([]byte(line), &out); err != nil {
		t.Fatalf("parse node_reuse result %q: %v", line, err)
	}
	return out
}

func TestFakeEgoNodeReuseAcrossCalls(t *testing.T) {
	bin := buildFakeEgo(t)
	stateFile := filepath.Join(t.TempDir(), "node_reuse_state.json")

	// Call 1: resolve #first -> node_id 1.
	r1 := runNodeReuse(t, bin, stateFile,
		`{"steps":[{"method":"DOM.enable"},{"method":"DOM.getDocument"},{"method":"DOM.describeNode","selector":"#first"}]}`)
	if !r1.OK || r1.CallIndex != 1 || len(r1.Steps) != 3 {
		t.Fatalf("call 1 unexpected result: %+v", r1)
	}
	s1 := r1.Steps[2]
	if s1.NodeID == nil || *s1.NodeID != 1 || s1.ResolvedSelector != "#first" || s1.ReusedAcrossCalls {
		t.Errorf("call 1 step = %+v", s1)
	}

	// Call 2: a different selector gets the same node_id 1 (cross-call reuse).
	r2 := runNodeReuse(t, bin, stateFile,
		`{"steps":[{"method":"DOM.enable"},{"method":"DOM.describeNode","selector":"#second"}]}`)
	if !r2.OK || r2.CallIndex != 2 {
		t.Fatalf("call 2 unexpected result: %+v", r2)
	}
	s2 := r2.Steps[1]
	if s2.NodeID == nil || *s2.NodeID != 1 || s2.ResolvedSelector != "#second" || !s2.ReusedAcrossCalls {
		t.Errorf("call 2 step = %+v", s2)
	}

	// Call 3: passing a node id from a previous call without resolving a
	// selector in this call fails with stale_node_id.
	r3 := runNodeReuse(t, bin, stateFile,
		`{"steps":[{"method":"DOM.enable"},{"method":"DOM.describeNode","node_id":1}]}`)
	if r3.OK || r3.Error == nil || r3.Error.Code != "stale_node_id" {
		t.Errorf("call 3 = %+v, want stale_node_id", r3)
	}

	// Call 4: DOM.* requires DOM enabled within the same call.
	r4 := runNodeReuse(t, bin, stateFile,
		`{"steps":[{"method":"DOM.describeNode","selector":"#third"}]}`)
	if r4.OK || r4.Error == nil || r4.Error.Code != "domain_not_enabled" {
		t.Errorf("call 4 = %+v, want domain_not_enabled", r4)
	}

	// Call 5: a cached node id that belongs to another selector in this call
	// fails with node_id_mismatch and reports what it actually resolves to.
	r5 := runNodeReuse(t, bin, stateFile,
		`{"steps":[{"method":"DOM.enable"},{"method":"DOM.describeNode","selector":"#a"},{"method":"DOM.describeNode","selector":"#b"},{"method":"DOM.getBoxModel","selector":"#b","node_id":1}]}`)
	if r5.OK || r5.Error == nil || r5.Error.Code != "node_id_mismatch" {
		t.Errorf("call 5 = %+v, want node_id_mismatch", r5)
	}
	if last := r5.Steps[len(r5.Steps)-1]; last.ResolvedSelector != "#a" {
		t.Errorf("call 5 last step resolved_selector = %q, want #a", last.ResolvedSelector)
	}

	// Call 6: CSS.* requires DOM + CSS enabled in the same call.
	r6 := runNodeReuse(t, bin, stateFile,
		`{"steps":[{"method":"DOM.enable"},{"method":"CSS.enable"},{"method":"CSS.getComputedStyleForNode","selector":"#second"}]}`)
	if !r6.OK || len(r6.Steps) != 3 {
		t.Fatalf("call 6 unexpected result: %+v", r6)
	}
	if s6 := r6.Steps[2]; s6.NodeID == nil || *s6.NodeID != 1 || s6.ResolvedSelector != "#second" {
		t.Errorf("call 6 step = %+v", s6)
	}

	// Call 7: Performance.* requires Performance enabled; {"enable": ...} form works.
	r7 := runNodeReuse(t, bin, stateFile,
		`{"steps":[{"enable":"Performance"},{"method":"Performance.getMetrics"}]}`)
	if !r7.OK || len(r7.Steps) != 2 {
		t.Fatalf("call 7 unexpected result: %+v", r7)
	}
	if domains := r7.Steps[0].EnabledDomains; len(domains) != 1 || domains[0] != "Performance" {
		t.Errorf("call 7 enable step = %+v", r7.Steps[0])
	}

	// Call 8: single-step top-level args form.
	r8 := runNodeReuse(t, bin, stateFile,
		`{"method":"DOM.describeNode","selector":"#single"}`)
	if r8.OK || r8.Error == nil || r8.Error.Code != "domain_not_enabled" {
		t.Errorf("call 8 = %+v, want domain_not_enabled", r8)
	}

	// Call 9: CSS.enable itself requires DOM.enable first (real runtime behavior).
	r9 := runNodeReuse(t, bin, stateFile,
		`{"steps":[{"method":"CSS.enable"}]}`)
	if r9.OK || r9.Error == nil || r9.Error.Code != "domain_not_enabled" {
		t.Errorf("call 9 = %+v, want domain_not_enabled", r9)
	}
	if !strings.Contains(r9.Error.Message, "DOM") {
		t.Errorf("call 9 error should mention DOM dependency: %+v", r9.Error)
	}
}

func TestFakeEgoProfileCreate(t *testing.T) {
	bin := buildFakeEgo(t)
	stateFile := filepath.Join(t.TempDir(), "profiles.json")
	const createScript = `const __EGOMCP_OP = "profile_create";
const __EGOMCP_ARGS = {"name":"QA Profile"};
const __EGOMCP_MARKER = "__EGOMCP_RESULT__:profile";
`
	stdout, stderr, code := runFakeEgo(t, bin, createScript,
		"FAKEGO_PROFILES_STATE="+stateFile,
		"FAKEGO_PROFILE_CREATED_ID=profile-9",
	)
	if code != 0 {
		t.Fatalf("profile_create exit code = %d, stderr=%q", code, stderr)
	}
	if stdout != "" {
		t.Errorf("stdout = %q, want empty", stdout)
	}
	parse := func(stderr string) struct {
		OK   bool `json:"ok"`
		Data struct {
			ID   string `json:"id"`
			Name string `json:"name"`
		} `json:"data"`
		Error *struct {
			Code    string `json:"code"`
			Message string `json:"message"`
		} `json:"error"`
	} {
		const marker = "__EGOMCP_RESULT__:profile"
		idx := strings.Index(stderr, marker)
		if idx < 0 {
			t.Fatalf("stderr missing marker: %q", stderr)
		}
		line := strings.SplitN(stderr[idx+len(marker):], "\n", 2)[0]
		var out struct {
			OK   bool `json:"ok"`
			Data struct {
				ID   string `json:"id"`
				Name string `json:"name"`
			} `json:"data"`
			Error *struct {
				Code    string `json:"code"`
				Message string `json:"message"`
			} `json:"error"`
		}
		if err := json.Unmarshal([]byte(line), &out); err != nil {
			t.Fatalf("parse result %q: %v", line, err)
		}
		return out
	}
	created := parse(stderr)
	if !created.OK || created.Data.ID != "profile-9" || created.Data.Name != "QA Profile" {
		t.Fatalf("profile_create result = %+v", created)
	}

	const listScript = `const __EGOMCP_OP = "profiles";
const __EGOMCP_ARGS = {};
const __EGOMCP_MARKER = "__EGOMCP_RESULT__:profile";
`
	_, listStderr, listCode := runFakeEgo(t, bin, listScript, "FAKEGO_PROFILES_STATE="+stateFile)
	if listCode != 0 {
		t.Fatalf("profiles exit code = %d, stderr=%q", listCode, listStderr)
	}
	const marker = "__EGOMCP_RESULT__:profile"
	idx := strings.Index(listStderr, marker)
	if idx < 0 {
		t.Fatalf("profiles stderr missing marker: %q", listStderr)
	}
	line := strings.SplitN(listStderr[idx+len(marker):], "\n", 2)[0]
	var listed struct {
		OK   bool `json:"ok"`
		Data struct {
			Profiles []struct {
				ID        string `json:"id"`
				Name      string `json:"name"`
				IsDefault bool   `json:"isDefault"`
			} `json:"profiles"`
		} `json:"data"`
	}
	if err := json.Unmarshal([]byte(line), &listed); err != nil {
		t.Fatalf("parse profiles %q: %v", line, err)
	}
	if !listed.OK || len(listed.Data.Profiles) != 2 || listed.Data.Profiles[0].ID != "Default" {
		t.Fatalf("profiles after create = %+v", listed)
	}
	if p := listed.Data.Profiles[1]; p.ID != "profile-9" || p.Name != "QA Profile" || p.IsDefault {
		t.Errorf("created profile listed = %+v", p)
	}

	// Old runtime: structured unsupported error.
	_, unsupportedStderr, code := runFakeEgo(t, bin, createScript,
		"FAKEGO_PROFILES_STATE="+stateFile,
		"FAKEGO_PROFILE_CREATE_UNSUPPORTED=1",
	)
	if code != 0 {
		t.Fatalf("unsupported exit code = %d, stderr=%q", code, unsupportedStderr)
	}
	unsupported := parse(unsupportedStderr)
	if unsupported.OK || unsupported.Error == nil || unsupported.Error.Code != "profile_create_unsupported" {
		t.Errorf("unsupported result = %+v", unsupported)
	}

	// Empty name is rejected before persistence.
	const emptyScript = `const __EGOMCP_OP = "profile_create";
const __EGOMCP_ARGS = {"name":" "};
const __EGOMCP_MARKER = "__EGOMCP_RESULT__:profile";
`
	_, emptyStderr, _ := runFakeEgo(t, bin, emptyScript, "FAKEGO_PROFILES_STATE="+stateFile)
	empty := parse(emptyStderr)
	if empty.OK || empty.Error == nil || empty.Error.Code != "invalid_params" {
		t.Errorf("empty name result = %+v", empty)
	}
}
