package app

import (
	"bytes"
	"context"
	"encoding/json"
	"io"
	"net/http"
	"strings"
	"sync"
	"testing"

	"github.com/yaofeng/ego-lite-mcp/internal/frp"
)

func mcpToolCall(t *testing.T, a *App, token, tool string, args map[string]any) (map[string]any, string) {
	t.Helper()
	params := map[string]any{
		"name":      tool,
		"arguments": args,
		"_meta": map[string]any{
			"io.modelcontextprotocol/protocolVersion":    "2026-07-28",
			"io.modelcontextprotocol/clientCapabilities": map[string]any{},
		},
	}
	body, _ := json.Marshal(map[string]any{"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": params})
	req, err := http.NewRequest(http.MethodPost, a.LocalURL(), bytes.NewReader(body))
	if err != nil {
		t.Fatalf("mcp request: %v", err)
	}
	req.Header.Set("Content-Type", "application/json")
	req.Header.Set("Accept", "application/json")
	req.Header.Set("Authorization", "Bearer "+token)
	req.Header.Set("MCP-Protocol-Version", "2026-07-28")
	req.Header.Set("Mcp-Method", "tools/call")
	req.Header.Set("Mcp-Name", tool)
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatalf("mcp call %s: %v", tool, err)
	}
	defer resp.Body.Close()
	data, _ := io.ReadAll(resp.Body)
	if resp.StatusCode != http.StatusOK {
		t.Fatalf("mcp call %s HTTP %d: %s", tool, resp.StatusCode, data)
	}
	var frame map[string]any
	if err := json.Unmarshal(data, &frame); err != nil {
		t.Fatalf("mcp call %s invalid response: %v (%s)", tool, err, data)
	}
	result, _ := frame["result"].(map[string]any)
	if result == nil {
		t.Fatalf("mcp call %s missing result: %s", tool, data)
	}
	if isErr, _ := result["isError"].(bool); isErr {
		sc, _ := result["structuredContent"].(map[string]any)
		return sc, string(data)
	}
	sc, _ := result["structuredContent"].(map[string]any)
	return sc, string(data)
}

