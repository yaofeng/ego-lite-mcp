package audit

import (
	"bytes"
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/auth"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

func openStore(t *testing.T) (*store.Store, string) {
	t.Helper()
	dir := t.TempDir()
	st, err := store.Open(filepath.Join(dir, "state.db"))
	if err != nil {
		t.Fatalf("store.Open: %v", err)
	}
	t.Cleanup(func() { st.Close() })
	return st, dir
}

func TestRedactParamsByTool(t *testing.T) {
	t.Run("fill_value_only_length", func(t *testing.T) {
		out := RedactParams("fill", json.RawMessage(`{"browser_session_id":"s1","selector":"#p","value":"hunter2"}`))
		if strings.Contains(out, "hunter2") {
			t.Errorf("fill output leaks value: %s", out)
		}
		if !strings.Contains(out, "redacted:7_chars") || !strings.Contains(out, `"value_len":7`) {
			t.Errorf("fill output missing length: %s", out)
		}
	})
	t.Run("page_evaluate_hash_and_length", func(t *testing.T) {
		expr := "document.body.innerText + 'secret'"
		out := RedactParams("page_evaluate", json.RawMessage(`{"browser_session_id":"s1","expression":`+MustJSON(expr)+`}`))
		if strings.Contains(out, "secret") {
			t.Errorf("page_evaluate leaks expression: %s", out)
		}
		sum := sha256.Sum256([]byte(expr))
		if !strings.Contains(out, hex.EncodeToString(sum[:])) || !strings.Contains(out, `"expression_len":`+MustJSON(len([]rune(expr)))) {
			t.Errorf("page_evaluate missing hash/length: %s", out)
		}
	})
	t.Run("url_query_fragment_counts", func(t *testing.T) {
		out := RedactParams("navigate", json.RawMessage(`{"browser_session_id":"s1","url":"https://example.com/path?token=abc&x=1#frag"}`))
		if strings.Contains(out, "token") || strings.Contains(out, "abc") || strings.Contains(out, "frag") {
			t.Errorf("URL secrets leaked: %s", out)
		}
		if !strings.Contains(out, "https://example.com/path") || !strings.Contains(out, "redacted:2_params") || !strings.Contains(out, "redacted:4_chars") {
			t.Errorf("URL redaction unexpected: %s", out)
		}
	})
	t.Run("cdp_only_method_and_keys", func(t *testing.T) {
		out := RedactParams("cdp_command", json.RawMessage(`{"browser_session_id":"s1","method":"DOM.describeNode","params":{"selector":"#secret-node"}}`))
		if strings.Contains(out, "secret-node") {
			t.Errorf("cdp params leaked: %s", out)
		}
		if !strings.Contains(out, `"method":"DOM.describeNode"`) || !strings.Contains(out, `"param_keys":["selector"]`) {
			t.Errorf("cdp redaction unexpected: %s", out)
		}
	})
	t.Run("file_upload_only_basename", func(t *testing.T) {
		out := RedactParams("file_upload", json.RawMessage(`{"browser_session_id":"s1","local_path":"/secret/dir/private.pdf","selector":"#f"}`))
		if strings.Contains(out, "/secret/dir") {
			t.Errorf("absolute path leaked: %s", out)
		}
		if !strings.Contains(out, `"local_path_basename":"private.pdf"`) {
			t.Errorf("basename missing: %s", out)
		}
	})
	t.Run("error_text_removes_token_and_truncates", func(t *testing.T) {
		_, secret, token, _ := auth.NewToken()
		msg := "upstream failed with " + token + " " + strings.Repeat("x", 2000)
		out := SanitizeErrorText(msg)
		if strings.Contains(out, token) || strings.Contains(out, secret) {
			t.Errorf("token leaked in sanitized error: %s", out)
		}
		if !strings.Contains(out, "egomcp_<redacted>") {
			t.Errorf("expected redaction marker: %s", out)
		}
		if len(out) > MaxErrorTextBytes {
			t.Errorf("error text length = %d, want <= %d", len(out), MaxErrorTextBytes)
		}
	})
	t.Run("field_size_cap_8k", func(t *testing.T) {
		big := strings.Repeat("A", 20000)
		out := RedactParams("extract", json.RawMessage(`{"browser_session_id":"s1","mode":"text","selector":"`+big+`"}`))
		if len(out) > MaxAuditFieldBytes {
			t.Errorf("redacted params len = %d, want <= %d", len(out), MaxAuditFieldBytes)
		}
	})
}

func TestBatchStepRecords(t *testing.T) {
	st, _ := openStore(t)
	now := time.Date(2026, 12, 18, 12, 0, 0, 0, time.UTC)
	rec := NewRecorder(st, 30, func() time.Time { return now })
	req, err := rec.BeginRequest(store.AuditRequest{MCPMethod: "tools/call", Tool: "batch_steps"})
	if err != nil {
		t.Fatal(err)
	}
	for i := 0; i < 20; i++ {
		if err := rec.RecordStep(store.AuditStep{
			RequestID: req.ID, StepIndex: i, Tool: "click", Decision: "allow",
			ResultStatus: "success", DurationMs: int64(i), ParamsRedacted: `{"selector":"#a"}`,
		}); err != nil {
			t.Fatalf("RecordStep %d: %v", i, err)
		}
	}
	steps, err := rec.Steps(req.ID)
	if err != nil {
		t.Fatalf("Steps: %v", err)
	}
	if len(steps) != 20 {
		t.Fatalf("steps = %d, want 20", len(steps))
	}
	for i, s := range steps {
		if s.StepIndex != i || s.Tool != "click" {
			t.Errorf("step[%d] = %+v", i, s)
		}
	}
}

func TestQueryPaginationStable(t *testing.T) {
	st, _ := openStore(t)
	now := time.Date(2026, 12, 18, 12, 0, 0, 0, time.UTC)
	rec := NewRecorder(st, 30, func() time.Time { return now })
	for i := 0; i < 9; i++ {
		req, err := rec.BeginRequest(store.AuditRequest{MCPMethod: "tools/call", Tool: "snapshot", KeyID: "k1", TS: int64(1000 + i)})
		if err != nil {
			t.Fatal(err)
		}
		if err := rec.FinalizeRequest(store.FinalizeData{ID: req.ID, Tool: "snapshot", KeyID: "k1", Decision: "allow", ResultStatus: "success", DurationMs: 5}); err != nil {
			t.Fatal(err)
		}
	}
	seen := map[string]bool{}
	cursor := ""
	total := 0
	for {
		page, err := rec.Query(store.AuditFilter{KeyID: "k1", Limit: 4, Cursor: cursor})
		if err != nil {
			t.Fatalf("Query: %v", err)
		}
		for _, it := range page.Items {
			if seen[it.ID] {
				t.Errorf("duplicate %s", it.ID)
			}
			seen[it.ID] = true
			total++
		}
		if page.NextCursor == "" {
			break
		}
		cursor = page.NextCursor
	}
	if total != 9 {
		t.Errorf("paginated total = %d, want 9", total)
	}
	stats, err := rec.Stats(store.AuditFilter{KeyID: "k1"})
	if err != nil {
		t.Fatal(err)
	}
	if stats.Total != 9 || stats.ByStatus["success"] != 9 || stats.AvgDurationMs != 5 {
		t.Errorf("stats = %+v", stats)
	}
}

func TestRetentionPurgeWithClock(t *testing.T) {
	st, dataDir := openStore(t)
	base := time.Date(2026, 12, 18, 12, 0, 0, 0, time.UTC)
	rec := NewRecorder(st, 30, func() time.Time { return base })
	cutoff := base.Add(-30 * 24 * time.Hour)

	insert := func(id string, ts time.Time) {
		_, err := rec.BeginRequest(store.AuditRequest{ID: id, TS: ts.UnixMilli(), Tool: "snapshot", ResultStatus: "success"})
		if err != nil {
			t.Fatal(err)
		}
	}
	insert("old", cutoff.Add(-time.Millisecond))
	insert("boundary", cutoff)
	insert("new", base)

	shotsPersist := NewScreenshotStore("persistent", st, dataDir, func() time.Time { return cutoff.Add(-time.Millisecond) })
	oldID, err := shotsPersist.Save("req-old", "s1", "image/png", []byte("old-shot"))
	if err != nil {
		t.Fatalf("save old persistent: %v", err)
	}
	// Persist a recent one with a later clock.
	later := base.Add(-time.Hour)
	shotsPersist.now = func() time.Time { return later }
	newID, err := shotsPersist.Save("req-new", "s1", "image/png", []byte("new-shot"))
	if err != nil {
		t.Fatalf("save new persistent: %v", err)
	}
	oldRec, _ := st.GetScreenshot(oldID)
	if _, err := os.Stat(oldRec.FilePath); err != nil {
		t.Fatalf("persistent old screenshot file missing before purge: %v", err)
	}

	res, err := rec.PurgeExpired(base, shotsPersist)
	if err != nil {
		t.Fatalf("PurgeExpired: %v", err)
	}
	if res.Requests != 1 {
		t.Errorf("purged requests = %d, want 1", res.Requests)
	}
	if res.Screenshots != 1 {
		t.Errorf("purged screenshots = %d, want 1", res.Screenshots)
	}
	page, _ := rec.Query(store.AuditFilter{Limit: 10})
	if len(page.Items) != 2 {
		t.Errorf("remaining requests = %d, want 2 (boundary + new)", len(page.Items))
	}
	for _, it := range page.Items {
		if it.ID == "old" {
			t.Errorf("old request not purged")
		}
	}
	if _, err := os.Stat(oldRec.FilePath); !os.IsNotExist(err) {
		t.Errorf("old persistent screenshot file still exists: %v", err)
	}
	if _, err := st.GetScreenshot(oldID); err == nil {
		t.Errorf("old screenshot row still exists")
	}
	newRec, err := st.GetScreenshot(newID)
	if err != nil {
		t.Errorf("new screenshot row missing: %v", err)
	} else if _, err := os.Stat(newRec.FilePath); err != nil {
		t.Errorf("new screenshot file missing: %v", err)
	}

	// session_cache entries are purged by age in memory too.
	shotsCache := NewScreenshotStore("session_cache", st, "", func() time.Time { return base.Add(-31 * 24 * time.Hour) })
	cacheOld, err := shotsCache.Save("req-old", "s1", "image/png", []byte("a"))
	if err != nil {
		t.Fatalf("cache save: %v", err)
	}
	shotsCache.now = func() time.Time { return base.Add(-time.Hour) }
	cacheNew, err := shotsCache.Save("req-new", "s1", "image/png", []byte("b"))
	if err != nil {
		t.Fatalf("cache save new: %v", err)
	}
	removed, err := shotsCache.PurgeOlderThan(cutoff)
	if err != nil || removed != 1 {
		t.Fatalf("cache purge removed=%d err=%v, want 1", removed, err)
	}
	if _, _, err := shotsCache.Get(cacheOld); err == nil {
		t.Errorf("old cache screenshot not purged")
	}
	if _, _, err := shotsCache.Get(cacheNew); err != nil {
		t.Errorf("new cache screenshot should remain: %v", err)
	}
}

func TestScreenshotSessionCacheMemoryOnly(t *testing.T) {
	st, dataDir := openStore(t)
	now := time.Now()
	shots := NewScreenshotStore("session_cache", st, dataDir, func() time.Time { return now })
	id, err := shots.Save("req1", "sess1", "image/png", []byte("png-bytes"))
	if err != nil {
		t.Fatalf("Save: %v", err)
	}
	// Never persisted to disk or DB in session_cache mode.
	if _, err := os.Stat(filepath.Join(dataDir, "screenshots")); !os.IsNotExist(err) {
		t.Errorf("session_cache must not create screenshots dir on disk (err=%v)", err)
	}
	var count int
	if err := st.DB().QueryRow(`SELECT COUNT(*) FROM screenshots`).Scan(&count); err != nil {
		t.Fatal(err)
	}
	if count != 0 {
		t.Errorf("screenshots table rows = %d, want 0 in session_cache mode", count)
	}
	data, mime, err := shots.Get(id)
	if err != nil || string(data) != "png-bytes" || mime != "image/png" {
		t.Errorf("Get = %q %q %v", data, mime, err)
	}
	shots.RemoveSession("sess1")
	if _, _, err := shots.Get(id); err == nil {
		t.Errorf("screenshot should be gone after session close")
	}
	if _, err := shots.Save("req2", "sess1", "image/png", make([]byte, MaxScreenshotBytes+1)); err != ErrScreenshotTooLarge {
		t.Errorf("oversized screenshot err = %v, want ErrScreenshotTooLarge", err)
	}
	// none mode rejects saving.
	none := NewScreenshotStore("none", st, dataDir, func() time.Time { return now })
	if _, err := none.Save("req3", "s", "image/png", []byte("x")); err != ErrScreenshotDisabled {
		t.Errorf("none mode err = %v, want ErrScreenshotDisabled", err)
	}
}

func TestNoSecretsInDBOrLogs(t *testing.T) {
	st, dataDir := openStore(t)
	now := time.Now().UTC()
	id, secret, token, hash := auth.NewToken()
	scopes, adv, domains, _ := policy.MarshalPermission(policy.DefaultPermission("Default"))
	if err := st.CreateKey(store.Key{ID: id, Name: "k", SecretHash: hash, Profile: "Default",
		ScopesJSON: scopes, AdvancedJSON: adv, AllowedDomainsJSON: domains, CreatedAt: now, UpdatedAt: now}); err != nil {
		t.Fatal(err)
	}
	rec := NewRecorder(st, 30, func() time.Time { return now })
	password := "hunter2-super-secret-password"
	params := json.RawMessage(`{"browser_session_id":"s1","selector":"#pw","value":"` + password + `"}`)
	req, err := rec.BeginRequest(store.AuditRequest{MCPMethod: "tools/call", Tool: "fill", KeyID: id, KeyName: "k", ParamsRedacted: RedactParams("fill", params)})
	if err != nil {
		t.Fatal(err)
	}
	errorText := "failed authorization for " + token
	if err := rec.FinalizeRequest(store.FinalizeData{ID: req.ID, Tool: "fill", KeyID: id, Decision: "allow",
		ResultStatus: "error", ErrorCode: "upstream_error", ResultSummary: SanitizeErrorText(errorText)}); err != nil {
		t.Fatal(err)
	}
	var logBuf bytes.Buffer
	logBuf.WriteString(SanitizeErrorText(errorText)) // simulated log line
	if strings.Contains(logBuf.String(), token) || strings.Contains(logBuf.String(), secret) {
		t.Errorf("log buffer leaks secret/token: %s", logBuf.String())
	}
	// Scan all DB/WAL files for plaintext secrets.
	entries, err := os.ReadDir(dataDir)
	if err != nil {
		t.Fatal(err)
	}
	needles := [][]byte{[]byte(secret), []byte(token), []byte(password)}
	for _, e := range entries {
		if e.IsDir() {
			continue
		}
		data, err := os.ReadFile(filepath.Join(dataDir, e.Name()))
		if err != nil {
			t.Fatal(err)
		}
		for _, n := range needles {
			if bytes.Contains(data, n) {
				t.Errorf("file %s contains secret material %q", e.Name(), n)
			}
		}
	}
}
