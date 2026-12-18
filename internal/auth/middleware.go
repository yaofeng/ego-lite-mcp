package auth

import "net/http"

// AuthenticateRequest is the concrete *http.Request entry point used by the
// HTTP server.
func (a *Authenticator) AuthenticateRequest(r *http.Request) (Principal, *APIError) {
	return a.Authenticate(r)
}
