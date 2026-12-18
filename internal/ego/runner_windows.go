//go:build windows

package ego

import (
	"os/exec"
	"sync"
	"sync/atomic"
	"syscall"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
)

// procHandle owns a Job Object containing the child and every descendant it
// spawns. Closing the job handle with JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
// terminates the whole tree.
type procHandle struct {
	pid       int
	label     string
	startedAt time.Time
	job       windows.Handle
	mu        sync.Mutex
	closed    bool
	external  atomic.Bool
}

func (p *procHandle) setLabel(label string) { p.label = label }

func startProcessTree(cmd *exec.Cmd) (*procHandle, error) {
	cmd.SysProcAttr = &syscall.SysProcAttr{CreationFlags: windows.CREATE_NEW_PROCESS_GROUP}

	job, err := windows.CreateJobObject(nil, nil)
	if err != nil {
		return nil, err
	}
	var info windows.JOBOBJECT_EXTENDED_LIMIT_INFORMATION
	info.BasicLimitInformation.LimitFlags = windows.JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE
	if _, err := windows.SetInformationJobObject(
		job,
		windows.JobObjectExtendedLimitInformation,
		uintptr(unsafe.Pointer(&info)),
		uint32(unsafe.Sizeof(info)),
	); err != nil {
		_ = windows.CloseHandle(job)
		return nil, err
	}

	if err := cmd.Start(); err != nil {
		_ = windows.CloseHandle(job)
		return nil, err
	}

	// Assign after Start; there is a short window before assignment, so the
	// generated scripts must not spawn long-lived children before they
	// perform their first operation. (Tracked for Task 8 hardening.)
	procHandleRaw, err := windows.OpenProcess(
		windows.PROCESS_SET_QUOTA|windows.PROCESS_TERMINATE,
		false,
		uint32(cmd.Process.Pid),
	)
	if err != nil {
		_ = windows.CloseHandle(job)
		_ = cmd.Process.Kill()
		return nil, err
	}
	err = windows.AssignProcessToJobObject(job, procHandleRaw)
	_ = windows.CloseHandle(procHandleRaw)
	if err != nil {
		_ = windows.CloseHandle(job)
		_ = cmd.Process.Kill()
		return nil, err
	}
	return &procHandle{
		pid:       cmd.Process.Pid,
		startedAt: time.Now(),
		job:       job,
	}, nil
}

func (p *procHandle) terminate() {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.closed {
		return
	}
	p.closed = true
	_ = windows.TerminateJobObject(p.job, 1)
	_ = windows.CloseHandle(p.job)
}

// Kill terminates every process in the job object.
func (p *procHandle) Kill() { p.terminate() }

// KillExternal is Kill for shutdown/cancel initiated outside the Run call.
func (p *procHandle) KillExternal() {
	p.external.Store(true)
	p.terminate()
}

func (p *procHandle) wasExternallyKilled() bool { return p.external.Load() }

// Close releases the job handle; KILL_ON_JOB_CLOSE reaps any leftovers.
func (p *procHandle) Close() {
	p.mu.Lock()
	defer p.mu.Unlock()
	if p.closed {
		return
	}
	p.closed = true
	_ = windows.CloseHandle(p.job)
}
