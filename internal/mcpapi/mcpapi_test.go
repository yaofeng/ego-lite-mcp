package mcpapi

import (
	"bytes"
	"context"
	"encoding/base64"
	"encoding/json"
	"io"
	"net/http"
	"net/http/httptest"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/yaofeng/ego-lite-mcp/internal/audit"
	"github.com/yaofeng/ego-lite-mcp/internal/auth"
	"github.com/yaofeng/ego-lite-mcp/internal/config"
	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/session"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
	"github.com/yaofeng/ego-lite-mcp/internal/tools"
)

type stubEgo struct {
	mu      sync.Mutex
	calls   map[string]int
	handler func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool)
}

func (s *stubEgo) setHandler(h func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool)) {
	s.mu.Lock()
	s.handler = h
	s.mu.Unlock()
}

func newStubEgo() *stubEgo { return &stubEgo{calls: map[string]int{}} }

func (s *stubEgo) RunOp(ctx context.Context, op string, args map[string]any, timeout time.Duration, env []string) (ego.OpResult, *ego.OpError) {
	s.mu.Lock()
	s.calls[op]++
	h := s.handler
	cp := map[string]any{}
	for k, v := range args {
		cp[k] = v
	}
	s.mu.Unlock()
	if ctx != nil && ctx.Err() != nil {
		return ego.OpResult{}, &ego.OpError{Code: "canceled", Message: "canceled"}
	}
	if h != nil {
		if res, err, handled := h(op, cp); handled {
			return res, err
		}
	}
	switch op {
	case "profiles":
		return ego.OpResult{Data: json.RawMessage(`{"profiles":[{"name":"Default","is_default":true}]}`)}, nil
	case "session_create":
		return ego.OpResult{Data: json.RawMessage(`{"space_id":"space_1"}`)}, nil
	case "ownership":
		return ego.OpResult{Ownership: "agent"}, nil
	case "handoff":
		return ego.OpResult{Ownership: "agentDelegatedToUser"}, nil
	default:
		return ego.OpResult{}, nil
	}
}

func (s *stubEgo) TakeOverTaskSpace(ctx context.Context, spaceName string, timeout time.Duration) (ego.OpResult, *ego.OpError) {
	s.mu.Lock()
	s.calls["takeover"]++
	s.mu.Unlock()
	return ego.OpResult{Ownership: "agent"}, nil
}

func (s *stubEgo) count(op string) int {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.calls[op]
}

func (s *stubEgo) total() int {
	s.mu.Lock()
	defer s.mu.Unlock()
	n := 0
	for _, v := range s.calls {
		n += v
	}
	return n
}

type testServer struct {
	t        *testing.T
	st       *store.Store
	dataDir  string
	rec      *audit.Recorder
	shots    *audit.ScreenshotStore
	ego      *stubEgo
	mgr      *session.Manager
	toolsReg *tools.Registry
	srv      *Server
	httpSrv  *httptest.Server
	mu       sync.Mutex
	settings config.Settings
	keyID    string
	keyName  string
	token    string
	perm     policy.Permission
	nextID   atomic.Int64
}

func newTestServer(t *testing.T) *testServer {
	return newTestServerWithTimeout(t, 0)
}

func newTestServerWithTimeout(t *testing.T, sessionTimeout time.Duration) *testServer {
	t.Helper()
	dataDir := t.TempDir()
	st, err := store.Open(filepath.Join(dataDir, "state.db"))
	if err != nil {
		t.Fatalf("store.Open: %v", err)
	}
	t.Cleanup(func() { st.Close() })
	ts := &testServer{t: t, st: st, dataDir: dataDir, ego: newStubEgo()}
	settings := config.Default(dataDir)
	settings.ListenHost = "127.0.0.1"
	settings.ListenPort = 38471
	ts.settings = settings
	now := func() time.Time { return time.Now() }
	ts.rec = audit.NewRecorder(st, 30, now)
	ts.shots = audit.NewScreenshotStore("session_cache", st, dataDir, now)
	ts.mgr = session.NewManager(session.Options{Store: st, Ego: ts.ego, Audit: ts.rec})
	ts.toolsReg = tools.NewRegistry(tools.Deps{
		Sessions: ts.mgr, Audit: ts.rec, Screenshots: ts.shots, DataDir: dataDir,
		UploadRoots: []string{filepath.Join(dataDir, "uploads")}, DownloadRoot: filepath.Join(dataDir, "downloads"),
		MaxUploadBytes: 1 << 20, MaxDownloadFileBytes: 1 << 20, MaxDownloadSessionBytes: 1 << 20,
	})
	ts.srv = NewServer(Deps{
		Store: st, Auth: auth.NewAuthenticator(st), Audit: ts.rec, Tools: ts.toolsReg,
		Settings: func() config.Settings { ts.mu.Lock(); defer ts.mu.Unlock(); return ts.settings },
		Version:  "0.1.0-internal.2", SessionTimeout: sessionTimeout,
	})
	ts.httpSrv = httptest.NewServer(ts.srv.Handler())
	t.Cleanup(ts.httpSrv.Close)
	ts.keyID, ts.keyName, ts.token, ts.perm = ts.addKey("key-1", policy.DefaultPermission("Default"))
	return ts
}

func (ts *testServer) addKey(name string, perm policy.Permission) (string, string, string, policy.Permission) {
	ts.t.Helper()
	id, _, token, hash := auth.NewToken()
	scopes, adv, domains, err := policy.MarshalPermission(perm)
	if err != nil {
		ts.t.Fatal(err)
	}
	now := time.Now()
	if err := ts.st.CreateKey(store.Key{ID: id, Name: name, SecretHash: hash, Profile: perm.Profile,
		ScopesJSON: scopes, AdvancedJSON: adv, AllowedDomainsJSON: domains, CreatedAt: now, UpdatedAt: now}); err != nil {
		ts.t.Fatal(err)
	}
	return id, name, token, perm
}

