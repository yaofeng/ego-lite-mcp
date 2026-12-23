package app

import (
	"context"
	"encoding/json"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"reflect"
	"strings"
	"sync"
	"testing"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/audit"
	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
	"github.com/yaofeng/ego-lite-mcp/internal/tools"
)

func toolCall(a *App, ctx context.Context, keyID, keyName, tool string, args map[string]any) tools.Result {
	raw, _ := json.Marshal(args)
	if ctx == nil {
		ctx = context.Background()
	}
	return a.registry.CallTool(ctx, tools.Call{
		KeyID: keyID, KeyName: keyName, RequestID: audit.NewID("req_"),
		Permission: policy.DefaultPermission("Default"),
	}, tool, raw)
}

func TestIPCProfilesListAndProfileBinding(t *testing.T) {
	stub := newStubEgo()
	stub.setProfiles("Default", "Work")
	a := openTestApp(t, stub)

	// profiles.list reflects the live runtime list.
	prof, ierr := callIPC(t, a, "profiles.list", nil)
	if ierr != nil {
		t.Fatalf("profiles.list: %v", ierr)
	}
	list, _ := prof["profiles"].([]any)
	if len(list) != 2 || list[0].(map[string]any)["name"] != "Default" || list[1].(map[string]any)["name"] != "Work" {
		t.Errorf("profiles.list = %+v", prof)
	}

	// keys.create rejects an unknown runtime profile and leaves no key behind.
	if _, ierr := callIPC(t, a, "keys.create", map[string]any{"name": "bad", "profile": "Missing"}); ierr == nil || ierr.Code != "profile_not_found" {
		t.Errorf("keys.create missing profile err = %v, want profile_not_found", ierr)
	}
	if keys, _ := a.Store().ListKeys(); len(keys) != 0 {
		t.Errorf("failed key create left rows: %d", len(keys))
	}
	keyID, _, _ := createKeyViaIPC(t, a, "work-key", map[string]any{"profile": "Work"})

	// keys.update profile binding must exist in runtime; failure rolls back.
	if _, ierr := callIPC(t, a, "keys.update", map[string]any{"id": keyID, "profile": "Missing"}); ierr == nil || ierr.Code != "profile_not_found" {
		t.Errorf("keys.update missing profile err = %v, want profile_not_found", ierr)
	}
	k, _ := a.Store().GetKey(keyID)
	if k.Profile != "Work" {
		t.Errorf("profile changed after rejected update: %q", k.Profile)
	}

	// session_create validates the binding against the runtime profile list.
	res := toolCall(a, nil, keyID, "work-key", "session_create", map[string]any{})
	if res.IsError {
		t.Fatalf("session_create Work failed: %+v", res.StructuredContent)
	}
	sid, _ := res.StructuredContent["session_id"].(string)
	sess, _ := a.Store().GetSession(sid)
	if sess.Profile != "Work" {
		t.Errorf("session profile = %q, want Work", sess.Profile)
	}
	creates := stub.count("session_create")

	// Runtime drops the Work profile: binding is now stale -> explicit reject
	// without creating any new runtime session.
	stub.setProfiles("Default")
	prof2, _ := callIPC(t, a, "profiles.list", nil)
	if l, _ := prof2["profiles"].([]any); len(l) != 1 {
		t.Errorf("profiles.list after removal = %+v", prof2)
	}
	res2 := toolCall(a, nil, keyID, "work-key", "session_create", map[string]any{})
	if !res2.IsError || res2.ErrorCode != "profile_not_found" {
		t.Errorf("stale binding session_create = %+v, want profile_not_found", res2.StructuredContent)
	}
	if stub.count("session_create") != creates {
		t.Errorf("stale profile must not call runtime session_create")
	}
	if sessions, _ := a.Store().ListSessions(); len(sessions) != 1 {
		t.Errorf("stale profile created a session row: %d", len(sessions))
	}

	// Rebind to an existing profile works.
	if _, ierr := callIPC(t, a, "keys.update", map[string]any{"id": keyID, "profile": "Default"}); ierr != nil {
		t.Fatalf("rebind profile: %v", ierr)
	}
	if res3 := toolCall(a, nil, keyID, "work-key", "session_create", map[string]any{}); res3.IsError {
		t.Errorf("session_create after rebind failed: %+v", res3.StructuredContent)
	}

	// Runtime unavailable: profiles.list / key create / session create fail
	// explicitly instead of silently deriving profiles from keys.
	stub.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op == "profiles" {
			return ego.OpResult{}, &ego.OpError{Code: "upstream_unavailable", Message: "ego-browser not running"}, true
		}
		return ego.OpResult{}, nil, false
	})
	if _, ierr := callIPC(t, a, "profiles.list", nil); ierr == nil || ierr.Code != "upstream_unavailable" {
		t.Errorf("profiles.list with runtime down err = %v", ierr)
	}
	if _, ierr := callIPC(t, a, "keys.create", map[string]any{"name": "x", "profile": "Default"}); ierr == nil || ierr.Code != "upstream_unavailable" {
		t.Errorf("keys.create with runtime down err = %v", ierr)
	}
	if res := toolCall(a, nil, keyID, "work-key", "session_create", map[string]any{}); !res.IsError || res.ErrorCode != "upstream_unavailable" {
		t.Errorf("session_create with runtime down = %+v", res.StructuredContent)
	}
	stub.setHandler(nil)
}

