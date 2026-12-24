//go:build windows

package frp

import (
	"os"
	"path/filepath"
	"testing"

	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

// TestStopReleasesFRPLogFileHandle guards against the frps logger keeping its
// rotating log file open after a stop. On Windows an open file cannot be
// removed, so removing it while the Manager is still alive is a direct check
// that the logger writer was closed rather than merely replaced on the next
// start.
func TestStopReleasesFRPLogFileHandle(t *testing.T) {
	dir := t.TempDir()
	st, err := store.Open(filepath.Join(dir, "state.db"))
	if err != nil {
		t.Fatalf("store: %v", err)
	}
	defer st.Close()
	m := newTestManager(t, dir, st)

	listenPort := freePort(t)
	input := DraftInput{
		ListenHost: "127.0.0.1", ListenPort: listenPort, ProxyBindHost: "127.0.0.1",
		TLSForce: true, AllowedPorts: "6000-6100",
		ExternalAddresses: []ExternalAddress{
			{ID: "addr_primary", Label: "本机入口", Host: "127.0.0.1", Port: listenPort, Enabled: true},
		},
	}
	if _, ferr := m.SaveDraft(input); ferr != nil {
		t.Fatalf("save draft: %v", ferr)
	}
	if _, _, ferr := m.GenerateToken(); ferr != nil {
		t.Fatalf("generate token: %v", ferr)
	}
	if _, ferr := m.Apply(input, true); ferr != nil {
		t.Fatalf("apply+start: %v", ferr)
	}
	logPath := filepath.Join(dir, "logs", "frps.log")
	if _, err := os.Stat(logPath); err != nil {
		t.Fatalf("frps.log missing while running: %v", err)
	}

	if _, ferr := m.Stop(); ferr != nil {
		t.Fatalf("stop: %v", ferr)
	}
	if err := os.Remove(logPath); err != nil {
		t.Fatalf("frps.log is still locked after Stop: %v", err)
	}

	// A second start must create a fresh writer, and stopping it again must
	// release that file too (no accumulating handles across restarts).
	if _, ferr := m.Start(); ferr != nil {
		t.Fatalf("start again: %v", ferr)
	}
	if _, ferr := m.Restart(); ferr != nil {
		t.Fatalf("restart: %v", ferr)
	}
	if _, ferr := m.Stop(); ferr != nil {
		t.Fatalf("stop again: %v", ferr)
	}
	if err := os.Remove(logPath); err != nil {
		t.Fatalf("frps.log is still locked after restart+Stop: %v", err)
	}
}
