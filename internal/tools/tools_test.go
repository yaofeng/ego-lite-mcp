package tools

import (
	"context"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/audit"
	"github.com/yaofeng/ego-lite-mcp/internal/auth"
	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/session"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

type stubCall struct {
	Op   string
	Args map[string]any
}

type stubEgo struct {
	mu            sync.Mutex
	calls         []stubCall
	handler       func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool)
	takeoverCount int32
	takeoverErr   *ego.OpError
	ownership     string
}

func (s *stubEgo) RunOp(ctx context.Context, op string, args map[string]any, timeout time.Duration, env []string) (ego.OpResult, *ego.OpError) {
	cp := map[string]any{}
	for k, v := range args {
		cp[k] = v
	}
	s.mu.Lock()
	s.calls = append(s.calls, stubCall{Op: op, Args: cp})
	h := s.handler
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
	if s.takeoverErr != nil {
		return ego.OpResult{}, s.takeoverErr
	}
	return ego.OpResult{Ownership: "agent"}, nil
}

func (s *stubEgo) count(op string) int {
	s.mu.Lock()
	defer s.mu.Unlock()
	if op == "" {
		return len(s.calls)
	}
	n := 0
	for _, c := range s.calls {
		if c.Op == op {
			n++
		}
	}
	return n
}

func (s *stubEgo) total() int { return s.count("") }

func (s *stubEgo) last(op string) (stubCall, bool) {
	s.mu.Lock()
	defer s.mu.Unlock()
	for i := len(s.calls) - 1; i >= 0; i-- {
		if s.calls[i].Op == op {
			return s.calls[i], true
		}
	}
	return stubCall{}, false
}

func (s *stubEgo) setHandler(h func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool)) {
	s.mu.Lock()
	s.handler = h
	s.mu.Unlock()
}

type testEnv struct {
	t       *testing.T
	st      *store.Store
	dataDir string
	mu      sync.Mutex
	now     time.Time
	rec     *audit.Recorder
	shots   *audit.ScreenshotStore
	ego     *stubEgo
	mgr     *session.Manager
	reg     *Registry
	keyID   string
	keyName string
	perm    policy.Permission
	call    Call
}

func newTestEnv(t *testing.T) *testEnv {
	return newTestEnvWithMode(t, "session_cache")
}

func newTestEnvWithMode(t *testing.T, shotMode string) *testEnv {
	t.Helper()
	dataDir := t.TempDir()
	st, err := store.Open(filepath.Join(dataDir, "state.db"))
	if err != nil {
		t.Fatalf("store.Open: %v", err)
	}
	t.Cleanup(func() { st.Close() })
	env := &testEnv{t: t, st: st, dataDir: dataDir, now: time.Date(2026, 12, 18, 12, 0, 0, 0, time.UTC)}
	env.ego = &stubEgo{}
	clock := func() time.Time { env.mu.Lock(); defer env.mu.Unlock(); return env.now }
	env.rec = audit.NewRecorder(st, 30, clock)
	env.shots = audit.NewScreenshotStore(shotMode, st, dataDir, clock)
	env.mgr = session.NewManager(session.Options{Store: st, Ego: env.ego, Audit: env.rec, Now: clock})
	env.reg = NewRegistry(Deps{
		Sessions: env.mgr, Audit: env.rec, Screenshots: env.shots,
		DataDir: dataDir, UploadRoots: []string{filepath.Join(dataDir, "uploads")},
		DownloadRoot:   filepath.Join(dataDir, "downloads"),
		MaxUploadBytes: 1 << 20, MaxDownloadFileBytes: 1 << 20, MaxDownloadSessionBytes: 1 << 20,
		Now: clock, CleanupDelay: 150 * time.Millisecond,
	})
	env.keyID, env.keyName, env.perm = env.addKey("key-1", policy.DefaultPermission("Default"))
	env.call = Call{KeyID: env.keyID, KeyName: env.keyName, RequestID: toolNewID("req_"), Permission: env.perm}
	return env
}

func (e *testEnv) clock() time.Time { e.mu.Lock(); defer e.mu.Unlock(); return e.now }

func (e *testEnv) addKey(name string, perm policy.Permission) (string, string, policy.Permission) {
	e.t.Helper()
	id, _, _, hash := auth.NewToken()
	scopes, adv, domains, err := policy.MarshalPermission(perm)
	if err != nil {
		e.t.Fatal(err)
	}
	now := e.clock()
	if err := e.st.CreateKey(store.Key{ID: id, Name: name, SecretHash: hash, Profile: perm.Profile,
		ScopesJSON: scopes, AdvancedJSON: adv, AllowedDomainsJSON: domains, CreatedAt: now, UpdatedAt: now}); err != nil {
		e.t.Fatal(err)
	}
	return id, name, perm
}

