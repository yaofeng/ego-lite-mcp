//go:build windows

package ego

import (
	"context"
	"path/filepath"
	"strings"
	"syscall"
	"testing"
	"time"

	"golang.org/x/sys/windows"
)

func processExists(pid int) bool {
	handle, err := windows.OpenProcess(
		windows.PROCESS_QUERY_LIMITED_INFORMATION|windows.SYNCHRONIZE,
		false,
		uint32(pid),
	)
	if err != nil {
		return false
	}
	defer windows.CloseHandle(handle)
	event, err := windows.WaitForSingleObject(handle, 0)
	if err != nil {
		return false
	}
	return event == uint32(syscall.WAIT_TIMEOUT)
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
		if handle, err := windows.OpenProcess(windows.PROCESS_TERMINATE, false, uint32(pid)); err == nil {
			_ = windows.TerminateProcess(handle, 1)
			_ = windows.CloseHandle(handle)
		}
		t.Errorf("process %d still exists after %s", pid, timeout)
	}
}

// TestExecRunnerLingeringChildInheritedPipesWindows verifies that a successful
// CLI call is not misreported as upstream_unavailable when a descendant keeps
// the inherited stdout/stderr pipes open, and that the descendant survives the
// CLI's normal completion. Before the fix, cmd.Wait returned ErrWaitDelay and
// proc.Close's kill-on-close Job handle terminated the child.
func TestExecRunnerLingeringChildInheritedPipesWindows(t *testing.T) {
	bin := buildFakeEgo(t)
	dir := t.TempDir()
	target := filepath.Join(dir, "linger", "done.txt")
	pidFile := filepath.Join(dir, "linger.pid")
	res, opErr := NewAdapter(NewExecRunner(bin)).RunOp(
		context.Background(),
		"probe",
		map[string]any{"k": "v"},
		15*time.Second,
		[]string{
			"FAKEEGO_SCENARIO=lingering_child",
			// Ensure the CLI is assigned to the Job before it spawns the child.
			"FAKEEGO_STARTUP_DELAY_MS=200",
			"FAKEEGO_LINGER_MS=3000",
			"FAKEEGO_LINGER_PIDFILE=" + pidFile,
			"FAKEEGO_LINGER_WRITE_PATH=" + target,
			"FAKEEGO_LINGER_CONTENT=survived",
		},
	)
	if opErr != nil {
		t.Fatalf("RunOp: %v, want success despite lingering child holding stdio pipes", opErr)
	}
	if res.ExitCode != 0 || res.HandedOff() {
		t.Fatalf("unexpected result: %+v", res)
	}
	if !strings.Contains(res.Stderr, "__EGOMCP_RESULT__:") {
		t.Fatalf("stderr missing success marker: %q", res.Stderr)
	}
	childPID := waitFileInt(t, pidFile, 2*time.Second)
	// The child stays in the CLI's Job (no breakaway flags) and must survive
	// normal completion long enough to finish its delayed write.
	waitFileContent(t, target, "survived", 8*time.Second)
	waitProcessGone(t, childPID, 4*time.Second)
}

