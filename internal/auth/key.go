// Package auth implements API key token generation, SHA-256 storage digests
// and Bearer authentication middleware (R-KEY).
package auth

import (
	"crypto/rand"
	"crypto/sha256"
	"crypto/subtle"
	"encoding/base32"
	"encoding/base64"
	"errors"
	"fmt"
	"net/http"
	"strings"

	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

const (
	TokenPrefix = "egomcp_"
	KeyIDLen    = 12
	SecretBytes = 32
	SecretLen   = 43 // base64url raw length of 32 bytes
)

var idEncoding = base32.NewEncoding("abcdefghijklmnopqrstuvwxyz234567").WithPadding(base32.NoPadding)

// HashSecret returns the SHA-256 digest stored for a secret.
func HashSecret(secret string) []byte {
	sum := sha256.Sum256([]byte(secret))
	return sum[:]
}

// FormatToken builds egomcp_<12-char id>_<43-char secret>.
func FormatToken(id, secret string) string {
	return TokenPrefix + id + "_" + secret
}

// NewToken generates a fresh key id, secret, full token and secret hash.
func NewToken() (id, secret, token string, hash []byte) {
	rawID := make([]byte, 7)
	if _, err := rand.Read(rawID); err != nil {
		panic("auth: crypto/rand failed: " + err.Error())
	}
	id = idEncoding.EncodeToString(rawID)[:KeyIDLen]
	rawSecret := make([]byte, SecretBytes)
	if _, err := rand.Read(rawSecret); err != nil {
		panic("auth: crypto/rand failed: " + err.Error())
	}
	secret = base64.RawURLEncoding.EncodeToString(rawSecret)
	token = FormatToken(id, secret)
	return id, secret, token, HashSecret(secret)
}

// ParseToken validates the token shape and returns id/secret.
func ParseToken(token string) (id, secret string, ok bool) {
	if !strings.HasPrefix(token, TokenPrefix) {
		return "", "", false
	}
	rest := strings.TrimPrefix(token, TokenPrefix)
	// Fixed layout: 12-char id + '_' + 43-char base64url secret (the secret
	// alphabet includes '_' and '-', so do not split on the separator).
	if len(rest) != KeyIDLen+1+SecretLen || rest[KeyIDLen] != '_' {
		return "", "", false
	}
	id, secret = rest[:KeyIDLen], rest[KeyIDLen+1:]
	if len(id) != KeyIDLen || len(secret) != SecretLen {
		return "", "", false
	}
	for i := 0; i < len(id); i++ {
		c := id[i]
		if !(c >= 'a' && c <= 'z' || c >= '2' && c <= '7') {
			return "", "", false
		}
	}
	raw, err := base64.RawURLEncoding.DecodeString(secret)
	if err != nil || len(raw) != SecretBytes {
		return "", "", false
	}
	return id, secret, true
}

// APIError is an HTTP-level auth error.
type APIError struct {
	Status  int
	Code    string
	Message string
}

func (e *APIError) Error() string { return fmt.Sprintf("%s: %s", e.Code, e.Message) }

// Principal is the authenticated key context attached to a request.
type Principal struct {
	KeyID      string
	KeyName    string
	Profile    string
	Permission policy.Permission
}

// KeyLookup is the minimal store dependency of the authenticator.
type KeyLookup interface {
	GetKey(id string) (store.Key, error)
}

// Authenticator validates Authorization: Bearer tokens. Tokens in query
// parameters are never accepted.
type Authenticator struct {
	keys KeyLookup
}

// NewAuthenticator builds an authenticator over the key store.
func NewAuthenticator(keys KeyLookup) *Authenticator {
	return &Authenticator{keys: keys}
}

// Authenticate authenticates r. Returned errors never contain the supplied
// token or header value.
func (a *Authenticator) Authenticate(r *http.Request) (Principal, *APIError) {
	header := ""
	if r != nil {
		header = r.Header.Get("Authorization")
	}
	if strings.TrimSpace(header) == "" {
		return Principal{}, &APIError{Status: 401, Code: "missing_api_key", Message: "Authorization: Bearer API key is required"}
	}
	parts := strings.Fields(header)
	if len(parts) != 2 || !strings.EqualFold(parts[0], "Bearer") {
		return Principal{}, &APIError{Status: 401, Code: "missing_api_key", Message: "Authorization header must use Bearer scheme"}
	}
	id, secret, ok := ParseToken(parts[1])
	if !ok {
		return Principal{}, &APIError{Status: 401, Code: "invalid_api_key", Message: "API key is invalid"}
	}
	key, err := a.keys.GetKey(id)
	if err != nil {
		if errors.Is(err, store.ErrNotFound) {
			return Principal{}, &APIError{Status: 401, Code: "invalid_api_key", Message: "API key is invalid"}
		}
		return Principal{}, &APIError{Status: 500, Code: "internal_error", Message: "key lookup failed"}
	}
	expected := HashSecret(secret)
	if subtle.ConstantTimeCompare(key.SecretHash, expected) != 1 {
		return Principal{}, &APIError{Status: 401, Code: "invalid_api_key", Message: "API key is invalid"}
	}
	if key.Revoked {
		return Principal{}, &APIError{Status: 403, Code: "key_revoked", Message: "API key has been revoked"}
	}
	if key.Disabled {
		return Principal{}, &APIError{Status: 403, Code: "key_disabled", Message: "API key is disabled"}
	}
	perm, err := policy.ParseStoredPermission(key.ScopesJSON, key.AdvancedJSON, key.AllowedDomainsJSON, key.Profile)
	if err != nil {
		return Principal{}, &APIError{Status: 500, Code: "internal_error", Message: "key permission data is corrupt"}
	}
	return Principal{
		KeyID:      key.ID,
		KeyName:    key.Name,
		Profile:    key.Profile,
		Permission: perm,
	}, nil
}
