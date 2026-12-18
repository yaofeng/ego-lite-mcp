package store

import (
	"database/sql"
	"errors"
	"time"
)

// Session is a browser task-space session owned by one key.
type Session struct {
	ID                string
	KeyID             string
	SpaceID           string
	SpaceName         string
	Profile           string
	State             string
	Ownership         string
	FreshReadRequired bool
	SnapshotID        string
	CurrentURL        string
	Title             string
	SelectedTab       string
	CreatedAt         time.Time
	UpdatedAt         time.Time
	ClosedAt          *time.Time
}

const sessionColumns = `id, key_id, space_id, space_name, profile, state, ownership, fresh_read_required, snapshot_id, current_url, title, selected_tab, created_at, updated_at, closed_at`

// CreateSession inserts a session.
func (s *Store) CreateSession(x Session) error {
	_, err := s.db.Exec(`INSERT INTO sessions(`+sessionColumns+`) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		x.ID, x.KeyID, x.SpaceID, x.SpaceName, x.Profile, x.State, x.Ownership, boolInt(x.FreshReadRequired),
		x.SnapshotID, x.CurrentURL, x.Title, x.SelectedTab, nowMs(x.CreatedAt), nowMs(x.UpdatedAt), nullableMs(x.ClosedAt))
	return err
}

// UpdateSession updates all mutable fields of a session.
func (s *Store) UpdateSession(x Session) error {
	res, err := s.db.Exec(`UPDATE sessions SET space_id = ?, space_name = ?, profile = ?, state = ?, ownership = ?, fresh_read_required = ?, snapshot_id = ?, current_url = ?, title = ?, selected_tab = ?, updated_at = ?, closed_at = ? WHERE id = ?`,
		x.SpaceID, x.SpaceName, x.Profile, x.State, x.Ownership, boolInt(x.FreshReadRequired), x.SnapshotID,
		x.CurrentURL, x.Title, x.SelectedTab, nowMs(x.UpdatedAt), nullableMs(x.ClosedAt), x.ID)
	if err != nil {
		return err
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return ErrNotFound
	}
	return nil
}

func scanSession(row interface{ Scan(...any) error }) (Session, error) {
	var x Session
	var fresh int
	var created, updated int64
	var closed sql.NullInt64
	err := row.Scan(&x.ID, &x.KeyID, &x.SpaceID, &x.SpaceName, &x.Profile, &x.State, &x.Ownership,
		&fresh, &x.SnapshotID, &x.CurrentURL, &x.Title, &x.SelectedTab, &created, &updated, &closed)
	if errors.Is(err, sql.ErrNoRows) {
		return Session{}, ErrNotFound
	}
	if err != nil {
		return Session{}, err
	}
	x.FreshReadRequired = fresh != 0
	x.CreatedAt = fromMs(created)
	x.UpdatedAt = fromMs(updated)
	if closed.Valid {
		t := fromMs(closed.Int64)
		x.ClosedAt = &t
	}
	return x, nil
}

// GetSession fetches a session by id.
func (s *Store) GetSession(id string) (Session, error) {
	row := s.db.QueryRow(`SELECT `+sessionColumns+` FROM sessions WHERE id = ?`, id)
	return scanSession(row)
}

// ListSessions returns all sessions ordered by creation time.
func (s *Store) ListSessions() ([]Session, error) {
	rows, err := s.db.Query(`SELECT ` + sessionColumns + ` FROM sessions ORDER BY created_at ASC, id ASC`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Session
	for rows.Next() {
		x, err := scanSession(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, x)
	}
	return out, rows.Err()
}

// ListSessionsByKey returns sessions owned by keyID.
func (s *Store) ListSessionsByKey(keyID string) ([]Session, error) {
	rows, err := s.db.Query(`SELECT `+sessionColumns+` FROM sessions WHERE key_id = ? ORDER BY created_at ASC, id ASC`, keyID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Session
	for rows.Next() {
		x, err := scanSession(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, x)
	}
	return out, rows.Err()
}

func nullableMs(t *time.Time) any {
	if t == nil {
		return nil
	}
	return nowMs(*t)
}
