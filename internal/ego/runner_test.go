//go:build unix

package ego

import (
	"context"
	"errors"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"syscall"
	"testing"
	"time"
)

func processExists(pid int) bool {
	err := syscall.Kill(pid, 0)
	if err != nil && !errors.Is(err, syscall.EPERM) {
		return false
	}
	// A killed orphan can remain as a zombie until the system reaps it (in
	// containers PID 1 may not reap). A zombie is not a running process.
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
	if processExists(pid) {
		_ = syscall.Kill(pid, syscall.SIGKILL)
		t.Errorf("process %d still exists after %s", pid, timeout)
	}
}

func TestExecRunnerSuccess(t *testing.T) {
	bin := buildFakeEgo(t)
	r := NewExecRunner(bin)
	res, err := r.Run(context.Background(), probeScript, RunOptions{
		Marker: "__EGOMCP_RESULT__:runner",
		Env:    []string{"FAKEEGO_SCENARIO=ok"},
	})
	if err != nil {
		t.Fatalf("Run: %v", err)
	}
	if res.ExitCode != 0 || res.PauseDetected || res.TimedOut || res.Canceled {
		t.Errorf("unexpected result: %+v", res)
	}
	if len(res.Stdout) != 0 {
		t.Errorf("stdout = %q, want empty", res.Stdout)
	}
	if !strings.Contains(string(res.Stderr), "[ego-browser:notice]") {
		t.Errorf("stderr missing notice: %q", res.Stderr)
	}
	if !strings.Contains(string(res.Stderr), `__EGOMCP_RESULT__:runner{"ok":true,"op":"probe","args":{"k":"v"}}`) {
		t.Errorf("stderr missing marker result: %q", res.Stderr)
	}
	if res.DurationMs < 0 {
		t.Errorf("DurationMs = %d, want >= 0", res.DurationMs)
	}
}

func TestExecRunnerPauseDetectedEvenWithExitZero(t *testing.T) {
	bin := buildFakeEgo(t)
	r := NewExecRunner(bin)
	res, err := r.Run(context.Background(), probeScript, RunOptions{Env: []string{"FAKEEGO_SCENARIO=pause"}})
	if err != nil {
		t.Fatalf("Run: %v", err)
	}
	if res.ExitCode != 0 {
		t.Errorf("ExitCode = %d, want 0", res.ExitCode)
	}
	if !res.PauseDetected {
		t.Errorf("PauseDetected = false, want true; stderr=%q", res.Stderr)
	}
	if strings.Contains(string(res.Stderr), "__EGOMCP_RESULT__:runner") {
		t.Errorf("pause scenario must not include marker: %q", res.Stderr)
	}
}

func TestExecRunnerCapturesStdoutResult(t *testing.T) {
	bin := buildFakeEgo(t)
	r := NewExecRunner(bin)
	res, err := r.Run(context.Background(), probeScript, RunOptions{
		Marker: "__EGOMCP_RESULT__:runner",
		Env:    []string{"FAKEEGO_SCENARIO=stdout_result"},
	})
	if err != nil {
		t.Fatalf("Run: %v", err)
	}
	if res.ExitCode != 0 || res.PauseDetected {
		t.Errorf("unexpected result: %+v", res)
	}
	if !strings.Contains(string(res.Stdout), `__EGOMCP_RESULT__:runner{"ok":true,"op":"probe","args":{"k":"v"}}`) {
		t.Errorf("stdout missing marker result: %q", res.Stdout)
	}
	if !strings.Contains(string(res.Stderr), "[ego-browser:notice]") {
		t.Errorf("stderr missing notice: %q", res.Stderr)
	}
}

func TestExecRunnerPauseDetectedOnStdout(t *testing.T) {
	bin := buildFakeEgo(t)
	r := NewExecRunner(bin)
	res, err := r.Run(context.Background(), probeScript, RunOptions{Env: []string{"FAKEEGO_SCENARIO=pause_stdout"}})
	if err != nil {
		t.Fatalf("Run: %v", err)
	}
	if !res.PauseDetected {
		t.Errorf("PauseDetected = false, want true; stdout=%q", res.Stdout)
	}
	if !strings.Contains(string(res.Stdout), PauseText) {
		t.Errorf("stdout missing pause text: %q", res.Stdout)
	}
}

