package store

import (
	"database/sql"
	"errors"
	"time"
)

// Key is an API key record. Only the SHA-256 digest of the secret is stored.
type Key struct {
	ID                 string
	Name               string
	SecretHash         []byte
	Profile            string
	ScopesJSON         string
	AdvancedJSON       string
	AllowedDomainsJSON string
	Disabled           bool
	Revoked            bool
	CreatedAt          time.Time
	UpdatedAt          time.Time
}

// CreateKey inserts a new key.
func (s *Store) CreateKey(k Key) error {
	_, err := s.db.Exec(`INSERT INTO keys(id, name, secret_hash, profile, scopes_json, advanced_json, allowed_domains_json, disabled, revoked, created_at, updated_at)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		k.ID, k.Name, k.SecretHash, k.Profile, k.ScopesJSON, k.AdvancedJSON, k.AllowedDomainsJSON,
		boolInt(k.Disabled), boolInt(k.Revoked), nowMs(k.CreatedAt), nowMs(k.UpdatedAt))
	return err
}

func scanKey(row interface{ Scan(...any) error }) (Key, error) {
	var k Key
	var disabled, revoked int
	var created, updated int64
	err := row.Scan(&k.ID, &k.Name, &k.SecretHash, &k.Profile, &k.ScopesJSON, &k.AdvancedJSON, &k.AllowedDomainsJSON,
		&disabled, &revoked, &created, &updated)
	if errors.Is(err, sql.ErrNoRows) {
		return Key{}, ErrNotFound
	}
	if err != nil {
		return Key{}, err
	}
	k.Disabled = disabled != 0
	k.Revoked = revoked != 0
	k.CreatedAt = fromMs(created)
	k.UpdatedAt = fromMs(updated)
	return k, nil
}

const keyColumns = `id, name, secret_hash, profile, scopes_json, advanced_json, allowed_domains_json, disabled, revoked, created_at, updated_at`

// GetKey fetches a key by id.
func (s *Store) GetKey(id string) (Key, error) {
	row := s.db.QueryRow(`SELECT `+keyColumns+` FROM keys WHERE id = ?`, id)
	return scanKey(row)
}

// ListKeys returns all keys ordered by creation time.
func (s *Store) ListKeys() ([]Key, error) {
	rows, err := s.db.Query(`SELECT ` + keyColumns + ` FROM keys ORDER BY created_at ASC, id ASC`)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []Key
	for rows.Next() {
		k, err := scanKey(rows)
		if err != nil {
			return nil, err
		}
		out = append(out, k)
	}
	return out, rows.Err()
}

// UpdateKey writes mutable metadata and permission fields.
func (s *Store) UpdateKey(k Key) error {
	res, err := s.db.Exec(`UPDATE keys SET name = ?, profile = ?, scopes_json = ?, advanced_json = ?, allowed_domains_json = ?, disabled = ?, revoked = ?, updated_at = ? WHERE id = ?`,
		k.Name, k.Profile, k.ScopesJSON, k.AdvancedJSON, k.AllowedDomainsJSON, boolInt(k.Disabled), boolInt(k.Revoked), nowMs(k.UpdatedAt), k.ID)
	if err != nil {
		return err
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return ErrNotFound
	}
	return nil
}

// UpdateKeySecret replaces the stored secret hash (key rotation).
func (s *Store) UpdateKeySecret(id string, hash []byte, now time.Time) error {
	res, err := s.db.Exec(`UPDATE keys SET secret_hash = ?, updated_at = ? WHERE id = ?`, hash, nowMs(now), id)
	if err != nil {
		return err
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return ErrNotFound
	}
	return nil
}

// SetKeyStatus updates disabled/revoked flags.
func (s *Store) SetKeyStatus(id string, disabled, revoked bool, now time.Time) error {
	res, err := s.db.Exec(`UPDATE keys SET disabled = ?, revoked = ?, updated_at = ? WHERE id = ?`,
		boolInt(disabled), boolInt(revoked), nowMs(now), id)
	if err != nil {
		return err
	}
	if n, _ := res.RowsAffected(); n == 0 {
		return ErrNotFound
	}
	return nil
}
