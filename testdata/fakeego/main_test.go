package main

import (
	"bytes"
	"encoding/json"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
)

const sampleScript = `const __EGOMCP_OP = "click";
const __EGOMCP_ARGS = {"ref":"@1","snapshot_id":"snap_1"};
const __EGOMCP_MARKER = "__EGOMCP_RESULT__:test001";
`

func buildFakeEgo(t *testing.T) string {
	t.Helper()
	bin := filepath.Join(t.TempDir(), "fakeego")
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
