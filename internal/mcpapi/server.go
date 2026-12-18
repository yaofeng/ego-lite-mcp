// Package mcpapi implements the Streamable HTTP MCP endpoint with dual
// protocol support (2026-07-28 stateless + legacy stateful versions), Host/
// Origin checks, Bearer auth, global pause, per-request audit and per-key
// tool list filtering.
package mcpapi

import (
	"bytes"
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"net/http"
	"strconv"
	"strings"
	"sync"
	"sync/atomic"
	"time"

	"github.com/modelcontextprotocol/go-sdk/mcp"

	"github.com/yaofeng/ego-lite-mcp/internal/audit"
	"github.com/yaofeng/ego-lite-mcp/internal/auth"
	"github.com/yaofeng/ego-lite-mcp/internal/config"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
	"github.com/yaofeng/ego-lite-mcp/internal/tools"
)

// Deps are the server dependencies.
type Deps struct {
	Store    *store.Store
	Auth     *auth.Authenticator
	Audit    *audit.Recorder
	Tools    *tools.Registry
	Settings func() config.Settings
	Version  string
	Now      func() time.Time
	// SessionTimeout overrides the legacy MCP session idle timeout (tests).
	SessionTimeout time.Duration
}

// Server is the /mcp HTTP endpoint.
type Server struct {
	deps Deps

	paused    atomic.Bool
	calls     *callRegistry
	sdkServer *mcp.Server

	statelessSSE  *mcp.StreamableHTTPHandler
	statelessJSON *mcp.StreamableHTTPHandler
	stateful      *mcp.StreamableHTTPHandler

	sessionsMu       sync.Mutex
	sessionKeys      map[string]string
	sessionProtocols map[string]string
}

// NewServer constructs the HTTP handler components.
func NewServer(deps Deps) *Server {
	if deps.Now == nil {
		deps.Now = time.Now
	}
	if deps.Settings == nil {
		deps.Settings = func() config.Settings { return config.Default(".") }
	}
	settings := deps.Settings()
	maxBody := settings.MaxRequestBodyBytes
	if maxBody <= 0 {
		maxBody = config.DefaultMaxRequestBodyBytes
	}
	timeout := deps.SessionTimeout
	if timeout <= 0 {
		minutes := settings.MCPSessionIdleMinutes
		if minutes <= 0 {
			minutes = config.DefaultMCPSessionIdleMinutes
		}
		timeout = time.Duration(minutes) * time.Minute
	}
	s := &Server{
		deps:             deps,
		calls:            newCallRegistry(),
		sessionKeys:      map[string]string{},
		sessionProtocols: map[string]string{},
	}
	s.sdkServer = s.buildSDKServer()
	s.statelessSSE = mcp.NewStreamableHTTPHandler(func(*http.Request) *mcp.Server { return s.sdkServer }, &mcp.StreamableHTTPOptions{
		Stateless:                    true,
		DisableLocalhostProtection:   true,
		PropagateRequestCancellation: true,
		MaxRequestBodyBytes:          maxBody,
	})
	s.statelessJSON = mcp.NewStreamableHTTPHandler(func(*http.Request) *mcp.Server { return s.sdkServer }, &mcp.StreamableHTTPOptions{
		Stateless:                    true,
		JSONResponse:                 true,
		DisableLocalhostProtection:   true,
		PropagateRequestCancellation: true,
		MaxRequestBodyBytes:          maxBody,
	})
	s.stateful = mcp.NewStreamableHTTPHandler(func(*http.Request) *mcp.Server { return s.sdkServer }, &mcp.StreamableHTTPOptions{
		DisableLocalhostProtection:   true,
		PropagateRequestCancellation: true,
		SessionTimeout:               timeout,
		MaxRequestBodyBytes:          maxBody,
	})
	return s
}

// SetPaused toggles the global pause state (403 service_paused for all tools).
func (s *Server) SetPaused(paused bool) { s.paused.Store(paused) }

// Paused reports the global pause state.
func (s *Server) Paused() bool { return s.paused.Load() }

// Handler returns the HTTP handler; only /mcp is served (everything else 404).
func (s *Server) Handler() http.Handler {
	mux := http.NewServeMux()
	mux.HandleFunc("/mcp", s.serveMCP)
	mux.HandleFunc("/", func(w http.ResponseWriter, r *http.Request) {
		http.NotFound(w, r)
	})
	return mux
}

