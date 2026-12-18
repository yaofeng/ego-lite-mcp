package auth

import (
	"net/http"
	"net/http/httptest"
	"regexp"
	"strings"
	"testing"

	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

type memKeys map[string]store.Key

func (m memKeys) GetKey(id string) (store.Key, error) {
	k, ok := m[id]
	if !ok {
		return store.Key{}, store.ErrNotFound
	}
	return k, nil
}

func makeKey(t *testing.T, name string) (store.Key, string) {
	t.Helper()
	id, _, token, hash := NewToken()
	scopes, adv, domains, err := policy.MarshalPermission(policy.DefaultPermission("Default"))
	if err != nil {
		t.Fatal(err)
	}
	return store.Key{
		ID: id, Name: name, SecretHash: hash, Profile: "Default",
		ScopesJSON: scopes, AdvancedJSON: adv, AllowedDomainsJSON: domains,
	}, token
}

func reqWithAuth(header string) *http.Request {
	r := httptest.NewRequest(http.MethodPost, "/mcp", nil)
	if header != "" {
		r.Header.Set("Authorization", header)
	}
	return r
}

func TestTokenFormatAndUniqueness(t *testing.T) {
	re := regexp.MustCompile(`^egomcp_[a-z2-7]{12}_[A-Za-z0-9_-]{43}$`)
	seen := map[string]bool{}
	for i := 0; i < 100; i++ {
		id, secret, token, hash := NewToken()
		if !re.MatchString(token) {
			t.Fatalf("token %q does not match format", token)
		}
		if len(id) != 12 || len(secret) != 43 || len(hash) != 32 {
			t.Fatalf("unexpected lengths id=%d secret=%d hash=%d", len(id), len(secret), len(hash))
		}
		if seen[token] {
			t.Fatalf("duplicate token generated")
		}
		seen[token] = true
		gotID, gotSecret, ok := ParseToken(token)
		if !ok || gotID != id || gotSecret != secret {
			t.Fatalf("ParseToken(%q) = %q %q %v", token, gotID, gotSecret, ok)
		}
		if string(hash) != string(HashSecret(secret)) {
			t.Fatal("hash mismatch")
		}
	}
	if _, _, ok := ParseToken("egomcp_short_secret"); ok {
		t.Error("malformed token parsed as valid")
	}
	if _, _, ok := ParseToken("not-a-token"); ok {
		t.Error("non-token parsed as valid")
	}
}

func TestTamperedSecretRejected(t *testing.T) {
	key, token := makeKey(t, "k1")
	auth := NewAuthenticator(memKeys{key.ID: key})
	if _, err := auth.Authenticate(reqWithAuth("Bearer " + token)); err != nil {
		t.Fatalf("valid token rejected: %v", err)
	}
	prefix := token[:len(token)-1]
	last := token[len(token)-1]
	replacement := byte('A')
	if last == 'A' {
		replacement = 'B'
	}
	tampered := prefix + string(replacement)
	if tampered == token {
		t.Fatal("tamper helper produced identical token")
	}
	_, apiErr := auth.Authenticate(reqWithAuth("Bearer " + tampered))
	if apiErr == nil || apiErr.Code != "invalid_api_key" || apiErr.Status != 401 {
		t.Errorf("tampered secret error = %+v, want 401 invalid_api_key", apiErr)
	}
}

func TestAuthStatusMapping(t *testing.T) {
	key, token := makeKey(t, "k1")

	cases := []struct {
		name   string
		header string
		token  string
		setup  func(store.Key) store.Key
		status int
		code   string
	}{
		{"missing_header", "", "", nil, 401, "missing_api_key"},
		{"wrong_scheme", "Basic abc", "", nil, 401, "missing_api_key"},
		{"malformed", "Bearer not-a-token", "", nil, 401, "invalid_api_key"},
		{"unknown_id", "Bearer ", "egomcp_aaaaaaaaaaaa_" + strings.Repeat("A", 43), nil, 401, "invalid_api_key"},
		{"valid", "Bearer ", token, nil, 0, ""},
		{"disabled", "Bearer ", token, func(k store.Key) store.Key { k.Disabled = true; return k }, 403, "key_disabled"},
		{"revoked", "Bearer ", token, func(k store.Key) store.Key { k.Revoked = true; return k }, 403, "key_revoked"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			k := key
			if tc.setup != nil {
				k = tc.setup(k)
			}
			a := NewAuthenticator(memKeys{k.ID: k})
			header := tc.header
			if tc.token != "" {
				header += tc.token
			}
			p, apiErr := a.Authenticate(reqWithAuth(header))
			if tc.status == 0 {
				if apiErr != nil {
					t.Fatalf("unexpected error: %+v", apiErr)
				}
				if p.KeyID != key.ID || p.KeyName != "k1" || p.Profile != "Default" {
					t.Errorf("principal = %+v", p)
				}
				if len(p.Permission.Scopes) != 5 {
					t.Errorf("permission scopes = %v", p.Permission.Scopes)
				}
				return
			}
			if apiErr == nil {
				t.Fatalf("expected error %s, got principal %+v", tc.code, p)
			}
			if apiErr.Status != tc.status || apiErr.Code != tc.code {
				t.Errorf("error = %d/%s, want %d/%s", apiErr.Status, apiErr.Code, tc.status, tc.code)
			}
		})
	}
}

func TestQueryParamTokenIgnored(t *testing.T) {
	key, token := makeKey(t, "k1")
	auth := NewAuthenticator(memKeys{key.ID: key})
	r := httptest.NewRequest(http.MethodPost, "/mcp?api_key="+token+"&key="+token, nil)
	if _, err := auth.Authenticate(r); err == nil || err.Code != "missing_api_key" {
		t.Errorf("query param token must be ignored, got %+v", err)
	}
	r2 := httptest.NewRequest(http.MethodPost, "/mcp?api_key=bogus", nil)
	r2.Header.Set("Authorization", "Bearer "+token)
	if _, err := auth.Authenticate(r2); err != nil {
		t.Errorf("valid header with bogus query token rejected: %+v", err)
	}
}

func TestTokenNeverInError(t *testing.T) {
	_, token := makeKey(t, "k1")
	auth := NewAuthenticator(memKeys{})
	_, err := auth.Authenticate(reqWithAuth("Bearer " + token))
	if err == nil {
		t.Fatal("expected error")
	}
	_, secret, ok := ParseToken(token)
	if !ok {
		t.Fatal("generated token failed to parse")
	}
	if strings.Contains(err.Message, token) || strings.Contains(err.Error(), token) || strings.Contains(err.Error(), secret) {
		t.Errorf("error leaks token: %q", err.Error())
	}
}
