package store

import (
	"errors"
	"os"
	"path/filepath"
	"testing"
	"time"
)

func openTemp(t *testing.T) (*Store, string) {
	t.Helper()
	path := filepath.Join(t.TempDir(), "state.db")
	s, err := Open(path)
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	t.Cleanup(func() { s.Close() })
	return s, path
}

func TestMigrationsIdempotent(t *testing.T) {
	s, path := openTemp(t)
	info, err := os.Stat(path)
	if err != nil {
		t.Fatalf("stat db: %v", err)
	}
	if perm := info.Mode().Perm(); perm != 0o600 {
		t.Errorf("db mode = %o, want 600", perm)
	}
	dirInfo, err := os.Stat(filepath.Dir(path))
	if err != nil {
		t.Fatalf("stat dir: %v", err)
	}
	if perm := dirInfo.Mode().Perm(); perm != 0o700 {
		t.Errorf("dir mode = %o, want 700", perm)
	}
	if err := s.Close(); err != nil {
		t.Fatalf("close: %v", err)
	}
	s2, err := Open(path)
	if err != nil {
		t.Fatalf("reopen: %v", err)
	}
	defer s2.Close()
	var count int
	if err := s2.DB().QueryRow(`SELECT COUNT(*) FROM schema_migrations`).Scan(&count); err != nil {
		t.Fatalf("count migrations: %v", err)
	}
	if count != len(migrations) {
		t.Errorf("migrations count = %d, want %d", count, len(migrations))
	}
}

func TestAuditFinalizeOnce(t *testing.T) {
	s, _ := openTemp(t)
	req := AuditRequest{ID: "req-1", TS: 1000, MCPMethod: "tools/call", Tool: "session_create"}
	if err := s.BeginRequest(req); err != nil {
		t.Fatalf("BeginRequest: %v", err)
	}
	got, err := s.GetAuditRequest("req-1")
	if err != nil {
		t.Fatalf("GetAuditRequest: %v", err)
	}
	if got.ResultStatus != "in_progress" {
		t.Errorf("status = %q, want in_progress", got.ResultStatus)
	}
	final := FinalizeData{ID: "req-1", MCPMethod: "tools/call", Tool: "session_create", Decision: "allow", ResultStatus: "success", DurationMs: 12}
	if err := s.FinalizeRequest(final); err != nil {
		t.Fatalf("FinalizeRequest: %v", err)
	}
	if err := s.FinalizeRequest(final); !errors.Is(err, ErrAlreadyFinalized) {
		t.Errorf("second FinalizeRequest err = %v, want ErrAlreadyFinalized", err)
	}
	if err := s.FinalizeRequest(FinalizeData{ID: "missing", ResultStatus: "error"}); !errors.Is(err, ErrNotFound) {
		t.Errorf("finalize missing err = %v, want ErrNotFound", err)
	}
}

func TestMarkInterruptedOnOpen(t *testing.T) {
	path := filepath.Join(t.TempDir(), "state.db")
	s, err := Open(path)
	if err != nil {
		t.Fatalf("Open: %v", err)
	}
	now := time.Now()
	if err := s.BeginRequest(AuditRequest{ID: "req-inflight", TS: 1, ResultStatus: "in_progress"}); err != nil {
		t.Fatalf("BeginRequest: %v", err)
	}
	if err := s.BeginRequest(AuditRequest{ID: "req-done", TS: 2, ResultStatus: "success"}); err != nil {
		t.Fatalf("BeginRequest: %v", err)
	}
	if err := s.CreateKey(Key{ID: "k1", Name: "k", SecretHash: []byte{1}, ScopesJSON: "[]", AdvancedJSON: "{}", AllowedDomainsJSON: "[]", CreatedAt: now, UpdatedAt: now}); err != nil {
		t.Fatalf("CreateKey: %v", err)
	}
	for _, sess := range []Session{
		{ID: "s-active", KeyID: "k1", State: "active", CreatedAt: now, UpdatedAt: now},
		{ID: "s-wait", KeyID: "k1", State: "waiting_user", CreatedAt: now, UpdatedAt: now},
		{ID: "s-closed", KeyID: "k1", State: "closed", CreatedAt: now, UpdatedAt: now},
	} {
		if err := s.CreateSession(sess); err != nil {
			t.Fatalf("CreateSession: %v", err)
		}
	}
	if err := s.CreateApproval(Approval{ID: "a1", SessionID: "s-wait", KeyID: "k1", Status: "awaiting_user_approval", CreatedAt: now, ExpiresAt: now.Add(time.Minute)}); err != nil {
		t.Fatalf("CreateApproval: %v", err)
	}
	s.Close()

	s2, err := Open(path)
	if err != nil {
		t.Fatalf("reopen: %v", err)
	}
	defer s2.Close()
	a1, _ := s2.GetAuditRequest("req-inflight")
	if a1.ResultStatus != "interrupted_unknown" {
		t.Errorf("in-flight request status = %q, want interrupted_unknown", a1.ResultStatus)
	}
	a2, _ := s2.GetAuditRequest("req-done")
	if a2.ResultStatus != "success" {
		t.Errorf("done request status = %q, want success", a2.ResultStatus)
	}
	for id, want := range map[string]string{"s-active": "interrupted", "s-wait": "interrupted", "s-closed": "closed"} {
		sess, err := s2.GetSession(id)
		if err != nil {
			t.Fatalf("GetSession %s: %v", id, err)
		}
		if sess.State != want {
			t.Errorf("session %s state = %q, want %q", id, sess.State, want)
		}
	}
	appr, err := s2.GetApproval("a1")
	if err != nil {
		t.Fatalf("GetApproval: %v", err)
	}
	if appr.Status != "expired" {
		t.Errorf("approval status = %q, want expired", appr.Status)
	}
}

