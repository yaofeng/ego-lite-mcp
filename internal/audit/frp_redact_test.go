package audit

import (
	"strings"
	"testing"
)

func TestFrpTokenRedaction(t *testing.T) {
	token := "egofrp_ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopq" // 43 base64url chars
	msg := "frps auth failed for token=" + token + " address=203.0.113.10:7000"
	out := SanitizeErrorText(msg)
	if strings.Contains(out, token) {
		t.Fatalf("frp token leaked: %s", out)
	}
	if !strings.Contains(out, "egofrp_<redacted>") {
		t.Fatalf("expected frp redaction marker: %s", out)
	}
	if !strings.Contains(out, "203.0.113.10:7000") {
		t.Errorf("non-secret context should remain: %s", out)
	}
	// Params scrubbing also removes egofrp_ tokens from arbitrary fields.
	params := RedactParams("frp_access_info", []byte(`{"note":"`+token+`"}`))
	if strings.Contains(params, token) || !strings.Contains(params, "egofrp_") || !strings.Contains(params, "redacted") {
		t.Errorf("params scrub = %s", params)
	}
}

func TestFrpAccessInfoResultSummaryNeverStoresToken(t *testing.T) {
	token := "egofrp_SECRET_TOKEN_VALUE_SHOULD_NEVER_BE_IN_AUDIT_000"
	// Simulate a full frp_access_info structured result (authorized caller)
	// including nested auth/frpc configs and the raw TOML.
	res := map[string]any{
		"ok":                true,
		"frps_status":       "running",
		"frps_running":      true,
		"address_count":     2,
		"credential_access": true,
		"token_restricted":  false,
		"token_configured":  true,
		"frps_version":      "0.72.1",
		"auth":              map[string]any{"method": "token", "token": token},
		"access_addresses":  []any{map[string]any{"host": "203.0.113.10", "port": 7000}},
		"frpc": map[string]any{
			"auth_token": token,
			"configs":    []any{map[string]any{"config_toml": "auth.token = \"" + token + "\"\n"}},
		},
		"warnings": []any{"secret-ish " + token},
	}
	got := RedactResultSummary("frp_access_info", res)
	if strings.Contains(got, token) {
		t.Fatalf("audit result summary leaked token: %s", got)
	}
	if strings.Contains(got, "config_toml") || strings.Contains(got, "access_addresses") {
		t.Errorf("nested non-allowlisted fields leaked: %s", got)
	}
	for _, want := range []string{`"ok":true`, `"frps_running":true`, `"address_count":2`, `"credential_access":true`, `"token_restricted":false`, `"token_configured":true`} {
		if !strings.Contains(got, want) {
			t.Errorf("summary missing %s: %s", want, got)
		}
	}
	// Error path only carries allowlisted scalars.
	errRes := map[string]any{"error_code": "frp_disabled", "message": "token " + token}
	gotErr := RedactResultSummary("frp_access_info", errRes)
	if strings.Contains(gotErr, token) || strings.Contains(gotErr, "message") {
		t.Errorf("error summary leaked message/token: %s", gotErr)
	}
}
