package app

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/audit"
	"github.com/yaofeng/ego-lite-mcp/internal/auth"
	"github.com/yaofeng/ego-lite-mcp/internal/config"
	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/ipc"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/session"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
	"github.com/yaofeng/ego-lite-mcp/internal/tools"
)

type stubEgo struct {
	mu            sync.Mutex
	calls         map[string]int
	finishCount   int32
	takeoverCount int32
	ownership     string
	blockOp       string
	entered       chan struct{}
	profiles      []string
	profilesData  json.RawMessage
	handler       func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool)
}

func newStubEgo() *stubEgo { return &stubEgo{calls: map[string]int{}} }

func (s *stubEgo) RunOp(ctx context.Context, op string, args map[string]any, timeout time.Duration, env []string) (ego.OpResult, *ego.OpError) {
	s.mu.Lock()
	s.calls[op]++
	block := s.blockOp
	entered := s.entered
	handler := s.handler
	profiles := append([]string(nil), s.profiles...)
	profilesData := s.profilesData
	s.mu.Unlock()
	if op == "finish" {
		atomic.AddInt32(&s.finishCount, 1)
	}
	if handler != nil {
		if res, err, handled := handler(op, args); handled {
			return res, err
		}
	}
	if op == block {
		if entered != nil {
			select {
			case entered <- struct{}{}:
			default:
			}
		}
		<-ctx.Done()
		return ego.OpResult{}, &ego.OpError{Code: "canceled", Message: "canceled"}
	}
	if ctx != nil && ctx.Err() != nil {
		return ego.OpResult{}, &ego.OpError{Code: "canceled", Message: "canceled"}
	}
	switch op {
	case "profiles":
		if len(profilesData) > 0 {
			return ego.OpResult{Data: profilesData}, nil
		}
		if profiles == nil {
			profiles = []string{"Default"}
		}
		list := make([]map[string]any, 0, len(profiles))
		for i, n := range profiles {
			list = append(list, map[string]any{"id": n, "name": n, "isDefault": i == 0})
		}
		b, _ := json.Marshal(map[string]any{"profiles": list})
		return ego.OpResult{Data: b}, nil
	case "profile_create":
		var p struct {
			Name string `json:"name"`
		}
		rawArgs, _ := json.Marshal(args)
		_ = json.Unmarshal(rawArgs, &p)
		name := strings.TrimSpace(p.Name)
		if name == "" {
			return ego.OpResult{}, &ego.OpError{Code: "invalid_params", Message: "profile name is required"}
		}
		s.mu.Lock()
		if s.profiles == nil {
			s.profiles = []string{"Default"}
		}
		if s.profilesData != nil {
			var wrapped struct {
				Profiles []map[string]any `json:"profiles"`
			}
			if json.Unmarshal(s.profilesData, &wrapped) == nil && wrapped.Profiles != nil {
				list := make([]string, 0, len(wrapped.Profiles))
				for _, item := range wrapped.Profiles {
					if id, ok := item["id"].(string); ok {
						list = append(list, id)
					}
				}
				s.profiles = list
				s.profilesData = nil
			}
		}
		s.profiles = append(s.profiles, name)
		s.mu.Unlock()
		b, _ := json.Marshal(map[string]any{"id": name, "name": name})
		return ego.OpResult{Data: b}, nil
	case "screenshot":
		return ego.OpResult{Data: json.RawMessage(`{"data_base64":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNkYPhfDwAChwGA60e6kgAAAABJRU5ErkJggg=="}`)}, nil
	case "session_create":
		return ego.OpResult{Data: json.RawMessage(`{"space_id":"space_1"}`)}, nil
	case "ownership":
		own := s.ownership
		if own == "" {
			own = "agent"
		}
		return ego.OpResult{Ownership: own}, nil
	case "handoff":
		return ego.OpResult{Ownership: "agentDelegatedToUser"}, nil
	default:
		return ego.OpResult{}, nil
	}
}

func (s *stubEgo) TakeOverTaskSpace(ctx context.Context, spaceName string, timeout time.Duration) (ego.OpResult, *ego.OpError) {
	atomic.AddInt32(&s.takeoverCount, 1)
	return ego.OpResult{Ownership: "agent"}, nil
}

func (s *stubEgo) setProfiles(names ...string) {
	s.mu.Lock()
	s.profiles = names
	s.profilesData = nil
	s.mu.Unlock()
}

func (s *stubEgo) setProfilesData(raw string) {
	s.mu.Lock()
	s.profilesData = json.RawMessage(raw)
	s.mu.Unlock()
}

func (s *stubEgo) setHandler(h func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool)) {
	s.mu.Lock()
	s.handler = h
	s.mu.Unlock()
}

func (s *stubEgo) count(op string) int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.calls[op]
}

func (s *stubEgo) setBlock(op string) chan struct{} {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.blockOp = op
	s.entered = make(chan struct{}, 1)
	return s.entered
}

func freeAddr(t *testing.T) (string, int) {
	t.Helper()
	// Probe on the wildcard address so the chosen port is free for both
	// loopback and 0.0.0.0/:: listeners used by subsequent tests.
	ln, err := net.Listen("tcp", "0.0.0.0:0")
	if err != nil {
		t.Fatal(err)
	}
	port := ln.Addr().(*net.TCPAddr).Port
	_ = ln.Close()
	return net.JoinHostPort("127.0.0.1", fmt.Sprint(port)), port
}

