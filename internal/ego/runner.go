// Package ego adapts the official `ego-browser` CLI for the MCP control
// plane. This file contains the S1 prototype of the process runner: one
// `ego-browser nodejs` child per call, script passed on stdin, output parsed
// from stderr, and process-tree cleanup on timeout, cancellation and shutdown.
package ego

import (
	"bytes"
	"context"
	"errors"
	"os"
	"os/exec"
	"strings"
	"sync"
	"time"
)

// PauseText appears in stderr while control of the task space is delegated to
// the user. The runtime still exits with code 0 in that state, so callers
// must check this text rather than trusting the exit code.
const PauseText = "Control of this task space is with the user"

// defaultMaxCapture caps how much of stdout/stderr is buffered per call.
const defaultMaxCapture = 1 << 20

// RunOptions controls a single runner invocation.
type RunOptions struct {
	// Marker identifies this call's structured output line (Task 8 uses it
	// for exact result parsing; the S1 runner only records it).
	Marker string
	// Timeout applies an additional deadline when the caller context has none
	// or a shorter one. Zero means rely on ctx only.
	Timeout time.Duration
	// MaxBytes caps buffered stdout/stderr. Zero uses 1 MiB.
	MaxBytes int
	// Env entries ("KEY=VALUE") are appended to the sidecar environment.
	Env []string
	// Label is diagnostic metadata exposed via Active (e.g. probe op name).
	Label string
}

// RunResult is the outcome of one CLI invocation. Non-zero exit codes and
// cancellation/timeout are reported here rather than as error; error is
// reserved for failures to launch or wait on the process.
type RunResult struct {
	PID           int
	ExitCode      int
	Stdout        []byte
	Stderr        []byte
	PauseDetected bool
	TimedOut      bool
	Canceled      bool
	DurationMs    int64
}

// Runner is the adapter seam used by the tool layer and tests.
type Runner interface {
	Run(ctx context.Context, script string, opts RunOptions) (RunResult, error)
}

// ExecRunner runs the real (or fake) `ego-browser` executable.
type ExecRunner struct {
	Path string

	mu     sync.Mutex
	active map[*procHandle]struct{}
}

// NewExecRunner returns a runner that invokes path with `nodejs`.
func NewExecRunner(path string) *ExecRunner {
	return &ExecRunner{Path: path, active: make(map[*procHandle]struct{})}
}

// Run executes script via `ego-browser nodejs` and waits for completion,
// timeout, cancellation or an explicit KillAll call.
func (r *ExecRunner) Run(ctx context.Context, script string, opts RunOptions) (RunResult, error) {
	res := RunResult{ExitCode: -1}
	if r.Path == "" {
		return res, errors.New("ego: browser path is not configured")
	}
	if ctx == nil {
		ctx = context.Background()
	}
	if err := ctx.Err(); err != nil {
		markContextOutcome(&res, err)
		return res, nil
	}

	maxCapture := opts.MaxBytes
	if maxCapture <= 0 {
		maxCapture = defaultMaxCapture
	}
	stdout := &cappedBuffer{limit: maxCapture}
	stderr := &cappedBuffer{limit: maxCapture}

	cmd := exec.Command(r.Path, "nodejs")
	cmd.Stdin = strings.NewReader(script)
	cmd.Stdout = stdout
	cmd.Stderr = stderr
	cmd.WaitDelay = 2 * time.Second
	if len(opts.Env) > 0 {
		cmd.Env = append(os.Environ(), opts.Env...)
	}

	proc, err := startProcessTree(cmd)
	if err != nil {
		return res, err
	}
	proc.setLabel(opts.Label)
	res.PID = proc.pid
	r.track(proc)
	defer r.untrack(proc)

	start := time.Now()
	// opts.Timeout bounds the execution phase after the child has launched;
	// process launch/cold start is outside this timer. Caller context
	// cancellation still applies end-to-end.
	var timeoutCh <-chan time.Time
	if opts.Timeout > 0 {
		timer := time.NewTimer(opts.Timeout)
		defer timer.Stop()
		timeoutCh = timer.C
	}
	done := make(chan error, 1)
	go func() { done <- cmd.Wait() }()

	var waitErr error
	select {
	case waitErr = <-done:
		if proc.wasExternallyKilled() {
			res.Canceled = true
		}
	case <-ctx.Done():
		proc.Kill()
		waitErr = <-done
		markContextOutcome(&res, ctx.Err())
	case <-timeoutCh:
		proc.Kill()
		waitErr = <-done
		if err := ctx.Err(); err != nil {
			markContextOutcome(&res, err)
		} else {
			res.TimedOut = true
		}
	}
	// A surviving descendant may inherit stdout/stderr and keep the pipes
	// open after the CLI exits. cmd.Wait then reports ErrWaitDelay even though
	// the CLI itself exited successfully; treat that as success so captured
	// output is still parsed instead of misreporting upstream_unavailable.
	if errors.Is(waitErr, exec.ErrWaitDelay) && cmd.ProcessState != nil && cmd.ProcessState.Success() {
		waitErr = nil
	}
	// Release the process-tree handle. Descendants that outlive the CLI are
	// intentionally left running on normal completion; timeout, cancellation
	// and KillAll already terminate the tree through Kill/KillExternal.
	proc.Close()

	res.DurationMs = time.Since(start).Milliseconds()
	res.Stdout = stdout.Bytes()
	res.Stderr = stderr.Bytes()
	res.PauseDetected = HasPauseText(res.Stdout) || HasPauseText(res.Stderr)

	if waitErr == nil {
		res.ExitCode = 0
		return res, nil
	}
	var exitErr *exec.ExitError
	if errors.As(waitErr, &exitErr) {
		// A run terminated by us (cancel, timeout, KillAll/shutdown) has no
		// meaningful child exit code: Unix reports -1 for SIGKILL while
		// Windows reports the code passed to TerminateJobObject. Normalize
		// those to -1 so callers observe the same value on every platform.
		if res.Canceled || res.TimedOut {
			res.ExitCode = -1
		} else {
			res.ExitCode = exitErr.ExitCode()
		}
		return res, nil
	}
	return res, waitErr
}

