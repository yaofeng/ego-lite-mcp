package main

import (
	"bufio"
	"bytes"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"syscall"
	"testing"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/ipc"
)

var (
	egomcpBin  string
	fakeegoBin string
)

func TestMain(m *testing.M) {
	dir, err := os.MkdirTemp("", "egomcp-test-*")
	if err != nil {
		fmt.Fprintf(os.Stderr, "mktemp: %v\n", err)
		os.Exit(1)
	}
	build := func(out, pkg string) error {
		cmd := exec.Command("go", "build", "-o", out, pkg)
		cmd.Env = append(os.Environ(), "CGO_ENABLED=0")
		if outBytes, err := cmd.CombinedOutput(); err != nil {
			return fmt.Errorf("go build %s: %v\n%s", pkg, err, outBytes)
		}
		return nil
	}
	egomcpBin = filepath.Join(dir, "egomcp")
	fakeegoBin = filepath.Join(dir, "fakeego")
	if err := build(egomcpBin, "."); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	if err := build(fakeegoBin, "../../testdata/fakeego"); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
	code := m.Run()
	_ = os.RemoveAll(dir)
	os.Exit(code)
}

type safeBuffer struct {
	mu  sync.Mutex
	buf bytes.Buffer
}

func (b *safeBuffer) Write(p []byte) (int, error) {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.Write(p)
}

func (b *safeBuffer) String() string {
	b.mu.Lock()
	defer b.mu.Unlock()
	return b.buf.String()
}

type sidecarProc struct {
	t       *testing.T
	cmd     *exec.Cmd
	stdin   io.WriteCloser
	stderr  *safeBuffer
	nextID  atomic.Uint64
	mu      sync.Mutex
	pending map[uint64]chan ipc.Response
	evMu    sync.Mutex
	events  []ipc.Event
	done    chan struct{}
	waitErr error
}

func startSidecar(t *testing.T, egoPath string) *sidecarProc {
	t.Helper()
	cmd := exec.Command(egomcpBin)
	cmd.Env = append(os.Environ(), "EGOMCP_EGO_BROWSER_PATH="+egoPath)
	stdin, err := cmd.StdinPipe()
	if err != nil {
		t.Fatalf("StdinPipe: %v", err)
	}
	stdout, err := cmd.StdoutPipe()
	if err != nil {
		t.Fatalf("StdoutPipe: %v", err)
	}
	stderr := &safeBuffer{}
	cmd.Stderr = stderr
	if err := cmd.Start(); err != nil {
		t.Fatalf("start egomcp: %v", err)
	}
	p := &sidecarProc{
		t:       t,
		cmd:     cmd,
		stdin:   stdin,
		stderr:  stderr,
		pending: make(map[uint64]chan ipc.Response),
		done:    make(chan struct{}),
	}
	go p.readLoop(stdout)
	go func() {
		p.waitErr = cmd.Wait()
		close(p.done)
	}()
	t.Cleanup(func() {
		_ = cmd.Process.Kill()
		select {
		case <-p.done:
		case <-time.After(2 * time.Second):
		}
	})
	return p
}

func (p *sidecarProc) readLoop(r io.Reader) {
	rd := bufio.NewReader(r)
	for {
		line, err := rd.ReadBytes('\n')
		trimmed := bytes.TrimSpace(line)
		if len(trimmed) > 0 {
			var probe struct {
				Event string `json:"event"`
				ID    uint64 `json:"id"`
			}
			if json.Unmarshal(trimmed, &probe) == nil && probe.Event != "" {
				var ev ipc.Event
				if json.Unmarshal(trimmed, &ev) == nil {
					p.evMu.Lock()
					p.events = append(p.events, ev)
					p.evMu.Unlock()
				}
			} else {
				var resp ipc.Response
				if json.Unmarshal(trimmed, &resp) == nil {
					p.mu.Lock()
					ch := p.pending[resp.ID]
					delete(p.pending, resp.ID)
					p.mu.Unlock()
					if ch != nil {
						ch <- resp
					}
				}
			}
		}
		if err != nil {
			return
		}
	}
}

