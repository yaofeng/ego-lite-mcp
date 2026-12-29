//go:build unix

package ego

import (
	"context"
	"encoding/json"
	"errors"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestRenderScriptEscapesInjection(t *testing.T) {
	payload := "'); process.exit(1);// ${process.exit(1)} \"quoted\" \nconst __EGOMCP_MARKER = \"evil\";\u2028\u2029"
	op := "navigate"
	script, marker := RenderScript(op, map[string]any{"url": payload, "nested": map[string]any{"x": payload}})
	_, marker2 := RenderScript(op, map[string]any{"url": payload})
	if marker == marker2 {
		t.Fatal("marker must be unique per call")
	}
	if !strings.HasPrefix(marker, "__EGOMCP_RESULT__:") {
		t.Errorf("marker = %q", marker)
	}

	// Exactly three const prelude lines; injected newlines/content cannot add more.
	constLines := 0
	var opLine, argsLine, markerLine string
	for _, line := range strings.Split(script, "\n") {
		if strings.HasPrefix(line, "const __EGOMCP_") {
			constLines++
			switch {
			case strings.HasPrefix(line, "const __EGOMCP_OP = "):
				opLine = line
			case strings.HasPrefix(line, "const __EGOMCP_ARGS = "):
				argsLine = line
			case strings.HasPrefix(line, "const __EGOMCP_MARKER = "):
				markerLine = line
			}
		}
	}
	if constLines != 3 {
		t.Fatalf("const prelude lines = %d, want 3", constLines)
	}
	if strings.Contains(script, payload) {
		t.Fatal("raw payload must not be embedded verbatim")
	}
	if strings.ContainsRune(script, '\u2028') || strings.ContainsRune(script, '\u2029') {
		t.Fatal("raw U+2028/U+2029 must be escaped")
	}
	if !strings.Contains(script, "\\u2028") || !strings.Contains(script, "\\u2029") {
		t.Fatal("expected escaped U+2028/U+2029 sequences")
	}

	parseLit := func(line, prefix string) string {
		t.Helper()
		lit := strings.TrimSuffix(strings.TrimPrefix(line, prefix), ";")
		return lit
	}
	var gotOp string
	if err := json.Unmarshal([]byte(parseLit(opLine, "const __EGOMCP_OP = ")), &gotOp); err != nil || gotOp != op {
		t.Fatalf("op literal = %q (err=%v), want %q", gotOp, err, op)
	}
	var gotArgs map[string]any
	if err := json.Unmarshal([]byte(parseLit(argsLine, "const __EGOMCP_ARGS = ")), &gotArgs); err != nil {
		t.Fatalf("args literal invalid: %v", err)
	}
	if gotArgs["url"] != payload {
		t.Errorf("args.url did not round-trip:\n got: %q\nwant: %q", gotArgs["url"], payload)
	}
	nested, _ := gotArgs["nested"].(map[string]any)
	if nested["x"] != payload {
		t.Errorf("nested payload did not round-trip")
	}
	var gotMarker string
	if err := json.Unmarshal([]byte(parseLit(markerLine, "const __EGOMCP_MARKER = ")), &gotMarker); err != nil || gotMarker != marker {
		t.Fatalf("marker literal = %q (err=%v), want %q", gotMarker, err, marker)
	}
	// No injected executable statement line.
	for _, line := range strings.Split(script, "\n") {
		if strings.TrimSpace(line) == "console.log('pwned')" || strings.TrimSpace(line) == "process.exit(1)" {
			t.Fatalf("injected statement line found: %q", line)
		}
	}
}

func TestParseResult(t *testing.T) {
	marker := "__EGOMCP_RESULT__:mine"
	t.Run("success_with_notice", func(t *testing.T) {
		stderr := "[ego-browser:notice] update available\n" + marker + `{"ok":true,"data":{"x":1}}` + "\n"
		res, err := ParseResult([]byte(stderr), marker)
		if err != nil {
			t.Fatalf("ParseResult: %v", err)
		}
		if !res.OK || res.PauseDetected || string(res.Data) != `{"x":1}` {
			t.Errorf("unexpected result: %+v data=%s", res, res.Data)
		}
	})
	t.Run("structured_error_exit0", func(t *testing.T) {
		stderr := marker + `{"ok":false,"error":{"code":"ElementResolutionError","message":"not found"}}` + "\n"
		res, err := ParseResult([]byte(stderr), marker)
		if err != nil {
			t.Fatalf("ParseResult: %v", err)
		}
		if res.OK || res.Error == nil || res.Error.Code != "ElementResolutionError" {
			t.Errorf("unexpected result: %+v", res)
		}
	})
	t.Run("pause_text_without_marker", func(t *testing.T) {
		stderr := "[ego-browser:notice] x\n" + fullPauseLike() + "\n"
		res, err := ParseResult([]byte(stderr), marker)
		if err != nil {
			t.Fatalf("ParseResult: %v", err)
		}
		if !res.PauseDetected {
			t.Errorf("PauseDetected = false, want true")
		}
	})
	t.Run("no_marker_no_pause", func(t *testing.T) {
		_, err := ParseResult([]byte("[ego-browser:notice] nothing\n"), marker)
		oe, ok := err.(*OpError)
		if !ok || oe.Code != "upstream_protocol_error" {
			t.Errorf("err = %v, want upstream_protocol_error", err)
		}
	})
	t.Run("bad_json_after_marker", func(t *testing.T) {
		_, err := ParseResult([]byte(marker+"{not-json}\n"), marker)
		oe, ok := err.(*OpError)
		if !ok || oe.Code != "upstream_protocol_error" {
			t.Errorf("err = %v, want upstream_protocol_error", err)
		}
	})
	t.Run("multiple_markers_only_own", func(t *testing.T) {
		stderr := "__EGOMCP_RESULT__:other{\"ok\":false,\"broken\"\n" +
			marker + `{"ok":true,"data":{"mine":true}}` + "\n"
		res, err := ParseResult([]byte(stderr), marker)
		if err != nil {
			t.Fatalf("ParseResult: %v", err)
		}
		if !res.OK || string(res.Data) != `{"mine":true}` {
			t.Errorf("unexpected result: %+v", res)
		}
		// Only another call's marker present -> protocol error.
		_, err = ParseResult([]byte("__EGOMCP_RESULT__:other{\"ok\":true}\n"), marker)
		if err == nil {
			t.Errorf("foreign marker must not satisfy this call")
		}
	})
}

func fullPauseLike() string {
	return PauseText + "\nThis is a hard stop, not an obstacle to route around — do not retry and do not take control back on your own."
}

// TestParseOutput covers ego-browser 0.6.6, which writes script console.log
// output to stdout while keeping its own notices on stderr.
func TestParseOutput(t *testing.T) {
	marker := "__EGOMCP_RESULT__:mine"
	t.Run("marker_in_stdout_with_stderr_notice", func(t *testing.T) {
		stdout := "some script output\n" + marker + `{"ok":true,"data":{"profiles":[]}}` + "\n"
		stderr := "[ego-browser:notice] update available\n"
		res, err := ParseOutput([]byte(stdout), []byte(stderr), marker)
		if err != nil {
			t.Fatalf("ParseOutput: %v", err)
		}
		if !res.OK || res.PauseDetected || string(res.Data) != `{"profiles":[]}` {
			t.Errorf("unexpected result: %+v data=%s", res, res.Data)
		}
	})
	t.Run("marker_in_stderr_legacy_layout", func(t *testing.T) {
		stdout := ""
		stderr := marker + `{"ok":true,"data":{"x":2}}` + "\n"
		res, err := ParseOutput([]byte(stdout), []byte(stderr), marker)
		if err != nil || !res.OK || string(res.Data) != `{"x":2}` {
			t.Fatalf("res=%+v err=%v", res, err)
		}
	})
	t.Run("structured_error_on_stdout", func(t *testing.T) {
		stdout := marker + `{"ok":false,"error":{"code":"fake_error","message":"boom"}}` + "\n"
		res, err := ParseOutput([]byte(stdout), []byte("[ego-browser:notice] x\n"), marker)
		if err != nil {
			t.Fatalf("ParseOutput: %v", err)
		}
		if res.OK || res.Error == nil || res.Error.Code != "fake_error" {
			t.Errorf("unexpected result: %+v", res)
		}
	})
	t.Run("marker_wins_over_pause_text_in_other_stream", func(t *testing.T) {
		stdout := marker + `{"ok":true,"data":{"x":3}}` + "\n"
		stderr := fullPauseLike() + "\n"
		res, err := ParseOutput([]byte(stdout), []byte(stderr), marker)
		if err != nil {
			t.Fatalf("ParseOutput: %v", err)
		}
		if res.PauseDetected || !res.OK || string(res.Data) != `{"x":3}` {
			t.Errorf("marker must win over pause text: %+v", res)
		}
	})
	t.Run("pause_text_on_stdout", func(t *testing.T) {
		res, err := ParseOutput([]byte(fullPauseLike()+"\n"), []byte("[ego-browser:notice] x\n"), marker)
		if err != nil {
			t.Fatalf("ParseOutput: %v", err)
		}
		if !res.PauseDetected {
			t.Errorf("PauseDetected = false, want true")
		}
	})
	t.Run("no_marker_anywhere", func(t *testing.T) {
		_, err := ParseOutput([]byte("stdout noise\n"), []byte("[ego-browser:notice] nothing\n"), marker)
		oe, ok := err.(*OpError)
		if !ok || oe.Code != "upstream_protocol_error" {
			t.Errorf("err = %v, want upstream_protocol_error", err)
		}
	})
}

func TestAdapterRunOp(t *testing.T) {
	bin := buildFakeEgo(t)
	adapter := NewAdapter(NewExecRunner(bin))
	ctx := context.Background()

	t.Run("ok_with_data", func(t *testing.T) {
		res, opErr := adapter.RunOp(ctx, "probe", map[string]any{
			"k":           "v",
			"__fake_data": map[string]any{"value": 42},
		}, 30*time.Second, []string{"FAKEEGO_SCENARIO=ok"})
		if opErr != nil {
			t.Fatalf("RunOp: %v", opErr)
		}
		if res.HandedOff() || res.ExitCode != 0 {
			t.Errorf("unexpected result: %+v", res)
		}
		if string(res.Data) != `{"value":42}` {
			t.Errorf("data = %s", res.Data)
		}
	})
	t.Run("structured_error", func(t *testing.T) {
		_, opErr := adapter.RunOp(ctx, "probe", map[string]any{}, 30*time.Second, []string{"FAKEEGO_SCENARIO=result_error"})
		if opErr == nil || opErr.Code != "fake_error" {
			t.Errorf("opErr = %v, want fake_error", opErr)
		}
	})
	t.Run("exit1", func(t *testing.T) {
		_, opErr := adapter.RunOp(ctx, "probe", map[string]any{}, 30*time.Second, []string{"FAKEEGO_SCENARIO=exit1"})
		if opErr == nil || opErr.Code != "upstream_error" {
			t.Errorf("opErr = %v, want upstream_error", opErr)
		}
	})
	t.Run("pause_handoff", func(t *testing.T) {
		res, opErr := adapter.RunOp(ctx, "click", map[string]any{"selector": "#a"}, 30*time.Second, []string{"FAKEEGO_SCENARIO=pause"})
		if opErr != nil {
			t.Fatalf("pause should not be an adapter error: %v", opErr)
		}
		if !res.HandedOff() {
			t.Errorf("HandedOff = false, result=%+v", res)
		}
	})
	t.Run("ownership_user_handoff", func(t *testing.T) {
		res, opErr := adapter.RunOp(ctx, "click", map[string]any{"selector": "#a"}, 30*time.Second, []string{"FAKEEGO_SCENARIO=ownership_user"})
		if opErr != nil {
			t.Fatalf("RunOp: %v", opErr)
		}
		if !res.HandedOff() || res.Ownership != "agentDelegatedToUser" {
			t.Errorf("expected ownership user handoff, got %+v", res)
		}
	})
	t.Run("stdout_result_0606", func(t *testing.T) {
		res, opErr := adapter.RunOp(ctx, "profiles", map[string]any{"__fake_data": map[string]any{"profiles": []any{map[string]any{"id": "p1", "name": "P1"}}}}, 30*time.Second, []string{"FAKEEGO_SCENARIO=stdout_result"})
		if opErr != nil {
			t.Fatalf("RunOp: %v", opErr)
		}
		if res.ExitCode != 0 || res.HandedOff() {
			t.Errorf("unexpected result: %+v", res)
		}
		if string(res.Data) != `{"profiles":[{"id":"p1","name":"P1"}]}` {
			t.Errorf("data = %s", res.Data)
		}
	})
	t.Run("pause_handoff_on_stdout", func(t *testing.T) {
		res, opErr := adapter.RunOp(ctx, "click", map[string]any{"selector": "#a"}, 30*time.Second, []string{"FAKEEGO_SCENARIO=pause_stdout"})
		if opErr != nil {
			t.Fatalf("pause should not be an adapter error: %v", opErr)
		}
		if !res.HandedOff() {
			t.Errorf("HandedOff = false, result=%+v", res)
		}
	})
	t.Run("missing_binary", func(t *testing.T) {
		bad := NewAdapter(NewExecRunner("/nonexistent/ego-browser"))
		_, opErr := bad.RunOp(ctx, "probe", nil, 5*time.Second, nil)
		if opErr == nil || opErr.Code != "upstream_unavailable" {
			t.Errorf("opErr = %v, want upstream_unavailable", opErr)
		}
	})
	t.Run("inherited_stdio_pipe_success", func(t *testing.T) {
		dir := t.TempDir()
		res, opErr := adapter.RunOp(ctx, "probe", map[string]any{"k": "v"}, 15*time.Second, []string{
			"FAKEEGO_SCENARIO=lingering_child",
			"FAKEEGO_LINGER_MS=2500",
			"FAKEEGO_LINGER_WRITE_PATH=" + filepath.Join(dir, "late.txt"),
		})
		if opErr != nil {
			t.Fatalf("RunOp: %v, want success despite lingering child holding stdio pipes", opErr)
		}
		if res.ExitCode != 0 {
			t.Errorf("ExitCode = %d, want 0", res.ExitCode)
		}
	})
}

func TestDoctor(t *testing.T) {
	bin := buildFakeEgo(t)
	runner := NewExecRunner(bin)
	ctx := context.Background()

	t.Run("compatible", func(t *testing.T) {
		t.Setenv("EGOMCP_DISK_VERSION", "")
		rep := Doctor(ctx, runner, bin)
		if !rep.Compatible || !rep.CLIAvailable || !rep.ProbeOK || !rep.SkillCompatible {
			t.Fatalf("expected compatible, got %+v", rep)
		}
		if rep.RunVersion == "" || rep.SkillVersion == "" {
			t.Errorf("versions missing: %+v", rep)
		}
		if len(rep.Warnings) != 0 {
			t.Errorf("unexpected warnings: %v", rep.Warnings)
		}
	})
	t.Run("disk_runtime_mismatch_warning", func(t *testing.T) {
		t.Setenv("FAKEEGO_VERSION", "0.6.5.30")
		t.Setenv("EGOMCP_DISK_VERSION", "0.6.5.32")
		rep := Doctor(ctx, runner, bin)
		if !rep.Compatible {
			t.Errorf("mismatch should warn but stay compatible: %+v", rep)
		}
		found := false
		for _, w := range rep.Warnings {
			if strings.Contains(w, "differs") {
				found = true
			}
		}
		if !found {
			t.Errorf("expected version mismatch warning, got %v", rep.Warnings)
		}
	})
	t.Run("skill_outdated", func(t *testing.T) {
		t.Setenv("EGOMCP_DISK_VERSION", "")
		t.Setenv("FAKEEGO_SKILL_VERSION", "v2.0.0")
		rep := Doctor(ctx, runner, bin)
		if rep.SkillCompatible || rep.Compatible {
			t.Errorf("old skill must be incompatible: %+v", rep)
		}
	})
	t.Run("missing_cli", func(t *testing.T) {
		rep := Doctor(ctx, runner, "/nonexistent/ego-browser")
		if rep.CLIAvailable || rep.Compatible {
			t.Errorf("missing CLI must be incompatible: %+v", rep)
		}
		if len(rep.Warnings) == 0 {
			t.Errorf("expected warning for missing CLI")
		}
	})
	t.Run("probe_failure", func(t *testing.T) {
		t.Setenv("EGOMCP_DISK_VERSION", "")
		t.Setenv("FAKEEGO_SKILL_VERSION", "")
		t.Setenv("FAKEEGO_SCENARIO", "exit1")
		rep := Doctor(ctx, runner, bin)
		if rep.ProbeOK || rep.Compatible {
			t.Errorf("probe failure must make doctor incompatible: %+v", rep)
		}
	})
	var _ = errors.New
}