func (ts *testServer) setPerm(keyID string, perm policy.Permission) {
	ts.t.Helper()
	k, err := ts.st.GetKey(keyID)
	if err != nil {
		ts.t.Fatal(err)
	}
	scopes, adv, domains, _ := policy.MarshalPermission(perm)
	k.ScopesJSON, k.AdvancedJSON, k.AllowedDomainsJSON = scopes, adv, domains
	if err := ts.st.UpdateKey(k); err != nil {
		ts.t.Fatal(err)
	}
}

type rawResponse struct {
	resp *http.Response
	body []byte
}

func (ts *testServer) rawDo(method, token string, headers map[string]string, body []byte) rawResponse {
	ts.t.Helper()
	req, err := http.NewRequest(method, ts.httpSrv.URL+"/mcp", bytes.NewReader(body))
	if err != nil {
		ts.t.Fatal(err)
	}
	if body != nil {
		req.Header.Set("Content-Type", "application/json")
	}
	req.Header.Set("Accept", "application/json, text/event-stream")
	if token != "" {
		req.Header.Set("Authorization", "Bearer "+token)
	}
	skipStd := headers["X-Test-No-Std-Headers"] == "1"
	for k, v := range headers {
		if k == "Host" {
			req.Host = v
			continue
		}
		if k == "X-Test-No-Std-Headers" {
			continue
		}
		if v == "" {
			req.Header.Del(k)
			continue
		}
		req.Header.Set(k, v)
	}
	// Populate the mandatory 2026-07-28 standard headers unless explicitly testing their absence.
	if !skipStd && req.Header.Get("MCP-Protocol-Version") == version20260728 {
		info := parseJSONRPC(body)
		if info.Method != "" && req.Header.Get("Mcp-Method") == "" {
			req.Header.Set("Mcp-Method", info.Method)
		}
		if info.Method == "tools/call" && req.Header.Get("Mcp-Name") == "" {
			req.Header.Set("Mcp-Name", info.Tool)
		}
	}
	resp, err := ts.httpSrv.Client().Do(req)
	if err != nil {
		ts.t.Fatalf("HTTP %s: %v", method, err)
	}
	data, _ := io.ReadAll(resp.Body)
	resp.Body.Close()
	return rawResponse{resp: resp, body: data}
}

func (ts *testServer) rpc(version string, id int, method string, params map[string]any) []byte {
	p := map[string]any{}
	for k, v := range params {
		p[k] = v
	}
	if version == version20260728 && method != "notifications/initialized" {
		meta, _ := p["_meta"].(map[string]any)
		if meta == nil {
			meta = map[string]any{}
		}
		meta["io.modelcontextprotocol/protocolVersion"] = version20260728
		if _, ok := meta["io.modelcontextprotocol/clientCapabilities"]; !ok {
			meta["io.modelcontextprotocol/clientCapabilities"] = map[string]any{}
		}
		p["_meta"] = meta
	}
	body := map[string]any{"jsonrpc": "2.0", "method": method}
	if id >= 0 {
		body["id"] = id
	}
	if len(p) > 0 {
		body["params"] = p
	}
	data, _ := json.Marshal(body)
	return data
}

func parseRPC(t *testing.T, rr rawResponse) map[string]any {
	t.Helper()
	ct := rr.resp.Header.Get("Content-Type")
	if strings.Contains(ct, "text/event-stream") {
		for _, line := range strings.Split(string(rr.body), "\n") {
			line = strings.TrimSpace(line)
			if !strings.HasPrefix(line, "data:") {
				continue
			}
			payload := strings.TrimSpace(strings.TrimPrefix(line, "data:"))
			var m map[string]any
			if json.Unmarshal([]byte(payload), &m) == nil {
				if _, hasResult := m["result"]; hasResult {
					return m
				}
				if _, hasErr := m["error"]; hasErr {
					return m
				}
			}
		}
		t.Fatalf("no JSON-RPC frame in SSE body: %q", rr.body)
	}
	var m map[string]any
	if err := json.Unmarshal(rr.body, &m); err != nil {
		t.Fatalf("response is not JSON (%s): %q", ct, rr.body)
	}
	return m
}

func rpcErrorCode(rr rawResponse) string {
	var m map[string]any
	if err := json.Unmarshal(rr.body, &m); err != nil {
		return ""
	}
	if e, ok := m["error"].(map[string]any); ok {
		code, _ := e["code"].(string)
		return code
	}
	// SDK JSON-RPC errors may carry numeric code plus message; return message for matching.
	if e, ok := m["error"].(map[string]any); ok {
		msg, _ := e["message"].(string)
		return msg
	}
	return ""
}

func (ts *testServer) httpErrorCode(rr rawResponse) string {
	var m map[string]any
	if err := json.Unmarshal(rr.body, &m); err != nil {
		return ""
	}
	if e, ok := m["error"].(map[string]any); ok {
		code, _ := e["code"].(string)
		return code
	}
	return ""
}

func toolNamesFromResult(t *testing.T, frame map[string]any) []string {
	t.Helper()
	result, ok := frame["result"].(map[string]any)
	if !ok {
		t.Fatalf("frame has no result: %+v", frame)
	}
	rawTools, _ := result["tools"].([]any)
	out := make([]string, 0, len(rawTools))
	for _, rt := range rawTools {
		m, _ := rt.(map[string]any)
		if name, _ := m["name"].(string); name != "" {
			out = append(out, name)
		}
	}
	return out
}