func (p *sidecarProc) request(method string, params any, timeout time.Duration) ipc.Response {
	id := p.nextID.Add(1)
	ch := make(chan ipc.Response, 1)
	p.mu.Lock()
	p.pending[id] = ch
	p.mu.Unlock()

	var raw json.RawMessage
	if params == nil {
		raw = json.RawMessage(`{}`)
	} else {
		data, err := json.Marshal(params)
		if err != nil {
			return ipc.Response{OK: false, Error: &ipc.Error{Code: "test_encode_error", Message: err.Error()}}
		}
		raw = data
	}
	line, err := ipc.EncodeLine(ipc.Request{V: 1, ID: id, Method: method, Params: raw})
	if err != nil {
		return ipc.Response{OK: false, Error: &ipc.Error{Code: "test_encode_error", Message: err.Error()}}
	}
	if _, err := p.stdin.Write(line); err != nil {
		return ipc.Response{OK: false, Error: &ipc.Error{Code: "test_write_error", Message: err.Error()}}
	}
	select {
	case resp := <-ch:
		return resp
	case <-time.After(timeout):
		p.mu.Lock()
		delete(p.pending, id)
		p.mu.Unlock()
		return ipc.Response{OK: false, Error: &ipc.Error{Code: "test_timeout", Message: "no response for " + method}}
	}
}

func (p *sidecarProc) waitEvent(name string, timeout time.Duration) (ipc.Event, bool) {
	deadline := time.Now().Add(timeout)
	for time.Now().Before(deadline) {
		p.evMu.Lock()
		for _, ev := range p.events {
			if ev.Event == name {
				p.evMu.Unlock()
				return ev, true
			}
		}
		p.evMu.Unlock()
		time.Sleep(10 * time.Millisecond)
	}
	return ipc.Event{}, false
}

func (p *sidecarProc) waitExit(timeout time.Duration) (int, bool) {
	select {
	case <-p.done:
		if p.cmd.ProcessState == nil {
			return -1, true
		}
		return p.cmd.ProcessState.ExitCode(), true
	case <-time.After(timeout):
		return -1, false
	}
}

func decodeResult(t *testing.T, resp ipc.Response, into any) {
	t.Helper()
	if !resp.OK {
		t.Fatalf("request failed: %+v", resp.Error)
	}
	data, err := json.Marshal(resp.Result)
	if err != nil {
		t.Fatalf("marshal result: %v", err)
	}
	if err := json.Unmarshal(data, into); err != nil {
		t.Fatalf("decode result %s: %v", data, err)
	}
}

func waitPidFile(t *testing.T, path string, timeout time.Duration) int {
	t.Helper()
	deadline := time.Now().Add(timeout)
	for time.Now().Before(deadline) {
		data, err := os.ReadFile(path)
		if err == nil {
			if pid, convErr := strconv.Atoi(strings.TrimSpace(string(data))); convErr == nil && pid > 0 {
				return pid
			}
		}
		time.Sleep(15 * time.Millisecond)
	}
	t.Fatalf("timed out waiting for pid file %s; sidecar stderr=%s", path, "")
	return 0
}

func activeChildPIDs(t *testing.T, p *sidecarProc) []int {
	t.Helper()
	resp := p.request("system.status", nil, 2*time.Second)
	var status struct {
		ActiveChildren int `json:"active_children"`
		Children       []struct {
			PID int `json:"pid"`
		} `json:"children"`
	}
	decodeResult(t, resp, &status)
	pids := make([]int, 0, len(status.Children))
	for _, c := range status.Children {
		pids = append(pids, c.PID)
	}
	return pids
}

func waitActiveChildCount(t *testing.T, p *sidecarProc, want int, timeout time.Duration) []int {
	t.Helper()
	deadline := time.Now().Add(timeout)
	var last []int
	for time.Now().Before(deadline) {
		last = activeChildPIDs(t, p)
		if len(last) == want {
			return last
		}
		time.Sleep(15 * time.Millisecond)
	}
	t.Fatalf("active children = %v, want %d; stderr=%s", last, want, p.stderr.String())
	return nil
}

