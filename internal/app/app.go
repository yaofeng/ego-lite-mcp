// Package app wires the M1 Go control plane: store, audit, ego adapter,
// session manager, tool registry, MCP HTTP server, local IPC methods and
// process lifecycle.
package app

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"net"
	"net/http"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/audit"
	"github.com/yaofeng/ego-lite-mcp/internal/auth"
	"github.com/yaofeng/ego-lite-mcp/internal/buildinfo"
	"github.com/yaofeng/ego-lite-mcp/internal/config"
	"github.com/yaofeng/ego-lite-mcp/internal/ego"
	"github.com/yaofeng/ego-lite-mcp/internal/frp"
	"github.com/yaofeng/ego-lite-mcp/internal/ipc"
	"github.com/yaofeng/ego-lite-mcp/internal/mcpapi"
	"github.com/yaofeng/ego-lite-mcp/internal/session"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
	"github.com/yaofeng/ego-lite-mcp/internal/tools"
)

// Options configures App startup.
type Options struct {
	DataDir            string
	Ego                session.EgoRunner // tests inject a stub runner
	EgoBrowserPath     string
	Now                func() time.Time
	ListenAddrOverride string
	SessionTimeout     time.Duration // legacy MCP session idle override (tests)
	DisableRetention   bool
}

// App is the sidecar application.
type App struct {
	dataDir string
	now     func() time.Time
	opts    Options

	lock *fileLock
	st   *store.Store

	mu         sync.Mutex
	settings   config.Settings
	httpServer *http.Server
	listener   net.Listener
	url        string
	paused     bool

	recorder    *audit.Recorder
	screenshots *audit.ScreenshotStore
	runner      *ego.ExecRunner
	adapter     *ego.Adapter
	egoOps      session.EgoRunner
	sessions    *session.Manager
	registry    *tools.Registry
	authn       *auth.Authenticator
	mcp         *mcpapi.Server
	frp         *frp.Manager

	started       time.Time
	retentionStop context.CancelFunc
	shutdownOnce  sync.Once
	emitMu        sync.Mutex
	emit          func(name string, data any)
}

// Error carries a stable code for startup failures.
type Error struct {
	Code    string
	Message string
}

func (e *Error) Error() string { return e.Code + ": " + e.Message }

func appErr(code, msg string) *Error { return &Error{Code: code, Message: msg} }

const settingsStoreKey = "settings"