func TestIPCSettingsLiveFileAndScreenshotPolicy(t *testing.T) {
	stub := newStubEgo()
	a := openTestApp(t, stub)
	keyID, _, _ := createKeyViaIPC(t, a, "files-key", map[string]any{
		"advanced":     map[string]any{"file_upload": true, "file_download": true},
		"advanced_ack": true,
	})
	res := toolCall(a, nil, keyID, "files-key", "session_create", map[string]any{})
	if res.IsError {
		t.Fatalf("session_create: %+v", res.StructuredContent)
	}
	sid := res.StructuredContent["session_id"].(string)

	rootA := a.DataDir() + "/uploads"
	if err := writeTestFile(rootA+"/a.txt", "aaa"); err != nil {
		t.Fatal(err)
	}
	rootB := a.DataDir() + "/uploads-b"
	if err := writeTestFile(rootB+"/b.txt", "bbb"); err != nil {
		t.Fatal(err)
	}
	// Initial defaults: upload from root A works.
	if r := toolCall(a, nil, keyID, "files-key", "file_upload", map[string]any{"browser_session_id": sid, "local_path": rootA + "/a.txt", "selector": "#f"}); r.IsError {
		t.Fatalf("upload from default root failed: %+v", r.StructuredContent)
	}
	uploadCalls := stub.count("upload")

	downloadRoot2 := a.DataDir() + "/downloads2"
	if _, ierr := callIPC(t, a, "settings.update", map[string]any{
		"upload_roots":            []string{rootB},
		"download_root":           downloadRoot2,
		"max_upload_bytes":        2,
		"max_download_file_bytes": 1024,
		"screenshot_storage":      "none",
	}); ierr != nil {
		t.Fatalf("settings.update live file/screenshot: %v", ierr)
	}
	// Next call sees new upload roots: A is rejected, runtime not called.
	aPath := rootA + "/a.txt"
	if r := toolCall(a, nil, keyID, "files-key", "file_upload", map[string]any{"browser_session_id": sid, "local_path": aPath, "selector": "#f"}); !r.IsError || r.ErrorCode != "file_outside_allowed_dir" {
		t.Errorf("upload from removed root = %+v, want file_outside_allowed_dir", r.StructuredContent)
	}
	if stub.count("upload") != uploadCalls {
		t.Errorf("rejected upload reached runtime")
	}
	// New max_upload_bytes=2 applies to next call (b.txt is 3 bytes).
	bPath := rootB + "/b.txt"
	if r := toolCall(a, nil, keyID, "files-key", "file_upload", map[string]any{"browser_session_id": sid, "local_path": bPath, "selector": "#f"}); !r.IsError || r.ErrorCode != "file_too_large" {
		t.Errorf("upload over live max_upload_bytes = %+v, want file_too_large", r.StructuredContent)
	}
	if _, ierr := callIPC(t, a, "settings.update", map[string]any{"max_upload_bytes": 1024}); ierr != nil {
		t.Fatal(ierr)
	}
	if r := toolCall(a, nil, keyID, "files-key", "file_upload", map[string]any{"browser_session_id": sid, "local_path": bPath, "selector": "#f"}); r.IsError {
		t.Errorf("upload from new root failed: %+v", r.StructuredContent)
	}
	// upload_roots=[] applies on the next call.
	if _, ierr := callIPC(t, a, "settings.update", map[string]any{"upload_roots": []string{}}); ierr != nil {
		t.Fatal(ierr)
	}
	if r := toolCall(a, nil, keyID, "files-key", "file_upload", map[string]any{"browser_session_id": sid, "local_path": bPath, "selector": "#f"}); !r.IsError || r.ErrorCode != "file_roots_not_configured" {
		t.Errorf("upload with empty roots = %+v, want file_roots_not_configured", r.StructuredContent)
	}

	// Screenshot policy none takes effect on the next call.
	if r := toolCall(a, nil, keyID, "files-key", "screenshot", map[string]any{"browser_session_id": sid}); !r.IsError || r.ErrorCode != "screenshot_storage_disabled" {
		t.Errorf("screenshot with none policy = %+v, want screenshot_storage_disabled", r.StructuredContent)
	}
	// Switch to persistent: next screenshot is written to disk and DB.
	var countBefore int
	_ = a.Store().DB().QueryRow(`SELECT COUNT(*) FROM screenshots`).Scan(&countBefore)
	if _, ierr := callIPC(t, a, "settings.update", map[string]any{"screenshot_storage": "persistent"}); ierr != nil {
		t.Fatal(ierr)
	}
	shotRes := toolCall(a, nil, keyID, "files-key", "screenshot", map[string]any{"browser_session_id": sid})
	if shotRes.IsError {
		t.Fatalf("persistent screenshot failed: %+v", shotRes.StructuredContent)
	}
	shotID, _ := shotRes.StructuredContent["screenshot_id"].(string)
	var countAfter int
	_ = a.Store().DB().QueryRow(`SELECT COUNT(*) FROM screenshots`).Scan(&countAfter)
	if countAfter != countBefore+1 {
		t.Errorf("persistent policy did not persist screenshot row (%d -> %d)", countBefore, countAfter)
	}
	rec, err := a.Store().GetScreenshot(shotID)
	screenshotDir := filepath.Join(a.DataDir(), "screenshots") + string(filepath.Separator)
	if err != nil || !strings.HasPrefix(rec.FilePath, screenshotDir) {
		t.Errorf("persistent screenshot record = %+v err=%v", rec, err)
	}
	// Switch to session_cache: next screenshot is memory-only (no new DB row).
	if _, ierr := callIPC(t, a, "settings.update", map[string]any{"screenshot_storage": "session_cache"}); ierr != nil {
		t.Fatal(ierr)
	}
	shot2 := toolCall(a, nil, keyID, "files-key", "screenshot", map[string]any{"browser_session_id": sid})
	if shot2.IsError {
		t.Fatalf("session_cache screenshot failed: %+v", shot2.StructuredContent)
	}
	var countFinal int
	_ = a.Store().DB().QueryRow(`SELECT COUNT(*) FROM screenshots`).Scan(&countFinal)
	if countFinal != countAfter {
		t.Errorf("session_cache policy persisted a row (%d -> %d)", countAfter, countFinal)
	}
	if id2, _ := shot2.StructuredContent["screenshot_id"].(string); id2 == "" || id2 == shotID {
		t.Errorf("screenshot ids identical/unexpected: %q vs %q", shotID, id2)
	}

	// Download root switch + live per-file limit.
	stub.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op != "download" {
			return ego.OpResult{}, nil, false
		}
		saveTo, _ := args["save_to"].(string)
		_ = writeTestFile(saveTo, "download-bytes")
		return ego.OpResult{Data: json.RawMessage(`{"suggested_name":"file.bin"}`)}, nil, true
	})
	if r := toolCall(a, nil, keyID, "files-key", "file_download", map[string]any{"browser_session_id": sid, "url": "https://example.com/f"}); r.IsError {
		t.Fatalf("download failed: %+v", r.StructuredContent)
	}
	if _, err := statFile(downloadRoot2 + "/" + sid + "/file.bin"); err != nil {
		t.Errorf("download not delivered to new download_root: %v", err)
	}
	if _, err := statFile(a.DataDir() + "/downloads/" + sid + "/file.bin"); err == nil {
		t.Errorf("download delivered to old download_root")
	}
	// max_download_file_bytes=3 rejects the 14-byte download before delivery.
	if _, ierr := callIPC(t, a, "settings.update", map[string]any{"max_download_file_bytes": 3}); ierr != nil {
		t.Fatal(ierr)
	}
	if r := toolCall(a, nil, keyID, "files-key", "file_download", map[string]any{"browser_session_id": sid, "url": "https://example.com/f"}); !r.IsError || r.ErrorCode != "file_too_large" {
		t.Errorf("oversized download = %+v, want file_too_large", r.StructuredContent)
	}
	stub.setHandler(nil)
}

