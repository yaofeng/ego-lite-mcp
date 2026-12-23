//go:build unix

package app

import (
	"errors"
	"os/exec"
	"strconv"
	"strings"
	"syscall"
)

// processExists reports whether pid is still alive and not a zombie. Used by
// tests that verify shutdown terminates the sidecar's process tree.
func processExists(pid int) bool {
	err := syscall.Kill(pid, 0)
	if err != nil && !errors.Is(err, syscall.EPERM) {
		return false
	}
	out, err := exec.Command("ps", "-o", "stat=", "-p", strconv.Itoa(pid)).Output()
	if err != nil {
		return false
	}
	stat := strings.TrimSpace(string(out))
	return stat != "" && !strings.HasPrefix(stat, "Z")
}
