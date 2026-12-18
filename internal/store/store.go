// Package store is the SQLite persistence layer (state.db): settings, API
// keys, browser sessions, approvals, audit requests/steps and screenshot
// metadata. All writes are serialised through a single connection.
package store

import (
	"database/sql"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"time"

	_ "modernc.org/sqlite"
)

var (
	ErrNotFound              = errors.New("store: not found")
	ErrAlreadyFinalized      = errors.New("store: audit request already finalized")
	ErrPendingApprovalExists = errors.New("store: session already has a pending approval")
)

// Store wraps state.db.
type Store struct {
	db   *sql.DB
	path string
}

type migration struct {
	version int
	sql     string
}

var migrations = []migration{
	{1, schemaV1},
	{2, `ALTER TABLE sessions ADD COLUMN selected_tab TEXT NOT NULL DEFAULT '';`},
}

const schemaV1 = `
CREATE TABLE IF NOT EXISTS settings (
  key TEXT PRIMARY KEY,
  value TEXT NOT NULL
);
CREATE TABLE IF NOT EXISTS keys (
  id TEXT PRIMARY KEY,
  name TEXT NOT NULL,
  secret_hash BLOB NOT NULL,
  profile TEXT NOT NULL,
  scopes_json TEXT NOT NULL,
  advanced_json TEXT NOT NULL,
  allowed_domains_json TEXT NOT NULL,
  disabled INTEGER NOT NULL DEFAULT 0,
  revoked INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS sessions (
  id TEXT PRIMARY KEY,
  key_id TEXT NOT NULL,
  space_id TEXT NOT NULL DEFAULT '',
  space_name TEXT NOT NULL DEFAULT '',
  profile TEXT NOT NULL DEFAULT '',
  state TEXT NOT NULL,
  ownership TEXT NOT NULL DEFAULT '',
  fresh_read_required INTEGER NOT NULL DEFAULT 0,
  snapshot_id TEXT NOT NULL DEFAULT '',
  current_url TEXT NOT NULL DEFAULT '',
  title TEXT NOT NULL DEFAULT '',
  created_at INTEGER NOT NULL,
  updated_at INTEGER NOT NULL,
  closed_at INTEGER
);
CREATE INDEX IF NOT EXISTS idx_sessions_key ON sessions(key_id);
CREATE TABLE IF NOT EXISTS audit_requests (
  id TEXT PRIMARY KEY,
  ts INTEGER NOT NULL,
  mcp_request_id TEXT NOT NULL DEFAULT '',
  mcp_method TEXT NOT NULL DEFAULT '',
  tool TEXT NOT NULL DEFAULT '',
  key_id TEXT NOT NULL DEFAULT '',
  key_name TEXT NOT NULL DEFAULT '',
  browser_session_id TEXT NOT NULL DEFAULT '',
  space_id TEXT NOT NULL DEFAULT '',
  profile TEXT NOT NULL DEFAULT '',
  protocol_version TEXT NOT NULL DEFAULT '',
  transport_mode TEXT NOT NULL DEFAULT '',
  remote_addr TEXT NOT NULL DEFAULT '',
  decision TEXT NOT NULL DEFAULT 'na',
  result_status TEXT NOT NULL,
  error_code TEXT NOT NULL DEFAULT '',
  duration_ms INTEGER NOT NULL DEFAULT 0,
  params_redacted TEXT NOT NULL DEFAULT '',
  result_summary TEXT NOT NULL DEFAULT '',
  screenshot_id TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_audit_requests_ts ON audit_requests(ts DESC, id DESC);
CREATE INDEX IF NOT EXISTS idx_audit_requests_status ON audit_requests(result_status);
CREATE INDEX IF NOT EXISTS idx_audit_requests_key ON audit_requests(key_id);
CREATE TABLE IF NOT EXISTS audit_steps (
  id INTEGER PRIMARY KEY AUTOINCREMENT,
  request_id TEXT NOT NULL REFERENCES audit_requests(id) ON DELETE CASCADE,
  step_index INTEGER NOT NULL,
  ts INTEGER NOT NULL,
  tool TEXT NOT NULL,
  decision TEXT NOT NULL,
  result_status TEXT NOT NULL,
  error_code TEXT NOT NULL DEFAULT '',
  duration_ms INTEGER NOT NULL DEFAULT 0,
  params_redacted TEXT NOT NULL DEFAULT '',
  result_summary TEXT NOT NULL DEFAULT ''
);
CREATE INDEX IF NOT EXISTS idx_audit_steps_request ON audit_steps(request_id, step_index);
CREATE TABLE IF NOT EXISTS approvals (
  id TEXT PRIMARY KEY,
  session_id TEXT NOT NULL REFERENCES sessions(id),
  key_id TEXT NOT NULL,
  reason TEXT NOT NULL DEFAULT '',
  status TEXT NOT NULL,
  created_at INTEGER NOT NULL,
  expires_at INTEGER NOT NULL,
  decided_at INTEGER
);
CREATE UNIQUE INDEX IF NOT EXISTS idx_approvals_one_pending
  ON approvals(session_id) WHERE status = 'awaiting_user_approval';
CREATE INDEX IF NOT EXISTS idx_approvals_session ON approvals(session_id);
CREATE TABLE IF NOT EXISTS screenshots (
  id TEXT PRIMARY KEY,
  request_id TEXT NOT NULL DEFAULT '',
  session_id TEXT NOT NULL,
  mime TEXT NOT NULL,
  size_bytes INTEGER NOT NULL,
  data BLOB,
  file_path TEXT NOT NULL DEFAULT '',
  persistent INTEGER NOT NULL DEFAULT 0,
  created_at INTEGER NOT NULL
);
CREATE INDEX IF NOT EXISTS idx_screenshots_session ON screenshots(session_id);
CREATE INDEX IF NOT EXISTS idx_screenshots_created ON screenshots(created_at);
`