func TestApprovalsSinglePendingPerSession(t *testing.T) {
	s, _ := openTemp(t)
	now := time.Now()
	if err := s.CreateKey(Key{ID: "k1", Name: "k", SecretHash: []byte{1}, ScopesJSON: "[]", AdvancedJSON: "{}", AllowedDomainsJSON: "[]", CreatedAt: now, UpdatedAt: now}); err != nil {
		t.Fatalf("CreateKey: %v", err)
	}
	if err := s.CreateSession(Session{ID: "s1", KeyID: "k1", State: "waiting_user", CreatedAt: now, UpdatedAt: now}); err != nil {
		t.Fatalf("CreateSession: %v", err)
	}
	a1 := Approval{ID: "a1", SessionID: "s1", KeyID: "k1", Status: "awaiting_user_approval", CreatedAt: now, ExpiresAt: now.Add(time.Minute)}
	if err := s.CreateApproval(a1); err != nil {
		t.Fatalf("CreateApproval a1: %v", err)
	}
	a2 := Approval{ID: "a2", SessionID: "s1", KeyID: "k1", Status: "awaiting_user_approval", CreatedAt: now, ExpiresAt: now.Add(time.Minute)}
	if err := s.CreateApproval(a2); !errors.Is(err, ErrPendingApprovalExists) {
		t.Errorf("second pending approval err = %v, want ErrPendingApprovalExists", err)
	}
	// After the first is decided, a new pending approval is allowed.
	decided := now.Add(time.Second)
	a1.Status = "rejected"
	a1.DecidedAt = &decided
	if err := s.UpdateApproval(a1); err != nil {
		t.Fatalf("UpdateApproval: %v", err)
	}
	if err := s.CreateApproval(a2); err != nil {
		t.Errorf("CreateApproval after decision: %v", err)
	}
}

func TestAuditQueryPaginationAndStats(t *testing.T) {
	s, _ := openTemp(t)
	for i := 0; i < 7; i++ {
		id := "req-" + string(rune('a'+i))
		if err := s.BeginRequest(AuditRequest{ID: id, TS: int64(1000 + i), Tool: "click", KeyID: "k1", Decision: "allow", ResultStatus: "success", DurationMs: int64(10 + i)}); err != nil {
			t.Fatalf("BeginRequest: %v", err)
		}
	}
	page, err := s.QueryAudit(AuditFilter{KeyID: "k1", Limit: 3})
	if err != nil {
		t.Fatalf("QueryAudit: %v", err)
	}
	if len(page.Items) != 3 || page.NextCursor == "" || page.Total != 7 {
		t.Fatalf("page1 = %+v", page)
	}
	seen := map[string]bool{}
	cursor := page.NextCursor
	total := 0
	for _, it := range page.Items {
		seen[it.ID] = true
		total++
	}
	for cursor != "" {
		next, err := s.QueryAudit(AuditFilter{KeyID: "k1", Limit: 3, Cursor: cursor})
		if err != nil {
			t.Fatalf("QueryAudit cursor: %v", err)
		}
		for _, it := range next.Items {
			if seen[it.ID] {
				t.Errorf("duplicate item %s across pages", it.ID)
			}
			seen[it.ID] = true
			total++
		}
		cursor = next.NextCursor
	}
	if total != 7 {
		t.Errorf("total items = %d, want 7", total)
	}
	stats, err := s.AuditStats(AuditFilter{KeyID: "k1"})
	if err != nil {
		t.Fatalf("AuditStats: %v", err)
	}
	if stats.Total != 7 || stats.ByStatus["success"] != 7 || stats.ByTool["click"] != 7 {
		t.Errorf("unexpected stats: %+v", stats)
	}
}
