package store

import (
	"database/sql"
	"errors"
	"time"
)

// Approval is a user-authorised resume request bound to one waiting session.
type Approval struct {
	ID        string
	SessionID string
	KeyID     string
	Reason    string
	Status    string
	CreatedAt time.Time
	ExpiresAt time.Time
	DecidedAt *time.Time
}

// CreateApproval inserts an approval; the partial unique index enforces at
// most one pending approval per session.
func (s *Store) CreateApproval(a Approval) error {
	_, err := s.db.Exec(`INSERT INTO approvals(id, session_id, key_id, reason, status, created_at, expires_at, decided_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?)`,
		a.ID, a.SessionID, a.KeyID, a.Reason, a.Status, nowMs(a.CreatedAt), nowMs(a.ExpiresAt), nullableMs(a.DecidedAt))
	if err != nil {
		if isUniqueViolation(err) {
			return ErrPendingApprovalExists
		}
		return err
	}
	return nil
}

func isUniqueViolation(err error) bool {
	if err == nil {
		return false
	}
	msg := err.Error()
	return contains(msg, "UNIQUE constraint failed") || contains(msg, "constraint failed")
}

func contains(s, sub string) bool {
	for i := 0; i+len(sub) <= len(s); i++ {
		if s[i:i+len(sub)] == sub {
			return true
		}
	}
	return false
}

const approvalColumns = `id, session_id, key_id, reason, status, created_at, expires_at, decided_at`

func scanApproval(row interface{ Scan(...any) error }) (Approval, error) {
	var a Approval
	var created, expires int64
	var decided sql.NullInt64
	err := row.Scan(&a.ID, &a.SessionID, &a.KeyID, &a.Reason, &a.Status, &created, &expires, &decided)
	if errors.Is(err, sql.ErrNoRows) {
		return Approval{}, ErrNotFound
	}
	if err != nil {
		return Approval{}, err
	}
	a.CreatedAt = fromMs(created)
	a.ExpiresAt = fromMs(expires)
	if decided.Valid {
		t := fromMs(decided.Int64)
		a.DecidedAt = &t
	}
	return a, nil
}

// GetApproval fetches an approval by id.
func (s *Store) GetApproval(id string) (Approval, error) {
	return scanApproval(s.db.QueryRow(`SELECT `+approvalColumns+` FROM approvals WHERE id = ?`, id))
}

// UpdateApproval persists mutable approval fields.
func (s *Store) UpdateApproval(a Approval) error {
	res, err := s.db.Exec(`UPDATE approvals SET status = ?, reason = ?, expires_at = ?, decided_at = ? WHERE id = ?`,
		a.Status, a.Reason, nowMs(a.ExpiresAt), nullableMs(a.DecidedAt), a.ID)
	if err != nil {
		return err
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return ErrNotFound
	}
	return nil
}

// ListApprovals returns all approvals (newest first).
func (s *Store) ListApprovals() ([]Approval, error) {
	rows, err := s.db.Query(`SELECT ` + approvalColumns + ` FROM approvals ORDER BY created_at DESC, id DESC`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Approval
	for rows.Next() {
		a, err := scanApproval(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, a)
	}
	return out, rows.Err()
}

// FindPendingApproval returns the pending approval for a session if present.
func (s *Store) FindPendingApproval(sessionID string) (Approval, error) {
	return scanApproval(s.db.QueryRow(`SELECT `+approvalColumns+` FROM approvals WHERE session_id = ? AND status = 'awaiting_user_approval'`, sessionID))
}
