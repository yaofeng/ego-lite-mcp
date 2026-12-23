package main

import (
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

const internalLingerEnv = "FAKEEGO_INTERNAL_LINGER"

// runLingeringChild is executed by the lingering child (fakeego re-exec) after
// the CLI process has already exited. It waits FAKEEGO_LINGER_MS and then
// optionally writes FAKEEGO_LINGER_CONTENT to FAKEEGO_LINGER_WRITE_PATH.
// The child intentionally inherits the CLI's stdout/stderr handles so tests
// can verify that a surviving descendant holding the output pipes open does
// not turn a successful CLI run into an error.
func runLingeringChild() {
	delay := envInt("FAKEEGO_LINGER_MS", 3000)
	if delay < 0 {
		delay = 0
	}
	time.Sleep(time.Duration(delay) * time.Millisecond)

	target := strings.TrimSpace(os.Getenv("FAKEEGO_LINGER_WRITE_PATH"))
	content := os.Getenv("FAKEEGO_LINGER_CONTENT")
	if content == "" {
		content = "lingering-child-done"
	}
	if target != "" {
		if err := os.MkdirAll(filepath.Dir(target), 0o700); err == nil {
			_ = os.WriteFile(target, []byte(content), 0o600)
		}
	}
}

// startLingeringChild spawns a child that keeps the CLI's stdout/stderr
// handles open and stays in the CLI's process group / Windows Job (no
// Setsid or breakaway flags). This models a runtime process that survives the
// CLI's own exit and is still alive when the runner cleans up the call.
func startLingeringChild() (int, error) {
	cmd := exec.Command(os.Args[0])
	cmd.Env = append(os.Environ(), internalLingerEnv+"=1")
	cmd.Stdin = nil
	cmd.Stdout = os.Stdout
	cmd.Stderr = os.Stderr
	if err := cmd.Start(); err != nil {
		return 0, err
	}
	pid := cmd.Process.Pid
	_ = cmd.Process.Release()
	return pid, nil
}

func scenarioLingeringChild(sc script) int {
	pid, err := startLingeringChild()
	if err != nil {
		fmt.Fprintf(os.Stderr, "Error: fakeego start lingering child: %v\n", err)
		return 1
	}
	if pidFile := strings.TrimSpace(os.Getenv("FAKEEGO_LINGER_PIDFILE")); pidFile != "" {
		_ = os.WriteFile(pidFile, []byte(strconv.Itoa(pid)+"\n"), 0o600)
	}
	fmt.Fprintf(os.Stderr, "[fakeego] lingering child pid=%d\n", pid)
	// The CLI reports success and exits immediately; the child keeps running
	// with inherited stdout/stderr and writes its marker file afterwards.
	emitResult(sc.Marker, resultEnvelope{OK: true, Op: sc.Op, Args: sc.Args})
	return 0
}
