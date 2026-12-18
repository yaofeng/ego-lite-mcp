package main

import (
	"bytes"
	"context"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestParseMCPResponseJSONAndSSE(t *testing.T) {
	m, err := parseMCPResponse([]byte(`{"jsonrpc":"2.0","id":1,"result":{"tools":[]}}`), "application/json")
	if err != nil || m["result"] == nil {
		t.Fatalf("json parse: %v %v", m, err)
	}
	sse := "event: message\ndata: {\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"ok\":true}}\n\n"
	m, err = parseMCPResponse([]byte(sse), "text/event-stream")
	if err != nil || m["result"] == nil {
		t.Fatalf("sse parse: %v %v", m, err)
	}
	if _, err := parseMCPResponse([]byte("event: message\n\n"), "text/event-stream"); err == nil {
		t.Error("expected error for SSE without data frame")
	}
}

func TestSmokeAgainstBuiltBinaries(t *testing.T) {
	goBin, err := exec.LookPath("go")
	if err != nil {
		t.Skip("go toolchain not available to build smoke fixtures")
	}
	root, err := filepath.Abs(filepath.Join("..", ".."))
	if err != nil {
		t.Fatal(err)
	}
	tmp := t.TempDir()
	egomcp := filepath.Join(tmp, exeName("egomcp"))
	fakeego := filepath.Join(tmp, exeName("fakeego"))
	build := func(out, pkg string) error {
		ctx, cancel := context.WithTimeout(context.Background(), 60*time.Second)
		defer cancel()
		cmd := exec.CommandContext(ctx, goBin, "build", "-trimpath", "-o", out, pkg)
		cmd.Dir = root
		data, err := cmd.CombinedOutput()
		if err != nil {
			return &buildError{out: string(data), err: err}
		}
		return nil
	}
	if err := build(egomcp, "./cmd/egomcp"); err != nil {
		t.Skipf("cannot build egomcp fixture: %v", err)
	}
	if err := build(fakeego, "./testdata/fakeego"); err != nil {
		t.Skipf("cannot build fakeego fixture: %v", err)
	}

	var out bytes.Buffer
	err = runSmoke(options{
		egoMCP:     egomcp,
		egoBrowser: fakeego,
		timeout:    45 * time.Second,
		out:        &out,
	})
	if err != nil {
		t.Fatalf("runSmoke failed: %v\noutput:\n%s", err, out.String())
	}
	text := out.String()
	for _, want := range []string{"PASS  ipc.service.started", "PASS  ipc.keys.create", "PASS  mcp.tools/list", "PASS  mcp.tools/call", "PASS  ipc.keys.revoke", "ALL PASS (egosmoke)"} {
		if !strings.Contains(text, want) {
			t.Errorf("smoke output missing %q:\n%s", want, text)
		}
	}
}

type buildError struct {
	out string
	err error
}

func (e *buildError) Error() string { return e.err.Error() + ": " + e.out }

func defaultEgoMCPForTest() string {
	if exe, err := os.Executable(); err == nil {
		return filepath.Join(filepath.Dir(exe), exeName("egomcp"))
	}
	return "egomcp"
}