// Open acquires the single-instance lock, opens state.db, loads settings,
// builds all components and starts the MCP HTTP listener.
func Open(opts Options) (*App, error) {
	if opts.Now == nil {
		opts.Now = time.Now
	}
	if opts.DataDir == "" {
		d, err := config.ResolveDataDir()
		if err != nil {
			return nil, appErr("data_dir_unavailable", err.Error())
		}
		opts.DataDir = d
	}
	if err := os.MkdirAll(opts.DataDir, 0o700); err != nil {
		return nil, appErr("data_dir_unavailable", err.Error())
	}
	_ = os.Chmod(opts.DataDir, 0o700)
	lock, err := acquireFileLock(filepath.Join(opts.DataDir, "egomcp.lock"))
	if err != nil {
		return nil, appErr("already_running", "another egomcp sidecar is already using this data directory")
	}
	st, err := store.Open(filepath.Join(opts.DataDir, "state.db"))
	if err != nil {
		lock.release()
		return nil, appErr("store_unavailable", err.Error())
	}
	for _, sub := range []string{"uploads", "downloads", "tmp", "logs"} {
		d := filepath.Join(opts.DataDir, sub)
		if err := os.MkdirAll(d, 0o700); err != nil {
			st.Close()
			lock.release()
			return nil, appErr("data_dir_unavailable", err.Error())
		}
		_ = os.Chmod(d, 0o700)
	}

	a := &App{dataDir: opts.DataDir, now: opts.Now, opts: opts, lock: lock, st: st, started: opts.Now()}

	settings := config.Default(opts.DataDir)
	values, err := st.GetSettings()
	if err != nil {
		st.Close()
		lock.release()
		return nil, appErr("store_unavailable", err.Error())
	}
	if raw, ok := values[settingsStoreKey]; ok && strings.TrimSpace(raw) != "" {
		if err := json.Unmarshal([]byte(raw), &settings); err != nil {
			st.Close()
			lock.release()
			return nil, appErr("invalid_settings", "stored settings are corrupt: "+err.Error())
		}
	}
	if opts.EgoBrowserPath != "" {
		settings.EgoBrowserPath = opts.EgoBrowserPath
	}
	if settings.EgoBrowserPath == "" {
		if env := strings.TrimSpace(os.Getenv("EGOMCP_EGO_BROWSER_PATH")); env != "" {
			settings.EgoBrowserPath = env
		}
	}
	if override := strings.TrimSpace(opts.ListenAddrOverride); override != "" {
		host, portStr, err := net.SplitHostPort(override)
		if err != nil {
			st.Close()
			lock.release()
			return nil, appErr("invalid_listen_addr", err.Error())
		}
		port, err := strconv.Atoi(portStr)
		if err != nil {
			st.Close()
			lock.release()
			return nil, appErr("invalid_listen_addr", err.Error())
		}
		settings.ListenHost = host
		settings.ListenPort = port
	}
	if err := settings.ValidateStored(opts.DataDir); err != nil {
		st.Close()
		lock.release()
		code := config.ErrorCode(err)
		if code == "" {
			code = "invalid_settings"
		}
		return nil, appErr(code, err.Error())
	}

	a.settings = settings
	a.recorder = audit.NewRecorder(st, settings.RetentionDays, opts.Now)
	a.recorder.SetOnTerminal(func(data map[string]any) { a.emitEvent("audit.updated", data) })
	a.screenshots = audit.NewScreenshotStore(settings.ScreenshotStorage, st, opts.DataDir, opts.Now)
	a.runner = ego.NewExecRunner(settings.EgoBrowserPath)
	a.adapter = ego.NewAdapter(a.runner)
	var egoForSession session.EgoRunner = a.adapter
	if opts.Ego != nil {
		egoForSession = opts.Ego
	}
	a.egoOps = egoForSession
	a.sessions = session.NewManager(session.Options{
		Store: st, Ego: egoForSession, Audit: a.recorder, Now: opts.Now,
		MaxPerKey: settings.MaxSessionsPerKey, MaxTotal: settings.MaxSessionsTotal,
		ApprovalTTL: time.Duration(settings.HandoffApprovalTTLSeconds) * time.Second,
		OnEvent:     func(name string, data any) { a.emitEvent(name, data) },
	})
	a.sessions.OnSessionClosed = func(id string) { a.screenshots.RemoveSession(id) }
	a.frp = frp.NewManager(frp.Options{
		DataDir: opts.DataDir, Store: st, Now: opts.Now,
		Emit: func(name string, data any) { a.emitEvent(name, data) },
		RecordEvent: func(eventName, paramsJSON string) {
			_ = a.recorder.RecordEvent(eventName, "", "", "allow", "", paramsJSON)
		},
	})
	a.registry = tools.NewRegistry(tools.Deps{
		Sessions: a.sessions, FRP: a.frp, Audit: a.recorder, Screenshots: a.screenshots,
		DataDir: opts.DataDir, UploadRoots: settings.UploadRoots, DownloadRoot: settings.DownloadRoot,
		MaxUploadBytes: settings.MaxUploadBytes, MaxDownloadFileBytes: settings.MaxDownloadFileBytes,
		MaxDownloadSessionBytes: settings.MaxDownloadSessionBytes, Now: opts.Now,
		Settings: a.CurrentSettings,
	})
	a.authn = auth.NewAuthenticator(st)
	a.mcp = mcpapi.NewServer(mcpapi.Deps{
		Store: st, Auth: a.authn, Audit: a.recorder, Tools: a.registry,
		Settings: a.CurrentSettings, Version: buildinfo.Version, Now: opts.Now,
		SessionTimeout: opts.SessionTimeout,
	})
	if err := a.startHTTP(settings); err != nil {
		st.Close()
		lock.release()
		return nil, err
	}
	if err := a.persistSettings(settings); err != nil {
		_ = a.listener.Close()
		st.Close()
		lock.release()
		return nil, appErr("store_unavailable", err.Error())
	}
	if !opts.DisableRetention {
		ctx, cancel := context.WithCancel(context.Background())
		a.retentionStop = cancel
		a.recorder.StartRetentionLoop(ctx, 6*time.Hour, a.screenshots)
	}
	return a, nil
}

// localServiceURL is the sidecar's bound HTTP address (what the listener is
// actually attached to), independent of any external proxy URL.
func localServiceURL(settings config.Settings) string {
	return "http://" + settings.ListenAddr() + "/mcp"
}

