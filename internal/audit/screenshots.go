package audit

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"errors"
	"os"
	"path/filepath"
	"sync"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

const (
	MaxScreenshotBytes = 10 << 20 // 10 MiB per screenshot
	MaxScreenshotCache = 32 << 20 // 32 MiB in-memory session cache
)

var (
	ErrScreenshotTooLarge = errors.New("audit: screenshot too large")
	ErrScreenshotDisabled = errors.New("audit: screenshot storage disabled")
	ErrScreenshotNotFound = errors.New("audit: screenshot not found")
)

type cachedScreenshot struct {
	ID        string
	RequestID string
	SessionID string
	Mime      string
	Data      []byte
	CreatedAt time.Time
}

// ScreenshotStore implements the three screenshot modes:
//   - session_cache (default): memory only, never touches disk/DB; cleared per
//     session on close and on restart; cap 32 MiB.
//   - persistent: files under <dataDir>/screenshots with DB metadata; removed
//     by retention purge.
//   - none: saving is rejected.
type ScreenshotStore struct {
	mu       sync.Mutex
	modeMu   sync.RWMutex
	mode     string
	st       *store.Store
	dir      string
	now      func() time.Time
	cache    map[string]cachedScreenshot
	order    []string
	total    int64
	maxCache int64
}

// NewScreenshotStore builds a screenshot store. dataDir may be "" in tests
// using session_cache/none only.
func NewScreenshotStore(mode string, st *store.Store, dataDir string, now func() time.Time) *ScreenshotStore {
	if now == nil {
		now = time.Now
	}
	dir := ""
	if dataDir != "" {
		dir = filepath.Join(dataDir, "screenshots")
	}
	return &ScreenshotStore{
		mode:     mode,
		st:       st,
		dir:      dir,
		now:      now,
		cache:    map[string]cachedScreenshot{},
		maxCache: MaxScreenshotCache,
	}
}

// Mode returns session_cache/persistent/none.
func (s *ScreenshotStore) Mode() string {
	s.modeMu.RLock()
	defer s.modeMu.RUnlock()
	return s.mode
}

// SetMode switches the storage policy for subsequent calls (settings update).
// Switching away from session_cache clears the in-memory cache.
func (s *ScreenshotStore) SetMode(mode string) {
	switch mode {
	case "session_cache", "persistent", "none":
	default:
		return
	}
	s.modeMu.Lock()
	old := s.mode
	s.mode = mode
	s.modeMu.Unlock()
	if old != mode && mode != "session_cache" {
		s.ClearCache()
	}
}

func newScreenshotID() string {
	b := make([]byte, 8)
	_, _ = rand.Read(b)
	return "shot_" + hex.EncodeToString(b)
}

// Save stores a screenshot and returns its id. Per-screenshot size is limited
// to 10 MiB.
func (s *ScreenshotStore) Save(requestID, sessionID, mime string, data []byte) (string, error) {
	mode := s.Mode()
	if mode == "none" {
		return "", ErrScreenshotDisabled
	}
	if len(data) > MaxScreenshotBytes {
		return "", ErrScreenshotTooLarge
	}
	id := newScreenshotID()
	now := s.now()
	switch mode {
	case "session_cache":
		if len(data) > int(s.maxCache) {
			return "", ErrScreenshotTooLarge
		}
		s.mu.Lock()
		defer s.mu.Unlock()
		for s.total+int64(len(data)) > s.maxCache && len(s.order) > 0 {
			oldest := s.order[0]
			s.order = s.order[1:]
			if old, ok := s.cache[oldest]; ok {
				s.total -= int64(len(old.Data))
				delete(s.cache, oldest)
			}
		}
		s.cache[id] = cachedScreenshot{ID: id, RequestID: requestID, SessionID: sessionID, Mime: mime, Data: append([]byte(nil), data...), CreatedAt: now}
		s.order = append(s.order, id)
		s.total += int64(len(data))
		return id, nil
	case "persistent":
		if s.st == nil || s.dir == "" {
			return "", ErrScreenshotDisabled
		}
		if err := os.MkdirAll(s.dir, 0o700); err != nil {
			return "", err
		}
		path := filepath.Join(s.dir, id+".png")
		if err := os.WriteFile(path, data, 0o600); err != nil {
			return "", err
		}
		rec := store.Screenshot{ID: id, RequestID: requestID, SessionID: sessionID, Mime: mime, SizeBytes: int64(len(data)), FilePath: path, Persistent: true, CreatedAt: now}
		if err := s.st.SaveScreenshot(rec); err != nil {
			_ = os.Remove(path)
			return "", err
		}
		return id, nil
	default:
		return "", ErrScreenshotDisabled
	}
}