func TestExecRunnerNonZeroExitReportedInResult(t *testing.T) {
	bin := buildFakeEgo(t)
	r := NewExecRunner(bin)
	res, err := r.Run(context.Background(), probeScript, RunOptions{Env: []string{"FAKEEGO_SCENARIO=exit1"}})
	if err != nil {
		t.Fatalf("Run returned transport error for exit1: %v", err)
	}
	if res.ExitCode != 1 {
		t.Errorf("ExitCode = %d, want 1", res.ExitCode)
	}
	if !strings.Contains(string(res.Stderr), "Error:") {
		t.Errorf("stderr missing Error: %q", res.Stderr)
	}
}

func TestExecRunnerMissingBinary(t *testing.T) {
	r := NewExecRunner(filepath.Join(t.TempDir(), "missing-ego-browser"))
	_, err := r.Run(context.Background(), probeScript, RunOptions{})
	if err == nil {
		t.Fatal("Run with missing binary returned nil error")
	}
}

func TestExecRunnerTimeoutKillsTree(t *testing.T) {
	bin := buildFakeEgo(t)
	r := NewExecRunner(bin)
	dir := t.TempDir()
	pidFile := filepath.Join(dir, "grandchild.pid")
	readyFile := filepath.Join(dir, "ready")
	const opTimeout = 500 * time.Millisecond
	// Cold start (process launch, script read, grandchild spawn) is waited on
	// separately: the 500ms deadline under test is armed only after fakeego
	// reports ready via FAKEEGO_READY_FILE. The 800ms startup delay is longer
	// than the timeout itself, proving cold start is not counted into it.
	ctx := newReadyDeadlineContext(readyFile, opTimeout)
	res, err := r.Run(ctx, probeScript, RunOptions{
		Env: []string{
			"FAKEEGO_SCENARIO=hang",
			"FAKEEGO_HANG_MS=60000",
			"FAKEEGO_GRANDCHILD_PIDFILE=" + pidFile,
			"FAKEEGO_READY_FILE=" + readyFile,
			"FAKEEGO_STARTUP_DELAY_MS=800",
		},
	})
	if err != nil {
		t.Fatalf("Run: %v", err)
	}
	readyAt, ready := ctx.ReadyAt()
	if !ready {
		t.Fatalf("fakeego never reached ready state; ctxErr=%v result=%+v", ctx.Err(), res)
	}
	opElapsed := time.Since(readyAt)
	if !res.TimedOut || res.Canceled {
		t.Errorf("TimedOut=%v Canceled=%v (ctxErr=%v), want TimedOut=true Canceled=false", res.TimedOut, res.Canceled, ctx.Err())
	}
	if opElapsed > 5*time.Second {
		t.Errorf("timeout teardown took %s after ready, want <= 5s", opElapsed)
	}
	fakePID := pidFromStderr(t, res.Stderr)
	grandPID := waitFileInt(t, pidFile, time.Second)
	waitProcessGone(t, fakePID, time.Second)
	waitProcessGone(t, grandPID, time.Second)
}