func (e *testEnv) setPerm(keyID string, perm policy.Permission) {
	e.t.Helper()
	k, err := e.st.GetKey(keyID)
	if err != nil {
		e.t.Fatal(err)
	}
	scopes, adv, domains, err := policy.MarshalPermission(perm)
	if err != nil {
		e.t.Fatal(err)
	}
	k.ScopesJSON, k.AdvancedJSON, k.AllowedDomainsJSON = scopes, adv, domains
	k.UpdatedAt = e.clock()
	if err := e.st.UpdateKey(k); err != nil {
		e.t.Fatal(err)
	}
}

func (e *testEnv) mutateKey(keyID string, fn func(*store.Key)) {
	e.t.Helper()
	k, err := e.st.GetKey(keyID)
	if err != nil {
		e.t.Fatal(err)
	}
	fn(&k)
	if err := e.st.UpdateKey(k); err != nil {
		e.t.Fatal(err)
	}
}

func (e *testEnv) callTool(tool string, args any) Result {
	e.t.Helper()
	var raw []byte
	switch v := args.(type) {
	case nil:
		raw = []byte(`{}`)
	case json.RawMessage:
		raw = v
	case string:
		raw = []byte(v)
	default:
		var err error
		raw, err = json.Marshal(args)
		if err != nil {
			e.t.Fatal(err)
		}
	}
	return e.reg.CallTool(context.Background(), e.call, tool, raw)
}

func (e *testEnv) createSession() string {
	e.t.Helper()
	res := e.callTool("session_create", nil)
	if res.IsError {
		e.t.Fatalf("session_create failed: %+v", res.StructuredContent)
	}
	id, _ := res.StructuredContent["session_id"].(string)
	if id == "" {
		e.t.Fatalf("missing session_id: %+v", res.StructuredContent)
	}
	return id
}

func (e *testEnv) beginRequest() string {
	e.t.Helper()
	id := toolNewID("req_")
	if _, err := e.rec.BeginRequest(store.AuditRequest{ID: id, MCPMethod: "tools/call", Tool: "test"}); err != nil {
		e.t.Fatal(err)
	}
	e.call.RequestID = id
	return id
}

func errCode(res Result) string {
	if res.StructuredContent == nil {
		return ""
	}
	s, _ := res.StructuredContent["error_code"].(string)
	return s
}