func TestFrpIPCAndMCPAccessTokenFlow(t *testing.T) {
	a := openTestApp(t, newStubEgo())
	var eventsMu sync.Mutex
	var eventsRaw []string
	a.SetEmit(func(name string, data any) {
		b, _ := json.Marshal(map[string]any{"event": name, "data": data})
		eventsMu.Lock()
		eventsRaw = append(eventsRaw, string(b))
		eventsMu.Unlock()
	})

	// Fresh state: disabled, no applied config, no token.
	res, ierr := callIPC(t, a, "frp.get", nil)
	if ierr != nil {
		t.Fatalf("frp.get: %v", ierr)
	}
	state, _ := res["state"].(map[string]any)
	if state == nil || state["status"] != "disabled" || state["running"] != false || state["token_configured"] != false || state["applied"] != nil {
		t.Fatalf("fresh frp.get state = %+v", res)
	}

	_, listenPort := freeAddr(t)
	draft := map[string]any{
		"listen_host": "127.0.0.1", "listen_port": listenPort, "proxy_bind_host": "127.0.0.1",
		"tls_force": true, "allowed_ports": "6000-6100", "http_port": 0, "https_port": 0,
		"external_addresses": []map[string]any{
			{"label": "公网入口", "host": "203.0.113.10", "port": listenPort, "enabled": true},
			{"label": "备用入口", "host": "frp.example.com", "port": 7443, "enabled": false},
		},
	}

	// Apply before generating token: validation error points at the token field.
	applyParams := map[string]any{"start": true}
	for k, v := range draft {
		applyParams[k] = v
	}
	if _, ierr := callIPC(t, a, "frp.apply", applyParams); ierr == nil || ierr.Code != "frp_token_required" || ierr.Field != "token" {
		t.Fatalf("frp.apply without token err = %+v", ierr)
	}
	// Field-level error localization through IPC.
	badDraft := map[string]any{}
	for k, v := range draft {
		badDraft[k] = v
	}
	badDraft["listen_host"] = "0.0.0.0"
	if _, ierr := callIPC(t, a, "frp.save_draft", badDraft); ierr == nil || ierr.Field != "listen_host" {
		t.Fatalf("bad listen_host err = %+v", ierr)
	}

	if res, ierr = callIPC(t, a, "frp.save_draft", draft); ierr != nil {
		t.Fatalf("frp.save_draft: %v", ierr)
	}
	genRes, ierr := callIPC(t, a, "frp.generate_token", nil)
	if ierr != nil {
		t.Fatalf("frp.generate_token: %v", ierr)
	}
	token, _ := genRes["token"].(string)
	if !frp.IsValidTokenShape(token) {
		t.Fatalf("generated token invalid: %q", token)
	}
	genState, _ := genRes["state"].(map[string]any)
	if genState["token_configured"] != true || genState["token_masked"] != frp.MaskedToken {
		t.Fatalf("state after generate_token = %+v", genState)
	}
	// frp.get must never return the token.
	getRes, _ := callIPC(t, a, "frp.get", nil)
	getRaw, _ := json.Marshal(getRes)
	if strings.Contains(string(getRaw), token) {
		t.Fatalf("frp.get leaked token: %s", getRaw)
	}
	// Saving draft again without token preserves the stored token.
	if res, ierr = callIPC(t, a, "frp.save_draft", draft); ierr != nil {
		t.Fatalf("second save_draft: %v", ierr)
	}
	if st, _ := res["state"].(map[string]any); st["token_configured"] != true || st["token_masked"] != frp.MaskedToken {
		t.Fatalf("save_draft dropped token: %+v", st)
	}

	// Apply + start: addresses, TLS and token are effective.
	res, ierr = callIPC(t, a, "frp.apply", applyParams)
	if ierr != nil {
		t.Fatalf("frp.apply: %v", ierr)
	}
	state, _ = res["state"].(map[string]any)
	if state["status"] != "running" || state["running"] != true || state["dirty"] != false {
		t.Fatalf("state after apply = %+v", state)
	}
	applied, _ := state["applied"].(map[string]any)
	if applied == nil || applied["listen_port"] != float64(listenPort) || applied["tls_force"] != true || applied["token_configured"] != true {
		t.Fatalf("applied config = %+v", applied)
	}
	addrs, _ := applied["external_addresses"].([]any)
	if len(addrs) != 2 {
		t.Fatalf("applied external addresses = %+v", addrs)
	}
	rawApply, _ := json.Marshal(res)
	if strings.Contains(string(rawApply), token) {
		t.Fatalf("frp.apply leaked token: %s", rawApply)
	}

	// Lifecycle IPC methods.
	for _, method := range []string{"frp.refresh", "frp.restart"} {
		res, ierr = callIPC(t, a, method, nil)
		if ierr != nil {
			t.Fatalf("%s: %v", method, ierr)
		}
		if st, _ := res["state"].(map[string]any); st["status"] != "running" || st["running"] != true {
			t.Fatalf("%s state = %+v", method, st)
		}
	}
	if res, ierr = callIPC(t, a, "frp.stop", nil); ierr != nil {
		t.Fatalf("frp.stop: %v", ierr)
	} else if st, _ := res["state"].(map[string]any); st["status"] != "stopped" || st["running"] != false {
		t.Fatalf("stop state = %+v", st)
	}
	if res, ierr = callIPC(t, a, "frp.start", nil); ierr != nil {
		t.Fatalf("frp.start: %v", ierr)
	} else if st, _ := res["state"].(map[string]any); st["status"] != "running" || st["running"] != true {
		t.Fatalf("start state = %+v", st)
	}

	// Keys: frp_credentials requires advanced_ack on create and update.
	if _, ierr := callIPC(t, a, "keys.create", map[string]any{
		"name": "no-ack", "profile": "Default", "advanced": map[string]any{"frp_credentials": true},
	}); ierr == nil || ierr.Code != "advanced_ack_required" {
		t.Fatalf("keys.create frp_credentials without ack err = %+v", ierr)
	}
	defaultKeyID, defaultToken, _ := createKeyViaIPC(t, a, "mcp-default", nil)
	credKeyID, credToken, _ := createKeyViaIPC(t, a, "mcp-cred", map[string]any{
		"advanced": map[string]any{"frp_credentials": true}, "advanced_ack": true,
	})
	if _, ierr := callIPC(t, a, "keys.update", map[string]any{
		"id": defaultKeyID, "advanced": map[string]any{"frp_credentials": true},
	}); ierr == nil || ierr.Code != "advanced_ack_required" {
		t.Fatalf("keys.update frp_credentials without ack err = %+v", ierr)
	}
	// A key without read scope cannot call frp_access_info.
	noReadID, noReadToken, _ := createKeyViaIPC(t, a, "mcp-noread", map[string]any{"scopes": []string{"session"}})
	_ = noReadID

	// Default key: all parameters except the token.
	sc, raw := mcpToolCall(t, a, defaultToken, "frp_access_info", map[string]any{})
	if sc["ok"] != true || sc["frps_running"] != true || sc["frps_status"] != "running" {
		t.Fatalf("default frp_access_info = %+v", sc)
	}
	if sc["credential_access"] != false || sc["token_restricted"] != true || sc["token_configured"] != true {
		t.Fatalf("default credential flags = %+v", sc)
	}
	authObj, _ := sc["auth"].(map[string]any)
	if authObj["method"] != "token" || authObj["token"] != nil {
		t.Fatalf("default auth = %+v", authObj)
	}
	tlsObj, _ := sc["tls"].(map[string]any)
	if tlsObj["enabled"] != true || tlsObj["force"] != true {
		t.Fatalf("default tls = %+v", tlsObj)
	}
	addrList, _ := sc["access_addresses"].([]any)
	if len(addrList) != 1 {
		t.Fatalf("default access addresses (only enabled applied addresses) = %+v", addrList)
	}
	addr0, _ := addrList[0].(map[string]any)
	if addr0["host"] != "203.0.113.10" || addr0["port"] != float64(listenPort) || addr0["address"] != "203.0.113.10:"+itoa(listenPort) {
		t.Fatalf("default address = %+v", addr0)
	}
	frpcObj, _ := sc["frpc"].(map[string]any)
	configs, _ := frpcObj["configs"].([]any)
	if len(configs) != 1 {
		t.Fatalf("default frpc configs = %+v", frpcObj)
	}
	cfg0, _ := configs[0].(map[string]any)
	if cfg0["server_addr"] != "203.0.113.10" || cfg0["server_port"] != float64(listenPort) || cfg0["auth_token"] != nil || cfg0["tls_enable"] != true {
		t.Fatalf("default frpc config[0] = %+v", cfg0)
	}
	toml0, _ := cfg0["config_toml"].(string)
	if !strings.Contains(toml0, "serverAddr = \"203.0.113.10\"") || !strings.Contains(toml0, "auth.token = \"<restricted>\"") || strings.Contains(raw, token) {
		t.Fatalf("default TOML leaked token or missing params:\n%s", toml0)
	}

	// Credential-authorized key: token included in auth, frpc config and TOML.
	_, raw = mcpToolCall(t, a, credToken, "frp_access_info", map[string]any{})
	sc, _ = mcpToolCall(t, a, credToken, "frp_access_info", map[string]any{})
	if sc["credential_access"] != true || sc["token_restricted"] != false {
		t.Fatalf("credential flags = %+v", sc)
	}
	authObj, _ = sc["auth"].(map[string]any)
	if authObj["token"] != token {
		t.Fatalf("credential auth = %+v", authObj)
	}
	frpcObj, _ = sc["frpc"].(map[string]any)
	configs, _ = frpcObj["configs"].([]any)
	cfg0, _ = configs[0].(map[string]any)
	if cfg0["auth_token"] != token {
		t.Fatalf("credential frpc auth_token = %+v", cfg0)
	}
	toml0, _ = cfg0["config_toml"].(string)
	if !strings.Contains(toml0, "auth.token = \""+token+"\"") {
		t.Fatalf("credential TOML missing token:\n%s", toml0)
	}
	// Key without read scope is denied.
	sc, raw = mcpToolCall(t, a, noReadToken, "frp_access_info", map[string]any{})
	if sc["error_code"] != "permission_denied" {
		t.Fatalf("no-read frp_access_info = %+v (%s)", sc, raw)
	}

	// Removing frp_credentials takes effect on the very next MCP call.
	if _, ierr := callIPC(t, a, "keys.update", map[string]any{
		"id": credKeyID, "advanced": map[string]any{"frp_credentials": false},
	}); ierr != nil {
		t.Fatalf("keys.update disable frp_credentials: %v", ierr)
	}
	sc, raw = mcpToolCall(t, a, credToken, "frp_access_info", map[string]any{})
	if authObj, _ := sc["auth"].(map[string]any); authObj["token"] != nil || strings.Contains(raw, token) {
		t.Fatalf("revoked credential still visible: %+v", sc)
	}

	// Audit query must not contain the token or leaked configs anywhere.
	auditRes, ierr := callIPC(t, a, "audit.query", map[string]any{"limit": 200})
	if ierr != nil {
		t.Fatalf("audit.query: %v", ierr)
	}
	auditRaw, _ := json.Marshal(auditRes)
	if strings.Contains(string(auditRaw), token) {
		t.Fatalf("audit history leaked token: %s", auditRaw)
	}
	if !strings.Contains(string(auditRaw), "frp.token_generated") || !strings.Contains(string(auditRaw), "frp_access_info") {
		t.Fatalf("audit history missing frp events/tool call: %s", auditRaw)
	}

	// Emitted frp.updated events must never contain the token.
	eventsMu.Lock()
	defer eventsMu.Unlock()
	sawFrpEvent := false
	for _, ev := range eventsRaw {
		if strings.Contains(ev, token) {
			t.Fatalf("emitted event leaked token: %s", ev)
		}
		if strings.Contains(ev, `"event":"frp.updated"`) {
			sawFrpEvent = true
		}
	}
	if !sawFrpEvent {
		t.Errorf("expected frp.updated events to be emitted")
	}

	// Shutdown stops frps cleanly.
	a.Shutdown(context.Background())
}

func itoa(n int) string {
	b, _ := json.Marshal(n)
	return string(b)
}