type requestState struct {
	auditID     string
	start       time.Time
	info        jsonRPCInfo
	protocolVer string
	mode        string
	principal   *auth.Principal
	call        *callInfo
	early       bool
	decision    string
	result      string
	errorCode   string
	summary     string
	status      int
}

type statusRecorder struct {
	http.ResponseWriter
	status int
	wrote  bool
}

func (r *statusRecorder) WriteHeader(code int) {
	if !r.wrote {
		r.status = code
		r.wrote = true
	}
	r.ResponseWriter.WriteHeader(code)
}

func (r *statusRecorder) Write(p []byte) (int, error) {
	if !r.wrote {
		r.status = http.StatusOK
		r.wrote = true
	}
	return r.ResponseWriter.Write(p)
}

func (r *statusRecorder) Flush() {
	if f, ok := r.ResponseWriter.(http.Flusher); ok {
		f.Flush()
	}
}

func (r *statusRecorder) Unwrap() http.ResponseWriter { return r.ResponseWriter }

type bufferingResponseWriter struct {
	header http.Header
	status int
	buf    bytes.Buffer
}

func newBufferingResponseWriter() *bufferingResponseWriter {
	return &bufferingResponseWriter{header: make(http.Header)}
}

func (b *bufferingResponseWriter) Header() http.Header { return b.header }

func (b *bufferingResponseWriter) WriteHeader(code int) {
	if b.status == 0 {
		b.status = code
	}
}

func (b *bufferingResponseWriter) Write(p []byte) (int, error) {
	if b.status == 0 {
		b.status = http.StatusOK
	}
	return b.buf.Write(p)
}

func (b *bufferingResponseWriter) Flush() {}

func writeJSONError(w http.ResponseWriter, status int, code, message string) {
	w.Header().Set("Content-Type", "application/json")
	w.WriteHeader(status)
	_ = json.NewEncoder(w).Encode(map[string]any{"error": map[string]any{"code": code, "message": message}})
}