func hasTool(names []string, want string) bool {
	for _, n := range names {
		if n == want {
			return true
		}
	}
	return false
}

func TestStateless20260728(t *testing.T) {
	ts := newTestServer(t)
	hdr := map[string]string{"MCP-Protocol-Version": version20260728}

	// Raw HTTP tools/list with Accept both -> SSE response, no session header.
	rr := ts.rawDo(http.MethodPost, ts.token, hdr, ts.rpc(version20260728, 1, "tools/list", nil))
	if rr.resp.StatusCode != 200 {
		t.Fatalf("tools/list status=%d body=%s", rr.resp.StatusCode, rr.body)
	}
	if ct := rr.resp.Header.Get("Content-Type"); !strings.Contains(ct, "text/event-stream") {
		t.Errorf("Accept both should yield SSE, got Content-Type %q", ct)
	}
	if sid := rr.resp.Header.Get("Mcp-Session-Id"); sid != "" {
		t.Errorf("stateless response must not include Mcp-Session-Id, got %q", sid)
	}
	names := toolNamesFromResult(t, parseRPC(t, rr))
	if len(names) != 19 {
		t.Errorf("default tools/list count = %d, want 19 (%v)", len(names), names)
	}
	if hasTool(names, "page_evaluate") || hasTool(names, "cdp_command") || hasTool(names, "file_upload") || hasTool(names, "file_download") {
		t.Errorf("advanced tools visible by default: %v", names)
	}

	// JSON-only Accept -> application/json response.
	rrJSON := ts.rawDo(http.MethodPost, ts.token, map[string]string{
		"MCP-Protocol-Version": version20260728, "Accept": "application/json",
	}, ts.rpc(version20260728, 2, "tools/list", nil))
	if rrJSON.resp.StatusCode != 200 || !strings.Contains(rrJSON.resp.Header.Get("Content-Type"), "application/json") {
		t.Errorf("JSON accept: status=%d ct=%q body=%s", rrJSON.resp.StatusCode, rrJSON.resp.Header.Get("Content-Type"), rrJSON.body)
	}
	if names := toolNamesFromResult(t, parseRPC(t, rrJSON)); len(names) != 19 {
		t.Errorf("json tools/list count = %d", len(names))
	}

	// tools/call session_create over stateless protocol.
	callBody := ts.rpc(version20260728, 3, "tools/call", map[string]any{"name": "session_create", "arguments": map[string]any{}})
	rrCall := ts.rawDo(http.MethodPost, ts.token, hdr, callBody)
	if rrCall.resp.StatusCode != 200 {
		t.Fatalf("tools/call status=%d body=%s", rrCall.resp.StatusCode, rrCall.body)
	}
	frame := parseRPC(t, rrCall)
	resObj, _ := frame["result"].(map[string]any)
	if isErr, _ := resObj["isError"].(bool); isErr {
		t.Errorf("session_create returned isError: %+v", resObj)
	}
	sc, _ := resObj["structuredContent"].(map[string]any)
	sessionID, _ := sc["session_id"].(string)
	if sessionID == "" {
		t.Errorf("session_create missing session_id: %+v", resObj)
	}

	// GET and DELETE are 405 on stateless handlers.
	for _, method := range []string{http.MethodGet, http.MethodDelete} {
		rr := ts.rawDo(method, ts.token, hdr, nil)
		if rr.resp.StatusCode != http.StatusMethodNotAllowed {
			t.Errorf("%s stateless status = %d, want 405 (body=%s)", method, rr.resp.StatusCode, rr.body)
		}
	}

	// Version errors.
	rrBad := ts.rawDo(http.MethodPost, ts.token, map[string]string{"MCP-Protocol-Version": "1999-01-01"}, ts.rpc("1999-01-01", 4, "tools/list", nil))
	if rrBad.resp.StatusCode != 400 || ts.httpErrorCode(rrBad) != "unsupported_protocol_version" {
		t.Errorf("unsupported version: status=%d code=%q body=%s", rrBad.resp.StatusCode, ts.httpErrorCode(rrBad), rrBad.body)
	}
	rrMissing := ts.rawDo(http.MethodPost, ts.token, map[string]string{"MCP-Protocol-Version": ""}, ts.rpc("", 5, "tools/list", nil))
	if rrMissing.resp.StatusCode != 400 || ts.httpErrorCode(rrMissing) != "missing_protocol_version" {
		t.Errorf("missing version: status=%d code=%q body=%s", rrMissing.resp.StatusCode, ts.httpErrorCode(rrMissing), rrMissing.body)
	}
	initBody := ts.rpc(version20260728, 6, "initialize", map[string]any{
		"protocolVersion": version20260728, "capabilities": map[string]any{}, "clientInfo": map[string]any{"name": "t", "version": "1"},
	})
	rrInit := ts.rawDo(http.MethodPost, ts.token, hdr, initBody)
	if rrInit.resp.StatusCode != 400 || ts.httpErrorCode(rrInit) != "initialize_not_supported" {
		t.Errorf("initialize on 2026: status=%d code=%q body=%s", rrInit.resp.StatusCode, ts.httpErrorCode(rrInit), rrInit.body)
	}

	// Missing required Mcp-Method header is rejected for 2026-07-28 calls.
	rrNoStd := ts.rawDo(http.MethodPost, ts.token, map[string]string{
		"MCP-Protocol-Version": version20260728, "X-Test-No-Std-Headers": "1",
	}, ts.rpc(version20260728, 7, "tools/list", nil))
	if rrNoStd.resp.StatusCode != 400 {
		t.Errorf("missing Mcp-Method header status=%d body=%s, want 400", rrNoStd.resp.StatusCode, rrNoStd.body)
	}

	// SDK client over the stateless endpoint.
	client := mcp.NewClient(&mcp.Implementation{Name: "sdk-test", Version: "1"}, nil)
	transport := &mcp.StreamableClientTransport{
		Endpoint:             ts.httpSrv.URL + "/mcp",
		HTTPClient:           &http.Client{Transport: authRoundTripper{token: ts.token}},
		DisableStandaloneSSE: true,
	}
	cs, err := client.Connect(context.Background(), transport, nil)
	if err != nil {
		t.Fatalf("SDK client connect: %v", err)
	}
	defer cs.Close()
	listRes, err := cs.ListTools(context.Background(), nil)
	if err != nil {
		t.Fatalf("SDK ListTools: %v", err)
	}
	if len(listRes.Tools) != 19 {
		t.Errorf("SDK tools count = %d, want 19", len(listRes.Tools))
	}
	callRes, err := cs.CallTool(context.Background(), &mcp.CallToolParams{Name: "session_create", Arguments: map[string]any{}})
	if err != nil {
		t.Fatalf("SDK CallTool: %v", err)
	}
	if callRes.IsError {
		t.Errorf("SDK session_create returned tool error: %+v", callRes.StructuredContent)
	}
}