func TestAdvancedGatingAndRuntimeIsolation(t *testing.T) {
	env := newTestEnv(t)
	sid := env.createSession()
	base := env.ego.total()

	advCalls := map[string]string{
		"page_evaluate": `{"browser_session_id":"` + sid + `","expression":"1+1"}`,
		"cdp_command":   `{"browser_session_id":"` + sid + `","method":"Browser.getVersion"}`,
		"file_upload":   `{"browser_session_id":"` + sid + `","local_path":"/tmp/x","selector":"#f"}`,
		"file_download": `{"browser_session_id":"` + sid + `","url":"https://example.com/x"}`,
	}
	for tool, args := range advCalls {
		res := env.callTool(tool, args)
		if !res.IsError || errCode(res) != "advanced_disabled" || res.Decision != "deny" {
			t.Errorf("%s default: res=%+v", tool, res)
		}
	}
	if env.ego.total() != base {
		t.Errorf("denied advanced tools must not start runtime calls (calls %d -> %d)", base, env.ego.total())
	}

	// Enable page_script only: page_evaluate works; other advanced stay off.
	perm := env.perm
	perm.Advanced.PageScript = true
	env.setPerm(env.keyID, perm)
	if res := env.callTool("page_evaluate", advCalls["page_evaluate"]); res.IsError {
		t.Errorf("page_evaluate with page_script=true failed: %+v", res.StructuredContent)
	}
	for _, tool := range []string{"cdp_command", "file_upload", "file_download"} {
		if res := env.callTool(tool, advCalls[tool]); !res.IsError || errCode(res) != "advanced_disabled" {
			t.Errorf("%s must remain disabled: %+v", tool, res.StructuredContent)
		}
	}

	// Read scope removal takes effect immediately.
	perm2 := env.perm
	perm2.Scopes = []string{policy.ScopeSession}
	env.setPerm(env.keyID, perm2)
	before := env.ego.count("snapshot")
	if res := env.callTool("snapshot", map[string]any{"browser_session_id": sid}); !res.IsError || errCode(res) != "permission_denied" {
		t.Errorf("snapshot after scope removal = %+v", res.StructuredContent)
	}
	if env.ego.count("snapshot") != before {
		t.Errorf("permission-denied snapshot must not call runtime")
	}

	// Queued call waiting on the session lock is rejected after permission
	// change ("撤权后排队中的操作也会被拦截").
	env.setPerm(env.keyID, env.perm)
	lease, terr := env.mgr.Acquire(context.Background(), env.keyID, sid)
	if terr != nil {
		t.Fatal(terr)
	}
	type outcome struct{ res Result }
	ch := make(chan outcome, 1)
	snapBefore := env.ego.count("snapshot")
	go func() {
		ch <- outcome{env.reg.CallTool(context.Background(), env.call, "snapshot", json.RawMessage(`{"browser_session_id":"`+sid+`"}`))}
	}()
	time.Sleep(60 * time.Millisecond)
	perm3 := env.perm
	perm3.Scopes = []string{policy.ScopeSession}
	env.setPerm(env.keyID, perm3)
	lease.Release()
	select {
	case out := <-ch:
		if !out.res.IsError || errCode(out.res) != "permission_denied" {
			t.Errorf("queued call after scope removal = %+v", out.res.StructuredContent)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("queued call did not return")
	}
	if env.ego.count("snapshot") != snapBefore {
		t.Errorf("queued denied call must not call runtime")

	}

	// Queued call rejected after key revocation.
	env.setPerm(env.keyID, env.perm)
	lease2, terr := env.mgr.Acquire(context.Background(), env.keyID, sid)
	if terr != nil {
		t.Fatal(terr)
	}
	ch2 := make(chan outcome, 1)
	go func() {
		ch2 <- outcome{env.reg.CallTool(context.Background(), env.call, "navigate", json.RawMessage(`{"browser_session_id":"`+sid+`","url":"https://example.com/"}`))}
	}()
	time.Sleep(60 * time.Millisecond)
	env.mutateKey(env.keyID, func(k *store.Key) { k.Revoked = true })
	env.mgr.CancelKey(env.keyID)
	lease2.Release()
	select {
	case out := <-ch2:
		if !out.res.IsError || errCode(out.res) != "key_revoked" {
			t.Errorf("queued call after revoke = %+v", out.res.StructuredContent)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("queued call after revoke did not return")
	}
}

func TestBatchLimitsAndStepPermissions(t *testing.T) {
	env := newTestEnv(t)
	sid := env.createSession()

	// 20 steps succeed and produce 20 step audit rows.
	reqID := env.beginRequest()
	steps := make([]map[string]any, 20)
	for i := range steps {
		steps[i] = map[string]any{"tool": "click", "args": map[string]any{"selector": "#a"}}
	}
	res := env.callTool("batch_steps", map[string]any{"browser_session_id": sid, "steps": steps})
	if res.IsError {
		t.Fatalf("20-step batch failed: %+v", res.StructuredContent)
	}
	if res.StructuredContent["succeeded"] != 20 || res.StructuredContent["failed"] != 0 {
		t.Errorf("counts = %+v", res.StructuredContent)
	}
	recorded, err := env.rec.Steps(reqID)
	if err != nil {
		t.Fatal(err)
	}
	if len(recorded) != 20 {
		t.Errorf("audit steps = %d, want 20", len(recorded))
	}

	// 21 steps rejected by schema.
	steps21 := append(append([]map[string]any{}, steps...), map[string]any{"tool": "click", "args": map[string]any{"selector": "#a"}})
	if res := env.callTool("batch_steps", map[string]any{"browser_session_id": sid, "steps": steps21}); !res.IsError || errCode(res) != "invalid_params" {
		t.Errorf("21 steps = %+v", res.StructuredContent)
	}
	// nested/advanced/ref steps rejected.
	for _, bad := range []map[string]any{
		{"tool": "batch_steps", "args": map[string]any{}},
		{"tool": "page_evaluate", "args": map[string]any{"expression": "1"}},
		{"tool": "click", "args": map[string]any{"ref": "@1", "snapshot_id": "snap_x"}},
	} {
		res := env.callTool("batch_steps", map[string]any{"browser_session_id": sid, "steps": []map[string]any{bad}})
		if !res.IsError || errCode(res) != "invalid_params" {
			t.Errorf("bad step %v = %+v", bad, res.StructuredContent)
		}
	}

	// stop_on_error + skipped accounting with a domain-blocked step.
	perm := env.perm
	perm.AllowedDomains = []string{"allowed.test"}
	env.setPerm(env.keyID, perm)
	reqID2 := env.beginRequest()
	res2 := env.callTool("batch_steps", map[string]any{
		"browser_session_id": sid,
		"stop_on_error":      true,
		"steps": []map[string]any{
			{"tool": "click", "args": map[string]any{"selector": "#ok"}},
			{"tool": "navigate", "args": map[string]any{"url": "https://evil.test/"}},
			{"tool": "click", "args": map[string]any{"selector": "#never"}},
		},
	})
	if !res2.IsError || errCode(res2) != "domain_not_allowed" || res2.StructuredContent["failed"] != 1 || res2.StructuredContent["skipped"] != 1 || res2.StructuredContent["stopped_early"] != true {
		t.Errorf("stop_on_error batch = %+v", res2.StructuredContent)
	}
	steps2, _ := env.rec.Steps(reqID2)
	if len(steps2) != 3 || steps2[0].ResultStatus != "success" || steps2[1].ResultStatus != "denied" || steps2[1].ErrorCode != "domain_not_allowed" || steps2[2].ResultStatus != "skipped" {
		t.Errorf("audit steps = %+v", steps2)
	}

	// Revoking a scope in the middle of a batch blocks the next step.
	env.setPerm(env.keyID, env.perm) // fresh permission without domains
	clickBefore := env.ego.count("click")
	var once sync.Once
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op == "click" {
			once.Do(func() {
				// Remove the action scope after the first click is admitted.
				env.mutateKey(env.keyID, func(k *store.Key) {
					k.ScopesJSON = `["session","read","batch","handoff"]`
				})
			})
		}
		return ego.OpResult{}, nil, false
	})
	reqID3 := env.beginRequest()
	res3 := env.callTool("batch_steps", map[string]any{
		"browser_session_id": sid,
		"stop_on_error":      true,
		"steps": []map[string]any{
			{"tool": "click", "args": map[string]any{"selector": "#first"}},
			{"tool": "click", "args": map[string]any{"selector": "#second"}},
			{"tool": "click", "args": map[string]any{"selector": "#third"}},
		},
	})
	if !res3.IsError || errCode(res3) != "permission_denied" {
		t.Errorf("mid-batch revocation result = %+v", res3.StructuredContent)
	}
	if got := env.ego.count("click") - clickBefore; got != 1 {
		t.Errorf("clicks executed after revocation = %d, want 1", got)
	}
	steps3, _ := env.rec.Steps(reqID3)
	if len(steps3) != 3 || steps3[1].ResultStatus != "denied" || steps3[1].ErrorCode != "permission_denied" || steps3[2].ResultStatus != "skipped" {
		t.Errorf("mid-batch audit steps = %+v", steps3)
	}
	env.ego.setHandler(nil)
}