func TestExecRunnerOptionTimeoutKillsTree(t *testing.T) {
	bin := buildFakeEgo(t)
	r := NewExecRunner(bin)
	dir := t.TempDir()
	pidFile := filepath.Join(dir, "grandchild.pid")
	readyFile := filepath.Join(dir, "ready")
	const opTimeout = 1500 * time.Millisecond
	type outcome struct {
		res RunResult
		err error
	}
	ch := make(chan outcome, 1)
	go func() {
		res, err := r.Run(context.Background(), probeScript, RunOptions{
			Timeout: opTimeout,
			Env: []string{
				"FAKEEGO_SCENARIO=hang",
				"FAKEEGO_HANG_MS=60000",
				"FAKEEGO_GRANDCHILD_PIDFILE=" + pidFile,
				"FAKEEGO_READY_FILE=" + readyFile,
			},
		})
		ch <- outcome{res, err}
	}()

	// Cold-start wait, separate from the timeout under test. If Run returns
	// first, the timeout preempted child startup and the failure says so
	// explicitly instead of surfacing as an empty stderr.
	var readyAt time.Time
	readyDeadline := time.Now().Add(coldStartWait)
	for readyAt.IsZero() {
		if _, err := os.Stat(readyFile); err == nil {
			readyAt = time.Now()
			break
		}
		select {
		case out := <-ch:
			t.Fatalf("Run returned before fakeego became ready (timed_out=%v canceled=%v): timeout %s fired during cold start",
				out.res.TimedOut, out.res.Canceled, opTimeout)
		default:
		}
		if time.Now().After(readyDeadline) {
			t.Fatalf("fakeego ready file %s did not appear within cold-start wait %s", readyFile, coldStartWait)
		}
		time.Sleep(10 * time.Millisecond)
	}

	var out outcome
	select {
	case out = <-ch:
	case <-time.After(5 * time.Second):
		t.Fatal("Run did not return within 5s after fakeego became ready")
	}
	if out.err != nil {
		t.Fatalf("Run: %v", out.err)
	}
	if !out.res.TimedOut || out.res.Canceled {
		t.Errorf("TimedOut=%v Canceled=%v, want TimedOut=true Canceled=false; result=%+v", out.res.TimedOut, out.res.Canceled, out.res)
	}
	if elapsed := time.Since(readyAt); elapsed > 5*time.Second {
		t.Errorf("timeout teardown took %s after ready, want <= 5s", elapsed)
	}
	fakePID := pidFromStderr(t, out.res.Stderr)
	grandPID := waitFileInt(t, pidFile, time.Second)
	waitProcessGone(t, fakePID, time.Second)
	waitProcessGone(t, grandPID, time.Second)
}

func TestExecRunnerCancelKillsTree(t *testing.T) {
	bin := buildFakeEgo(t)
	r := NewExecRunner(bin)
	pidFile := filepath.Join(t.TempDir(), "grandchild.pid")
	ctx, cancel := context.WithCancel(context.Background())
	defer cancel()

	type outcome struct {
		res RunResult
		err error
	}
	ch := make(chan outcome, 1)
	go func() {
		res, err := r.Run(ctx, probeScript, RunOptions{
			Env: []string{"FAKEEGO_SCENARIO=hang", "FAKEEGO_HANG_MS=60000", "FAKEEGO_GRANDCHILD_PIDFILE=" + pidFile},
		})
		ch <- outcome{res, err}
	}()
	grandPID := waitFileInt(t, pidFile, coldStartWait)
	cancel()
	select {
	case out := <-ch:
		if out.err != nil {
			t.Fatalf("Run: %v", out.err)
		}
		if !out.res.Canceled || out.res.TimedOut {
			t.Errorf("Canceled=%v TimedOut=%v, want Canceled=true TimedOut=false", out.res.Canceled, out.res.TimedOut)
		}
		fakePID := pidFromStderr(t, out.res.Stderr)
		waitProcessGone(t, fakePID, time.Second)
	case <-time.After(3 * time.Second):
		t.Fatal("Run did not return after cancel")
	}
	waitProcessGone(t, grandPID, time.Second)
}

func TestExecRunnerKillAll(t *testing.T) {
	bin := buildFakeEgo(t)
	r := NewExecRunner(bin)
	pidFile := filepath.Join(t.TempDir(), "grandchild.pid")

	type outcome struct {
		res RunResult
		err error
	}
	ch := make(chan outcome, 1)
	go func() {
		res, err := r.Run(context.Background(), probeScript, RunOptions{
			Env: []string{"FAKEEGO_SCENARIO=hang", "FAKEEGO_HANG_MS=60000", "FAKEEGO_GRANDCHILD_PIDFILE=" + pidFile},
		})
		ch <- outcome{res, err}
	}()
	grandPID := waitFileInt(t, pidFile, coldStartWait)
	r.KillAll()
	select {
	case out := <-ch:
		if out.err != nil {
			t.Fatalf("Run: %v", out.err)
		}
		if !out.res.Canceled {
			t.Errorf("Canceled = false after KillAll; result=%+v", out.res)
		}
		fakePID := pidFromStderr(t, out.res.Stderr)
		waitProcessGone(t, fakePID, time.Second)
	case <-time.After(3 * time.Second):
		t.Fatal("Run did not return after KillAll")
	}
	waitProcessGone(t, grandPID, time.Second)
}