func TestScreenshotReturnsImageContent(t *testing.T) {
	ts := newTestServer(t)
	pngBytes := []byte("\x89PNG\r\n\x1a\nreal-screenshot-payload")
	ts.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op == "screenshot" {
			data, _ := json.Marshal(map[string]any{"data_base64": base64.StdEncoding.EncodeToString(pngBytes)})
			return ego.OpResult{Data: data}, nil, true
		}
		return ego.OpResult{}, nil, false
	})

	client := mcp.NewClient(&mcp.Implementation{Name: "sdk-test", Version: "1"}, nil)
	transport := &mcp.StreamableClientTransport{
		Endpoint:             ts.httpSrv.URL + "/mcp",
		HTTPClient:           &http.Client{Transport: authRoundTripper{token: ts.token}},
		DisableStandaloneSSE: true,
	}
	cs, err := client.Connect(context.Background(), transport, nil)
	if err != nil {
		t.Fatalf("SDK client connect: %v", err)
	}
	defer cs.Close()

	createRes, err := cs.CallTool(context.Background(), &mcp.CallToolParams{Name: "session_create", Arguments: map[string]any{}})
	if err != nil || createRes.IsError {
		t.Fatalf("session_create: %v %+v", err, createRes)
	}
	createSC, _ := createRes.StructuredContent.(map[string]any)
	sid, _ := createSC["session_id"].(string)
	if sid == "" {
		t.Fatalf("session_create missing session_id: %+v", createRes.StructuredContent)
	}

	shotRes, err := cs.CallTool(context.Background(), &mcp.CallToolParams{
		Name:      "screenshot",
		Arguments: map[string]any{"browser_session_id": sid},
	})
	if err != nil || shotRes.IsError {
		t.Fatalf("screenshot: %v %+v", err, shotRes)
	}
	var img *mcp.ImageContent
	var text string
	for _, c := range shotRes.Content {
		switch v := c.(type) {
		case *mcp.ImageContent:
			img = v
		case *mcp.TextContent:
			text = v.Text
		}
	}
	if img == nil {
		t.Fatalf("screenshot result has no image content: %+v", shotRes.Content)
	}
	if img.MIMEType != "image/png" || string(img.Data) != string(pngBytes) {
		t.Errorf("image content mime=%q data=%q, want image/png %q", img.MIMEType, img.Data, pngBytes)
	}
	if !strings.Contains(text, `"screenshot_id"`) {
		t.Errorf("screenshot text content missing metadata: %q", text)
	}
}

type authRoundTripper struct {
	token string
}

func (a authRoundTripper) RoundTrip(req *http.Request) (*http.Response, error) {
	r2 := req.Clone(req.Context())
	r2.Header.Set("Authorization", "Bearer "+a.token)
	return http.DefaultTransport.RoundTrip(r2)
}