func writeTestFile(path, content string) error {
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return err
	}
	return os.WriteFile(path, []byte(content), 0o600)
}

func statFile(path string) (os.FileInfo, error)          { return os.Stat(path) }
func removeAll(path string) error                        { return os.RemoveAll(path) }
func readDirIfExists(path string) ([]os.DirEntry, error) { return os.ReadDir(path) }
func listenTCP(addr string) (net.Listener, error)        { return net.Listen("tcp", addr) }
func mustKeys(t *testing.T, a *App) []store.Key {
	t.Helper()
	keys, err := a.Store().ListKeys()
	if err != nil {
		t.Fatal(err)
	}
	return keys
}
func httpGetStatus(url string) int {
	resp, err := http.Get(url)
	if err != nil {
		return 0
	}
	resp.Body.Close()
	return resp.StatusCode
}

func TestQueuedUploadAfterRootRemoved(t *testing.T) {
	ctx := context.Background()
	t.Run("root_removed_from_settings_while_queued", func(t *testing.T) {
		stub := newStubEgo()
		a := openTestApp(t, stub)
		keyID, _, _ := createKeyViaIPC(t, a, "q-key", map[string]any{
			"advanced": map[string]any{"file_upload": true}, "advanced_ack": true,
		})
		res := toolCall(a, nil, keyID, "q-key", "session_create", map[string]any{})
		if res.IsError {
			t.Fatalf("session_create: %+v", res.StructuredContent)
		}
		sid := res.StructuredContent["session_id"].(string)
		rootA := a.DataDir() + "/uploads"
		filePath := rootA + "/q.txt"
		if err := writeTestFile(filePath, "queued"); err != nil {
			t.Fatal(err)
		}
		lease, terr := a.Sessions().Acquire(ctx, keyID, sid)
		if terr != nil {
			t.Fatal(terr)
		}
		resultCh := make(chan tools.Result, 1)
		go func() {
			resultCh <- toolCall(a, nil, keyID, "q-key", "file_upload", map[string]any{
				"browser_session_id": sid, "local_path": filePath, "selector": "#f",
			})
		}()
		time.Sleep(60 * time.Millisecond)
		// While the request is queued, remove the upload root from settings.
		if _, ierr := callIPC(t, a, "settings.update", map[string]any{"upload_roots": []string{}}); ierr != nil {
			t.Fatalf("settings.update: %v", ierr)
		}
		lease.Release()
		select {
		case r := <-resultCh:
			if !r.IsError || r.ErrorCode != "file_roots_not_configured" {
				t.Errorf("queued upload after root removal = %+v, want file_roots_not_configured", r.StructuredContent)
			}
		case <-time.After(2 * time.Second):
			t.Fatal("queued upload did not return")
		}
		if stub.count("upload") != 0 {
			t.Errorf("queued upload reached runtime after root removal")
		}
	})
	t.Run("root_directory_deleted_while_queued", func(t *testing.T) {
		stub := newStubEgo()
		a := openTestApp(t, stub)
		keyID, _, _ := createKeyViaIPC(t, a, "q-key2", map[string]any{
			"advanced": map[string]any{"file_upload": true}, "advanced_ack": true,
		})
		rootB := a.DataDir() + "/uploads-b"
		if err := writeTestFile(rootB+"/q.txt", "queued"); err != nil {
			t.Fatal(err)
		}
		if _, ierr := callIPC(t, a, "settings.update", map[string]any{"upload_roots": []string{rootB}}); ierr != nil {
			t.Fatal(ierr)
		}
		res := toolCall(a, nil, keyID, "q-key2", "session_create", map[string]any{})
		if res.IsError {
			t.Fatalf("session_create: %+v", res.StructuredContent)
		}
		sid := res.StructuredContent["session_id"].(string)
		lease, terr := a.Sessions().Acquire(ctx, keyID, sid)
		if terr != nil {
			t.Fatal(terr)
		}
		resultCh := make(chan tools.Result, 1)
		go func() {
			resultCh <- toolCall(a, nil, keyID, "q-key2", "file_upload", map[string]any{
				"browser_session_id": sid, "local_path": rootB + "/q.txt", "selector": "#f",
			})
		}()
		time.Sleep(60 * time.Millisecond)
		if err := removeAll(rootB); err != nil {
			t.Fatal(err)
		}
		lease.Release()
		select {
		case r := <-resultCh:
			if !r.IsError || r.ErrorCode != "file_root_unavailable" {
				t.Errorf("queued upload after directory deletion = %+v, want file_root_unavailable", r.StructuredContent)
			}
		case <-time.After(2 * time.Second):
			t.Fatal("queued upload did not return")
		}
		if stub.count("upload") != 0 {
			t.Errorf("queued upload reached runtime after directory deletion")
		}
	})
}

