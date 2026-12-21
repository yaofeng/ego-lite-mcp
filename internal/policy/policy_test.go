package policy

import (
	"encoding/json"
	"reflect"
	"sort"
	"testing"
)

func names(tools []ToolSpec) []string {
	out := make([]string, 0, len(tools))
	for _, t := range tools {
		out = append(out, t.Name)
	}
	sort.Strings(out)
	return out
}

func TestDefaultKeySurfaceIs19Core0Advanced(t *testing.T) {
	p := DefaultPermission("Default")
	tools := EffectiveTools(p)
	if len(tools) != 19 {
		t.Fatalf("effective tools = %d, want 19: %v", len(tools), names(tools))
	}
	adv := map[string]bool{}
	for _, n := range AdvancedToolNames() {
		adv[n] = true
	}
	for _, tool := range tools {
		if adv[tool.Name] || tool.Advanced {
			t.Errorf("advanced tool %s must not be visible by default", tool.Name)
		}
	}
	if len(AllTools()) != 23 {
		t.Errorf("catalog size = %d, want 23", len(AllTools()))
	}
	if got := len(StandardScopes()); got != 5 {
		t.Errorf("standard scopes = %d, want 5", got)
	}
	if err := ValidatePermission(p); err != nil {
		t.Errorf("default permission invalid: %v", err)
	}
}

func TestScopeMatrix(t *testing.T) {
	cases := []struct {
		scope string
		want  []string
	}{
		{ScopeSession, []string{"session_close", "session_create", "session_list"}},
		{ScopeRead, []string{"extract", "frp_access_info", "page_info", "screenshot", "snapshot", "tabs_list", "wait_for"}},
		{ScopeAction, []string{"click", "fill", "navigate", "tab_close", "tab_new", "tab_select"}},
		{ScopeBatch, []string{"batch_steps"}},
		{ScopeHandoff, []string{"handoff", "resume_request"}},
	}
	for _, tc := range cases {
		t.Run(tc.scope, func(t *testing.T) {
			p := Permission{Scopes: []string{tc.scope}, Profile: "Default"}
			got := names(EffectiveTools(p))
			sort.Strings(tc.want)
			if !reflect.DeepEqual(got, tc.want) {
				t.Errorf("tools = %v, want %v", got, tc.want)
			}
		})
	}
}

func TestAdvancedMatrix(t *testing.T) {
	advTools := []struct {
		name string
		set  func(*Advanced)
	}{
		{"page_evaluate", func(a *Advanced) { a.PageScript = true }},
		{"cdp_command", func(a *Advanced) { a.CDP = true }},
		{"file_upload", func(a *Advanced) { a.FileUpload = true }},
		{"file_download", func(a *Advanced) { a.FileDownload = true }},
	}
	for mask := 0; mask < 16; mask++ {
		p := DefaultPermission("Default")
		want := map[string]bool{}
		for i, at := range advTools {
			if mask&(1<<i) != 0 {
				at.set(&p.Advanced)
				want[at.name] = true
			}
		}
		tools := EffectiveTools(p)
		gotAdv := map[string]bool{}
		for _, tool := range tools {
			if tool.Advanced {
				gotAdv[tool.Name] = true
			}
		}
		if !reflect.DeepEqual(gotAdv, want) {
			t.Errorf("mask %04b: advanced tools = %v, want %v", mask, gotAdv, want)
		}
		if len(tools) != 19+len(want) {
			t.Errorf("mask %04b: total tools = %d, want %d", mask, len(tools), 19+len(want))
		}
	}
}

func TestCheckToolErrors(t *testing.T) {
	p := DefaultPermission("Default")
	if err := CheckTool("does_not_exist", p); err == nil || err.(*ToolError).Code != "tool_not_found" {
		t.Errorf("unknown tool err = %v", err)
	}
	noRead := p
	noRead.Scopes = []string{ScopeSession}
	if err := CheckTool("snapshot", noRead); err == nil || err.(*ToolError).Code != "permission_denied" {
		t.Errorf("missing scope err = %v", err)
	}
	if err := CheckTool("page_evaluate", p); err == nil || err.(*ToolError).Code != "advanced_disabled" {
		t.Errorf("advanced disabled err = %v", err)
	}
	p.Advanced.PageScript = true
	if err := CheckTool("page_evaluate", p); err != nil {
		t.Errorf("page_evaluate should be allowed: %v", err)
	}
	if err := CheckTool("cdp_command", p); err == nil || err.(*ToolError).Code != "advanced_disabled" {
		t.Errorf("cdp must stay disabled when only page_script enabled: %v", err)
	}
}

