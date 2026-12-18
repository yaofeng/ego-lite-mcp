//go:build windows

package main

import "syscall"

const (
	windowsDetachedProcess     = 0x00000008
	windowsCreateNewProcessGrp = 0x00000200
)

// detachedSysProcAttr starts the delayed writer detached from the CLI's
// console and process group so cleanup aimed at the CLI does not stop it.
func detachedSysProcAttr() *syscall.SysProcAttr {
	return &syscall.SysProcAttr{CreationFlags: windowsDetachedProcess | windowsCreateNewProcessGrp}
}