func setupDownloadRecheck(t *testing.T) (*App, *stubEgo, string, string, chan struct{}, chan struct{}) {
	t.Helper()
	stub := newStubEgo()
	a := openTestApp(t, stub)
	keyID, _, _ := createKeyViaIPC(t, a, "dl-key", map[string]any{
		"advanced": map[string]any{"file_download": true}, "advanced_ack": true,
	})
	res := toolCall(a, nil, keyID, "dl-key", "session_create", map[string]any{})
	if res.IsError {
		t.Fatalf("session_create: %+v", res.StructuredContent)
	}
	sid := res.StructuredContent["session_id"].(string)
	runtimeDone := make(chan struct{}, 1)
	release := make(chan struct{})
	stub.setHandler(func(op string, args map[string]any) (ego.OpResult, *ego.OpError, bool) {
		if op != "download" {
			return ego.OpResult{}, nil, false
		}
		saveTo, _ := args["save_to"].(string)
		_ = writeTestFile(saveTo, "download-payload")
		runtimeDone <- struct{}{}
		<-release
		return ego.OpResult{Data: json.RawMessage(`{"suggested_name":"late.txt"}`)}, nil, true
	})
	t.Cleanup(func() { closeOnce(release) })
	return a, stub, keyID, sid, runtimeDone, release
}