// ActiveChild describes one currently running child process tree.
type ActiveChild struct {
	PID       int       `json:"pid"`
	Label     string    `json:"label"`
	StartedAt time.Time `json:"started_at"`
}

// Active lists the child process trees currently tracked by the runner.
func (r *ExecRunner) Active() []ActiveChild {
	r.mu.Lock()
	defer r.mu.Unlock()
	out := make([]ActiveChild, 0, len(r.active))
	for p := range r.active {
		out = append(out, ActiveChild{PID: p.pid, Label: p.label, StartedAt: p.startedAt})
	}
	return out
}

func markContextOutcome(res *RunResult, err error) {
	if errors.Is(err, context.DeadlineExceeded) {
		res.TimedOut = true
		return
	}
	res.Canceled = true
}

// KillAll terminates every in-flight child process tree and returns how many
// were signalled. In-flight Run calls return with Canceled=true.
func (r *ExecRunner) KillAll() int {
	r.mu.Lock()
	procs := make([]*procHandle, 0, len(r.active))
	for p := range r.active {
		procs = append(procs, p)
	}
	r.mu.Unlock()
	for _, p := range procs {
		p.KillExternal()
	}
	return len(procs)
}

// ActiveCount reports how many child process trees are currently tracked.
func (r *ExecRunner) ActiveCount() int {
	r.mu.Lock()
	defer r.mu.Unlock()
	return len(r.active)
}

func (r *ExecRunner) track(p *procHandle) {
	r.mu.Lock()
	r.active[p] = struct{}{}
	r.mu.Unlock()
}

func (r *ExecRunner) untrack(p *procHandle) {
	r.mu.Lock()
	delete(r.active, p)
	r.mu.Unlock()
}

type cappedBuffer struct {
	limit     int
	buf       bytes.Buffer
	truncated bool
}

func (b *cappedBuffer) Write(p []byte) (int, error) {
	if b.limit <= 0 {
		return len(p), nil
	}
	remaining := b.limit - b.buf.Len()
	if remaining <= 0 {
		b.truncated = true
		return len(p), nil
	}
	if len(p) > remaining {
		b.truncated = true
		_, _ = b.buf.Write(p[:remaining])
		return len(p), nil
	}
	_, _ = b.buf.Write(p)
	return len(p), nil
}

func (b *cappedBuffer) Bytes() []byte { return b.buf.Bytes() }