func processExists(pid int) bool {
	err := syscall.Kill(pid, 0)
	if err != nil && !errors.Is(err, syscall.EPERM) {
		return false
	}
	out, err := exec.Command("ps", "-o", "stat=", "-p", strconv.Itoa(pid)).Output()
	if err != nil {
		return false
	}
	stat := strings.TrimSpace(string(out))
	return stat != "" && !strings.HasPrefix(stat, "Z")
}

func waitProcessGone(t *testing.T, pid int, timeout time.Duration) {
	t.Helper()
	deadline := time.Now().Add(timeout)
	for time.Now().Before(deadline) {
		if !processExists(pid) {
			return
		}
		time.Sleep(15 * time.Millisecond)
	}
	_ = syscall.Kill(pid, syscall.SIGKILL)
	t.Errorf("process %d still exists after %s", pid, timeout)
}

type probeResultView struct {
	ExitCode  int    `json:"exit_code"`
	Duration  int64  `json:"duration_ms"`
	Paused    bool   `json:"paused"`
	TimedOut  bool   `json:"timed_out"`
	Canceled  bool   `json:"canceled"`
	Stdout    string `json:"stdout"`
	Stderr    string `json:"stderr"`
	ChildPID  int    `json:"child_pid"`
	MarkerHit bool   `json:"marker_hit"`
}

func makeProbeParams(env map[string]string, timeoutMS int) map[string]any {
	params := map[string]any{
		"op":   "probe",
		"args": map[string]any{"source": "egomcp-test"},
		"env":  env,
	}
	if timeoutMS > 0 {
		params["timeout_ms"] = timeoutMS
	}
	return params
}

func TestIPCRoundTripAndStatus(t *testing.T) {
	p := startSidecar(t, fakeegoBin)
	ev, ok := p.waitEvent("service.started", 2*time.Second)
	if !ok {
		t.Fatalf("missing service.started event; stderr=%s", p.stderr.String())
	}
	if ev.V != 1 || ev.Seq != 1 {
		t.Errorf("unexpected event envelope: %+v", ev)
	}

	resp := p.request("system.status", nil, 2*time.Second)
	var status struct {
		Version        string `json:"version"`
		PID            int    `json:"pid"`
		UptimeMs       int64  `json:"uptime_ms"`
		EgoBrowserPath string `json:"ego_browser_path"`
		ActiveChildren int    `json:"active_children"`
		Children       []any  `json:"children"`
		GoVersion      string `json:"go_version"`
	}
	decodeResult(t, resp, &status)
	if status.Version != "0.1.0-internal.1" {
		t.Errorf("version = %q, want 0.1.0-internal.1", status.Version)
	}
	if status.PID != p.cmd.Process.Pid {
		t.Errorf("pid = %d, want %d", status.PID, p.cmd.Process.Pid)
	}
	if status.EgoBrowserPath != fakeegoBin {
		t.Errorf("ego_browser_path = %q, want %q", status.EgoBrowserPath, fakeegoBin)
	}
	if status.ActiveChildren != 0 || len(status.Children) != 0 {
		t.Errorf("expected no active children, got %+v", status)
	}
	if status.UptimeMs < 0 || status.GoVersion == "" {
		t.Errorf("unexpected status fields: %+v", status)
	}

	echo := p.request("system.echo", map[string]any{"hello": "世界", "n": 3}, 2*time.Second)
	var echoed map[string]any
	decodeResult(t, echo, &echoed)
	if echoed["hello"] != "世界" || echoed["n"] != float64(3) {
		t.Errorf("echo result = %+v", echoed)
	}

	unknown := p.request("system.does_not_exist", nil, 2*time.Second)
	if unknown.OK || unknown.Error == nil || unknown.Error.Code != "method_not_found" {
		t.Errorf("unknown method response = %+v, want method_not_found", unknown)
	}

	shutdown := p.request("system.shutdown", nil, 2*time.Second)
	if !shutdown.OK {
		t.Errorf("shutdown failed: %+v", shutdown.Error)
	}
	if code, exited := p.waitExit(2 * time.Second); !exited || code != 0 {
		t.Errorf("exit code=%d exited=%v, want 0/true; stderr=%s", code, exited, p.stderr.String())
	}
}