func TestValidatePermission(t *testing.T) {
	if err := ValidatePermission(Permission{Scopes: []string{"bogus"}, Profile: "p"}); err == nil {
		t.Error("invalid scope accepted")
	}
	if err := ValidatePermission(Permission{Scopes: StandardScopes(), Profile: "p", AllowedDomains: []string{"http://example.com"}}); err == nil {
		t.Error("invalid domain syntax accepted")
	}
	if err := ValidatePermission(Permission{Scopes: StandardScopes(), Profile: " "}); err == nil {
		t.Error("empty profile accepted")
	}
	if err := ValidatePermission(Permission{Scopes: StandardScopes(), Profile: "p", AllowedDomains: []string{"*.example.com", "example.org", "10.0.0.1"}}); err != nil {
		t.Errorf("valid permission rejected: %v", err)
	}
}

func TestParseStoredPermissionDefaults(t *testing.T) {
	p, err := ParseStoredPermission("", "", "", "Default")
	if err != nil {
		t.Fatalf("parse: %v", err)
	}
	if len(p.Scopes) != 0 || p.Advanced.PageScript || p.Advanced.CDP || p.Advanced.FileUpload || p.Advanced.FileDownload || p.Advanced.FRPCredentials {
		t.Errorf("empty stored permission must default to no scopes and all advanced false: %+v", p)
	}
	scopes, adv, domains, err := MarshalPermission(DefaultPermission("P1"))
	if err != nil {
		t.Fatalf("marshal: %v", err)
	}
	p2, err := ParseStoredPermission(scopes, adv, domains, "P1")
	if err != nil {
		t.Fatalf("parse roundtrip: %v", err)
	}
	if len(p2.Scopes) != 5 || p2.Profile != "P1" || len(p2.AllowedDomains) != 0 || p2.Advanced != (Advanced{}) {
		t.Errorf("roundtrip permission = %+v", p2)
	}
}

func TestValidateToolArgs(t *testing.T) {
	spec, _ := ToolByName("wait_for")
	if err := ValidateArgs(spec, json.RawMessage(`{"browser_session_id":"s1","function":"() => true"}`)); err == nil || err.Code != "invalid_params" {
		t.Errorf("wait_for with function field must be rejected: %v", err)
	}
	if err := ValidateArgs(spec, json.RawMessage(`{"browser_session_id":"s1","selector":"#a","timeout_ms":30000}`)); err != nil {
		t.Errorf("valid wait_for rejected: %v", err)
	}
	if err := ValidateArgs(spec, json.RawMessage(`{"browser_session_id":"s1","timeout_ms":30001}`)); err == nil {
		t.Errorf("wait_for timeout > 30000 must be rejected")
	}
	batchSpec, _ := ToolByName("batch_steps")
	steps := make([]string, 21)
	for i := range steps {
		steps[i] = `{"tool":"click","args":{}}`
	}
	if err := ValidateArgs(batchSpec, json.RawMessage(`{"browser_session_id":"s1","steps":[`+join(steps, ",")+`]}`)); err == nil {
		t.Errorf("batch with 21 steps must be rejected by schema")
	}
	clickSpec, _ := ToolByName("click")
	if err := ValidateArgs(clickSpec, json.RawMessage(`{"browser_session_id":"s1","extra":1}`)); err == nil {
		t.Errorf("unknown field must be rejected")
	}
	// Every catalog schema has additionalProperties:false at the top level.
	for _, sp := range AllTools() {
		var m map[string]any
		if err := json.Unmarshal(sp.InputSchema, &m); err != nil {
			t.Errorf("%s schema invalid JSON: %v", sp.Name, err)
		}
		if ap, ok := m["additionalProperties"].(bool); !ok || ap {
			t.Errorf("%s schema must set additionalProperties:false", sp.Name)
		}
	}
}

func join(items []string, sep string) string {
	out := ""
	for i, it := range items {
		if i > 0 {
			out += sep
		}
		out += it
	}
	return out
}