var closeOnceMu sync.Mutex

func closeOnce(ch chan struct{}) {
	closeOnceMu.Lock()
	defer closeOnceMu.Unlock()
	select {
	case <-ch:
	default:
		close(ch)
	}
}

func assertNoDelivered(t *testing.T, a *App, sid string) {
	t.Helper()
	entries, err := readDirIfExists(a.DataDir() + "/downloads/" + sid)
	if err == nil && len(entries) != 0 {
		t.Errorf("download was delivered: %v", entries)
	}
}

func TestDownloadDeliveryRecheck(t *testing.T) {
	dbg := func(ch chan struct{}) {
		select {
		case <-ch:
		default:
		}
	}
	_ = dbg

	t.Run("permission_removed_mid_transfer", func(t *testing.T) {
		a, _, keyID, sid, runtimeDone, release := setupDownloadRecheck(t)
		resultCh := make(chan tools.Result, 1)
		go func() {
			resultCh <- toolCall(a, nil, keyID, "dl-key", "file_download", map[string]any{
				"browser_session_id": sid, "url": "https://example.com/f",
			})
		}()
		select {
		case <-runtimeDone:
		case <-time.After(2 * time.Second):
			t.Fatal("download runtime did not start")
		}
		// Disable file_download while the runtime call is in flight.
		if _, ierr := callIPC(t, a, "keys.update", map[string]any{"id": keyID, "advanced": map[string]any{}}); ierr != nil {
			t.Fatalf("keys.update: %v", ierr)
		}
		closeOnce(release)
		select {
		case r := <-resultCh:
			if !r.IsError || r.ErrorCode != "advanced_disabled" {
				t.Errorf("recheck result = %+v, want advanced_disabled", r.StructuredContent)
			}
			if r.StructuredContent["delivered"] != false || r.StructuredContent["underlying_transfer"] != "completed" {
				t.Errorf("recheck audit fields = %+v", r.StructuredContent)
			}
		case <-time.After(2 * time.Second):
			t.Fatal("download did not return")
		}
		assertNoDelivered(t, a, sid)
	})
	t.Run("key_revoked_mid_transfer", func(t *testing.T) {
		a, _, keyID, sid, runtimeDone, release := setupDownloadRecheck(t)
		resultCh := make(chan tools.Result, 1)
		go func() {
			resultCh <- toolCall(a, nil, keyID, "dl-key", "file_download", map[string]any{
				"browser_session_id": sid, "url": "https://example.com/f",
			})
		}()
		select {
		case <-runtimeDone:
		case <-time.After(2 * time.Second):
			t.Fatal("download runtime did not start")
		}
		if _, ierr := callIPC(t, a, "keys.revoke", map[string]any{"id": keyID}); ierr != nil {
			t.Fatalf("keys.revoke: %v", ierr)
		}
		closeOnce(release)
		select {
		case r := <-resultCh:
			if !r.IsError || (r.ErrorCode != "key_revoked" && r.ErrorCode != "canceled") {
				t.Errorf("revoked mid-transfer result = %+v, want key_revoked/canceled", r.StructuredContent)
			}
			if r.StructuredContent["delivered"] != false {
				t.Errorf("revoked download delivered: %+v", r.StructuredContent)
			}
		case <-time.After(2 * time.Second):
			t.Fatal("download did not return")
		}
		assertNoDelivered(t, a, sid)
	})
	t.Run("request_canceled_mid_transfer", func(t *testing.T) {
		a, _, keyID, sid, runtimeDone, release := setupDownloadRecheck(t)
		ctx, cancel := context.WithCancel(context.Background())
		resultCh := make(chan tools.Result, 1)
		go func() {
			resultCh <- toolCall(a, ctx, keyID, "dl-key", "file_download", map[string]any{
				"browser_session_id": sid, "url": "https://example.com/f",
			})
		}()
		select {
		case <-runtimeDone:
		case <-time.After(2 * time.Second):
			t.Fatal("download runtime did not start")
		}
		cancel()
		closeOnce(release)
		select {
		case r := <-resultCh:
			if !r.IsError || r.ErrorCode != "canceled" {
				t.Errorf("canceled mid-transfer result = %+v, want canceled", r.StructuredContent)
			}
			if r.StructuredContent["request_canceled"] != true || r.StructuredContent["delivered"] != false {
				t.Errorf("canceled audit fields = %+v", r.StructuredContent)
			}
		case <-time.After(2 * time.Second):
			t.Fatal("download did not return")
		}
		assertNoDelivered(t, a, sid)
	})
}