func TestQueuedBatchBlockedAfterRevocation(t *testing.T) {
	env := newTestEnv(t)
	sid := env.createSession()
	env.setPerm(env.keyID, env.perm)
	env.beginRequest()

	// Accept the batch call itself but revoke "action" while it is queued.
	lease, terr := env.mgr.Acquire(context.Background(), env.keyID, sid)
	if terr != nil {
		t.Fatal(terr)
	}
	clickBefore := env.ego.count("click")
	type out struct{ res Result }
	ch := make(chan out, 1)
	go func() {
		ch <- out{env.reg.CallTool(context.Background(), env.call, "batch_steps", json.RawMessage(
			`{"browser_session_id":"`+sid+`","steps":[{"tool":"click","args":{"selector":"#a"}}]}`))}
	}()
	time.Sleep(60 * time.Millisecond)
	env.mutateKey(env.keyID, func(k *store.Key) {
		k.ScopesJSON = `["session","read","batch","handoff"]`
	})
	lease.Release()
	select {
	case o := <-ch:
		if !o.res.IsError || errCode(o.res) != "permission_denied" {
			t.Errorf("queued batch result = %+v", o.res.StructuredContent)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("queued batch did not return")
	}
	if env.ego.count("click") != clickBefore {
		t.Errorf("queued batch must not execute steps after scope removal")
	}
}

func TestSnapshotRefRulesAndExtractPagination(t *testing.T) {
	env := newTestEnv(t)
	sid := env.createSession()
	if res := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://example.com/"}); res.IsError {
		t.Fatalf("navigate: %+v", res.StructuredContent)
	}
	snap := env.callTool("snapshot", map[string]any{"browser_session_id": sid})
	if snap.IsError {
		t.Fatalf("snapshot: %+v", snap.StructuredContent)
	}
	snapID, _ := snap.StructuredContent["snapshot_id"].(string)
	if !strings.HasPrefix(snapID, "snap_") {
		t.Fatalf("snapshot_id = %q", snapID)
	}
	// ref with matching snapshot ok.
	if res := env.callTool("click", map[string]any{"browser_session_id": sid, "ref": "@1", "snapshot_id": snapID}); res.IsError {
		t.Errorf("ref click with current snapshot failed: %+v", res.StructuredContent)
	}
	// After write the old snapshot id is stale.
	if res := env.callTool("click", map[string]any{"browser_session_id": sid, "ref": "@1", "snapshot_id": snapID}); !res.IsError || errCode(res) != "stale_snapshot_ref" {
		t.Errorf("stale snapshot click = %+v", res.StructuredContent)
	}
	// ref without snapshot_id requires snapshot.
	if res := env.callTool("click", map[string]any{"browser_session_id": sid, "ref": "@1"}); !res.IsError || errCode(res) != "snapshot_required" {
		t.Errorf("ref click missing snapshot = %+v", res.StructuredContent)
	}
	// Locator clicks do not need a snapshot.
	if res := env.callTool("click", map[string]any{"browser_session_id": sid, "selector": "#start-btn"}); res.IsError {
		t.Errorf("locator click failed: %+v", res.StructuredContent)
	}
	// wait_for rejects function by schema.
	if res := env.callTool("wait_for", map[string]any{"browser_session_id": sid, "function": "() => true"}); !res.IsError || errCode(res) != "invalid_params" {
		t.Errorf("wait_for function = %+v", res.StructuredContent)
	}

	// extract cursor pagination (5 items, limit 2).
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op != "extract" {
			return ego.OpResult{}, nil, false
		}
		offset, _ := args["offset"].(int)
		limit, _ := args["limit"].(int)
		all := []string{"r0", "r1", "r2", "r3", "r4"}
		start := offset
		if start > len(all) {
			start = len(all)
		}
		end := start + limit
		if end > len(all) {
			end = len(all)
		}
		items := make([]any, 0, end-start)
		for _, it := range all[start:end] {
			items = append(items, map[string]any{"text": it})
		}
		data, _ := json.Marshal(map[string]any{"items": items, "total": len(all)})
		return ego.OpResult{Data: data}, nil, true
	})
	var collected []string
	cursor := ""
	pages := 0
	for {
		args := map[string]any{"browser_session_id": sid, "mode": "text", "limit": 2}
		if cursor != "" {
			args["cursor"] = cursor
		}
		res := env.callTool("extract", args)
		if res.IsError {
			t.Fatalf("extract: %+v", res.StructuredContent)
		}
		items, _ := res.StructuredContent["items"].([]any)
		for _, raw := range items {
			m, _ := raw.(map[string]any)
			collected = append(collected, fmt.Sprint(m["text"]))
		}
		pages++
		cursor, _ = res.StructuredContent["next_cursor"].(string)
		if cursor == "" {
			break
		}
		if pages > 10 {
			t.Fatal("pagination did not terminate")
		}
	}
	if strings.Join(collected, ",") != "r0,r1,r2,r3,r4" || pages != 3 {
		t.Errorf("extract pagination: items=%v pages=%d", collected, pages)
	}
	if res := env.callTool("extract", map[string]any{"browser_session_id": sid, "mode": "text", "cursor": "!!bad"}); !res.IsError || errCode(res) != "invalid_params" {
		t.Errorf("bad cursor = %+v", res.StructuredContent)
	}
	env.ego.setHandler(nil)
}

