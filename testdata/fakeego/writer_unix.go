//go:build unix

package main

import "syscall"

// detachedSysProcAttr puts the delayed writer in its own session and process
// group (Setsid implies a new pgid) so the runner's process-group cleanup of
// the CLI process tree does not kill it.
func detachedSysProcAttr() *syscall.SysProcAttr {
	return &syscall.SysProcAttr{Setsid: true}
}