func (s *Server) serveMCP(w http.ResponseWriter, r *http.Request) {
	settings := s.deps.Settings()
	start := s.deps.Now()
	maxBody := settings.MaxRequestBodyBytes
	if maxBody <= 0 {
		maxBody = config.DefaultMaxRequestBodyBytes
	}
	var body []byte
	if r.Body != nil {
		data, err := io.ReadAll(io.LimitReader(r.Body, maxBody+1))
		if err != nil {
			writeJSONError(w, http.StatusBadRequest, "invalid_request", "failed to read request body")
			return
		}
		body = data
	}
	r.Body = io.NopCloser(bytes.NewReader(body))
	info := parseJSONRPC(body)
	ver := strings.TrimSpace(r.Header.Get("MCP-Protocol-Version"))
	auditID := audit.NewID("req_")
	mcpReqID := ""
	if len(info.ID) > 0 {
		mcpReqID = strings.TrimSpace(string(info.ID))
	}
	st := &requestState{auditID: auditID, start: start, info: info, protocolVer: ver, mode: "unknown"}

	if int64(len(body)) > maxBody {
		_, _ = s.deps.Audit.BeginRequest(store.AuditRequest{
			ID: auditID, TS: start.UnixMilli(), MCPRequestID: mcpReqID, MCPMethod: info.Method, Tool: info.Tool,
			ProtocolVersion: ver, RemoteAddr: r.RemoteAddr, Decision: "na", ResultStatus: "in_progress",
		})
		st.early = true
		st.status = http.StatusRequestEntityTooLarge
		st.result = "error"
		st.decision = "na"
		st.errorCode = "payload_too_large"
		st.summary = fmt.Sprintf("request body exceeds %d bytes", maxBody)
		writeJSONError(w, http.StatusRequestEntityTooLarge, "payload_too_large", st.summary)
		s.finalizeRequest(st)
		return
	}

	paramsRedacted := ""
	if info.Tool != "" {
		paramsRedacted = audit.RedactParams(info.Tool, info.Arguments)
	}
	if _, err := s.deps.Audit.BeginRequest(store.AuditRequest{
		ID: auditID, TS: start.UnixMilli(), MCPRequestID: mcpReqID, MCPMethod: info.Method, Tool: info.Tool,
		ProtocolVersion: ver, RemoteAddr: r.RemoteAddr, ParamsRedacted: paramsRedacted, Decision: "na", ResultStatus: "in_progress",
	}); err != nil {
		writeJSONError(w, http.StatusInternalServerError, "internal_error", "failed to record audit request")
		return
	}
	defer s.finalizeRequest(st)

	// Host and Origin checks (R-NET).
	if code := checkHost(r, settings); code != "" {
		st.early, st.status, st.decision, st.result, st.errorCode = true, http.StatusForbidden, "deny", "denied", code
		writeJSONError(w, http.StatusForbidden, code, "Host header is not allowed")
		return
	}
	if code := checkOrigin(r, settings); code != "" {
		st.early, st.status, st.decision, st.result, st.errorCode = true, http.StatusForbidden, "deny", "denied", code
		writeJSONError(w, http.StatusForbidden, code, "Origin header is not allowed")
		return
	}

	// Bearer auth (query tokens are never consulted).
	principal, apiErr := s.deps.Auth.Authenticate(r)
	if apiErr != nil {
		if apiErr.Status == http.StatusUnauthorized {
			w.Header().Set("WWW-Authenticate", "Bearer")
		}
		st.early, st.status, st.decision, st.result, st.errorCode = true, apiErr.Status, "deny", "denied", apiErr.Code
		st.summary = apiErr.Message
		writeJSONError(w, apiErr.Status, apiErr.Code, apiErr.Message)
		return
	}
	st.principal = &principal

	// Global pause.
	if s.paused.Load() {
		st.early, st.status, st.decision, st.result, st.errorCode = true, http.StatusForbidden, "deny", "denied", "service_paused"
		st.summary = "service is globally paused"
		writeJSONError(w, http.StatusForbidden, "service_paused", st.summary)
		return
	}

	// Malformed JSON / JSON-RPC batch.
	if info.Malformed || info.IsBatch {
		code := "invalid_json"
		msg := "request body is not valid JSON"
		if info.IsBatch {
			code = "batch_not_supported"
			msg = "JSON-RPC batch requests are not supported"
		}
		st.early, st.status, st.decision, st.result, st.errorCode = true, http.StatusBadRequest, "na", "error", code
		st.summary = msg
		writeJSONError(w, http.StatusBadRequest, code, msg)
		return
	}

	// Protocol version routing.
	mode, modeName, routeErr := decideRoute(ver, r.Header.Get("Mcp-Session-Id"), info)
	if routeErr != nil {
		st.early, st.status, st.decision, st.result, st.errorCode = true, routeErr.Status, "na", "error", routeErr.Code
		st.mode = modeName
		st.summary = routeErr.Message
		writeJSONError(w, routeErr.Status, routeErr.Code, routeErr.Message)
		return
	}
	st.mode = modeName
	if info.Method == "initialize" && ver != "" && info.InitializeProtocol != "" && ver != info.InitializeProtocol {
		st.early, st.status, st.decision, st.result, st.errorCode = true, http.StatusBadRequest, "na", "error", "protocol_version_mismatch"
		st.summary = "MCP-Protocol-Version header does not match initialize params.protocolVersion"
		writeJSONError(w, http.StatusBadRequest, "protocol_version_mismatch", st.summary)
		return
	}
	if ver != "" {
		if sid := strings.TrimSpace(r.Header.Get("Mcp-Session-Id")); sid != "" {
			if expected, ok := s.sessionProtocol(sid); ok && expected != "" && ver != expected {
				st.early, st.status, st.decision, st.result, st.errorCode = true, http.StatusBadRequest, "na", "error", "protocol_version_mismatch"
				st.summary = "MCP-Protocol-Version header does not match the negotiated session protocol"
				writeJSONError(w, http.StatusBadRequest, "protocol_version_mismatch", st.summary)
				return
			}
		}
	}

	// Cross-key session protection.
	if sid := strings.TrimSpace(r.Header.Get("Mcp-Session-Id")); sid != "" {
		if owner, ok := s.sessionOwner(sid); ok && owner != principal.KeyID {
			st.early, st.status, st.decision, st.result, st.errorCode = true, http.StatusForbidden, "deny", "denied", "session_forbidden"
			writeJSONError(w, http.StatusForbidden, "session_forbidden", "MCP transport session belongs to another API key")
			return
		}
	}

	call := &callInfo{AuditID: auditID, method: info.Method, tool: info.Tool, transportMode: modeName, protocolVer: ver}
	call.Principal.KeyID = principal.KeyID
	call.Principal.KeyName = principal.KeyName
	call.Principal.Profile = principal.Profile
	call.Call = tools.Call{KeyID: principal.KeyID, KeyName: principal.KeyName, RequestID: auditID, Permission: principal.Permission}
	if sid := sessionIDFromArgs(info.Arguments); sid != "" {
		call.sessionID = sid
	}
	nonce := s.calls.register(call)
	r.Header.Set(internalCallHeader, nonce)
	defer s.calls.unregister(nonce)
	st.call = call

	// Choose SDK handler and normalize Accept.
	var sdkHandler *mcp.StreamableHTTPHandler
	if mode == modeStateless {
		if acceptPlan(r.Header.Values("Accept")) {
			sdkHandler = s.statelessJSON
		} else {
			sdkHandler = s.statelessSSE
		}
	} else {
		sdkHandler = s.stateful
	}
	r.Header.Set("Accept", normalizeAccept(r.Header.Get("Accept")))

	isToolsList := info.Method == "tools/list"
	sw := &statusRecorder{ResponseWriter: w}
	if isToolsList {
		bw := newBufferingResponseWriter()
		sdkHandler.ServeHTTP(bw, r)
		status := bw.status
		if status == 0 {
			status = http.StatusOK
		}
		outBody := bw.buf.Bytes()
		if status < 400 {
			allowed := s.allowedToolNames(principal.KeyID, principal.Permission)
			outBody = filterToolsList(outBody, allowed)
		}
		dst := w.Header()
		for k, vals := range bw.header {
			for _, v := range vals {
				dst.Add(k, v)
			}
		}
		dst.Del("Content-Length")
		sw.WriteHeader(status)
		_, _ = sw.Write(outBody)
	} else {
		sdkHandler.ServeHTTP(sw, r)
	}
	st.status = sw.status
	if st.status == 0 {
		st.status = http.StatusOK
	}
	if info.Method == "initialize" && st.status < 400 {
		if sid := sw.Header().Get("Mcp-Session-Id"); sid != "" {
			negotiated := info.InitializeProtocol
			if negotiated == "" {
				negotiated = ver
			}
			s.rememberSession(sid, principal.KeyID, negotiated)
		}
	}
	if r.Method == http.MethodDelete && st.status < 400 {
		if sid := strings.TrimSpace(r.Header.Get("Mcp-Session-Id")); sid != "" {
			s.forgetSession(sid)
		}
	}
}

