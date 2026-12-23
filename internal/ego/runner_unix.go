//go:build unix

package ego

import (
	"os/exec"
	"sync"
	"sync/atomic"
	"syscall"
	"time"
)

// procHandle owns one child started in its own process group so that
// terminating it also terminates every descendant that stays in the group.
type procHandle struct {
	pid       int
	pgid      int
	label     string
	startedAt time.Time
	once      sync.Once
	external  atomic.Bool
}

func (p *procHandle) setLabel(label string) { p.label = label }

func startProcessTree(cmd *exec.Cmd) (*procHandle, error) {
	cmd.SysProcAttr = &syscall.SysProcAttr{Setpgid: true}
	if err := cmd.Start(); err != nil {
		return nil, err
	}
	return &procHandle{
		pid:       cmd.Process.Pid,
		pgid:      cmd.Process.Pid,
		startedAt: time.Now(),
	}, nil
}

// Kill sends SIGKILL to the whole process group.
func (p *procHandle) Kill() {
	p.once.Do(func() {
		_ = syscall.Kill(-p.pgid, syscall.SIGKILL)
	})
}

// KillExternal is Kill for shutdown/cancel initiated outside the Run call.
func (p *procHandle) KillExternal() {
	p.external.Store(true)
	p.Kill()
}

func (p *procHandle) wasExternallyKilled() bool { return p.external.Load() }

// Close releases the process-group handle without signalling survivors.
// Normal completion must not kill descendants that outlive the CLI (for
// example a newly launched profile); timeout, cancellation and KillAll
// terminate the tree through Kill/KillExternal.
func (p *procHandle) Close() {}
