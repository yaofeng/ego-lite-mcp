package main

import (
	"encoding/json"
	"fmt"
	"os"
	"os/exec"
	"path/filepath"
	"strconv"
	"strings"
	"time"
)

const internalWriterEnv = "FAKEEGO_INTERNAL_WRITER"

const defaultDelayedContent = "late-download-payload\n"

// runDelayedWriter is executed by the detached writer child (fakeego
// re-exec) after the CLI process has already exited. It waits FAKEEGO_DELAY_MS
// and then writes FAKEEGO_DELAYED_CONTENT to FAKEEGO_DELAYED_WRITE_PATH,
// optionally appending a JSON record to FAKEEGO_DELAYED_LOG.
func runDelayedWriter() {
	delay := envInt("FAKEEGO_DELAY_MS", 1500)
	if delay < 0 {
		delay = 0
	}
	time.Sleep(time.Duration(delay) * time.Millisecond)

	target := strings.TrimSpace(os.Getenv("FAKEEGO_DELAYED_WRITE_PATH"))
	content := os.Getenv("FAKEEGO_DELAYED_CONTENT")
	if content == "" {
		content = defaultDelayedContent
	}
	wrote := false
	var writeErr string
	if target != "" {
		if err := os.MkdirAll(filepath.Dir(target), 0o700); err != nil {
			writeErr = err.Error()
		} else if err := os.WriteFile(target, []byte(content), 0o600); err != nil {
			writeErr = err.Error()
		} else {
			wrote = true
		}
	}
	if logPath := strings.TrimSpace(os.Getenv("FAKEEGO_DELAYED_LOG")); logPath != "" {
		entry := struct {
			TS        string `json:"ts"`
			WriterPID int    `json:"writer_pid"`
			Path      string `json:"path"`
			Bytes     int    `json:"bytes"`
			OK        bool   `json:"ok"`
			Error     string `json:"error,omitempty"`
		}{
			TS:        time.Now().UTC().Format(time.RFC3339Nano),
			WriterPID: os.Getpid(),
			Path:      target,
			Bytes:     len(content),
			OK:        wrote,
			Error:     writeErr,
		}
		if data, err := json.Marshal(entry); err == nil {
			if f, err := os.OpenFile(logPath, os.O_CREATE|os.O_WRONLY|os.O_APPEND, 0o600); err == nil {
				_, _ = f.Write(append(data, '\n'))
				_ = f.Close()
			}
		}
	}
}

// startDelayedWriter spawns the writer detached from the CLI's console and
// process group. On Unix Setsid takes it outside the runner's process group;
// on Windows DETACHED_PROCESS|CREATE_NEW_PROCESS_GROUP does not escape the
// CLI's Job, so it relies on normal completion not terminating the job (an
// explicit timeout/cancel/KillAll would terminate the whole job tree). This
// models a download finished by the browser runtime after the CLI command has
// already returned.
func startDelayedWriter() (int, error) {
	cmd := exec.Command(os.Args[0])
	cmd.Env = append(os.Environ(), internalWriterEnv+"=1")
	cmd.Stdin, cmd.Stdout, cmd.Stderr = nil, nil, nil
	cmd.SysProcAttr = detachedSysProcAttr()
	if err := cmd.Start(); err != nil {
		return 0, err
	}
	pid := cmd.Process.Pid
	_ = cmd.Process.Release()
	return pid, nil
}

func scenarioDelayedWrite(sc script) int {
	pid, err := startDelayedWriter()
	if err != nil {
		fmt.Fprintf(os.Stderr, "Error: fakeego start delayed writer: %v\n", err)
		return 1
	}
	if pidFile := strings.TrimSpace(os.Getenv("FAKEEGO_DELAYED_PIDFILE")); pidFile != "" {
		_ = os.WriteFile(pidFile, []byte(strconv.Itoa(pid)+"\n"), 0o600)
	}
	fmt.Fprintf(os.Stderr, "[fakeego] delayed writer pid=%d delay_ms=%d\n", pid, envInt("FAKEEGO_DELAY_MS", 1500))
	// The CLI reports success right away; the late file appears afterwards,
	// even if FAKEEGO_EXIT_CODE forces a failing exit for this CLI process.
	emitResult(sc.Marker, resultEnvelope{OK: true, Op: sc.Op, Args: sc.Args})
	return 0
}