func TestDomainEnforcement(t *testing.T) {
	env := newTestEnv(t)
	sid := env.createSession()
	perm := env.perm
	perm.AllowedDomains = []string{"*.allowed.test"}
	env.setPerm(env.keyID, perm)

	navBefore := env.ego.count("navigate")
	if res := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://evil.test/"}); !res.IsError || errCode(res) != "domain_not_allowed" {
		t.Errorf("navigate disallowed = %+v", res.StructuredContent)
	}
	if env.ego.count("navigate") != navBefore {
		t.Errorf("disallowed navigate must not start runtime call")
	}
	if res := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://a.allowed.test/ok"}); res.IsError {
		t.Errorf("navigate allowed failed: %+v", res.StructuredContent)
	}
	// Post-action redirect detection: tabs now include a disallowed URL.
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op == "tabs_list" {
			return ego.OpResult{Data: json.RawMessage(`{"tabs":[{"url":"http://localhost:47391/x"}]}`)}, nil, true
		}
		return ego.OpResult{}, nil, false
	})
	res := env.callTool("click", map[string]any{"browser_session_id": sid, "selector": "#go"})
	if !res.IsError || errCode(res) != "domain_not_allowed" {
		t.Errorf("post-action domain check = %+v", res.StructuredContent)
	}
	env.ego.setHandler(nil)
	sess, _ := env.st.GetSession(sid)
	if sess.State != session.StateDomainBlocked {
		t.Errorf("session state = %q, want domain_blocked", sess.State)
	}
	if res := env.callTool("snapshot", map[string]any{"browser_session_id": sid}); !res.IsError || errCode(res) != "domain_not_allowed" {
		t.Errorf("snapshot while domain blocked = %+v", res.StructuredContent)
	}
	if res := env.callTool("session_close", map[string]any{"browser_session_id": sid}); res.IsError {
		t.Errorf("session_close must be allowed while domain blocked: %+v", res.StructuredContent)
	}
}