func openTestApp(t *testing.T, egoRunner session.EgoRunner) *App {
	t.Helper()
	addr, _ := freeAddr(t)
	a, err := Open(Options{
		DataDir:            t.TempDir(),
		Ego:                egoRunner,
		ListenAddrOverride: addr,
		DisableRetention:   true,
	})
	if err != nil {
		t.Fatalf("app.Open: %v", err)
	}
	t.Cleanup(func() { a.Shutdown(context.Background()) })
	return a
}

func callIPC(t *testing.T, a *App, method string, params any) (map[string]any, *ipc.Error) {
	t.Helper()
	var raw json.RawMessage
	if params != nil {
		b, err := json.Marshal(params)
		if err != nil {
			t.Fatal(err)
		}
		raw = b
	} else {
		raw = json.RawMessage(`{}`)
	}
	res, err := a.DispatchIPC(context.Background(), method, raw)
	if err != nil {
		return nil, err
	}
	b, _ := json.Marshal(res)
	var m map[string]any
	_ = json.Unmarshal(b, &m)
	return m, nil
}

func createKeyViaIPC(t *testing.T, a *App, name string, extra map[string]any) (string, string, map[string]any) {
	t.Helper()
	params := map[string]any{"name": name, "profile": "Default"}
	for k, v := range extra {
		params[k] = v
	}
	res, ierr := callIPC(t, a, "keys.create", params)
	if ierr != nil {
		t.Fatalf("keys.create: %v", ierr)
	}
	token, _ := res["token"].(string)
	keyMap, _ := res["key"].(map[string]any)
	id, _ := keyMap["id"].(string)
	if token == "" || id == "" {
		t.Fatalf("keys.create missing token/id: %+v", res)
	}
	return id, token, keyMap
}

func TestIPCKeysSecretOnlyOnce(t *testing.T) {
	a := openTestApp(t, newStubEgo())
	var events []map[string]any
	var evMu sync.Mutex
	a.SetEmit(func(name string, data any) {
		evMu.Lock()
		b, _ := json.Marshal(map[string]any{"event": name, "data": data})
		var m map[string]any
		_ = json.Unmarshal(b, &m)
		events = append(events, m)
		evMu.Unlock()
	})

	keyID, token, _ := createKeyViaIPC(t, a, "alpha", nil)
	_, secret, ok := auth.ParseToken(token)
	if !ok {
		t.Fatalf("generated token invalid: %q", token)
	}
	// list/update/rotate events must never contain the secret/token.
	listRes, ierr := callIPC(t, a, "keys.list", nil)
	if ierr != nil {
		t.Fatal(ierr)
	}
	listJSON, _ := json.Marshal(listRes)
	if strings.Contains(string(listJSON), token) || strings.Contains(string(listJSON), secret) {
		t.Errorf("keys.list leaks secret: %s", listJSON)
	}
	updRes, ierr := callIPC(t, a, "keys.update", map[string]any{"id": keyID, "name": "alpha-renamed"})
	if ierr != nil {
		t.Fatal(ierr)
	}
	updJSON, _ := json.Marshal(updRes)
	if strings.Contains(string(updJSON), token) || strings.Contains(string(updJSON), secret) {
		t.Errorf("keys.update leaks secret: %s", updJSON)
	}
	// Rotation returns a new token once; old secret invalid.
	rot, ierr := callIPC(t, a, "keys.rotate", map[string]any{"id": keyID})
	if ierr != nil {
		t.Fatalf("keys.rotate: %v", ierr)
	}
	newToken, _ := rot["token"].(string)
	if newToken == "" || newToken == token {
		t.Fatalf("rotate did not produce a new token: %+v", rot)
	}
	if strings.Contains(strings.TrimSpace(fmt.Sprint(rot["key"])), newToken) {
		t.Errorf("key metadata contains token")
	}
	// Old secret must no longer authenticate; new one must.
	ln, _ := net.Listen("tcp", "127.0.0.1:0")
	_ = ln.Close()
	authn := auth.NewAuthenticator(a.Store())
	for _, tc := range []struct {
		tok  string
		want bool
	}{{token, false}, {newToken, true}} {
		r, _ := http.NewRequest(http.MethodPost, "/mcp", nil)
		r.Header.Set("Authorization", "Bearer "+tc.tok)
		_, apiErr := authn.Authenticate(r)
		if (apiErr == nil) != tc.want {
			t.Errorf("authenticate old/new: want %v got err=%v", tc.want, apiErr)
		}
	}
	// Events never contain secrets/tokens.
	evMu.Lock()
	evJSON, _ := json.Marshal(events)
	evMu.Unlock()
	if strings.Contains(string(evJSON), token) || strings.Contains(string(evJSON), newToken) || strings.Contains(string(evJSON), secret) {
		t.Errorf("events leak secret: %s", evJSON)
	}
	// Database (including WAL) never contains plaintext tokens/secrets.
	entries, _ := os.ReadDir(a.DataDir())
	for _, e := range entries {
		if e.IsDir() {
			continue
		}
		data, _ := os.ReadFile(filepath.Join(a.DataDir(), e.Name()))
		for _, needle := range []string{token, secret, newToken} {
			if strings.Contains(string(data), needle) {
				t.Errorf("DB file %s contains plaintext secret material", e.Name())
			}
		}
	}
	// Advanced capabilities require advanced_ack.
	if _, ierr := callIPC(t, a, "keys.create", map[string]any{"name": "adv", "advanced": map[string]any{"cdp": true}}); ierr == nil || ierr.Code != "advanced_ack_required" {
		t.Errorf("advanced create without ack err = %v", ierr)
	}
	advID, _, _ := createKeyViaIPC(t, a, "adv-ok", map[string]any{"advanced": map[string]any{"cdp": true}, "advanced_ack": true})
	if _, ierr := callIPC(t, a, "keys.update", map[string]any{"id": advID, "advanced": map[string]any{"cdp": true, "page_script": true}}); ierr == nil || ierr.Code != "advanced_ack_required" {
		t.Errorf("advanced enable without ack err = %v", ierr)
	}
	if _, ierr := callIPC(t, a, "keys.update", map[string]any{"id": advID, "advanced": map[string]any{"cdp": true, "page_script": true}, "advanced_ack": true}); ierr != nil {
		t.Fatalf("advanced update with ack: %v", ierr)
	}
	page, _ := a.Recorder().Query(store.AuditFilter{Tool: "key.permissions_changed", Limit: 5})
	if len(page.Items) != 1 || !strings.Contains(page.Items[0].ParamsRedacted, "local_user") || !strings.Contains(page.Items[0].ParamsRedacted, "before") || !strings.Contains(page.Items[0].ParamsRedacted, "after") {
		t.Errorf("permissions_changed audit = %+v", page.Items)
	}
	// Revoke.
	if _, ierr := callIPC(t, a, "keys.revoke", map[string]any{"id": keyID}); ierr != nil {
		t.Errorf("keys.revoke: %v", ierr)
	}
	k, _ := a.Store().GetKey(keyID)
	if !k.Revoked {
		t.Errorf("key not marked revoked")
	}
}