// TestExecRunnerDelayedWriteSurvivesNormalExitWindows covers the fakeego
// delayed writer whose DETACHED_PROCESS|CREATE_NEW_PROCESS_GROUP flags do not
// escape the CLI's Job. It must still survive normal completion.
func TestExecRunnerDelayedWriteSurvivesNormalExitWindows(t *testing.T) {
	bin := buildFakeEgo(t)
	r := NewExecRunner(bin)
	dir := t.TempDir()
	target := filepath.Join(dir, "staging", "late.bin")
	pidFile := filepath.Join(dir, "writer.pid")
	res, err := r.Run(context.Background(), probeScript, RunOptions{
		Timeout: coldStartWait,
		Env: []string{
			"FAKEEGO_SCENARIO=delayed_write",
			"FAKEEGO_STARTUP_DELAY_MS=200",
			"FAKEEGO_DELAY_MS=800",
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
	writerPID := waitFileInt(t, pidFile, 2*time.Second)
	waitFileContent(t, target, "late-bytes", 8*time.Second)
	waitProcessGone(t, writerPID, 4*time.Second)
}

func TestExecRunnerTimeoutKillsTreeWindows(t *testing.T) {
	bin := buildFakeEgo(t)
	r := NewExecRunner(bin)
	dir := t.TempDir()
	pidFile := filepath.Join(dir, "grandchild.pid")
	readyFile := filepath.Join(dir, "ready")
	ctx := newReadyDeadlineContext(readyFile, 500*time.Millisecond)
	res, err := r.Run(ctx, probeScript, RunOptions{
		Env: []string{
			"FAKEEGO_SCENARIO=hang",
			"FAKEEGO_STARTUP_DELAY_MS=200",
			"FAKEEGO_HANG_MS=60000",
			"FAKEEGO_GRANDCHILD_PIDFILE=" + pidFile,
			"FAKEEGO_READY_FILE=" + readyFile,
		},
	})
	if err != nil {
		t.Fatalf("Run: %v", err)
	}
	if !res.TimedOut || res.Canceled {
		t.Errorf("TimedOut=%v Canceled=%v, want TimedOut=true Canceled=false; result=%+v", res.TimedOut, res.Canceled, res)
	}
	fakePID := pidFromStderr(t, res.Stderr)
	grandPID := waitFileInt(t, pidFile, 2*time.Second)
	waitProcessGone(t, fakePID, 4*time.Second)
	waitProcessGone(t, grandPID, 4*time.Second)
}

type runnerOutcome struct {
	res RunResult
	err error
}

func TestExecRunnerCancelAndKillAllKillTreeWindows(t *testing.T) {
	bin := buildFakeEgo(t)

	t.Run("cancel", func(t *testing.T) {
		r := NewExecRunner(bin)
		pidFile := filepath.Join(t.TempDir(), "grandchild.pid")
		ctx, cancel := context.WithCancel(context.Background())
		defer cancel()
		ch := make(chan runnerOutcome, 1)
		go func() {
			res, err := r.Run(ctx, probeScript, RunOptions{
				Env: []string{
					"FAKEEGO_SCENARIO=hang",
					"FAKEEGO_STARTUP_DELAY_MS=200",
					"FAKEEGO_HANG_MS=60000",
					"FAKEEGO_GRANDCHILD_PIDFILE=" + pidFile,
				},
			})
			ch <- runnerOutcome{res: res, err: err}
		}()
		grandPID := waitFileInt(t, pidFile, coldStartWait)
		cancel()
		select {
		case out := <-ch:
			if out.err != nil {
				t.Fatalf("Run: %v", out.err)
			}
			if !out.res.Canceled || out.res.TimedOut {
				t.Errorf("Canceled=%v TimedOut=%v, want Canceled=true TimedOut=false; result=%+v", out.res.Canceled, out.res.TimedOut, out.res)
			}
			fakePID := pidFromStderr(t, out.res.Stderr)
			waitProcessGone(t, fakePID, 4*time.Second)
		case <-time.After(5 * time.Second):
			t.Fatal("Run did not return after cancel")
		}
		waitProcessGone(t, grandPID, 4*time.Second)
	})

	t.Run("kill_all", func(t *testing.T) {
		r := NewExecRunner(bin)
		pidFile := filepath.Join(t.TempDir(), "grandchild.pid")
		ch := make(chan runnerOutcome, 1)
		go func() {
			res, err := r.Run(context.Background(), probeScript, RunOptions{
				Env: []string{
					"FAKEEGO_SCENARIO=hang",
					"FAKEEGO_STARTUP_DELAY_MS=200",
					"FAKEEGO_HANG_MS=60000",
					"FAKEEGO_GRANDCHILD_PIDFILE=" + pidFile,
				},
			})
			ch <- runnerOutcome{res: res, err: err}
		}()
		grandPID := waitFileInt(t, pidFile, coldStartWait)
		if killed := r.KillAll(); killed != 1 {
			t.Errorf("KillAll = %d, want 1", killed)
		}
		select {
		case out := <-ch:
			if out.err != nil {
				t.Fatalf("Run: %v", out.err)
			}
			if !out.res.Canceled {
				t.Errorf("Canceled = false after KillAll; result=%+v", out.res)
			}
			fakePID := pidFromStderr(t, out.res.Stderr)
			waitProcessGone(t, fakePID, 4*time.Second)
		case <-time.After(5 * time.Second):
			t.Fatal("Run did not return after KillAll")
		}
		waitProcessGone(t, grandPID, 4*time.Second)
	})
}