func TestStatefulOldVersions(t *testing.T) {
	versions := []string{version20250326, version20250618, version20251125}
	for _, ver := range versions {
		t.Run(ver, func(t *testing.T) {
			ts := newTestServer(t)
			initBody := ts.rpc(ver, 1, "initialize", map[string]any{
				"protocolVersion": ver, "capabilities": map[string]any{}, "clientInfo": map[string]any{"name": "t", "version": "1"},
			})
			rr := ts.rawDo(http.MethodPost, ts.token, map[string]string{"MCP-Protocol-Version": ver}, initBody)
			if rr.resp.StatusCode != 200 {
				t.Fatalf("initialize status=%d body=%s", rr.resp.StatusCode, rr.body)
			}
			sessionID := rr.resp.Header.Get("Mcp-Session-Id")
			if sessionID == "" {
				t.Fatalf("initialize did not return Mcp-Session-Id")
			}
			initFrame := parseRPC(t, rr)
			resObj, _ := initFrame["result"].(map[string]any)
			if resObj == nil {
				t.Fatalf("initialize result missing: %+v", initFrame)
			}
			// Notification -> 202.
			note := ts.rpc(ver, -1, "notifications/initialized", nil)
			rrNote := ts.rawDo(http.MethodPost, ts.token, map[string]string{
				"MCP-Protocol-Version": ver, "Mcp-Session-Id": sessionID,
			}, note)
			if rrNote.resp.StatusCode != http.StatusAccepted {
				t.Errorf("initialized notification status=%d, want 202 (body=%s)", rrNote.resp.StatusCode, rrNote.body)
			}
			// tools/list with session and version.
			rrList := ts.rawDo(http.MethodPost, ts.token, map[string]string{
				"MCP-Protocol-Version": ver, "Mcp-Session-Id": sessionID,
			}, ts.rpc(ver, 2, "tools/list", nil))
			if rrList.resp.StatusCode != 200 {
				t.Fatalf("tools/list status=%d body=%s", rrList.resp.StatusCode, rrList.body)
			}
			if names := toolNamesFromResult(t, parseRPC(t, rrList)); len(names) != 19 {
				t.Errorf("tools count = %d, want 19", len(names))
			}
			// tools/call through stateful session.
			rrCall := ts.rawDo(http.MethodPost, ts.token, map[string]string{
				"MCP-Protocol-Version": ver, "Mcp-Session-Id": sessionID,
			}, ts.rpc(ver, 3, "tools/call", map[string]any{"name": "session_create", "arguments": map[string]any{}}))
			if rrCall.resp.StatusCode != 200 {
				t.Fatalf("tools/call status=%d body=%s", rrCall.resp.StatusCode, rrCall.body)
			}
			callRes, _ := parseRPC(t, rrCall)["result"].(map[string]any)
			if callRes == nil || callRes["isError"] == true {
				t.Errorf("tools/call result = %+v", callRes)
			}
			// Missing session header on non-initialize -> 400.
			rrNoSess := ts.rawDo(http.MethodPost, ts.token, map[string]string{"MCP-Protocol-Version": ver}, ts.rpc(ver, 4, "tools/list", nil))
			if rrNoSess.resp.StatusCode != 400 || ts.httpErrorCode(rrNoSess) != "missing_session_id" {
				t.Errorf("missing session: status=%d code=%q body=%s", rrNoSess.resp.StatusCode, ts.httpErrorCode(rrNoSess), rrNoSess.body)
			}
			// Version header mismatch with negotiated protocol -> 400.
			other := version20250326
			if ver == version20250326 {
				other = version20250618
			}
			rrMismatch := ts.rawDo(http.MethodPost, ts.token, map[string]string{
				"MCP-Protocol-Version": other, "Mcp-Session-Id": sessionID,
			}, ts.rpc(other, 5, "tools/list", nil))
			// For 2025-03-26 the header is the assumed version; mismatch must be rejected.
			if rrMismatch.resp.StatusCode != 400 || ts.httpErrorCode(rrMismatch) != "protocol_version_mismatch" {
				t.Errorf("version mismatch: status=%d code=%q body=%s", rrMismatch.resp.StatusCode, ts.httpErrorCode(rrMismatch), rrMismatch.body)
			}
			// DELETE ends the session; subsequent use is 404.
			rrDel := ts.rawDo(http.MethodDelete, ts.token, map[string]string{
				"MCP-Protocol-Version": ver, "Mcp-Session-Id": sessionID,
			}, nil)
			if rrDel.resp.StatusCode >= 300 {
				t.Errorf("DELETE status=%d body=%s", rrDel.resp.StatusCode, rrDel.body)
			}
			rrAfter := ts.rawDo(http.MethodPost, ts.token, map[string]string{
				"MCP-Protocol-Version": ver, "Mcp-Session-Id": sessionID,
			}, ts.rpc(ver, 6, "tools/list", nil))
			if rrAfter.resp.StatusCode != http.StatusNotFound {
				t.Errorf("after DELETE status=%d, want 404 (body=%s)", rrAfter.resp.StatusCode, rrAfter.body)
			}
		})
	}
}

func TestStatefulSessionIsolationAndExpiry(t *testing.T) {
	ts := newTestServer(t)
	_, _, token2, _ := ts.addKey("key-2", policy.DefaultPermission("Default"))
	ver := version20250618
	initReq := func(token string) string {
		rr := ts.rawDo(http.MethodPost, token, map[string]string{"MCP-Protocol-Version": ver}, ts.rpc(ver, 1, "initialize", map[string]any{
			"protocolVersion": ver, "capabilities": map[string]any{}, "clientInfo": map[string]any{"name": "t", "version": "1"},
		}))
		if rr.resp.StatusCode != 200 {
			t.Fatalf("initialize status=%d body=%s", rr.resp.StatusCode, rr.body)
		}
		sid := rr.resp.Header.Get("Mcp-Session-Id")
		ts.rawDo(http.MethodPost, token, map[string]string{"MCP-Protocol-Version": ver, "Mcp-Session-Id": sid}, ts.rpc(ver, -1, "notifications/initialized", nil))
		return sid
	}
	sid2 := initReq(token2)
	// key-1 reusing key-2's transport session -> 403 session_forbidden.
	rr := ts.rawDo(http.MethodPost, ts.token, map[string]string{"MCP-Protocol-Version": ver, "Mcp-Session-Id": sid2}, ts.rpc(ver, 2, "tools/list", nil))
	if rr.resp.StatusCode != http.StatusForbidden || ts.httpErrorCode(rr) != "session_forbidden" {
		t.Errorf("cross-key session use: status=%d code=%q body=%s", rr.resp.StatusCode, ts.httpErrorCode(rr), rr.body)
	}

	// Session expiry: separate server with a short idle timeout.
	tsExp := newTestServerWithTimeout(t, 120*time.Millisecond)
	ver2 := version20250618
	rrInit := tsExp.rawDo(http.MethodPost, tsExp.token, map[string]string{"MCP-Protocol-Version": ver2}, tsExp.rpc(ver2, 1, "initialize", map[string]any{
		"protocolVersion": ver2, "capabilities": map[string]any{}, "clientInfo": map[string]any{"name": "t", "version": "1"},
	}))
	sid := rrInit.resp.Header.Get("Mcp-Session-Id")
	if sid == "" {
		t.Fatalf("expiry init failed: %d %s", rrInit.resp.StatusCode, rrInit.body)
	}
	time.Sleep(300 * time.Millisecond)
	rrOld := tsExp.rawDo(http.MethodPost, tsExp.token, map[string]string{"MCP-Protocol-Version": ver2, "Mcp-Session-Id": sid}, tsExp.rpc(ver2, 2, "tools/list", nil))
	if rrOld.resp.StatusCode != http.StatusNotFound {
		t.Errorf("expired session status=%d, want 404 (body=%s)", rrOld.resp.StatusCode, rrOld.body)
	}
}