func TestShutdownKillsChildrenAndExits(t *testing.T) {
	p := startSidecar(t, fakeegoBin)
	if _, ok := p.waitEvent("service.started", 2*time.Second); !ok {
		t.Fatalf("missing service.started event; stderr=%s", p.stderr.String())
	}
	pidFile := filepath.Join(t.TempDir(), "grandchild.pid")
	type outcome struct {
		resp ipc.Response
	}
	probeCh := make(chan outcome, 1)
	go func() {
		probeCh <- outcome{p.request("system.probe_child", makeProbeParams(map[string]string{
			"FAKEEGO_SCENARIO":           "hang",
			"FAKEEGO_HANG_MS":            "60000",
			"FAKEEGO_GRANDCHILD_PIDFILE": pidFile,
		}, 0), 10*time.Second)}
	}()

	grandPID := waitPidFile(t, pidFile, 3*time.Second)
	pids := waitActiveChildCount(t, p, 1, 3*time.Second)
	fakePID := pids[0]

	shutdown := p.request("system.shutdown", nil, 2*time.Second)
	var res struct {
		Stopping bool `json:"stopping"`
	}
	decodeResult(t, shutdown, &res)
	if !res.Stopping {
		t.Errorf("shutdown result = %+v, want stopping=true", res)
	}
	code, exited := p.waitExit(2 * time.Second)
	if !exited || code != 0 {
		t.Fatalf("sidecar exit code=%d exited=%v, want 0/true; stderr=%s", code, exited, p.stderr.String())
	}
	waitProcessGone(t, fakePID, time.Second)
	waitProcessGone(t, grandPID, time.Second)

	select {
	case out := <-probeCh:
		var pr probeResultView
		decodeResult(t, out.resp, &pr)
		if !pr.Canceled {
			t.Errorf("in-flight probe after shutdown: canceled=false, result=%+v", pr)
		}
	case <-time.After(2 * time.Second):
		t.Error("in-flight probe request never received a response")
	}
}

func TestStdinEOFExitsWithin2sAndKillsChildren(t *testing.T) {
	p := startSidecar(t, fakeegoBin)
	if _, ok := p.waitEvent("service.started", 2*time.Second); !ok {
		t.Fatalf("missing service.started event; stderr=%s", p.stderr.String())
	}
	pidFile := filepath.Join(t.TempDir(), "grandchild.pid")
	probeCh := make(chan ipc.Response, 1)
	go func() {
		probeCh <- p.request("system.probe_child", makeProbeParams(map[string]string{
			"FAKEEGO_SCENARIO":           "hang",
			"FAKEEGO_HANG_MS":            "60000",
			"FAKEEGO_GRANDCHILD_PIDFILE": pidFile,
		}, 0), 10*time.Second)
	}()

	grandPID := waitPidFile(t, pidFile, 3*time.Second)
	pids := waitActiveChildCount(t, p, 1, 3*time.Second)
	fakePID := pids[0]

	start := time.Now()
	if err := p.stdin.Close(); err != nil {
		t.Fatalf("close stdin: %v", err)
	}
	code, exited := p.waitExit(2 * time.Second)
	elapsed := time.Since(start)
	if !exited {
		t.Fatalf("sidecar did not exit within 2s of stdin EOF; stderr=%s", p.stderr.String())
	}
	if code != 0 {
		t.Errorf("sidecar exit code = %d, want 0; stderr=%s", code, p.stderr.String())
	}
	if elapsed > 2*time.Second {
		t.Errorf("sidecar took %s to exit after stdin EOF", elapsed)
	}
	waitProcessGone(t, fakePID, time.Second)
	waitProcessGone(t, grandPID, time.Second)
	select {
	case resp := <-probeCh:
		var pr probeResultView
		decodeResult(t, resp, &pr)
		if !pr.Canceled {
			t.Errorf("probe after stdin EOF: canceled=false, result=%+v", pr)
		}
	case <-time.After(time.Second):
		t.Error("in-flight probe request never received a response")
	}
}

