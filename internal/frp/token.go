package frp

import (
	"crypto/rand"
	"encoding/base64"
	"strings"
)

// TokenPrefix identifies frps access tokens so logs/audit can redact them.
const TokenPrefix = "egofrp_"

// TokenBytes is the random entropy size of a generated frps auth token.
const TokenBytes = 32

// MaskedToken is shown by the desktop UI when a token is configured.
const MaskedToken = "••••••••••••"

// GenerateToken creates a new random frps auth token (egofrp_<base64url>).
func GenerateToken() (string, error) {
	b := make([]byte, TokenBytes)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return TokenPrefix + base64.RawURLEncoding.EncodeToString(b), nil
}

// TokenConfigured reports whether a token has been generated.
func TokenConfigured(token string) bool {
	return strings.TrimSpace(token) != ""
}

// MaskToken returns a mask for display; empty when no token is configured.
func MaskToken(token string) string {
	if !TokenConfigured(token) {
		return ""
	}
	return MaskedToken
}

// IsValidTokenShape reports whether token looks like a generated token.
func IsValidTokenShape(token string) bool {
	if !strings.HasPrefix(token, TokenPrefix) {
		return false
	}
	rest := strings.TrimPrefix(token, TokenPrefix)
	raw, err := base64.RawURLEncoding.DecodeString(rest)
	return err == nil && len(raw) == TokenBytes
}