func TestToolsListFiltered(t *testing.T) {
	ts := newTestServer(t)
	hdr := map[string]string{"MCP-Protocol-Version": version20260728}
	listStateless := func(token string) []string {
		rr := ts.rawDo(http.MethodPost, token, hdr, ts.rpc(version20260728, 1, "tools/list", nil))
		if rr.resp.StatusCode != 200 {
			t.Fatalf("tools/list status=%d body=%s", rr.resp.StatusCode, rr.body)
		}
		return toolNamesFromResult(t, parseRPC(t, rr))
	}
	if names := listStateless(ts.token); len(names) != 19 {
		t.Errorf("default = %d tools", len(names))
	}
	// Enable page_script + cdp: 21 tools.
	perm := ts.perm
	perm.Advanced.PageScript = true
	perm.Advanced.CDP = true
	ts.setPerm(ts.keyID, perm)
	names := listStateless(ts.token)
	if len(names) != 21 || !hasTool(names, "page_evaluate") || !hasTool(names, "cdp_command") || hasTool(names, "file_upload") {
		t.Errorf("page_script+cdp tools = %d %v", len(names), names)
	}
	// All advanced: 23 tools.
	perm.Advanced = policy.Advanced{PageScript: true, CDP: true, FileUpload: true, FileDownload: true, FRPCredentials: true}
	ts.setPerm(ts.keyID, perm)
	if names := listStateless(ts.token); len(names) != 23 {
		t.Errorf("all advanced = %d tools", len(names))
	}
	// Removing page_script takes effect on the next request, including an
	// established stateful session.
	ver := version20250618
	rrInit := ts.rawDo(http.MethodPost, ts.token, map[string]string{"MCP-Protocol-Version": ver}, ts.rpc(ver, 1, "initialize", map[string]any{
		"protocolVersion": ver, "capabilities": map[string]any{}, "clientInfo": map[string]any{"name": "t", "version": "1"},
	}))
	sid := rrInit.resp.Header.Get("Mcp-Session-Id")
	ts.rawDo(http.MethodPost, ts.token, map[string]string{"MCP-Protocol-Version": ver, "Mcp-Session-Id": sid}, ts.rpc(ver, -1, "notifications/initialized", nil))
	perm.Advanced.PageScript = false
	ts.setPerm(ts.keyID, perm)
	rrList := ts.rawDo(http.MethodPost, ts.token, map[string]string{"MCP-Protocol-Version": ver, "Mcp-Session-Id": sid}, ts.rpc(ver, 2, "tools/list", nil))
	if rrList.resp.StatusCode != 200 {
		t.Fatalf("stateful tools/list status=%d body=%s", rrList.resp.StatusCode, rrList.body)
	}
	stateNames := toolNamesFromResult(t, parseRPC(t, rrList))
	if len(stateNames) != 22 || hasTool(stateNames, "page_evaluate") {
		t.Errorf("stateful tools/list after revocation = %d tools (page_evaluate present=%v)", len(stateNames), hasTool(stateNames, "page_evaluate"))
	}
}