func TestSettingsAndKeyConfigFailureRollback(t *testing.T) {
	stub := newStubEgo()
	a := openTestApp(t, stub)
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
	eventsLen := func() int {
		evMu.Lock()
		defer evMu.Unlock()
		return len(events)
	}
	cur := a.CurrentSettings()
	curURL := a.URL()
	persistedBefore, _ := a.Store().GetSettings()

	assertUnchanged := func(t *testing.T) {
		t.Helper()
		if !reflect.DeepEqual(a.CurrentSettings(), cur) {
			t.Errorf("settings mutated: %+v want %+v", a.CurrentSettings(), cur)
		}
		if a.URL() != curURL {
			t.Errorf("url mutated: %q want %q", a.URL(), curURL)
		}
		persistedAfter, _ := a.Store().GetSettings()
		if !reflect.DeepEqual(persistedAfter, persistedBefore) {
			t.Errorf("persisted settings mutated")
		}
		if a.Screenshots().Mode() != cur.ScreenshotStorage {
			t.Errorf("screenshot mode mutated: %q", a.Screenshots().Mode())
		}
	}

	// Busy port combined with other field changes must roll back everything.
	occAddr, busyPort := freeAddr(t)
	occ, err := listenTCP(occAddr)
	if err != nil {
		t.Fatal(err)
	}
	evBefore := eventsLen()
	_, ierr := callIPC(t, a, "settings.update", map[string]any{
		"listen_port": busyPort, "allowed_origins": []string{"https://x.test"},
		"retention_days": 90, "upload_roots": []string{filepath.Join(t.TempDir(), "other")}, "screenshot_storage": "none",
		"max_upload_bytes": 123,
	})
	if ierr == nil || ierr.Code != "listen_failed" {
		t.Errorf("busy port err = %v", ierr)
	}
	assertUnchanged(t)
	if eventsLen() != evBefore {
		t.Errorf("failed update emitted events")
	}
	_ = occ.Close()
	// Old listener still serves.
	if code := httpGetStatus(curURL); code != 401 {
		t.Errorf("old listener status after failed update = %d, want 401", code)
	}

	// Invalid configuration values fail validation without partial mutation.
	for _, patch := range []map[string]any{
		{"listen_host": "0.0.0.0", "network_mode": "loopback", "retention_days": 77},
		{"upload_roots": []string{"relative/path"}, "screenshot_storage": "none"},
		{"screenshot_storage": "bogus", "max_upload_bytes": 99},
		{"retention_days": 999},
		{"listen_port": 99999},
		{"network_mode": "reverse_proxy", "listen_host": "192.168.1.5"},
	} {
		evBefore = eventsLen()
		if _, ierr := callIPC(t, a, "settings.update", patch); ierr == nil {
			t.Errorf("invalid settings patch accepted: %v", patch)
		}
		assertUnchanged(t)
		if eventsLen() != evBefore {
			t.Errorf("invalid settings update emitted events: %v", patch)
		}
	}

	// Key configuration failures roll back cleanly (no DB change/audit event).
	keyID, _, _ := createKeyViaIPC(t, a, "stable-key", nil)
	kBefore, _ := a.Store().GetKey(keyID)
	auditBefore, _ := a.Recorder().Query(store.AuditFilter{Tool: "key.permissions_changed", Limit: 100})
	keyCountBefore := len(mustKeys(t, a))
	for _, tc := range []struct {
		name   string
		method string
		params map[string]any
		code   string
	}{
		{"invalid_scope", "keys.update", map[string]any{"id": keyID, "scopes": []string{"bogus"}}, "invalid_scope"},
		{"invalid_domain", "keys.update", map[string]any{"id": keyID, "allowed_domains": []string{"http://bad"}}, "invalid_domain"},
		{"empty_profile", "keys.update", map[string]any{"id": keyID, "profile": " "}, "invalid_profile"},
		{"missing_profile", "keys.update", map[string]any{"id": keyID, "profile": "Missing"}, "profile_not_found"},
		{"advanced_no_ack", "keys.update", map[string]any{"id": keyID, "advanced": map[string]any{"cdp": true}}, "advanced_ack_required"},
		{"create_bad_scope", "keys.create", map[string]any{"name": "bad", "scopes": []string{"bogus"}}, "invalid_scope"},
		{"create_missing_profile", "keys.create", map[string]any{"name": "bad", "profile": "Missing"}, "profile_not_found"},
		{"create_advanced_no_ack", "keys.create", map[string]any{"name": "bad", "advanced": map[string]any{"cdp": true}}, "advanced_ack_required"},
	} {
		t.Run(tc.name, func(t *testing.T) {
			if _, ierr := callIPC(t, a, tc.method, tc.params); ierr == nil || ierr.Code != tc.code {
				t.Errorf("%s: err = %v, want %s", tc.name, ierr, tc.code)
			}
			kAfter, _ := a.Store().GetKey(keyID)
			if !reflect.DeepEqual(kAfter, kBefore) {
				t.Errorf("key mutated by failed %s", tc.name)
			}
			auditAfter, _ := a.Recorder().Query(store.AuditFilter{Tool: "key.permissions_changed", Limit: 100})
			if len(auditAfter.Items) != len(auditBefore.Items) {
				t.Errorf("failed %s wrote permissions_changed audit", tc.name)
			}
		})
	}
	if got := len(mustKeys(t, a)); got != keyCountBefore {
		t.Errorf("failed key creates left rows: %d -> %d", keyCountBefore, got)
	}
}