// accessURL is the client-facing endpoint. An explicit external_url wins;
// reverse_proxy mode has no derivable client URL without it; wildcard
// listen addresses (0.0.0.0 / ::) have no single client-reachable address, so
// they return "" instead of fabricating 127.0.0.1.
func accessURL(settings config.Settings) string {
	if ext := strings.TrimSpace(settings.ExternalURL); ext != "" {
		return ext
	}
	switch settings.NetworkMode {
	case "reverse_proxy":
		return ""
	default:
		host := strings.TrimSpace(settings.ListenHost)
		if host == "" {
			return ""
		}
		if ip := net.ParseIP(host); ip != nil && ip.IsUnspecified() {
			return ""
		}
		return localServiceURL(settings)
	}
}

func (a *App) startHTTP(settings config.Settings) error {
	ln, err := net.Listen("tcp", settings.ListenAddr())
	if err != nil {
		return appErr("listen_failed", err.Error())
	}
	server := &http.Server{Handler: a.mcp.Handler(), ReadHeaderTimeout: 10 * time.Second}
	a.mu.Lock()
	a.listener = ln
	a.httpServer = server
	a.settings = settings
	a.url = accessURL(settings)
	a.mu.Unlock()
	go func() {
		if err := server.Serve(ln); err != nil && !errors.Is(err, http.ErrServerClosed) {
			fmt.Fprintf(os.Stderr, "egomcp: http serve error: %v\n", err)
		}
	}()
	return nil
}

func (a *App) persistSettings(settings config.Settings) error {
	raw, err := json.Marshal(settings)
	if err != nil {
		return err
	}
	return a.st.SetSettings(map[string]string{settingsStoreKey: string(raw)})
}

// SetEmit registers the IPC event emitter.
func (a *App) SetEmit(fn func(name string, data any)) {
	a.emitMu.Lock()
	a.emit = fn
	a.emitMu.Unlock()
}

func (a *App) emitEvent(name string, data any) {
	a.emitMu.Lock()
	fn := a.emit
	a.emitMu.Unlock()
	if fn != nil {
		fn(name, data)
	}
}

// CurrentSettings returns a copy of the live settings.
func (a *App) CurrentSettings() config.Settings {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.settings
}

// URL returns the client-facing MCP endpoint URL (may be empty when the
// listen address is a wildcard without an external_url, or reverse_proxy
// without external_url).
func (a *App) URL() string {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.url
}

// LocalURL returns the sidecar's bound local HTTP endpoint URL.
func (a *App) LocalURL() string {
	return localServiceURL(a.CurrentSettings())
}

// DataDir returns the data directory.
func (a *App) DataDir() string { return a.dataDir }

// Store exposes the underlying store (tests).
func (a *App) Store() *store.Store { return a.st }

// Recorder exposes the audit recorder (tests).
func (a *App) Recorder() *audit.Recorder { return a.recorder }

// Screenshots exposes the screenshot store (tests).
func (a *App) Screenshots() *audit.ScreenshotStore { return a.screenshots }

// Sessions exposes the session manager (tests).
func (a *App) Sessions() *session.Manager { return a.sessions }

// FRP exposes the embedded frps manager (tests).
func (a *App) FRP() *frp.Manager { return a.frp }

// SetPaused toggles global pause; pausing cancels in-flight and queued calls.
func (a *App) SetPaused(paused bool) {
	a.mu.Lock()
	a.paused = paused
	a.mu.Unlock()
	a.mcp.SetPaused(paused)
	if paused {
		a.sessions.CancelAll()
	}
	a.emitEvent("service.updated", map[string]any{"paused": paused})
}

// Paused reports global pause state.
func (a *App) Paused() bool {
	a.mu.Lock()
	defer a.mu.Unlock()
	return a.paused
}

// CancelRunning cancels queued/in-flight calls and kills child process trees.
// It is invoked at shutdown start (stdin EOF, system.shutdown, signal).
func (a *App) CancelRunning() {
	a.sessions.CancelAll()
	if a.runner != nil {
		_ = a.runner.KillAll()
	}
}