func TestAuthHostOriginLimitsPauseAudit(t *testing.T) {
	ts := newTestServer(t)
	hdr := map[string]string{"MCP-Protocol-Version": version20260728}
	body := ts.rpc(version20260728, 1, "tools/list", nil)

	// Missing header.
	rr := ts.rawDo(http.MethodPost, "", hdr, body)
	if rr.resp.StatusCode != 401 || ts.httpErrorCode(rr) != "missing_api_key" {
		t.Errorf("no auth: %d %s", rr.resp.StatusCode, rr.body)
	}
	// Wrong header scheme.
	rr = ts.rawDo(http.MethodPost, "", map[string]string{"MCP-Protocol-Version": version20260728, "Authorization": "Basic abc"}, body)
	if rr.resp.StatusCode != 401 || ts.httpErrorCode(rr) != "missing_api_key" {
		t.Errorf("basic auth: %d %s", rr.resp.StatusCode, rr.body)
	}
	// Malformed bearer token.
	rr = ts.rawDo(http.MethodPost, "", map[string]string{"MCP-Protocol-Version": version20260728, "Authorization": "Bearer nope"}, body)
	if rr.resp.StatusCode != 401 || ts.httpErrorCode(rr) != "invalid_api_key" {
		t.Errorf("bad token: %d %s", rr.resp.StatusCode, rr.body)
	}
	// Query parameter token is ignored.
	rr = ts.rawDo(http.MethodPost, "", map[string]string{"MCP-Protocol-Version": version20260728, "Authorization": ""}, body)
	if rr.resp.StatusCode != 401 {
		t.Errorf("query-less no auth should be 401")
	}
	// Disabled / revoked key -> 403.
	k, _ := ts.st.GetKey(ts.keyID)
	k.Disabled = true
	_ = ts.st.UpdateKey(k)
	rr = ts.rawDo(http.MethodPost, ts.token, hdr, body)
	if rr.resp.StatusCode != 403 || ts.httpErrorCode(rr) != "key_disabled" {
		t.Errorf("disabled: %d %s", rr.resp.StatusCode, rr.body)
	}
	k.Disabled = false
	k.Revoked = true
	_ = ts.st.UpdateKey(k)
	rr = ts.rawDo(http.MethodPost, ts.token, hdr, body)
	if rr.resp.StatusCode != 403 || ts.httpErrorCode(rr) != "key_revoked" {
		t.Errorf("revoked: %d %s", rr.resp.StatusCode, rr.body)
	}
	k.Revoked = false
	_ = ts.st.UpdateKey(k)

	// Host / Origin.
	rr = ts.rawDo(http.MethodPost, ts.token, map[string]string{"MCP-Protocol-Version": version20260728, "Host": "evil.test"}, body)
	if rr.resp.StatusCode != 403 || ts.httpErrorCode(rr) != "host_not_allowed" {
		t.Errorf("bad host: %d %s", rr.resp.StatusCode, rr.body)
	}
	rr = ts.rawDo(http.MethodPost, ts.token, map[string]string{"MCP-Protocol-Version": version20260728, "Origin": "https://evil.test"}, body)
	if rr.resp.StatusCode != 403 || ts.httpErrorCode(rr) != "origin_not_allowed" {
		t.Errorf("bad origin: %d %s", rr.resp.StatusCode, rr.body)
	}
	ts.mu.Lock()
	ts.settings.AllowedOrigins = []string{"https://ok.test"}
	ts.mu.Unlock()
	rr = ts.rawDo(http.MethodPost, ts.token, map[string]string{"MCP-Protocol-Version": version20260728, "Origin": "https://ok.test"}, body)
	if rr.resp.StatusCode != 200 {
		t.Errorf("allowed origin rejected: %d %s", rr.resp.StatusCode, rr.body)
	}

	// Global pause.
	ts.srv.SetPaused(true)
	rr = ts.rawDo(http.MethodPost, ts.token, hdr, body)
	if rr.resp.StatusCode != 403 || ts.httpErrorCode(rr) != "service_paused" {
		t.Errorf("paused: %d %s", rr.resp.StatusCode, rr.body)
	}
	ts.srv.SetPaused(false)

	// Body size limit 413.
	ts.mu.Lock()
	ts.settings.MaxRequestBodyBytes = 64
	ts.mu.Unlock()
	big := bytes.Repeat([]byte("a"), 100)
	rr = ts.rawDo(http.MethodPost, ts.token, hdr, big)
	if rr.resp.StatusCode != 413 || ts.httpErrorCode(rr) != "payload_too_large" {
		t.Errorf("oversized: %d %s", rr.resp.StatusCode, rr.body)
	}
	ts.mu.Lock()
	ts.settings.MaxRequestBodyBytes = config.DefaultMaxRequestBodyBytes
	ts.mu.Unlock()

	// Malformed JSON and JSON-RPC batch -> 400.
	rr = ts.rawDo(http.MethodPost, ts.token, hdr, []byte(`{"jsonrpc":`))
	if rr.resp.StatusCode != 400 || ts.httpErrorCode(rr) != "invalid_json" {
		t.Errorf("malformed: %d %s", rr.resp.StatusCode, rr.body)
	}
	batch := append(append([]byte("["), body...), ']')
	rr = ts.rawDo(http.MethodPost, ts.token, hdr, batch)
	if rr.resp.StatusCode != 400 || ts.httpErrorCode(rr) != "batch_not_supported" {
		t.Errorf("batch: %d %s", rr.resp.StatusCode, rr.body)
	}

	// 404 outside /mcp.
	resp, err := ts.httpSrv.Client().Get(ts.httpSrv.URL + "/other")
	if err != nil {
		t.Fatal(err)
	}
	resp.Body.Close()
	if resp.StatusCode != http.StatusNotFound {
		t.Errorf("non-/mcp path status = %d, want 404", resp.StatusCode)
	}
}

func TestExactlyOneRecordPerHTTPRequest(t *testing.T) {
	ts := newTestServer(t)
	hdr := map[string]string{"MCP-Protocol-Version": version20260728}
	body := ts.rpc(version20260728, 1, "tools/list", nil)
	// Mix of success, auth failure, host failure, malformed and 413.
	ts.rawDo(http.MethodPost, ts.token, hdr, body)
	ts.rawDo(http.MethodPost, "", hdr, body)
	ts.rawDo(http.MethodPost, ts.token, map[string]string{"MCP-Protocol-Version": version20260728, "Host": "evil.test"}, body)
	ts.rawDo(http.MethodPost, ts.token, hdr, []byte(`{bad`))
	ts.mu.Lock()
	ts.settings.MaxRequestBodyBytes = 32
	ts.mu.Unlock()
	ts.rawDo(http.MethodPost, ts.token, hdr, body)
	ts.mu.Lock()
	ts.settings.MaxRequestBodyBytes = config.DefaultMaxRequestBodyBytes
	ts.mu.Unlock()

	page, err := ts.rec.Query(store.AuditFilter{Limit: 100})
	if err != nil {
		t.Fatal(err)
	}
	if len(page.Items) != 5 {
		t.Fatalf("audit rows = %d, want 5", len(page.Items))
	}
	statuses := map[string]int{}
	for _, it := range page.Items {
		statuses[it.ResultStatus]++
		if it.ResultStatus == "in_progress" {
			t.Errorf("request %s left in_progress", it.ID)
		}
	}
	if statuses["success"] != 1 || statuses["denied"] < 2 || statuses["error"] < 2 {
		t.Errorf("unexpected audit statuses: %v", statuses)
	}
}