func TestIPCSettingsRebindAtomic(t *testing.T) {
	a := openTestApp(t, newStubEgo())
	cur := a.CurrentSettings()
	url1 := a.URL()
	// Old listener serves.
	resp, err := http.Get(url1)
	if err != nil {
		t.Fatalf("old listener unreachable: %v", err)
	}
	resp.Body.Close()
	if resp.StatusCode != 401 {
		t.Errorf("old listener status = %d, want 401", resp.StatusCode)
	}

	// Occupy a new port; rebind must fail and leave old listener serving.
	occ, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	busyPort := occ.Addr().(*net.TCPAddr).Port
	_, ierr := callIPC(t, a, "settings.update", map[string]any{"listen_port": busyPort})
	if ierr == nil || ierr.Code != "listen_failed" {
		t.Fatalf("rebind to busy port err = %v, want listen_failed", ierr)
	}
	if a.CurrentSettings().ListenPort != cur.ListenPort || a.URL() != url1 {
		t.Errorf("settings mutated after failed rebind")
	}
	resp, err = http.Get(url1)
	if err != nil {
		t.Fatalf("old listener broken after failed rebind: %v", err)
	}
	resp.Body.Close()
	if resp.StatusCode != 401 {
		t.Errorf("old listener status after failed rebind = %d", resp.StatusCode)
	}
	_ = occ.Close()

	// Successful rebind.
	newAddr, newPort := freeAddr(t)
	_ = newAddr
	updated, ierr := callIPC(t, a, "settings.update", map[string]any{"listen_port": newPort, "allowed_origins": []string{"https://ok.test"}})
	if ierr != nil {
		t.Fatalf("rebind: %v", ierr)
	}
	url2, _ := updated["url"].(string)
	if url2 == "" || url2 == url1 {
		t.Errorf("url did not update: %q -> %q", url1, url2)
	}
	// New listener serves, old refuses.
	resp, err = http.Get(url2)
	if err != nil {
		t.Fatalf("new listener unreachable: %v", err)
	}
	resp.Body.Close()
	if resp.StatusCode != 401 {
		t.Errorf("new listener status = %d, want 401", resp.StatusCode)
	}
	if _, err := http.Get(url1); err == nil {
		t.Errorf("old listener still accepting connections after rebind")
	}
	// Persisted to store.
	got, ierr := callIPC(t, a, "settings.get", nil)
	if ierr != nil {
		t.Fatal(ierr)
	}
	settingsMap, _ := got["settings"].(map[string]any)
	if settingsMap["listen_port"] != float64(newPort) {
		t.Errorf("settings.get listen_port = %v, want %d", settingsMap["listen_port"], newPort)
	}
	vals, _ := a.Store().GetSettings()
	if !strings.Contains(vals["settings"], fmt.Sprintf(`"listen_port":%d`, newPort)) {
		t.Errorf("settings not persisted: %s", vals["settings"])
	}
}