func TestHandoffBlocksAllToolsAndResumeFlow(t *testing.T) {
	env := newTestEnv(t)
	perm := env.perm
	perm.Advanced = policy.Advanced{PageScript: true, CDP: true, FileUpload: true, FileDownload: true}
	env.setPerm(env.keyID, perm)
	env.perm = perm
	sid := env.createSession()
	if res := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://example.com/"}); res.IsError {
		t.Fatalf("navigate: %+v", res.StructuredContent)
	}
	if res := env.callTool("snapshot", map[string]any{"browser_session_id": sid}); res.IsError {
		t.Fatalf("snapshot: %+v", res.StructuredContent)
	}
	if res := env.callTool("handoff", map[string]any{"browser_session_id": sid, "reason": "user"}); res.IsError || res.StructuredContent["state"] != session.StateWaitingUser {
		t.Fatalf("handoff: %+v", res.StructuredContent)
	}
	// Repeated handoff is idempotent.
	if res := env.callTool("handoff", map[string]any{"browser_session_id": sid}); res.IsError || res.StructuredContent["state"] != session.StateWaitingUser {
		t.Errorf("idempotent handoff = %+v", res.StructuredContent)
	}
	before := env.ego.total()
	blockedCalls := []struct {
		tool string
		args any
	}{
		{"navigate", map[string]any{"browser_session_id": sid, "url": "https://example.com/"}},
		{"snapshot", map[string]any{"browser_session_id": sid}},
		{"click", map[string]any{"browser_session_id": sid, "selector": "#a"}},
		{"batch_steps", map[string]any{"browser_session_id": sid, "steps": []map[string]any{{"tool": "click", "args": map[string]any{"selector": "#a"}}}}},
		{"page_evaluate", map[string]any{"browser_session_id": sid, "expression": "1"}},
		{"cdp_command", map[string]any{"browser_session_id": sid, "method": "Browser.getVersion"}},
		{"file_upload", map[string]any{"browser_session_id": sid, "local_path": "/tmp/x", "selector": "#f"}},
		{"file_download", map[string]any{"browser_session_id": sid, "url": "https://example.com/file"}},
	}
	for _, bc := range blockedCalls {
		res := env.callTool(bc.tool, bc.args)
		if !res.IsError || errCode(res) != "session_handed_off" {
			t.Errorf("%s in waiting_user = %+v", bc.tool, res.StructuredContent)
		}
	}
	if env.ego.total() != before {
		t.Errorf("waiting_user tools must not call runtime (%d -> %d)", before, env.ego.total())
	}
	// resume_request never takes over.
	rr := env.callTool("resume_request", map[string]any{"browser_session_id": sid, "reason": "please"})
	if rr.IsError {
		t.Fatalf("resume_request: %+v", rr.StructuredContent)
	}
	approvalID, _ := rr.StructuredContent["approval_id"].(string)
	if atomic.LoadInt32(&env.ego.takeoverCount) != 0 {
		t.Errorf("resume_request must not take over")
	}
	dec, resumed, terr := env.mgr.DecideApproval(context.Background(), approvalID, true)
	if terr != nil || dec.Status != "approved" || resumed.State != session.StateActive || !resumed.FreshReadRequired {
		t.Fatalf("approve: approval=%+v session=%+v err=%v", dec, resumed, terr)
	}
	if atomic.LoadInt32(&env.ego.takeoverCount) != 1 {
		t.Errorf("takeover count = %d, want 1", atomic.LoadInt32(&env.ego.takeoverCount))
	}
	// After resume: only page_info/snapshot/session_close allowed.
	if res := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://example.com/"}); !res.IsError || errCode(res) != "snapshot_required" {
		t.Errorf("navigate after resume = %+v", res.StructuredContent)
	}
	if res := env.callTool("page_info", map[string]any{"browser_session_id": sid}); res.IsError {
		t.Errorf("page_info after resume = %+v", res.StructuredContent)
	}
	snap := env.callTool("snapshot", map[string]any{"browser_session_id": sid})
	if snap.IsError {
		t.Fatalf("snapshot after resume: %+v", snap.StructuredContent)
	}
	newSnapID, _ := snap.StructuredContent["snapshot_id"].(string)
	if res := env.callTool("click", map[string]any{"browser_session_id": sid, "ref": "@1", "snapshot_id": "snap_old"}); !res.IsError || errCode(res) != "stale_snapshot_ref" {
		t.Errorf("old snapshot after resume = %+v", res.StructuredContent)
	}
	if res := env.callTool("click", map[string]any{"browser_session_id": sid, "ref": "@1", "snapshot_id": newSnapID}); res.IsError {
		t.Errorf("click after fresh snapshot failed: %+v", res.StructuredContent)
	}

	// External handoff detected mid-call: tool returns session_handed_off and
	// session enters waiting_user without any takeover.
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op == "navigate" {
			return ego.OpResult{Ownership: "agentDelegatedToUser"}, nil, true
		}
		return ego.OpResult{}, nil, false
	})
	res := env.callTool("navigate", map[string]any{"browser_session_id": sid, "url": "https://example.com/"})
	if !res.IsError || errCode(res) != "session_handed_off" {
		t.Errorf("external handoff navigate = %+v", res.StructuredContent)
	}
	env.ego.setHandler(nil)
	if atomic.LoadInt32(&env.ego.takeoverCount) != 1 {
		t.Errorf("external handoff must not call takeover")
	}
	sess, _ := env.st.GetSession(sid)
	if sess.State != session.StateWaitingUser {
		t.Errorf("state after external handoff = %q", sess.State)
	}
}