// Open opens (and migrates) the SQLite database at path. It enforces 0700
// directory / 0600 file permissions and marks leftover in-flight rows as
// interrupted (restart recovery).
func Open(path string) (*Store, error) {
	if path != ":memory:" && path != "" {
		dir := filepath.Dir(path)
		if err := os.MkdirAll(dir, 0o700); err != nil {
			return nil, fmt.Errorf("store: mkdir: %w", err)
		}
		if err := os.Chmod(dir, 0o700); err != nil {
			return nil, fmt.Errorf("store: chmod dir: %w", err)
		}
	}
	db, err := sql.Open("sqlite", path)
	if err != nil {
		return nil, fmt.Errorf("store: open: %w", err)
	}
	db.SetMaxOpenConns(1)
	for _, pragma := range []string{
		"PRAGMA busy_timeout = 5000",
		"PRAGMA foreign_keys = ON",
		"PRAGMA journal_mode = WAL",
	} {
		if _, err := db.Exec(pragma); err != nil {
			// journal_mode WAL is unavailable for :memory:; ignore only that.
			if pragma == "PRAGMA journal_mode = WAL" && path == ":memory:" {
				continue
			}
			db.Close()
			return nil, fmt.Errorf("store: %s: %w", pragma, err)
		}
	}
	if path != ":memory:" && path != "" {
		if err := os.Chmod(path, 0o600); err != nil {
			db.Close()
			return nil, fmt.Errorf("store: chmod: %w", err)
		}
	}
	s := &Store{db: db, path: path}
	if err := s.migrate(); err != nil {
		db.Close()
		return nil, err
	}
	if err := s.MarkInterrupted(time.Now()); err != nil {
		db.Close()
		return nil, err
	}
	return s, nil
}

// Close closes the database.
func (s *Store) Close() error {
	if s == nil || s.db == nil {
		return nil
	}
	return s.db.Close()
}

// DB exposes the underlying handle for diagnostics/tests.
func (s *Store) DB() *sql.DB { return s.db }

// Path returns the database path.
func (s *Store) Path() string { return s.path }

func (s *Store) migrate() error {
	if _, err := s.db.Exec(`CREATE TABLE IF NOT EXISTS schema_migrations (
		version INTEGER PRIMARY KEY,
		applied_at INTEGER NOT NULL
	)`); err != nil {
		return fmt.Errorf("store: create schema_migrations: %w", err)
	}
	for _, m := range migrations {
		var exists int
		err := s.db.QueryRow(`SELECT COUNT(*) FROM schema_migrations WHERE version = ?`, m.version).Scan(&exists)
		if err != nil {
			return fmt.Errorf("store: check migration %d: %w", m.version, err)
		}
		if exists > 0 {
			continue
		}
		tx, err := s.db.Begin()
		if err != nil {
			return err
		}
		if _, err := tx.Exec(m.sql); err != nil {
			tx.Rollback()
			return fmt.Errorf("store: apply migration %d: %w", m.version, err)
		}
		if _, err := tx.Exec(`INSERT INTO schema_migrations(version, applied_at) VALUES (?, ?)`, m.version, nowMs(time.Now())); err != nil {
			tx.Rollback()
			return fmt.Errorf("store: record migration %d: %w", m.version, err)
		}
		if err := tx.Commit(); err != nil {
			return err
		}
	}
	return nil
}

// MarkInterrupted converts leftover in-flight rows after a restart:
// audit_requests in_progress -> interrupted_unknown; non-closed sessions ->
// interrupted; pending approvals -> expired (never auto-resumed).
func (s *Store) MarkInterrupted(now time.Time) error {
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	ms := nowMs(now)
	if _, err := tx.Exec(`UPDATE audit_requests SET result_status = 'interrupted_unknown' WHERE result_status = 'in_progress'`); err != nil {
		return fmt.Errorf("store: mark interrupted requests: %w", err)
	}
	if _, err := tx.Exec(`UPDATE sessions SET state = 'interrupted', updated_at = ? WHERE state IN ('creating','active','waiting_user')`, ms); err != nil {
		return fmt.Errorf("store: mark interrupted sessions: %w", err)
	}
	if _, err := tx.Exec(`UPDATE approvals SET status = 'expired', decided_at = ? WHERE status = 'awaiting_user_approval'`, ms); err != nil {
		return fmt.Errorf("store: expire pending approvals: %w", err)
	}
	return tx.Commit()
}

// GetSettings returns all persisted key/value settings.
func (s *Store) GetSettings() (map[string]string, error) {
	rows, err := s.db.Query(`SELECT key, value FROM settings`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	out := map[string]string{}
	for rows.Next() {
		var k, v string
		if err := rows.Scan(&k, &v); err != nil {
			return nil, err
		}
		out[k] = v
	}
	return out, rows.Err()
}

// SetSettings upserts the given key/value pairs atomically.
func (s *Store) SetSettings(values map[string]string) error {
	tx, err := s.db.Begin()
	if err != nil {
		return err
	}
	defer tx.Rollback()
	for k, v := range values {
		if _, err := tx.Exec(`INSERT INTO settings(key, value) VALUES(?, ?)
			ON CONFLICT(key) DO UPDATE SET value = excluded.value`, k, v); err != nil {
			return err
		}
	}
	return tx.Commit()
}

func nowMs(t time.Time) int64 { return t.UnixMilli() }

func fromMs(ms int64) time.Time { return time.UnixMilli(ms) }

func boolInt(b bool) int {
	if b {
		return 1
	}
	return 0
}