func TestCancelChildren(t *testing.T) {
	p := startSidecar(t, fakeegoBin)
	if _, ok := p.waitEvent("service.started", 2*time.Second); !ok {
		t.Fatalf("missing service.started event; stderr=%s", p.stderr.String())
	}
	pidFile := filepath.Join(t.TempDir(), "grandchild.pid")
	probeCh := make(chan ipc.Response, 1)
	go func() {
		probeCh <- p.request("system.probe_child", makeProbeParams(map[string]string{
			"FAKEEGO_SCENARIO":           "hang",
			"FAKEEGO_HANG_MS":            "60000",
			"FAKEEGO_GRANDCHILD_PIDFILE": pidFile,
		}, 0), 10*time.Second)
	}()
	grandPID := waitPidFile(t, pidFile, 3*time.Second)
	pids := waitActiveChildCount(t, p, 1, 3*time.Second)
	fakePID := pids[0]

	cancelResp := p.request("system.cancel_children", nil, 2*time.Second)
	var cancelRes struct {
		Killed int `json:"killed"`
	}
	decodeResult(t, cancelResp, &cancelRes)
	if cancelRes.Killed != 1 {
		t.Errorf("killed = %d, want 1", cancelRes.Killed)
	}
	select {
	case resp := <-probeCh:
		var pr probeResultView
		decodeResult(t, resp, &pr)
		if !pr.Canceled || pr.TimedOut {
			t.Errorf("probe result after cancel: %+v", pr)
		}
		if pr.ExitCode != -1 {
			t.Errorf("exit_code = %d, want -1", pr.ExitCode)
		}
	case <-time.After(3 * time.Second):
		t.Fatal("probe request did not return after cancel_children")
	}
	waitProcessGone(t, fakePID, time.Second)
	waitProcessGone(t, grandPID, time.Second)
	waitActiveChildCount(t, p, 0, 2*time.Second)

	shutdown := p.request("system.shutdown", nil, 2*time.Second)
	if !shutdown.OK {
		t.Errorf("shutdown failed: %+v", shutdown.Error)
	}
	if code, exited := p.waitExit(2 * time.Second); !exited || code != 0 {
		t.Errorf("exit code=%d exited=%v, want 0/true", code, exited)
	}
}

func TestProbeTimeoutKillsTree(t *testing.T) {
	p := startSidecar(t, fakeegoBin)
	if _, ok := p.waitEvent("service.started", 2*time.Second); !ok {
		t.Fatalf("missing service.started event; stderr=%s", p.stderr.String())
	}
	pidFile := filepath.Join(t.TempDir(), "grandchild.pid")
	start := time.Now()
	resp := p.request("system.probe_child", makeProbeParams(map[string]string{
		"FAKEEGO_SCENARIO":           "hang",
		"FAKEEGO_HANG_MS":            "60000",
		"FAKEEGO_GRANDCHILD_PIDFILE": pidFile,
	}, 500), 5*time.Second)
	elapsed := time.Since(start)
	if elapsed > 5*time.Second {
		t.Errorf("probe timeout took %s", elapsed)
	}
	var pr probeResultView
	decodeResult(t, resp, &pr)
	if !pr.TimedOut || pr.Canceled {
		t.Errorf("timed_out=%v canceled=%v, want timed_out=true canceled=false (result=%+v)", pr.TimedOut, pr.Canceled, pr)
	}
	if pr.ExitCode != -1 {
		t.Errorf("exit_code = %d, want -1", pr.ExitCode)
	}
	if pr.ChildPID <= 0 {
		t.Errorf("child_pid = %d, want > 0", pr.ChildPID)
	}
	grandPID := waitPidFile(t, pidFile, 2*time.Second)
	waitProcessGone(t, pr.ChildPID, time.Second)
	waitProcessGone(t, grandPID, time.Second)
	waitActiveChildCount(t, p, 0, 2*time.Second)

	shutdown := p.request("system.shutdown", nil, 2*time.Second)
	if !shutdown.OK {
		t.Errorf("shutdown failed: %+v", shutdown.Error)
	}
	_, _ = p.waitExit(2 * time.Second)
}

