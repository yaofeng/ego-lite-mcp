package store

import (
	"database/sql"
	"errors"
	"time"
)

// Screenshot is a stored screenshot record. For session_cache mode only
// metadata lives in memory (audit package); persistent mode stores the PNG
// file on disk and metadata here.
type Screenshot struct {
	ID         string
	RequestID  string
	SessionID  string
	Mime       string
	SizeBytes  int64
	Data       []byte
	FilePath   string
	Persistent bool
	CreatedAt  time.Time
}

// SaveScreenshot inserts a screenshot metadata row.
func (s *Store) SaveScreenshot(x Screenshot) error {
	_, err := s.db.Exec(`INSERT INTO screenshots(id, request_id, session_id, mime, size_bytes, data, file_path, persistent, created_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		x.ID, x.RequestID, x.SessionID, x.Mime, x.SizeBytes, x.Data, x.FilePath, boolInt(x.Persistent), nowMs(x.CreatedAt))
	return err
}

// GetScreenshot fetches a screenshot by id.
func (s *Store) GetScreenshot(id string) (Screenshot, error) {
	var x Screenshot
	var persistent int
	var created int64
	err := s.db.QueryRow(`SELECT id, request_id, session_id, mime, size_bytes, data, file_path, persistent, created_at FROM screenshots WHERE id = ?`, id).
		Scan(&x.ID, &x.RequestID, &x.SessionID, &x.Mime, &x.SizeBytes, &x.Data, &x.FilePath, &persistent, &created)
	if errors.Is(err, sql.ErrNoRows) {
		return Screenshot{}, ErrNotFound
	}
	if err != nil {
		return Screenshot{}, err
	}
	x.Persistent = persistent != 0
	x.CreatedAt = fromMs(created)
	return x, nil
}

// ListScreenshotsBefore returns screenshots created strictly before cutoff.
func (s *Store) ListScreenshotsBefore(cutoff time.Time) ([]Screenshot, error) {
	rows, err := s.db.Query(`SELECT id, request_id, session_id, mime, size_bytes, file_path, persistent, created_at FROM screenshots WHERE created_at < ?`, nowMs(cutoff))
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Screenshot
	for rows.Next() {
		var x Screenshot
		var persistent int
		var created int64
		if err := rows.Scan(&x.ID, &x.RequestID, &x.SessionID, &x.Mime, &x.SizeBytes, &x.FilePath, &persistent, &created); err != nil {
			return nil, err
		}
		x.Persistent = persistent != 0
		x.CreatedAt = fromMs(created)
		out = append(out, x)
	}
	return out, rows.Err()
}

// DeleteScreenshot removes a screenshot metadata row.
func (s *Store) DeleteScreenshot(id string) error {
	_, err := s.db.Exec(`DELETE FROM screenshots WHERE id = ?`, id)
	return err
}

// ListScreenshotsBySession lists metadata for a session (persistent mode).
func (s *Store) ListScreenshotsBySession(sessionID string) ([]Screenshot, error) {
	rows, err := s.db.Query(`SELECT id, request_id, session_id, mime, size_bytes, file_path, persistent, created_at FROM screenshots WHERE session_id = ? ORDER BY created_at DESC`, sessionID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Screenshot
	for rows.Next() {
		var x Screenshot
		var persistent int
		var created int64
		if err := rows.Scan(&x.ID, &x.RequestID, &x.SessionID, &x.Mime, &x.SizeBytes, &x.FilePath, &persistent, &created); err != nil {
			return nil, err
		}
		x.Persistent = persistent != 0
		x.CreatedAt = fromMs(created)
		out = append(out, x)
	}
	return out, rows.Err()
}
