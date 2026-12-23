//go:build windows

package app

import (
	"syscall"

	"golang.org/x/sys/windows"
)

// processExists reports whether pid is still alive. Used by tests that verify
// shutdown terminates the sidecar's process tree.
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