func TestScreenshotToolModes(t *testing.T) {
	env := newTestEnv(t)
	sid := env.createSession()
	payload := []byte("png-payload-123")
	env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op == "screenshot" {
			data, _ := json.Marshal(map[string]any{"data_base64": base64.StdEncoding.EncodeToString(payload)})
			return ego.OpResult{Data: data}, nil, true
		}
		return ego.OpResult{}, nil, false
	})
	res := env.callTool("screenshot", map[string]any{"browser_session_id": sid})
	if res.IsError {
		t.Fatalf("screenshot: %+v", res.StructuredContent)
	}
	shotID, _ := res.StructuredContent["screenshot_id"].(string)
	if shotID == "" || res.ScreenshotID != shotID {
		t.Errorf("screenshot_id = %q result.ScreenshotID=%q", shotID, res.ScreenshotID)
	}
	var imageContent *Content
	for i := range res.Content {
		if res.Content[i].Type == "image" {
			imageContent = &res.Content[i]
			break
		}
	}
	if imageContent == nil {
		t.Fatalf("screenshot result has no image content: %+v", res.Content)
	}
	if imageContent.MimeType != "image/png" {
		t.Errorf("image mime = %q, want image/png", imageContent.MimeType)
	}
	decoded, err := base64.StdEncoding.DecodeString(imageContent.Data)
	if err != nil || string(decoded) != string(payload) {
		t.Errorf("image content = %q err=%v, want payload %q", decoded, err, payload)
	}
	got, _, err := env.shots.Get(shotID)
	if err != nil || string(got) != string(payload) {
		t.Errorf("screenshot Get = %q err=%v", got, err)
	}
	if _, err := os.Stat(filepath.Join(env.dataDir, "screenshots")); !os.IsNotExist(err) {
		t.Errorf("session_cache must not create screenshot files on disk")
	}
	if res := env.callTool("session_close", map[string]any{"browser_session_id": sid}); res.IsError {
		t.Fatalf("session_close: %+v", res.StructuredContent)
	}
	if _, _, err := env.shots.Get(shotID); err == nil {
		t.Errorf("screenshot should be cleared after session close in session_cache mode")
	}

	// none mode rejects screenshots.
	env2 := newTestEnvWithMode(t, "none")
	sid2 := env2.createSession()
	if res := env2.callTool("screenshot", map[string]any{"browser_session_id": sid2}); !res.IsError || errCode(res) != "screenshot_storage_disabled" {
		t.Errorf("none mode screenshot = %+v", res.StructuredContent)
	}
}