func TestIPCProfilesLiveIDsAndLegacyMigration(t *testing.T) {
	stub := newStubEgo()
	stub.setProfilesData(`{"profiles":[{"id":"Default","name":"Desk User","isDefault":true},{"id":"Work","name":"Work","isDefault":false}]}`)
	a := openTestApp(t, stub)

	prof, ierr := callIPC(t, a, "profiles.list", nil)
	if ierr != nil {
		t.Fatalf("profiles.list: %v", ierr)
	}
	list, _ := prof["profiles"].([]any)
	if len(list) != 2 {
		t.Fatalf("profiles.list = %+v", prof)
	}
	first, _ := list[0].(map[string]any)
	second, _ := list[1].(map[string]any)
	if first["id"] != "Default" || first["name"] != "Desk User" || first["is_default"] != true {
		t.Errorf("profile[0] = %+v, want id=Default name=Desk User is_default=true", first)
	}
	if second["id"] != "Work" || second["name"] != "Work" || second["is_default"] != false {
		t.Errorf("profile[1] = %+v", second)
	}

	// Default binding "Default" is the runtime ID and works.
	keyID, _, _ := createKeyViaIPC(t, a, "default-key", nil)
	k, _ := a.Store().GetKey(keyID)
	if k.Profile != "Default" {
		t.Errorf("default key profile = %q", k.Profile)
	}

	// New key given the unique display name resolves to the runtime ID.
	res, ierr := callIPC(t, a, "keys.create", map[string]any{"name": "display-key", "profile": "Desk User"})
	if ierr != nil {
		t.Fatalf("keys.create display name: %v", ierr)
	}
	dkMap, _ := res["key"].(map[string]any)
	dkID, _ := dkMap["id"].(string)
	dk, _ := a.Store().GetKey(dkID)
	if dk.Profile != "Default" {
		t.Errorf("display-name key stored profile = %q, want resolved ID Default", dk.Profile)
	}

	// Ambiguous display names are rejected and never migrated.
	stub.setProfilesData(`{"profiles":[{"id":"P1","name":"Same","isDefault":true},{"id":"P2","name":"Same","isDefault":false}]}`)
	keysBefore := len(mustKeys(t, a))
	if _, ierr := callIPC(t, a, "keys.create", map[string]any{"name": "amb-key", "profile": "Same"}); ierr == nil || ierr.Code != "profile_ambiguous" {
		t.Errorf("ambiguous keys.create err = %v, want profile_ambiguous", ierr)
	}
	if got := len(mustKeys(t, a)); got != keysBefore {
		t.Errorf("ambiguous create left rows: %d -> %d", keysBefore, got)
	}

	// Old stored display-name binding migrates only when unique on session creation.
	stub.setProfilesData(`{"profiles":[{"id":"Default","name":"Desk User","isDefault":true},{"id":"Work","name":"Work","isDefault":false}]}`)
	if _, ierr := callIPC(t, a, "keys.update", map[string]any{"id": keyID, "profile": "Desk User"}); ierr != nil {
		t.Fatalf("keys.update display name: %v", ierr)
	}
	k, _ = a.Store().GetKey(keyID)
	if k.Profile != "Default" {
		t.Errorf("keys.update display name stored = %q, want Default", k.Profile)
	}
	// Force a legacy stored binding, then verify session_create migrates it.
	k.Profile = "Desk User"
	if err := a.Store().UpdateKey(k); err != nil {
		t.Fatal(err)
	}
	sres := toolCall(a, nil, keyID, "default-key", "session_create", map[string]any{})
	if sres.IsError {
		t.Fatalf("session_create legacy binding: %+v", sres.StructuredContent)
	}
	k, _ = a.Store().GetKey(keyID)
	if k.Profile != "Default" {
		t.Errorf("legacy key profile after session_create = %q, want Default", k.Profile)
	}
	mig, _ := a.Recorder().Query(store.AuditFilter{Tool: "key.profile_migrated", Limit: 10})
	if len(mig.Items) != 1 || mig.Items[0].KeyID != keyID || !strings.Contains(mig.Items[0].ParamsRedacted, "Desk User") {
		t.Errorf("migration audit = %+v", mig.Items)
	}

	// Ambiguous old binding is rejected on session_create without migration.
	stub.setProfilesData(`{"profiles":[{"id":"P1","name":"Same","isDefault":true},{"id":"P2","name":"Same","isDefault":false}]}`)
	k.Profile = "Same"
	if err := a.Store().UpdateKey(k); err != nil {
		t.Fatal(err)
	}
	sres2 := toolCall(a, nil, keyID, "default-key", "session_create", map[string]any{})
	if !sres2.IsError || sres2.ErrorCode != "profile_ambiguous" {
		t.Errorf("ambiguous session_create = %+v, want profile_ambiguous", sres2.StructuredContent)
	}
	k, _ = a.Store().GetKey(keyID)
	if k.Profile != "Same" {
		t.Errorf("ambiguous binding was mutated to %q", k.Profile)
	}
}