func TestToolCallDeniedDefaultAndAuditRedaction(t *testing.T) {
	ts := newTestServer(t)
	hdr := map[string]string{"MCP-Protocol-Version": version20260728}
	// Create a session first.
	createBody := ts.rpc(version20260728, 1, "tools/call", map[string]any{"name": "session_create", "arguments": map[string]any{}})
	rrCreate := ts.rawDo(http.MethodPost, ts.token, hdr, createBody)
	createRes, _ := parseRPC(t, rrCreate)["result"].(map[string]any)
	sc, _ := createRes["structuredContent"].(map[string]any)
	sid, _ := sc["session_id"].(string)
	if sid == "" {
		t.Fatalf("no session: %+v", createRes)
	}
	// Call advanced page_evaluate on default key -> structured advanced_disabled, no runtime call.
	runtimeBefore := ts.ego.count("page_evaluate")
	advBody := ts.rpc(version20260728, 2, "tools/call", map[string]any{
		"name": "page_evaluate", "arguments": map[string]any{"browser_session_id": sid, "expression": "1+1"},
	})
	rrAdv := ts.rawDo(http.MethodPost, ts.token, hdr, advBody)
	if rrAdv.resp.StatusCode != 200 {
		t.Fatalf("advanced denial HTTP status = %d body=%s", rrAdv.resp.StatusCode, rrAdv.body)
	}
	advRes, _ := parseRPC(t, rrAdv)["result"].(map[string]any)
	if advRes == nil || advRes["isError"] != true {
		t.Fatalf("advanced default result = %+v", advRes)
	}
	advSC, _ := advRes["structuredContent"].(map[string]any)
	if advSC["error_code"] != "advanced_disabled" {
		t.Errorf("advanced error_code = %v, want advanced_disabled", advSC["error_code"])
	}
	if ts.ego.count("page_evaluate") != runtimeBefore {
		t.Errorf("denied advanced tool must not call runtime")
	}
	// Audit row for the denied call.
	page, _ := ts.rec.Query(store.AuditFilter{Tool: "page_evaluate", Limit: 5})
	if len(page.Items) != 1 || page.Items[0].Decision != "deny" || page.Items[0].ResultStatus != "denied" || page.Items[0].ErrorCode != "advanced_disabled" {
		t.Errorf("denied audit row = %+v", page.Items)
	}

	// fill redaction: secret value never stored in audit.
	fillBody := ts.rpc(version20260728, 3, "tools/call", map[string]any{
		"name": "fill", "arguments": map[string]any{"browser_session_id": sid, "selector": "#pw", "value": "hunter2-secret"},
	})
	rrFill := ts.rawDo(http.MethodPost, ts.token, hdr, fillBody)
	if rrFill.resp.StatusCode != 200 {
		t.Fatalf("fill status=%d body=%s", rrFill.resp.StatusCode, rrFill.body)
	}
	fillRes, _ := parseRPC(t, rrFill)["result"].(map[string]any)
	if fillRes["isError"] == true {
		t.Errorf("fill failed: %+v", fillRes)
	}
	pageFill, _ := ts.rec.Query(store.AuditFilter{Tool: "fill", Limit: 5})
	if len(pageFill.Items) != 1 {
		t.Fatalf("fill audit rows = %d", len(pageFill.Items))
	}
	row := pageFill.Items[0]
	if strings.Contains(row.ParamsRedacted, "hunter2-secret") || !strings.Contains(row.ParamsRedacted, "redacted:14_chars") {
		t.Errorf("fill params_redacted = %s", row.ParamsRedacted)
	}
	if row.BrowserSessionID != sid || row.KeyID != ts.keyID || row.Decision != "allow" || row.ResultStatus != "success" {
		t.Errorf("fill audit row = %+v", row)
	}

	// Batch steps are recorded individually.
	reqID := audit.NewID("req_")
	batchBody := ts.rpc(version20260728, 4, "tools/call", map[string]any{
		"name": "batch_steps",
		"arguments": map[string]any{
			"browser_session_id": sid,
			"steps": []map[string]any{
				{"tool": "click", "args": map[string]any{"selector": "#a"}},
				{"tool": "click", "args": map[string]any{"selector": "#b"}},
			},
		},
	})
	_ = reqID
	rrBatch := ts.rawDo(http.MethodPost, ts.token, hdr, batchBody)
	if rrBatch.resp.StatusCode != 200 {
		t.Fatalf("batch status=%d body=%s", rrBatch.resp.StatusCode, rrBatch.body)
	}
	pageBatch, _ := ts.rec.Query(store.AuditFilter{Tool: "batch_steps", Limit: 5})
	if len(pageBatch.Items) != 1 {
		t.Fatalf("batch audit rows = %d", len(pageBatch.Items))
	}
	steps, err := ts.rec.Steps(pageBatch.Items[0].ID)
	if err != nil || len(steps) != 2 {
		t.Errorf("batch step rows = %d err=%v, want 2", len(steps), err)
	}
	// Auth failure row has deny decision and error code.
	ts.rawDo(http.MethodPost, "", hdr, ts.rpc(version20260728, 9, "tools/list", nil))
	pageDenied, _ := ts.rec.Query(store.AuditFilter{Status: "denied", Limit: 10})
	foundAuth := false
	for _, it := range pageDenied.Items {
		if it.ErrorCode == "missing_api_key" && it.KeyID == "" {
			foundAuth = true
		}
	}
	if !foundAuth {
		t.Errorf("auth failure audit row missing")
	}
}