// Get fetches a screenshot by id.
func (s *ScreenshotStore) Get(id string) ([]byte, string, error) {
	mode := s.Mode()
	if mode == "none" {
		return nil, "", ErrScreenshotNotFound
	}
	if mode == "session_cache" {
		s.mu.Lock()
		defer s.mu.Unlock()
		if x, ok := s.cache[id]; ok {
			return append([]byte(nil), x.Data...), x.Mime, nil
		}
		return nil, "", ErrScreenshotNotFound
	}
	if s.st == nil {
		return nil, "", ErrScreenshotNotFound
	}
	rec, err := s.st.GetScreenshot(id)
	if err != nil {
		return nil, "", ErrScreenshotNotFound
	}
	data, err := os.ReadFile(rec.FilePath)
	if err != nil {
		return nil, "", ErrScreenshotNotFound
	}
	return data, rec.Mime, nil
}

// RemoveSession clears cached screenshots for a closed session. Persistent
// screenshots stay until retention; none is a no-op.
func (s *ScreenshotStore) RemoveSession(sessionID string) {
	if s.Mode() != "session_cache" {
		return
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	kept := s.order[:0]
	for _, id := range s.order {
		if x, ok := s.cache[id]; ok && x.SessionID == sessionID {
			s.total -= int64(len(x.Data))
			delete(s.cache, id)
			continue
		}
		kept = append(kept, id)
	}
	s.order = kept
}

// ClearCache removes all in-memory screenshots (restart / retention).
func (s *ScreenshotStore) ClearCache() {
	s.mu.Lock()
	defer s.mu.Unlock()
	s.cache = map[string]cachedScreenshot{}
	s.order = nil
	s.total = 0
}

// CacheBytes returns the current in-memory cache size.
func (s *ScreenshotStore) CacheBytes() int64 {
	s.mu.Lock()
	defer s.mu.Unlock()
	return s.total
}

// PurgeOlderThan removes cache entries and persistent screenshots older than
// cutoff. Returns the number of screenshots removed.
func (s *ScreenshotStore) PurgeOlderThan(cutoff time.Time) (int, error) {
	removed := 0
	mode := s.Mode()
	if mode == "session_cache" {
		s.mu.Lock()
		defer s.mu.Unlock()
		kept := s.order[:0]
		for _, id := range s.order {
			x, ok := s.cache[id]
			if ok && x.CreatedAt.Before(cutoff) {
				s.total -= int64(len(x.Data))
				delete(s.cache, id)
				removed++
				continue
			}
			kept = append(kept, id)
		}
		s.order = kept
		return removed, nil
	}
	if mode == "persistent" && s.st != nil {
		old, err := s.st.ListScreenshotsBefore(cutoff)
		if err != nil {
			return 0, err
		}
		for _, rec := range old {
			if rec.FilePath != "" {
				_ = os.Remove(rec.FilePath)
			}
			if err := s.st.DeleteScreenshot(rec.ID); err != nil {
				return removed, err
			}
			removed++
		}
	}
	return removed, nil
}

// NewScreenshotForTest is a small helper for tests.
func NewScreenshotForTest(mode string, st *store.Store, dir string, now func() time.Time) *ScreenshotStore {
	return NewScreenshotStore(mode, st, dir, now)
}

var _ = context.Background
