package app

import (
	"encoding/json"
	"strings"
	"sync"
	"testing"

	"github.com/yaofeng/ego-lite-mcp/internal/ego"
)

func TestIPCProfilesCreate(t *testing.T) {
	t.Run("returns created profile and registers in runtime", func(t *testing.T) {
		stub := newStubEgo()
		a := openTestApp(t, stub)
		res, ierr := callIPC(t, a, "profiles.create", map[string]any{"name": " Work "})
		if ierr != nil {
			t.Fatalf("profiles.create: %v", ierr)
		}
		if res["id"] != "Work" || res["name"] != "Work" {
			t.Errorf("profiles.create result = %+v, want id=Work name=Work", res)
		}
		if stub.count("profile_create") != 1 {
			t.Errorf("profile_create calls = %d, want 1", stub.count("profile_create"))
		}
		list, ierr := callIPC(t, a, "profiles.list", nil)
		if ierr != nil {
			t.Fatalf("profiles.list: %v", ierr)
		}
		profiles, _ := list["profiles"].([]any)
		found := false
		for _, item := range profiles {
			if p, _ := item.(map[string]any); p["id"] == "Work" && p["name"] == "Work" {
				found = true
			}
		}
		if !found {
			t.Errorf("profiles.list after create = %+v, missing Work", list)
		}
	})

	t.Run("preserves returned id distinct from name", func(t *testing.T) {
		stub := newStubEgo()
		a := openTestApp(t, stub)
		var mu sync.Mutex
		var gotArgs map[string]any
		stub.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
			if op != "profile_create" {
				return ego.OpResult{}, nil, false
			}
			mu.Lock()
			gotArgs = args
			mu.Unlock()
			return ego.OpResult{Data: json.RawMessage(`{"id":"profile-42","name":"QA Profile"}`)}, nil, true
		})
		res, ierr := callIPC(t, a, "profiles.create", map[string]any{"name": "QA Profile"})
		if ierr != nil {
			t.Fatalf("profiles.create: %v", ierr)
		}
		if res["id"] != "profile-42" || res["name"] != "QA Profile" {
			t.Errorf("profiles.create result = %+v", res)
		}
		mu.Lock()
		name, _ := gotArgs["name"].(string)
		mu.Unlock()
		if name != "QA Profile" {
			t.Errorf("profile_create args = %v, want name QA Profile", gotArgs)
		}

		// The returned id is a valid Key binding once the runtime lists it.
		stub.setHandler(nil)
		stub.setProfilesData(`{"profiles":[{"id":"Default","name":"Default","isDefault":true},{"id":"profile-42","name":"QA Profile","isDefault":false}]}`)
		keyID, _, _ := createKeyViaIPC(t, a, "qa-key", map[string]any{"profile": "profile-42"})
		k, _ := a.Store().GetKey(keyID)
		if k.Profile != "profile-42" {
			t.Errorf("key profile = %q, want returned profile id profile-42", k.Profile)
		}
	})

	t.Run("key create failure leaves created profile intact", func(t *testing.T) {
		stub := newStubEgo()
		a := openTestApp(t, stub)
		if _, ierr := callIPC(t, a, "profiles.create", map[string]any{"name": "Keep"}); ierr != nil {
			t.Fatalf("profiles.create: %v", ierr)
		}
		if _, ierr := callIPC(t, a, "keys.create", map[string]any{"name": "bad", "profile": "Keep", "scopes": []string{"bogus"}}); ierr == nil || ierr.Code != "invalid_scope" {
			t.Fatalf("keys.create invalid scopes err = %v, want invalid_scope", ierr)
		}
		list, ierr := callIPC(t, a, "profiles.list", nil)
		if ierr != nil {
			t.Fatalf("profiles.list: %v", ierr)
		}
		found := false
		for _, item := range list["profiles"].([]any) {
			if p, _ := item.(map[string]any); p["id"] == "Keep" {
				found = true
			}
		}
		if !found {
			t.Errorf("created profile disappeared after failed key create: %+v", list)
		}
		if keys, _ := a.Store().ListKeys(); len(keys) != 0 {
			t.Errorf("failed key create left rows: %d", len(keys))
		}
	})

	t.Run("empty name is rejected without calling runtime", func(t *testing.T) {
		stub := newStubEgo()
		a := openTestApp(t, stub)
		for _, params := range []any{nil, map[string]any{}, map[string]any{"name": "   "}} {
			if _, ierr := callIPC(t, a, "profiles.create", params); ierr == nil || ierr.Code != "invalid_params" {
				t.Errorf("profiles.create %v err = %v, want invalid_params", params, ierr)
			}
		}
		if stub.count("profile_create") != 0 {
			t.Errorf("profile_create called %d times for invalid names", stub.count("profile_create"))
		}
	})

	t.Run("runtime errors map explicitly", func(t *testing.T) {
		stub := newStubEgo()
		a := openTestApp(t, stub)
		for _, tc := range []struct {
			name    string
			result  ego.OpResult
			opErr   *ego.OpError
			wantErr string
		}{
			{"unavailable", ego.OpResult{}, &ego.OpError{Code: "upstream_unavailable", Message: "ego-browser not running"}, "upstream_unavailable"},
			{"unsupported", ego.OpResult{}, &ego.OpError{Code: "profile_create_unsupported", Message: "createProfile is not supported"}, "profile_create_unsupported"},
			{"handed_off", ego.OpResult{PauseDetected: true}, nil, "profile_unavailable"},
			{"bad_payload", ego.OpResult{Data: json.RawMessage(`{}`)}, nil, "upstream_protocol_error"},
		} {
			t.Run(tc.name, func(t *testing.T) {
				stub.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
					if op != "profile_create" {
						return ego.OpResult{}, nil, false
					}
					return tc.result, tc.opErr, true
				})
				_, ierr := callIPC(t, a, "profiles.create", map[string]any{"name": "X"})
				if ierr == nil || ierr.Code != tc.wantErr {
					t.Fatalf("err = %v, want %s", ierr, tc.wantErr)
				}
				if tc.wantErr == "profile_create_unsupported" && !strings.Contains(ierr.Message, "createProfile") {
					t.Errorf("unsupported message = %q, want readable createProfile hint", ierr.Message)
				}
			})
		}
	})
}