func TestIPCPauseAndRevokeCancel(t *testing.T) {
	stub := newStubEgo()
	a := openTestApp(t, stub)
	keyID, token, keyMap := createKeyViaIPC(t, a, "k1", nil)
	_ = keyMap
	// Create two sessions: one active, one waiting_user.
	s1, terr := a.Sessions().Create(context.Background(), keyID, "k1", policy.DefaultPermission("Default"))
	if terr != nil {
		t.Fatal(terr)
	}
	s2, terr := a.Sessions().Create(context.Background(), keyID, "k1", policy.DefaultPermission("Default"))
	if terr != nil {
		t.Fatal(terr)
	}
	lease2, terr := a.Sessions().Acquire(context.Background(), keyID, s2.ID)
	if terr != nil {
		t.Fatal(terr)
	}
	if terr := lease2.Handoff(context.Background(), "user"); terr != nil {
		t.Fatal(terr)
	}
	lease2.Release()

	entered := stub.setBlock("navigate")
	call := CallForTest(keyID, token, "k1")
	resultCh := make(chan ResultAlias, 1)
	go func() {
		res := a.registry.CallTool(context.Background(), call, "navigate", json.RawMessage(`{"browser_session_id":"`+s1.ID+`","url":"https://example.com/"}`))
		resultCh <- ResultAlias{IsError: res.IsError, Code: res.ErrorCode}
	}()
	select {
	case <-entered:
	case <-time.After(2 * time.Second):
		t.Fatal("navigate did not reach runtime")
	}
	// Global pause cancels in-flight call and blocks subsequent HTTP requests.
	if _, ierr := callIPC(t, a, "system.pause", map[string]any{"paused": true}); ierr != nil {
		t.Fatalf("system.pause: %v", ierr)
	}
	select {
	case res := <-resultCh:
		if !res.IsError || res.Code != "canceled" {
			t.Errorf("in-flight call after pause = %+v, want canceled", res)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("in-flight call not canceled by pause")
	}
	req, _ := http.NewRequest(http.MethodGet, a.URL(), nil)
	req.Header.Set("Authorization", "Bearer "+token)
	req.Header.Set("MCP-Protocol-Version", "2026-07-28")
	resp, err := http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	resp.Body.Close()
	if resp.StatusCode != 403 {
		t.Errorf("paused HTTP status = %d, want 403", resp.StatusCode)
	}
	// Resume: HTTP works again (stateless GET -> 405 from SDK, auth passed).
	if _, ierr := callIPC(t, a, "system.pause", map[string]any{"paused": false}); ierr != nil {
		t.Fatal(ierr)
	}
	req, _ = http.NewRequest(http.MethodGet, a.URL(), nil)
	req.Header.Set("Authorization", "Bearer "+token)
	req.Header.Set("MCP-Protocol-Version", "2026-07-28")
	resp, err = http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	resp.Body.Close()
	if resp.StatusCode != http.StatusMethodNotAllowed {
		t.Errorf("after resume HTTP status = %d, want 405", resp.StatusCode)
	}

	// Revoke cancels in-flight call; active session finished; waiting session
	// only marked revoked (no finish, no takeover).
	entered = stub.setBlock("navigate")
	resultCh2 := make(chan ResultAlias, 1)
	go func() {
		res := a.registry.CallTool(context.Background(), call, "navigate", json.RawMessage(`{"browser_session_id":"`+s1.ID+`","url":"https://example.com/"}`))
		resultCh2 <- ResultAlias{IsError: res.IsError, Code: res.ErrorCode}
	}()
	<-entered
	finishBefore := atomic.LoadInt32(&stub.finishCount)
	if _, ierr := callIPC(t, a, "keys.revoke", map[string]any{"id": keyID}); ierr != nil {
		t.Fatalf("keys.revoke: %v", ierr)
	}
	select {
	case res := <-resultCh2:
		if !res.IsError {
			t.Errorf("in-flight call after revoke should fail: %+v", res)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("in-flight call not canceled by revoke")
	}
	if atomic.LoadInt32(&stub.finishCount)-finishBefore != 1 {
		t.Errorf("revoke should finish exactly the active session, finish delta=%d", atomic.LoadInt32(&stub.finishCount)-finishBefore)
	}
	if atomic.LoadInt32(&stub.takeoverCount) != 0 {
		t.Errorf("revoke must not takeover")
	}
	sess1, _ := a.Store().GetSession(s1.ID)
	sess2, _ := a.Store().GetSession(s2.ID)
	if sess1.State != session.StateRevoked || sess2.State != session.StateRevoked {
		t.Errorf("session states after revoke: %s %s", sess1.State, sess2.State)
	}
	// Subsequent HTTP request with revoked key -> 403 key_revoked.
	req, _ = http.NewRequest(http.MethodGet, a.URL(), nil)
	req.Header.Set("Authorization", "Bearer "+token)
	req.Header.Set("MCP-Protocol-Version", "2026-07-28")
	resp, err = http.DefaultClient.Do(req)
	if err != nil {
		t.Fatal(err)
	}
	resp.Body.Close()
	if resp.StatusCode != 403 {
		t.Errorf("revoked key HTTP status = %d, want 403", resp.StatusCode)
	}
}

type ResultAlias struct {
	IsError bool
	Code    string
}

func CallForTest(keyID, token, name string) tools.Call {
	return tools.Call{KeyID: keyID, KeyName: name, RequestID: audit.NewID("req_"), Permission: policy.DefaultPermission("Default")}
}

func TestIPCApprovalOnlyPath(t *testing.T) {
	stub := newStubEgo()
	a := openTestApp(t, stub)
	ctx := context.Background()
	keyID, _, _ := createKeyViaIPC(t, a, "k1", nil)
	perm := policy.DefaultPermission("Default")
	s1, _ := a.Sessions().Create(ctx, keyID, "k1", perm)
	s2, _ := a.Sessions().Create(ctx, keyID, "k1", perm)

	// Waiting_user session via handoff.
	lease, terr := a.Sessions().Acquire(ctx, keyID, s1.ID)
	if terr != nil {
		t.Fatal(terr)
	}
	if terr := lease.Handoff(ctx, "need user"); terr != nil {
		t.Fatal(terr)
	}
	approval, terr := lease.RequestResume(ctx, "please resume")
	if terr != nil {
		t.Fatal(terr)
	}
	lease.Release()
	if atomic.LoadInt32(&stub.takeoverCount) != 0 {
		t.Errorf("resume_request must not take over")
	}
	// IPC sessions.cancel returns 0 (no queued/in-flight calls) and leaves state.
	if res, ierr := callIPC(t, a, "sessions.cancel", map[string]any{"id": s1.ID}); ierr != nil || res["canceled"] != float64(0) {
		t.Errorf("sessions.cancel = %+v err=%v", res, ierr)
	}
	// Reject via IPC: stays waiting_user, no takeover.
	dec, ierr := callIPC(t, a, "approvals.decide", map[string]any{"id": approval.ID, "decision": "reject"})
	if ierr != nil {
		t.Fatalf("reject: %v", ierr)
	}
	if dec["approval"].(map[string]any)["status"] != "rejected" || atomic.LoadInt32(&stub.takeoverCount) != 0 {
		t.Errorf("reject result = %+v", dec)
	}
	// New approval, approve via IPC -> takeover exactly once, active+fresh_read.
	lease2, terr := a.Sessions().Acquire(ctx, keyID, s1.ID)
	if terr != nil {
		t.Fatal(terr)
	}
	approval2, terr := lease2.RequestResume(ctx, "again")
	if terr != nil {
		t.Fatal(terr)
	}
	lease2.Release()
	dec2, ierr := callIPC(t, a, "approvals.decide", map[string]any{"id": approval2.ID, "decision": "approve"})
	if ierr != nil {
		t.Fatalf("approve: %v", ierr)
	}
	if atomic.LoadInt32(&stub.takeoverCount) != 1 {
		t.Errorf("takeover count = %d, want 1", atomic.LoadInt32(&stub.takeoverCount))
	}
	sessMap, _ := dec2["session"].(map[string]any)
	if sessMap["state"] != session.StateActive || sessMap["fresh_read_required"] != true {
		t.Errorf("approved session = %+v", sessMap)
	}
	// sessions.close on waiting_user session s2: no finish, no takeover.
	lease3, terr := a.Sessions().Acquire(ctx, keyID, s2.ID)
	if terr != nil {
		t.Fatal(terr)
	}
	if terr := lease3.Handoff(ctx, "user"); terr != nil {
		t.Fatal(terr)
	}
	lease3.Release()
	finishBefore := atomic.LoadInt32(&stub.finishCount)
	if _, ierr := callIPC(t, a, "sessions.close", map[string]any{"id": s2.ID}); ierr != nil {
		t.Fatalf("sessions.close waiting_user: %v", ierr)
	}
	if atomic.LoadInt32(&stub.finishCount) != finishBefore {
		t.Errorf("sessions.close on waiting_user must not call finish")
	}
	if atomic.LoadInt32(&stub.takeoverCount) != 1 {
		t.Errorf("sessions.close must not take over")
	}
	// sessions.recover: interrupted + user ownership -> waiting_user, no takeover;
	// interrupted + agent -> active.
	s3, _ := a.Sessions().Create(ctx, keyID, "k1", perm)
	storeSess, _ := a.Store().GetSession(s3.ID)
	storeSess.State = session.StateInterrupted
	_ = a.Store().UpdateSession(storeSess)
	stub.ownership = "agentDelegatedToUser"
	recRes, ierr := callIPC(t, a, "sessions.recover", map[string]any{"id": s3.ID})
	if ierr != nil {
		t.Fatalf("recover user: %v", ierr)
	}
	if recRes["session"].(map[string]any)["state"] != session.StateWaitingUser {
		t.Errorf("recover with user ownership = %+v", recRes)
	}
	stub.ownership = ""
	storeSess.State = session.StateInterrupted
	_ = a.Store().UpdateSession(storeSess)
	recRes2, ierr := callIPC(t, a, "sessions.recover", map[string]any{"id": s3.ID})
	if ierr != nil {
		t.Fatalf("recover agent: %v", ierr)
	}
	if recRes2["session"].(map[string]any)["state"] != session.StateActive {
		t.Errorf("recover with agent ownership = %+v", recRes2)
	}
	if atomic.LoadInt32(&stub.takeoverCount) != 1 {
		t.Errorf("recover must never take over")
	}
	// Active session close calls finish once.
	finishBefore = atomic.LoadInt32(&stub.finishCount)
	if _, ierr := callIPC(t, a, "sessions.close", map[string]any{"id": s3.ID}); ierr != nil {
		t.Fatalf("sessions.close active: %v", ierr)
	}
	if atomic.LoadInt32(&stub.finishCount)-finishBefore != 1 {
		t.Errorf("sessions.close active should call finish once")
	}
}

func TestIPCAuditQueryStatsScreenshots(t *testing.T) {
	a := openTestApp(t, newStubEgo())
	// Seed audit rows through the recorder.
	for i := 0; i < 5; i++ {
		reqID := audit.NewID("req_")
		_, err := a.Recorder().BeginRequest(store.AuditRequest{ID: reqID, TS: int64(1000 + i), Tool: "click", KeyID: "k1", BrowserSessionID: "sess_1", Decision: "allow"})
		if err != nil {
			t.Fatal(err)
		}
		_ = a.Recorder().FinalizeRequest(store.FinalizeData{ID: reqID, Tool: "click", KeyID: "k1", BrowserSessionID: "sess_1", Decision: "allow", ResultStatus: "success", DurationMs: int64(10 + i)})
	}
	page, ierr := callIPC(t, a, "audit.query", map[string]any{"session_id": "sess_1", "limit": 2})
	if ierr != nil {
		t.Fatalf("audit.query: %v", ierr)
	}
	items, _ := page["items"].([]any)
	if len(items) != 2 || page["next_cursor"] == nil {
		t.Errorf("audit.query page = %+v", page)
	}
	stats, ierr := callIPC(t, a, "audit.stats", map[string]any{"key_id": "k1"})
	if ierr != nil {
		t.Fatalf("audit.stats: %v", ierr)
	}
	if stats["total"] != float64(5) {
		t.Errorf("audit.stats total = %v", stats["total"])
	}
	sessPage, ierr := callIPC(t, a, "audit.session", map[string]any{"session_id": "sess_1", "limit": 10})
	if ierr != nil {
		t.Fatalf("audit.session: %v", ierr)
	}
	if items, _ := sessPage["items"].([]any); len(items) != 5 {
		t.Errorf("audit.session items = %d", len(items))
	}
	// Screenshot get from session cache, then gone after close/removal.
	shotID, err := a.Screenshots().Save("req_1", "sess_1", "image/png", []byte("png-bytes"))
	if err != nil {
		t.Fatal(err)
	}
	shot, ierr := callIPC(t, a, "screenshots.get", map[string]any{"id": shotID})
	if ierr != nil {
		t.Fatalf("screenshots.get: %v", ierr)
	}
	raw, _ := base64.StdEncoding.DecodeString(shot["data_base64"].(string))
	if string(raw) != "png-bytes" {
		t.Errorf("screenshot data = %q", raw)
	}
	a.Screenshots().RemoveSession("sess_1")
	if _, ierr := callIPC(t, a, "screenshots.get", map[string]any{"id": shotID}); ierr == nil || ierr.Code != "screenshot_not_found" {
		t.Errorf("screenshots.get after close err = %v", ierr)
	}
	if _, ierr := callIPC(t, a, "screenshots.get", map[string]any{"id": "missing"}); ierr == nil || ierr.Code != "screenshot_not_found" {
		t.Errorf("screenshots.get missing err = %v", ierr)
	}
}

func buildFakeEgoAppTest(t *testing.T) string {
	t.Helper()
	bin := filepath.Join(t.TempDir(), "fakeego")
	cmd := exec.Command("go", "build", "-o", bin, "../../testdata/fakeego")
	cmd.Env = append(os.Environ(), "CGO_ENABLED=0")
	if out, err := cmd.CombinedOutput(); err != nil {
		t.Fatalf("build fakeego: %v\n%s", err, out)
	}
	return bin
}

func TestIPCShutdownCleanupAndStdinEOF(t *testing.T) {
	fakeego := buildFakeEgoAppTest(t)
	addr, _ := freeAddr(t)
	a, err := Open(Options{DataDir: t.TempDir(), EgoBrowserPath: fakeego, ListenAddrOverride: addr, DisableRetention: true})
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	defer a.Shutdown(context.Background())
	keyID, _, _ := createKeyViaIPC(t, a, "k1", nil)
	sess, terr := a.Sessions().Create(context.Background(), keyID, "k1", policy.DefaultPermission("Default"))
	if terr != nil {
		t.Fatal(terr)
	}
	// Start a legacy probe child (fakeego hang + grandchild).
	pidFile := filepath.Join(t.TempDir(), "grandchild.pid")
	readyFile := filepath.Join(t.TempDir(), "ready")
	probeCh := make(chan map[string]any, 1)
	go func() {
		res, _ := a.DispatchIPC(context.Background(), "system.probe_child", json.RawMessage(fmt.Sprintf(
			`{"op":"probe","args":{},"env":{"FAKEEGO_SCENARIO":"hang","FAKEEGO_HANG_MS":"60000","FAKEEGO_GRANDCHILD_PIDFILE":%q,"FAKEEGO_READY_FILE":%q},"timeout_ms":60000}`,
			pidFile, readyFile)))
		b, _ := json.Marshal(res)
		var m map[string]any
		_ = json.Unmarshal(b, &m)
		probeCh <- m
	}()
	deadline := time.Now().Add(5 * time.Second)
	for time.Now().Before(deadline) {
		if _, err := os.Stat(readyFile); err == nil {
			break
		}
		time.Sleep(20 * time.Millisecond)
	}
	if _, err := os.Stat(readyFile); err != nil {
		t.Fatalf("fakeego did not become ready: %v", err)
	}
	pidBytes, _ := os.ReadFile(pidFile)
	var grandPID int
	fmt.Sscanf(strings.TrimSpace(string(pidBytes)), "%d", &grandPID)
	if grandPID <= 0 {
		t.Fatalf("grandchild pid missing: %q", pidBytes)
	}
	// Old HTTP listener serves.
	resp, err := http.Get(a.URL())
	if err != nil {
		t.Fatalf("HTTP listener not serving: %v", err)
	}
	resp.Body.Close()

	a.Shutdown(context.Background())
	// Listener stopped.
	if _, err := http.Get(a.URL()); err == nil {
		t.Errorf("HTTP listener still serving after shutdown")
	}
	// Probe child response indicates cancellation and tree is killed.
	select {
	case pr := <-probeCh:
		if pr["canceled"] != true {
			t.Errorf("probe result after shutdown = %+v", pr)
		}
	case <-time.After(3 * time.Second):
		t.Fatal("probe did not return after shutdown")
	}
	waitGone(t, grandPID, 2*time.Second)
	// Session marked interrupted.
	// Store is closed after Shutdown; check via a fresh store open on same DB.
	reopened, err := store.Open(filepath.Join(a.DataDir(), "state.db"))
	if err != nil {
		t.Fatalf("reopen store: %v", err)
	}
	defer reopened.Close()
	got, err := reopened.GetSession(sess.ID)
	if err != nil || got.State != session.StateInterrupted {
		t.Errorf("session after shutdown = %+v err=%v", got, err)
	}

	// IPC stdin EOF path: Serve returns and onShutdown hook fires.
	addr2, _ := freeAddr(t)
	a2, err := Open(Options{DataDir: t.TempDir(), Ego: newStubEgo(), ListenAddrOverride: addr2, DisableRetention: true})
	if err != nil {
		t.Fatalf("Open a2: %v", err)
	}
	defer a2.Shutdown(context.Background())
	pr, pw := io.Pipe()
	outR, outW := io.Pipe()
	srv := ipc.NewServer(a2.DispatchIPC, outW)
	a2.SetEmit(srv.Emit)
	stopped := make(chan struct{})
	srv.SetOnShutdown(func() { a2.CancelRunning(); close(stopped) })
	done := make(chan error, 1)
	go func() { done <- srv.Serve(context.Background(), pr) }()
	go func() { io.Copy(io.Discard, outR) }()
	// Wait for service.started by closing stdin (EOF) and ensure shutdown hook fires promptly.
	start := time.Now()
	_ = pw.Close()
	select {
	case <-done:
	case <-time.After(2 * time.Second):
		t.Fatal("IPC server did not stop on stdin EOF")
	}
	select {
	case <-stopped:
	case <-time.After(time.Second):
		t.Fatal("onShutdown hook did not fire on stdin EOF")
	}
	if elapsed := time.Since(start); elapsed > 2*time.Second {
		t.Errorf("stdin EOF shutdown took %s", elapsed)
	}
}

func waitGone(t *testing.T, pid int, timeout time.Duration) {
	t.Helper()
	deadline := time.Now().Add(timeout)
	for time.Now().Before(deadline) {
		out, err := exec.Command("ps", "-o", "stat=", "-p", fmt.Sprint(pid)).Output()
		if err != nil || strings.HasPrefix(strings.TrimSpace(string(out)), "Z") || strings.TrimSpace(string(out)) == "" {
			return
		}
		time.Sleep(20 * time.Millisecond)
	}
	t.Errorf("process %d still alive after %s", pid, timeout)
}

func TestSingleSidecarLock(t *testing.T) {
	addr1, _ := freeAddr(t)
	a1, err := Open(Options{DataDir: t.TempDir(), Ego: newStubEgo(), ListenAddrOverride: addr1, DisableRetention: true})
	if err != nil {
		t.Fatalf("first Open: %v", err)
	}
	// Use the same data dir for a second instance; it must fail with already_running.
	addr2, _ := freeAddr(t)
	_, err = Open(Options{DataDir: a1.DataDir(), Ego: newStubEgo(), ListenAddrOverride: addr2, DisableRetention: true})
	if err == nil {
		t.Fatal("second Open on same data dir succeeded")
	}
	ae, ok := err.(*Error)
	if !ok || ae.Code != "already_running" {
		t.Errorf("second Open error = %v, want already_running", err)
	}
	a1.Shutdown(context.Background())
	// After shutdown the lock is released.
	addr3, _ := freeAddr(t)
	a3, err := Open(Options{DataDir: a1.DataDir(), Ego: newStubEgo(), ListenAddrOverride: addr3, DisableRetention: true})
	if err != nil {
		t.Fatalf("Open after shutdown: %v", err)
	}
	a3.Shutdown(context.Background())
}

func TestSettingsURLFieldsAndExternalURL(t *testing.T) {
	a := openTestApp(t, newStubEgo())
	cur := a.CurrentSettings()

	got, ierr := callIPC(t, a, "settings.get", nil)
	if ierr != nil {
		t.Fatalf("settings.get: %v", ierr)
	}
	local, _ := got["local_url"].(string)
	if local != fmt.Sprintf("http://%s/mcp", cur.ListenAddr()) {
		t.Errorf("loopback local_url = %q, want http://%s/mcp", local, cur.ListenAddr())
	}
	if got["url"] != local {
		t.Errorf("loopback url = %v, want %q", got["url"], local)
	}
	settingsMap, _ := got["settings"].(map[string]any)
	if _, ok := settingsMap["external_url"]; !ok {
		t.Errorf("settings.get missing external_url: %v", settingsMap)
	}

	// reverse_proxy requires an explicit https external_url on update.
	if _, ierr := callIPC(t, a, "settings.update", map[string]any{"network_mode": "reverse_proxy"}); ierr == nil || ierr.Code != "external_url_required" {
		t.Fatalf("reverse_proxy without external_url err = %v, want external_url_required", ierr)
	}
	if _, ierr := callIPC(t, a, "settings.update", map[string]any{"network_mode": "reverse_proxy", "external_url": "http://mcp.example.test/mcp"}); ierr == nil || ierr.Code != "invalid_external_url" {
		t.Fatalf("reverse_proxy http external_url err = %v, want invalid_external_url", ierr)
	}
	updated, ierr := callIPC(t, a, "settings.update", map[string]any{
		"network_mode": "reverse_proxy",
		"external_url": "https://mcp.example.test/mcp",
	})
	if ierr != nil {
		t.Fatalf("reverse_proxy update: %v", ierr)
	}
	if updated["url"] != "https://mcp.example.test/mcp" {
		t.Errorf("reverse_proxy url = %v, want external_url", updated["url"])
	}
	localProxy, _ := updated["local_url"].(string)
	if !strings.HasPrefix(localProxy, fmt.Sprintf("http://%s", cur.ListenAddr())) {
		t.Errorf("reverse_proxy local_url = %q, want sidecar listen url", localProxy)
	}
	if a.URL() != "https://mcp.example.test/mcp" {
		t.Errorf("App.URL() = %q, want external_url", a.URL())
	}
	if a.LocalURL() != localProxy {
		t.Errorf("App.LocalURL() = %q, want %q", a.LocalURL(), localProxy)
	}
	got, ierr = callIPC(t, a, "settings.get", nil)
	if ierr != nil {
		t.Fatalf("settings.get after update: %v", ierr)
	}
	settingsMap, _ = got["settings"].(map[string]any)
	if settingsMap["external_url"] != "https://mcp.example.test/mcp" {
		t.Errorf("persisted external_url = %v", settingsMap["external_url"])
	}
	status, ierr := callIPC(t, a, "system.status", nil)
	if ierr != nil {
		t.Fatalf("system.status: %v", ierr)
	}
	if status["url"] != "https://mcp.example.test/mcp" || status["local_url"] != localProxy {
		t.Errorf("status url/local_url = %v / %v", status["url"], status["local_url"])
	}

	// VPN wildcard listen has no unique client URL unless external_url is set.
	// Retry with a fresh ephemeral port if another test/process grabbed it
	// between the probe and the bind.
	var wildcardPort int
	for attempt := 0; ; attempt++ {
		wildcardPort = 0
		_, wildcardPort = freeAddr(t)
		updated, ierr = callIPC(t, a, "settings.update", map[string]any{
			"network_mode": "vpn",
			"listen_host":  "0.0.0.0",
			"listen_port":  wildcardPort,
			"external_url": "",
		})
		if ierr == nil {
			break
		}
		if ierr.Code != "listen_failed" || attempt >= 4 {
			t.Fatalf("vpn wildcard update: %v", ierr)
		}
	}
	if updated["url"] != "" {
		t.Errorf("vpn wildcard url = %v, want empty", updated["url"])
	}
	if updated["local_url"] != fmt.Sprintf("http://0.0.0.0:%d/mcp", wildcardPort) {
		t.Errorf("vpn wildcard local_url = %v", updated["local_url"])
	}
	updated, ierr = callIPC(t, a, "settings.update", map[string]any{
		"external_url": "http://mcp.lan.test:8080/mcp",
	})
	if ierr != nil {
		t.Fatalf("vpn external url update: %v", ierr)
	}
	if updated["url"] != "http://mcp.lan.test:8080/mcp" {
		t.Errorf("vpn custom external url = %v", updated["url"])
	}

	// dev_plaintext non-loopback still requires the explicit risk switch.
	if _, ierr := callIPC(t, a, "settings.update", map[string]any{"network_mode": "dev_plaintext"}); ierr == nil || ierr.Code != "plaintext_remote_forbidden" {
		t.Fatalf("dev_plaintext without ack err = %v, want plaintext_remote_forbidden", ierr)
	}
}

func TestValidateStoredAllowsLegacyReverseProxyAtStartup(t *testing.T) {
	dir := t.TempDir()
	addr, port := freeAddr(t)
	_ = addr
	// Seed a legacy persisted reverse_proxy settings row without external_url.
	st, err := store.Open(filepath.Join(dir, "state.db"))
	if err != nil {
		t.Fatal(err)
	}
	legacy := `{"listen_host":"127.0.0.1","listen_port":` + fmt.Sprint(port) + `,"network_mode":"reverse_proxy","retention_days":30,"screenshot_storage":"session_cache","upload_roots":[],"download_root":"","max_upload_bytes":1,"max_download_file_bytes":1,"max_download_session_bytes":1,"max_request_body_bytes":1,"handoff_approval_ttl_seconds":120,"mcp_session_idle_minutes":30,"max_sessions_per_key":4,"max_sessions_total":8}`
	if err := st.SetSettings(map[string]string{"settings": legacy}); err != nil {
		t.Fatal(err)
	}
	_ = st.Close()
	a, err := Open(Options{DataDir: dir, Ego: newStubEgo(), DisableRetention: true})
	if err != nil {
		t.Fatalf("Open legacy reverse_proxy: %v", err)
	}
	defer a.Shutdown(context.Background())
	if a.URL() != "" {
		t.Errorf("legacy reverse_proxy url = %q, want empty (pending)", a.URL())
	}
	if a.CurrentSettings().ExternalURL != "" {
		t.Errorf("legacy external_url = %q", a.CurrentSettings().ExternalURL)
	}
}

func TestAuditUpdatedEventEmittedOnFinalize(t *testing.T) {
	a := openTestApp(t, newStubEgo())
	var mu sync.Mutex
	var events []map[string]any
	a.SetEmit(func(name string, data any) {
		if name != "audit.updated" {
			return
		}
		b, _ := json.Marshal(data)
		var m map[string]any
		_ = json.Unmarshal(b, &m)
		mu.Lock()
		events = append(events, m)
		mu.Unlock()
	})
	begun, err := a.Recorder().BeginRequest(store.AuditRequest{Tool: "click", KeyID: "k1", BrowserSessionID: "sess_1"})
	if err != nil {
		t.Fatalf("BeginRequest: %v", err)
	}
	if err := a.Recorder().FinalizeRequest(store.FinalizeData{
		ID: begun.ID, Tool: "click", MCPMethod: "tools/call", KeyID: "k1",
		BrowserSessionID: "sess_1", Decision: "allow", ResultStatus: "success",
	}); err != nil {
		t.Fatalf("FinalizeRequest: %v", err)
	}
	mu.Lock()
	defer mu.Unlock()
	if len(events) != 1 {
		t.Fatalf("audit.updated events = %d, want 1", len(events))
	}
	ev := events[0]
	if ev["id"] != begun.ID || ev["tool"] != "click" || ev["result_status"] != "success" || ev["session_id"] != "sess_1" {
		t.Errorf("unexpected audit.updated payload: %v", ev)
	}
}

func TestAccessURLTreatsUnspecifiedAddressesAsPending(t *testing.T) {
	for _, host := range []string{"0.0.0.0", "::", "0:0:0:0:0:0:0:0"} {
		s := config.Default(t.TempDir())
		s.NetworkMode = "vpn"
		s.ListenHost = host
		s.ListenPort = 38471
		if got := accessURL(s); got != "" {
			t.Errorf("accessURL(%q) = %q, want empty", host, got)
		}
		if got := localServiceURL(s); !strings.Contains(got, "38471") {
			t.Errorf("localServiceURL(%q) = %q", host, got)
		}
	}
}