// Shutdown stops the HTTP listener, cancels calls, kills child trees, marks
// active sessions interrupted, closes the store and releases the instance lock.
func (a *App) Shutdown(ctx context.Context) {
	a.shutdownOnce.Do(func() {
		if a.retentionStop != nil {
			a.retentionStop()
		}
		a.mu.Lock()
		srv := a.httpServer
		ln := a.listener
		a.httpServer = nil
		a.listener = nil
		a.mu.Unlock()
		if srv != nil {
			sctx, cancel := context.WithTimeout(ctx, 2*time.Second)
			_ = srv.Shutdown(sctx)
			cancel()
		}
		if ln != nil {
			_ = ln.Close()
		}
		a.CancelRunning()
		if a.frp != nil {
			a.frp.Close()
		}
		if a.st != nil {
			now := a.now()
			if sessions, err := a.st.ListSessions(); err == nil {
				for _, s := range sessions {
					switch s.State {
					case session.StateCreating, session.StateActive, session.StateWaitingUser, session.StateDomainBlocked:
						s.State = session.StateInterrupted
						s.SnapshotID = ""
						s.UpdatedAt = now
						_ = a.st.UpdateSession(s)
					}
				}
			}
		}
		if a.screenshots != nil {
			a.screenshots.ClearCache()
		}
		if a.st != nil {
			_ = a.st.Close()
			a.st = nil
		}
		if a.lock != nil {
			a.lock.release()
			a.lock = nil
		}
	})
}

// ApplySettingsPatch merges raw JSON fields onto current settings, validates
// and atomically rebinds the listener when the address changes.
func (a *App) ApplySettingsPatch(params json.RawMessage) (config.Settings, *ipc.Error) {
	cur := a.CurrentSettings()
	base, _ := json.Marshal(cur)
	merged := map[string]json.RawMessage{}
	_ = json.Unmarshal(base, &merged)
	var patch map[string]json.RawMessage
	if len(strings.TrimSpace(string(params))) > 0 {
		if err := json.Unmarshal(params, &patch); err != nil {
			return cur, &ipc.Error{Code: "invalid_params", Message: "invalid settings update payload"}
		}
		for k, v := range patch {
			merged[k] = v
		}
	}
	full, err := json.Marshal(merged)
	if err != nil {
		return cur, &ipc.Error{Code: "invalid_params", Message: "failed to merge settings"}
	}
	var next config.Settings
	if err := json.Unmarshal(full, &next); err != nil {
		return cur, &ipc.Error{Code: "invalid_params", Message: "invalid settings fields: " + err.Error()}
	}
	if err := next.Validate(a.dataDir); err != nil {
		code := config.ErrorCode(err)
		if code == "" {
			code = "invalid_settings"
		}
		return cur, &ipc.Error{Code: code, Message: err.Error()}
	}
	oldAddr := cur.ListenAddr()
	newAddr := next.ListenAddr()
	// Bind the new listener first (without serving) so a bind failure leaves
	// everything untouched; persist before swapping so persistence failures
	// also roll back cleanly (no partial configuration).
	var newLn net.Listener
	var newServer *http.Server
	if newAddr != oldAddr {
		ln, err := net.Listen("tcp", newAddr)
		if err != nil {
			return cur, &ipc.Error{Code: "listen_failed", Message: "cannot bind new listen address: " + err.Error()}
		}
		newLn = ln
		newServer = &http.Server{Handler: a.mcp.Handler(), ReadHeaderTimeout: 10 * time.Second}
	}
	if err := a.persistSettings(next); err != nil {
		if newLn != nil {
			_ = newLn.Close()
		}
		return cur, &ipc.Error{Code: "store_unavailable", Message: err.Error()}
	}
	a.recorder.SetRetentionDays(next.RetentionDays)
	a.screenshots.SetMode(next.ScreenshotStorage)
	if newAddr != oldAddr {
		go func() {
			if err := newServer.Serve(newLn); err != nil && !errors.Is(err, http.ErrServerClosed) {
				fmt.Fprintf(os.Stderr, "egomcp: http serve error: %v\n", err)
			}
		}()
		a.mu.Lock()
		oldServer, oldLn := a.httpServer, a.listener
		a.httpServer = newServer
		a.listener = newLn
		a.settings = next
		a.url = accessURL(next)
		a.mu.Unlock()
		if oldServer != nil {
			sctx, cancel := context.WithTimeout(context.Background(), 2*time.Second)
			_ = oldServer.Shutdown(sctx)
			cancel()
		}
		if oldLn != nil {
			_ = oldLn.Close()
		}
	} else {
		a.mu.Lock()
		a.settings = next
		a.url = accessURL(next)
		a.mu.Unlock()
	}
	a.emitEvent("settings.updated", map[string]any{"url": accessURL(next), "local_url": localServiceURL(next), "listen_addr": next.ListenAddr()})
	a.emitEvent("service.updated", map[string]any{"url": accessURL(next), "local_url": localServiceURL(next), "listen_addr": next.ListenAddr()})
	return next, nil
}
