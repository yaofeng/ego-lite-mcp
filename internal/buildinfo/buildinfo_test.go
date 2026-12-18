package buildinfo

import (
	"encoding/json"
	"testing"
)

func TestCurrentReportsDefaults(t *testing.T) {
	info := Current()
	if info.Version != "0.1.0-internal.2" {
		t.Errorf("Version = %q, want %q", info.Version, "0.1.0-internal.2")
	}
	if info.Commit == "" {
		t.Error("Commit must not be empty")
	}
	if info.BuildTime == "" {
		t.Error("BuildTime must not be empty")
	}
}

func TestCurrentMarshalsExpectedKeys(t *testing.T) {
	data, err := json.Marshal(Current())
	if err != nil {
		t.Fatalf("marshal: %v", err)
	}
	var got map[string]any
	if err := json.Unmarshal(data, &got); err != nil {
		t.Fatalf("unmarshal: %v", err)
	}
	for _, key := range []string{"version", "commit", "build_time"} {
		if _, ok := got[key]; !ok {
			t.Errorf("missing JSON key %q in %s", key, data)
		}
	}
}