func (s *Server) finalizeRequest(st *requestState) {
	decision, resultStatus, errorCode, summary := st.decision, st.result, st.errorCode, st.summary
	tool := st.info.Tool
	keyID, keyName, profile := "", "", ""
	if st.principal != nil {
		keyID, keyName, profile = st.principal.KeyID, st.principal.KeyName, st.principal.Profile
	}
	sessionID, spaceID, screenshotID := "", "", ""
	if st.call != nil {
		st.call.mu.Lock()
		if st.call.resultRecorded {
			decision = st.call.decision
			resultStatus = st.call.resultStatus
			errorCode = st.call.errorCode
			summary = st.call.resultSummary
			screenshotID = st.call.screenshotID
		}
		if st.call.tool != "" {
			tool = st.call.tool
		}
		if st.call.sessionID != "" {
			sessionID = st.call.sessionID
		}
		if st.call.spaceID != "" {
			spaceID = st.call.spaceID
		}
		if st.call.profile != "" {
			profile = st.call.profile
		}
		st.call.mu.Unlock()
	}
	if resultStatus == "" {
		if st.status >= 400 {
			resultStatus = "error"
		} else {
			resultStatus = "success"
		}
	}
	if decision == "" {
		if st.status >= 400 {
			decision = "na"
		} else {
			decision = "allow"
		}
	}
	if errorCode == "" && st.status >= 400 {
		errorCode = fmt.Sprintf("http_%d", st.status)
	}
	if sessionID != "" && (spaceID == "" || profile == "") {
		if sess, err := s.deps.Store.GetSession(sessionID); err == nil {
			if spaceID == "" {
				spaceID = sess.SpaceID
			}
			if profile == "" {
				profile = sess.Profile
			}
		}
	}
	_ = s.deps.Audit.FinalizeRequest(store.FinalizeData{
		ID: st.auditID, MCPRequestID: rawID(st.info.ID), MCPMethod: st.info.Method, Tool: tool,
		KeyID: keyID, KeyName: keyName, BrowserSessionID: sessionID, SpaceID: spaceID, Profile: profile,
		ProtocolVersion: st.protocolVer, TransportMode: st.mode,
		Decision: decision, ResultStatus: resultStatus, ErrorCode: errorCode,
		ResultSummary: summary, DurationMs: s.deps.Now().Sub(st.start).Milliseconds(), ScreenshotID: screenshotID,
	})
}