func TestExecRunnerConcurrentFour(t *testing.T) {
	bin := buildFakeEgo(t)
	r := NewExecRunner(bin)
	var wg sync.WaitGroup
	errs := make(chan error, 4)
	for i := 0; i < 4; i++ {
		wg.Add(1)
		go func() {
			defer wg.Done()
			res, err := r.Run(context.Background(), probeScript, RunOptions{
				Timeout: coldStartWait,
				Env:     []string{"FAKEEGO_SCENARIO=ok"},
			})
			if err != nil {
				errs <- err
				return
			}
			if res.ExitCode != 0 || !strings.Contains(string(res.Stderr), "__EGOMCP_RESULT__:runner") {
				errs <- errors.New("unexpected concurrent result: " + string(res.Stderr))
			}
		}()
	}
	wg.Wait()
	close(errs)
	for err := range errs {
		t.Error(err)
	}
}

func TestExecRunnerDelayedWriteSurvivesProcessTreeKill(t *testing.T) {
	bin := buildFakeEgo(t)
	r := NewExecRunner(bin)
	dir := t.TempDir()
	target := filepath.Join(dir, "staging", "late.bin")
	pidFile := filepath.Join(dir, "writer.pid")
	res, err := r.Run(context.Background(), probeScript, RunOptions{
		// Safety bound only; delayed_write exits promptly and the delayed
		// write timing is handled below after Run returns.
		Timeout: coldStartWait,
		Env: []string{
			"FAKEEGO_SCENARIO=delayed_write",
			"FAKEEGO_DELAY_MS=600",
			"FAKEEGO_DELAYED_WRITE_PATH=" + target,
			"FAKEEGO_DELAYED_PIDFILE=" + pidFile,
			"FAKEEGO_DELAYED_CONTENT=late-bytes",
		},
	})
	if err != nil {
		t.Fatalf("Run: %v", err)
	}
	if res.ExitCode != 0 || res.TimedOut || res.Canceled {
		t.Fatalf("unexpected result: %+v", res)
	}
	if _, err := os.Stat(target); !os.IsNotExist(err) {
		t.Fatalf("late file must not exist immediately after CLI exit (err=%v)", err)
	}
	writerPID := waitFileInt(t, pidFile, coldStartWait)
	// Normal completion must not terminate surviving descendants: even a
	// writer that escaped the process group completes its late write (the
	// hazard the download staging/atomic-delivery flow has to defend against).
	deadline := time.Now().Add(4 * time.Second)
	for {
		if data, err := os.ReadFile(target); err == nil {
			if string(data) != "late-bytes" {
				t.Fatalf("late file content = %q, want late-bytes", data)
			}
			break
		}
		if time.Now().After(deadline) {
			t.Fatalf("delayed write never appeared (writer pid=%d)", writerPID)
		}
		time.Sleep(20 * time.Millisecond)
	}
	waitProcessGone(t, writerPID, 2*time.Second)
}

func TestExecRunnerLingeringChildInheritedPipes(t *testing.T) {
	bin := buildFakeEgo(t)
	r := NewExecRunner(bin)
	dir := t.TempDir()
	target := filepath.Join(dir, "linger", "done.txt")
	pidFile := filepath.Join(dir, "linger.pid")
	res, err := r.Run(context.Background(), probeScript, RunOptions{
		Timeout: coldStartWait,
		Env: []string{
			"FAKEEGO_SCENARIO=lingering_child",
			"FAKEEGO_LINGER_MS=3000",
			"FAKEEGO_LINGER_PIDFILE=" + pidFile,
			"FAKEEGO_LINGER_WRITE_PATH=" + target,
			"FAKEEGO_LINGER_CONTENT=survived",
		},
	})
	if err != nil {
		t.Fatalf("Run: %v", err)
	}
	if res.ExitCode != 0 || res.TimedOut || res.Canceled {
		t.Fatalf("unexpected result: %+v", res)
	}
	if !strings.Contains(string(res.Stderr), "__EGOMCP_RESULT__:runner") {
		t.Fatalf("stderr missing success marker: %q", res.Stderr)
	}
	childPID := waitFileInt(t, pidFile, time.Second)
	// The child inherits stdout/stderr and stays in the CLI's process group,
	// so it used to (a) trigger ErrWaitDelay when the CLI exited and (b) be
	// killed by Close on normal completion. It must survive and complete.
	waitFileContent(t, target, "survived", 6*time.Second)
	waitProcessGone(t, childPID, 3*time.Second)
}