func TestProbeScenarios(t *testing.T) {
	p := startSidecar(t, fakeegoBin)
	if _, ok := p.waitEvent("service.started", 2*time.Second); !ok {
		t.Fatalf("missing service.started event; stderr=%s", p.stderr.String())
	}

	t.Run("ok", func(t *testing.T) {
		resp := p.request("system.probe_child", makeProbeParams(map[string]string{"FAKEEGO_SCENARIO": "ok"}, 5000), 5*time.Second)
		var pr probeResultView
		decodeResult(t, resp, &pr)
		if pr.ExitCode != 0 || pr.Paused || pr.TimedOut || pr.Canceled {
			t.Errorf("unexpected probe result: %+v", pr)
		}
		if pr.Stdout != "" {
			t.Errorf("stdout = %q, want empty", pr.Stdout)
		}
		if !strings.Contains(pr.Stderr, "[ego-browser:notice]") || !strings.Contains(pr.Stderr, "__EGOMCP_RESULT__:probe") {
			t.Errorf("stderr missing notice/marker: %q", pr.Stderr)
		}
		if !pr.MarkerHit {
			t.Errorf("marker_hit = false, want true")
		}
	})

	t.Run("pause", func(t *testing.T) {
		resp := p.request("system.probe_child", makeProbeParams(map[string]string{"FAKEEGO_SCENARIO": "pause"}, 5000), 5*time.Second)
		var pr probeResultView
		decodeResult(t, resp, &pr)
		if pr.ExitCode != 0 {
			t.Errorf("exit_code = %d, want 0", pr.ExitCode)
		}
		if !pr.Paused {
			t.Errorf("paused = false, want true; stderr=%q", pr.Stderr)
		}
		if pr.MarkerHit {
			t.Errorf("marker_hit = true on pause, want false")
		}
	})

	t.Run("exit1", func(t *testing.T) {
		resp := p.request("system.probe_child", makeProbeParams(map[string]string{"FAKEEGO_SCENARIO": "exit1"}, 5000), 5*time.Second)
		var pr probeResultView
		decodeResult(t, resp, &pr)
		if pr.ExitCode != 1 {
			t.Errorf("exit_code = %d, want 1", pr.ExitCode)
		}
		if !strings.Contains(pr.Stderr, "Error:") {
			t.Errorf("stderr missing Error: %q", pr.Stderr)
		}
	})

	shutdown := p.request("system.shutdown", nil, 2*time.Second)
	if !shutdown.OK {
		t.Errorf("shutdown failed: %+v", shutdown.Error)
	}
	_, _ = p.waitExit(2 * time.Second)
}

func TestProbeWithoutEgoPathReturnsError(t *testing.T) {
	p := startSidecar(t, "")
	if _, ok := p.waitEvent("service.started", 2*time.Second); !ok {
		t.Fatalf("missing service.started event; stderr=%s", p.stderr.String())
	}
	resp := p.request("system.probe_child", makeProbeParams(map[string]string{"FAKEEGO_SCENARIO": "ok"}, 1000), 2*time.Second)
	if resp.OK || resp.Error == nil || resp.Error.Code != "ego_unavailable" {
		t.Errorf("response = %+v, want error ego_unavailable", resp)
	}
	_ = p.request("system.shutdown", nil, 2*time.Second)
	_, _ = p.waitExit(2 * time.Second)
}
