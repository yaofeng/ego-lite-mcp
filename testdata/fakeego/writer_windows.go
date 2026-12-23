//go:build windows

package main

import "syscall"

const (
	windowsDetachedProcess     = 0x00000008
	windowsCreateNewProcessGrp = 0x00000200
)

// detachedSysProcAttr detaches the delayed writer from the CLI's console and
// process group. On Windows these flags do NOT escape a Job Object: without
// JOB_OBJECT_LIMIT_BREAKAWAY_OK and CREATE_BREAKAWAY_FROM_JOB the writer
// remains in the CLI's Job. It survives the CLI's normal exit because the
// runner closes the job handle without terminating the job; explicit timeout,
// cancellation and KillAll still terminate the whole job tree.
func detachedSysProcAttr() *syscall.SysProcAttr {
	return &syscall.SysProcAttr{CreationFlags: windowsDetachedProcess | windowsCreateNewProcessGrp}
}