func TestScreenshotReadsRuntimePathAndFailsExplicitly(t *testing.T) {
	pngBytes := []byte("\x89PNG\r\n\x1a\nreal-screenshot-payload")
	dir := t.TempDir()
	shotPath := filepath.Join(dir, "real-shot.png")
	if err := os.WriteFile(shotPath, pngBytes, 0o600); err != nil {
		t.Fatal(err)
	}
	emptyPath := filepath.Join(dir, "empty.png")
	if err := os.WriteFile(emptyPath, nil, 0o600); err != nil {
		t.Fatal(err)
	}

	env := newTestEnv(t)
	sid := env.createSession()
	setShot := func(data json.RawMessage) {
		env.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
			if op == "screenshot" {
				return ego.OpResult{Data: data}, nil, true
			}
			return ego.OpResult{}, nil, false
		})
	}
	// Real ego-lite returns the PNG path as a JSON string.
	setShot(mustMarshal(t, shotPath))
	res := env.callTool("screenshot", map[string]any{"browser_session_id": sid})
	if res.IsError {
		t.Fatalf("screenshot path read failed: %+v", res.StructuredContent)
	}
	shotID, _ := res.StructuredContent["screenshot_id"].(string)
	got, _, err := env.shots.Get(shotID)
	if err != nil || string(got) != string(pngBytes) {
		t.Errorf("stored screenshot = %q err=%v, want runtime path content", got, err)
	}

	// {"path": ...} object form also works.
	setShot(mustMarshal(t, map[string]any{"path": shotPath}))
	if res := env.callTool("screenshot", map[string]any{"browser_session_id": sid}); res.IsError {
		t.Errorf("screenshot path object failed: %+v", res.StructuredContent)
	}

	// Failure cases must be explicit errors, never a placeholder image.
	failures := []struct {
		name string
		data json.RawMessage
		code string
	}{
		{"missing_path", mustMarshal(t, filepath.Join(dir, "missing.png")), "screenshot_read_failed"},
		{"directory_path", mustMarshal(t, dir), "screenshot_read_failed"},
		{"empty_file", mustMarshal(t, emptyPath), "screenshot_read_failed"},
		{"empty_object", json.RawMessage(`{}`), "screenshot_read_failed"},
		{"no_payload", nil, "screenshot_read_failed"},
		{"bad_base64", json.RawMessage(`{"data_base64":"!!!"}`), "screenshot_read_failed"},
		{"empty_base64", json.RawMessage(`{"data_base64":""}`), "screenshot_read_failed"},
		{"unrecognized", json.RawMessage(`{"foo":"bar"}`), "screenshot_read_failed"},
	}
	for _, tc := range failures {
		t.Run(tc.name, func(t *testing.T) {
			setShot(tc.data)
			r := env.callTool("screenshot", map[string]any{"browser_session_id": sid})
			if !r.IsError || errCode(r) != tc.code {
				t.Errorf("screenshot %s = %+v, want %s", tc.name, r.StructuredContent, tc.code)
			}
			if _, ok := r.StructuredContent["screenshot_id"]; ok {
				t.Errorf("failed screenshot returned screenshot_id: %+v", r.StructuredContent)
			}
		})
	}

	// Persistent mode reads the runtime path and writes the real bytes.
	envP := newTestEnvWithMode(t, "persistent")
	sidP := envP.createSession()
	envP.ego.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op == "screenshot" {
			return ego.OpResult{Data: mustMarshal(t, shotPath)}, nil, true
		}
		return ego.OpResult{}, nil, false
	})
	rp := envP.callTool("screenshot", map[string]any{"browser_session_id": sidP})
	if rp.IsError {
		t.Fatalf("persistent path screenshot failed: %+v", rp.StructuredContent)
	}
	idP, _ := rp.StructuredContent["screenshot_id"].(string)
	gotP, _, err := envP.shots.Get(idP)
	if err != nil || string(gotP) != string(pngBytes) {
		t.Errorf("persistent screenshot bytes = %q err=%v", gotP, err)
	}
}

func mustMarshal(t *testing.T, v any) json.RawMessage {
	t.Helper()
	b, err := json.Marshal(v)
	if err != nil {
		t.Fatal(err)
	}
	return b
}