func rawID(id json.RawMessage) string {
	if len(id) == 0 {
		return ""
	}
	s := strings.TrimSpace(string(id))
	if len(s) >= 2 && s[0] == '"' && s[len(s)-1] == '"' {
		var out string
		if json.Unmarshal(id, &out) == nil {
			return out
		}
	}
	return s
}

func sessionIDFromArgs(args json.RawMessage) string {
	if len(args) == 0 {
		return ""
	}
	var m struct {
		BrowserSessionID string `json:"browser_session_id"`
	}
	if json.Unmarshal(args, &m) == nil {
		return m.BrowserSessionID
	}
	return ""
}

func (s *Server) allowedToolNames(keyID string, fallback policy.Permission) map[string]bool {
	perm := fallback
	if k, err := s.deps.Store.GetKey(keyID); err == nil && !k.Revoked && !k.Disabled {
		if p, err := policy.ParseStoredPermission(k.ScopesJSON, k.AdvancedJSON, k.AllowedDomainsJSON, k.Profile); err == nil {
			perm = p
		}
	}
	out := map[string]bool{}
	for _, spec := range policy.EffectiveTools(perm) {
		out[spec.Name] = true
	}
	return out
}

func checkHost(r *http.Request, settings config.Settings) string {
	hostHeader := strings.TrimSpace(r.Host)
	if hostHeader == "" {
		return "host_not_allowed"
	}
	host, port, err := net.SplitHostPort(hostHeader)
	if err != nil {
		host = hostHeader
		port = ""
	}
	host = strings.ToLower(strings.Trim(host, "[]"))
	listenHost := strings.ToLower(strings.Trim(settings.ListenHost, "[]"))
	if host == listenHost {
		return ""
	}
	if (host == "127.0.0.1" || host == "localhost" || host == "::1") && port == strconv.Itoa(settings.ListenPort) {
		return ""
	}
	for _, allowed := range settings.AllowedHosts {
		a := strings.ToLower(strings.TrimSpace(allowed))
		if a == "" {
			continue
		}
		if a == host || a == strings.ToLower(hostHeader) {
			return ""
		}
		if ah, ap, err := net.SplitHostPort(a); err == nil && strings.ToLower(strings.Trim(ah, "[]")) == host && ap == port {
			return ""
		}
	}
	return "host_not_allowed"
}

func checkOrigin(r *http.Request, settings config.Settings) string {
	origin := strings.TrimSpace(r.Header.Get("Origin"))
	if origin == "" {
		return ""
	}
	for _, allowed := range settings.AllowedOrigins {
		if strings.TrimSpace(allowed) == origin {
			return ""
		}
	}
	return "origin_not_allowed"
}

func (s *Server) rememberSession(sessionID, keyID, protocol string) {
	s.sessionsMu.Lock()
	s.sessionKeys[sessionID] = keyID
	s.sessionProtocols[sessionID] = protocol
	s.sessionsMu.Unlock()
}

func (s *Server) sessionProtocol(sessionID string) (string, bool) {
	s.sessionsMu.Lock()
	defer s.sessionsMu.Unlock()
	p, ok := s.sessionProtocols[sessionID]
	return p, ok
}

func (s *Server) forgetSession(sessionID string) {
	s.sessionsMu.Lock()
	delete(s.sessionKeys, sessionID)
	delete(s.sessionProtocols, sessionID)
	s.sessionsMu.Unlock()
}

func (s *Server) sessionOwner(sessionID string) (string, bool) {
	s.sessionsMu.Lock()
	defer s.sessionsMu.Unlock()
	owner, ok := s.sessionKeys[sessionID]
	return owner, ok
}

// CancelAll calls helper exposed for pause/revoke integration.
func (s *Server) Context() context.Context { return context.Background() }
