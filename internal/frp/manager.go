package frp

import (
	"context"
	"crypto/rand"
	"encoding/base64"
	"encoding/json"
	"fmt"
	"net"
	"os"
	"path/filepath"
	"reflect"
	"sort"
	"strconv"
	"strings"
	"sync"
	"time"

	"github.com/fatedier/frp/pkg/config/types"
	v1 "github.com/fatedier/frp/pkg/config/v1"
	"github.com/fatedier/frp/pkg/metrics/mem"
	frpserver "github.com/fatedier/frp/server"

	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

const (
	storeKey = "frp"
	// MaxEvents caps the in-memory event list shown by the desktop.
	MaxEvents = 50
)

// Runtime status values.
const (
	StatusDisabled = "disabled"
	StatusStopped  = "stopped"
	StatusStarting = "starting"
	StatusRunning  = "running"
	StatusFailed   = "failed"
)

// Options configures a Manager.
type Options struct {
	DataDir     string
	Store       *store.Store
	Now         func() time.Time
	Emit        func(name string, data any)
	RecordEvent func(eventName, paramsJSON string)
}

// EventView is one redacted lifecycle event shown in the desktop history.
type EventView struct {
	At      string `json:"at"`
	Kind    string `json:"kind"`
	Message string `json:"message"`
}

// MetricsView summarizes proxy/client counts.
type MetricsView struct {
	OnlineClients     int `json:"online_clients"`
	RegisteredProxies int `json:"registered_proxies"`
	OfflineProxies    int `json:"offline_proxies"`
}

// ProxyView is one registered/observed proxy shown in the service list.
type ProxyView struct {
	Name            string   `json:"name"`
	Type            string   `json:"type"`
	Entry           string   `json:"entry"`
	EntryAvailable  bool     `json:"entry_available"`
	Private         bool     `json:"private"`
	RemotePort      int      `json:"remote_port,omitempty"`
	Domains         []string `json:"domains,omitempty"`
	ClientID        string   `json:"client_id"`
	ClientKey       string   `json:"client_key"`
	ClientOnline    bool     `json:"client_online"`
	ClientKnown     bool     `json:"client_known"`
	State           string   `json:"state"`
	Registered      bool     `json:"registered"`
	LastStartAt     int64    `json:"last_start_at,omitempty"`
	LastCloseAt     int64    `json:"last_close_at,omitempty"`
	Conns           int64    `json:"conns"`
	TodayTrafficIn  int64    `json:"today_traffic_in"`
	TodayTrafficOut int64    `json:"today_traffic_out"`
}

// ClientView is one frpc client connection record.
type ClientView struct {
	Key              string `json:"key"`
	Name             string `json:"name"`
	User             string `json:"user,omitempty"`
	ClientID         string `json:"client_id"`
	RunID            string `json:"run_id,omitempty"`
	Hostname         string `json:"hostname,omitempty"`
	Version          string `json:"version,omitempty"`
	ClientIP         string `json:"client_ip,omitempty"`
	WireProtocol     string `json:"wire_protocol,omitempty"`
	Online           bool   `json:"online"`
	FirstConnectedAt int64  `json:"first_connected_at,omitempty"`
	LastConnectedAt  int64  `json:"last_connected_at,omitempty"`
	DisconnectedAt   int64  `json:"disconnected_at,omitempty"`
	Registered       int    `json:"registered"`
	Total            int    `json:"total"`
}

// StateView is the credential-free snapshot returned to the desktop.
type StateView struct {
	Status          string        `json:"status"`
	Running         bool          `json:"running"`
	Dirty           bool          `json:"dirty"`
	Applied         *PublicConfig `json:"applied"`
	Draft           PublicConfig  `json:"draft"`
	TokenConfigured bool          `json:"token_configured"`
	TokenMasked     string        `json:"token_masked"`
	Version         string        `json:"version,omitempty"`
	StartedAt       string        `json:"started_at,omitempty"`
	LastError       string        `json:"last_error,omitempty"`
	SnapshotAt      string        `json:"snapshot_at,omitempty"`
	Stale           bool          `json:"stale"`
	SnapshotError   string        `json:"snapshot_error,omitempty"`
	Proxies         []ProxyView   `json:"proxies"`
	Clients         []ClientView  `json:"clients"`
	Metrics         MetricsView   `json:"metrics"`
	Events          []EventView   `json:"events"`
}

type persisted struct {
	Draft   Config  `json:"draft"`
	Applied *Config `json:"applied,omitempty"`
}

type proxyMeta struct {
	entry      string
	remotePort int
	domains    []string
	private    bool
	clientKey  string
}

// Manager owns frps configuration and lifecycle. All exported methods are
// safe for concurrent use.
type Manager struct {
	mu      sync.Mutex
	dataDir string
	st      *store.Store
	now     func() time.Time
	emit    func(name string, data any)
	record  func(eventName, paramsJSON string)

	draft   Config
	applied *Config

	status      string
	lastError   string
	svc         *frpserver.Service
	logSink     *frpLogSink
	cancel      context.CancelFunc
	admin       *adminClient
	adminPort   int
	adminUser   string
	adminPass   string
	runningCfg  *Config
	startedAt   time.Time
	version     string
	proxyMeta   map[string]proxyMeta
	clientCache map[string]ClientView
	proxies     []ProxyView
	clients     []ClientView
	metrics     MetricsView
	snapshotAt  time.Time
	stale       bool
	snapshotErr string
	events      []EventView
}

// NewManager loads persisted draft/applied configuration from the store.
func NewManager(opts Options) *Manager {
	if opts.Now == nil {
		opts.Now = time.Now
	}
	m := &Manager{
		dataDir:     opts.DataDir,
		st:          opts.Store,
		now:         opts.Now,
		emit:        opts.Emit,
		record:      opts.RecordEvent,
		draft:       DefaultConfig(),
		status:      StatusDisabled,
		proxyMeta:   map[string]proxyMeta{},
		clientCache: map[string]ClientView{},
		proxies:     []ProxyView{},
		clients:     []ClientView{},
		events:      []EventView{},
	}
	if opts.Store != nil {
		if values, err := opts.Store.GetSettings(); err == nil {
			if raw, ok := values[storeKey]; ok && strings.TrimSpace(raw) != "" {
				var p persisted
				if err := json.Unmarshal([]byte(raw), &p); err == nil {
					m.draft = Normalize(p.Draft)
					if p.Applied != nil {
						a := Normalize(*p.Applied)
						m.applied = &a
						m.status = StatusStopped
					}
				} else {
					m.lastError = "已保存的 frp 配置损坏，已恢复默认草稿"
				}
			}
		}
	}
	if m.applied == nil {
		m.status = StatusDisabled
	}
	return m
}

func (m *Manager) persistLocked() *Error {
	if m.st == nil {
		return nil
	}
	raw, err := json.Marshal(persisted{Draft: m.draft, Applied: m.applied})
	if err != nil {
		return &Error{Code: "store_unavailable", Message: "序列化 frp 配置失败：" + err.Error()}
	}
	if err := m.st.SetSettings(map[string]string{storeKey: string(raw)}); err != nil {
		return &Error{Code: "store_unavailable", Message: "保存 frp 配置失败：" + err.Error()}
	}
	return nil
}

func (m *Manager) addEventLocked(kind, message string) {
	m.events = append(m.events, EventView{
		At:      m.now().UTC().Format(time.RFC3339),
		Kind:    kind,
		Message: message,
	})
	if len(m.events) > MaxEvents {
		m.events = m.events[len(m.events)-MaxEvents:]
	}
}

func (m *Manager) emitLocked(action string) {
	if m.emit == nil {
		return
	}
	m.emit("frp.updated", map[string]any{
		"action":             action,
		"status":             m.status,
		"running":            m.svc != nil,
		"online_clients":     m.metrics.OnlineClients,
		"registered_proxies": m.metrics.RegisteredProxies,
		"offline_proxies":    m.metrics.OfflineProxies,
	})
}

func (m *Manager) recordLocked(eventName, paramsJSON string) {
	if m.record != nil {
		m.record(eventName, paramsJSON)
	}
}

// Get returns the current state, refreshing the frps snapshot when running.
func (m *Manager) Get() StateView {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.svc != nil {
		m.refreshLocked()
	}
	return m.stateLocked()
}

// Refresh explicitly queries frps and returns the state (stale snapshot kept
// with stale=true on failure).
func (m *Manager) Refresh() StateView {
	return m.Get()
}

// SaveDraft validates and persists a draft without touching the running frps.
func (m *Manager) SaveDraft(in DraftInput) (StateView, *Error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	next := Normalize(Config{
		ListenHost:        in.ListenHost,
		ListenPort:        in.ListenPort,
		ProxyBindHost:     in.ProxyBindHost,
		Token:             m.draft.Token,
		TLSForce:          in.TLSForce,
		AllowedPorts:      in.AllowedPorts,
		HTTPPort:          in.HTTPPort,
		HTTPSPort:         in.HTTPSPort,
		ExternalAddresses: in.ExternalAddresses,
	})
	if err := ValidateDraft(next); err != nil {
		return m.stateLocked(), asError(err)
	}
	m.draft = next
	if perr := m.persistLocked(); perr != nil {
		return m.stateLocked(), perr
	}
	m.addEventLocked("draft_saved", "已保存配置草稿（运行配置不变）")
	m.emitLocked("save_draft")
	return m.stateLocked(), nil
}

// DiscardDraft reverts the draft to the last applied config (or defaults).
func (m *Manager) DiscardDraft() (StateView, *Error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.applied != nil {
		m.draft = Normalize(*m.applied)
	} else {
		m.draft = Normalize(DefaultConfig())
	}
	if perr := m.persistLocked(); perr != nil {
		return m.stateLocked(), perr
	}
	m.addEventLocked("draft_discarded", "已还原配置草稿")
	m.emitLocked("discard_draft")
	return m.stateLocked(), nil
}

// GenerateToken creates a new frps auth token in the draft and returns it once.
func (m *Manager) GenerateToken() (StateView, string, *Error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	token, err := GenerateToken()
	if err != nil {
		return m.stateLocked(), "", &Error{Code: "internal_error", Message: "生成接入令牌失败：" + err.Error()}
	}
	m.draft.Token = token
	if perr := m.persistLocked(); perr != nil {
		return m.stateLocked(), "", perr
	}
	m.addEventLocked("token_generated", "已生成新的 frpc 接入令牌（仅展示一次，已写入草稿）")
	m.recordLocked("frp.token_generated", `{"actor":"local_user"}`)
	m.emitLocked("generate_token")
	return m.stateLocked(), token, nil
}

// Start starts frps with the last applied configuration.
func (m *Manager) Start() (StateView, *Error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.svc != nil {
		m.refreshLocked()
		return m.stateLocked(), nil
	}
	if m.applied == nil {
		return m.stateLocked(), &Error{Code: "frp_not_configured", Message: "尚未应用 frps 配置，请先完成配置并校验"}
	}
	if ferr := m.startWithLocked(*m.applied); ferr != nil {
		return m.stateLocked(), ferr
	}
	m.addEventLocked("started", fmt.Sprintf("frps 已启动，接入监听 %s", net.JoinHostPort(m.runningCfg.ListenHost, strconv.Itoa(m.runningCfg.ListenPort))))
	m.recordLocked("frp.started", m.eventParamsLocked("start"))
	m.emitLocked("start")
	return m.stateLocked(), nil
}

// Stop stops the running frps server.
func (m *Manager) Stop() (StateView, *Error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.svc == nil {
		return m.stateLocked(), nil
	}
	m.stopLocked(true)
	m.addEventLocked("stopped", "frps 已停止，客户端无法接入")
	m.recordLocked("frp.stopped", m.eventParamsLocked("stop"))
	m.emitLocked("stop")
	return m.stateLocked(), nil
}

// Restart stops and starts frps with the applied configuration.
func (m *Manager) Restart() (StateView, *Error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.applied == nil {
		return m.stateLocked(), &Error{Code: "frp_not_configured", Message: "尚未应用 frps 配置，无法重启"}
	}
	if m.svc != nil {
		m.stopLocked(false)
	}
	if ferr := m.startWithLocked(*m.applied); ferr != nil {
		return m.stateLocked(), ferr
	}
	m.addEventLocked("restarted", fmt.Sprintf("frps 已按当前配置重启，接入监听 %s", net.JoinHostPort(m.runningCfg.ListenHost, strconv.Itoa(m.runningCfg.ListenPort))))
	m.recordLocked("frp.restarted", m.eventParamsLocked("restart"))
	m.emitLocked("restart")
	return m.stateLocked(), nil
}

// Apply validates the draft and makes it the applied configuration. When frps
// is running it is restarted with the new configuration; with start=true a
// stopped server is started after applying.
func (m *Manager) Apply(in DraftInput, start bool) (StateView, *Error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.applyLocked(in, start)
}

// ApplyDraft applies the currently saved draft configuration.
func (m *Manager) ApplyDraft(start bool) (StateView, *Error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	return m.applyLocked(DraftInputFromConfig(m.draft), start)
}

// DraftInputFromConfig converts cfg into an editable draft input (token excluded).
func DraftInputFromConfig(cfg Config) DraftInput {
	return DraftInput{
		ListenHost:        cfg.ListenHost,
		ListenPort:        cfg.ListenPort,
		ProxyBindHost:     cfg.ProxyBindHost,
		TLSForce:          cfg.TLSForce,
		AllowedPorts:      cfg.AllowedPorts,
		HTTPPort:          cfg.HTTPPort,
		HTTPSPort:         cfg.HTTPSPort,
		ExternalAddresses: cfg.ExternalAddresses,
	}
}

func (m *Manager) applyLocked(in DraftInput, start bool) (StateView, *Error) {
	next := Normalize(Config{
		ListenHost:        in.ListenHost,
		ListenPort:        in.ListenPort,
		ProxyBindHost:     in.ProxyBindHost,
		Token:             m.draft.Token,
		TLSForce:          in.TLSForce,
		AllowedPorts:      in.AllowedPorts,
		HTTPPort:          in.HTTPPort,
		HTTPSPort:         in.HTTPSPort,
		ExternalAddresses: in.ExternalAddresses,
	})
	if err := ValidateApplied(next); err != nil {
		return m.stateLocked(), asError(err)
	}
	if err := CheckLocalHost(next.ListenHost); err != nil {
		return m.stateLocked(), &Error{Code: "frp_listen_host_unavailable", Field: "listen_host", Message: fmt.Sprintf("frps 接入监听地址 %s 不属于本机网卡：%s", next.ListenHost, err)}
	}
	if err := CheckLocalHost(next.ProxyBindHost); err != nil {
		return m.stateLocked(), &Error{Code: "frp_listen_host_unavailable", Field: "proxy_bind_host", Message: fmt.Sprintf("代理监听地址 %s 不属于本机网卡：%s", next.ProxyBindHost, err)}
	}
	wasRunning := m.svc != nil
	sameAsRunning := wasRunning && m.runningCfg != nil && reflect.DeepEqual(next, *m.runningCfg)
	if sameAsRunning {
		if perr := m.setAppliedLocked(next, start); perr != nil {
			return m.stateLocked(), perr
		}
		m.emitLocked("apply")
		return m.stateLocked(), nil
	}
	if wasRunning {
		old := *m.applied
		m.stopLocked(false)
		m.draft = next
		if ferr := m.startWithLocked(next); ferr != nil {
			// Keep the new draft for editing and the previous applied config as
			// the last usable configuration for recovery. Preserve the field
			// that startWithLocked identified (e.g. listen_port when the new
			// access listen port is occupied) so the desktop can place the
			// reason inline under the offending control.
			m.applied = &old
			m.status = StatusFailed
			_ = m.persistLocked()
			m.addEventLocked("apply_failed", "应用新配置失败："+m.lastError)
			m.recordLocked("frp.apply_failed", m.eventParamsLocked("apply_failed"))
			m.emitLocked("apply_failed")
			return m.stateLocked(), &Error{Code: "frp_apply_failed", Field: ferr.Field, Message: "应用配置并重启 frps 失败：" + m.lastError + "；已保留草稿，可恢复上次可用配置并启动"}
		}
		m.applied = &next
		m.draft = next
		if perr := m.persistLocked(); perr != nil {
			return m.stateLocked(), perr
		}
		m.addEventLocked("applied", fmt.Sprintf("已应用新配置并重启 frps，接入监听 %s", net.JoinHostPort(next.ListenHost, strconv.Itoa(next.ListenPort))))
		m.recordLocked("frp.applied", m.eventParamsLocked("apply"))
		m.emitLocked("apply")
		return m.stateLocked(), nil
	}
	// Not running: check bind availability before persisting the applied config.
	if cerr := checkPortsAvailable(next); cerr != nil {
		return m.stateLocked(), cerr
	}
	m.applied = &next
	m.draft = next
	m.status = StatusStopped
	m.lastError = ""
	if perr := m.persistLocked(); perr != nil {
		return m.stateLocked(), perr
	}
	m.addEventLocked("applied", fmt.Sprintf("已校验并应用配置，接入监听 %s", net.JoinHostPort(next.ListenHost, strconv.Itoa(next.ListenPort))))
	m.recordLocked("frp.applied", m.eventParamsLocked("apply"))
	if start {
		if ferr := m.startWithLocked(next); ferr != nil {
			m.status = StatusFailed
			_ = m.persistLocked()
			m.addEventLocked("start_failed", "启动 frps 失败："+m.lastError)
			m.recordLocked("frp.start_failed", m.eventParamsLocked("start_failed"))
			m.emitLocked("apply_failed")
			return m.stateLocked(), &Error{Code: "frp_start_failed", Field: ferr.Field, Message: "配置已应用，但启动 frps 失败：" + m.lastError}
		}
		m.addEventLocked("started", fmt.Sprintf("frps 已启动，接入监听 %s", net.JoinHostPort(next.ListenHost, strconv.Itoa(next.ListenPort))))
		m.recordLocked("frp.started", m.eventParamsLocked("start"))
	}
	m.emitLocked("apply")
	return m.stateLocked(), nil
}

func (m *Manager) setAppliedLocked(next Config, start bool) *Error {
	m.applied = &next
	m.draft = next
	if perr := m.persistLocked(); perr != nil {
		return perr
	}
	if m.svc != nil {
		return nil
	}
	if start {
		if ferr := m.startWithLocked(next); ferr != nil {
			m.status = StatusFailed
			m.addEventLocked("start_failed", "启动 frps 失败："+m.lastError)
			m.recordLocked("frp.start_failed", m.eventParamsLocked("start_failed"))
			m.emitLocked("apply_failed")
			return &Error{Code: "frp_start_failed", Field: ferr.Field, Message: "配置已应用，但启动 frps 失败：" + m.lastError}
		}
		m.addEventLocked("started", fmt.Sprintf("frps 已启动，接入监听 %s", net.JoinHostPort(next.ListenHost, strconv.Itoa(next.ListenPort))))
		m.recordLocked("frp.started", m.eventParamsLocked("start"))
	} else {
		m.status = StatusStopped
		m.lastError = ""
	}
	return nil
}

// RestoreAndStart reverts the draft to the last applied (usable) config and
// starts frps with it. It is the recovery action offered after a failed apply.
func (m *Manager) RestoreAndStart() (StateView, *Error) {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.applied == nil {
		return m.stateLocked(), &Error{Code: "frp_not_configured", Message: "没有可恢复的上次可用配置"}
	}
	m.draft = Normalize(*m.applied)
	if m.svc != nil {
		if perr := m.persistLocked(); perr != nil {
			return m.stateLocked(), perr
		}
		return m.stateLocked(), nil
	}
	m.addEventLocked("draft_discarded", "已恢复上次可用配置为草稿")
	if ferr := m.startWithLocked(*m.applied); ferr != nil {
		m.status = StatusFailed
		_ = m.persistLocked()
		m.recordLocked("frp.start_failed", m.eventParamsLocked("restore_and_start"))
		m.emitLocked("restore_failed")
		return m.stateLocked(), &Error{Code: "frp_start_failed", Field: ferr.Field, Message: "恢复上次可用配置并启动失败：" + m.lastError}
	}
	if perr := m.persistLocked(); perr != nil {
		return m.stateLocked(), perr
	}
	m.addEventLocked("started", fmt.Sprintf("已恢复上次可用配置并启动 frps，接入监听 %s", net.JoinHostPort(m.applied.ListenHost, strconv.Itoa(m.applied.ListenPort))))
	m.recordLocked("frp.started", m.eventParamsLocked("restore_and_start"))
	m.emitLocked("restore_and_start")
	return m.stateLocked(), nil
}

// Close stops frps during sidecar shutdown.
func (m *Manager) Close() {
	m.mu.Lock()
	defer m.mu.Unlock()
	if m.svc != nil {
		m.stopLocked(false)
	}
	// Always detach/close the log file so the data directory can be removed
	// on Windows even if the manager never reached running state.
	m.closeFRPLogLocked()
}

// startWithLocked starts frps with cfg; caller must validate and hold m.mu.
func (m *Manager) startWithLocked(cfg Config) *Error {
	if cerr := checkPortsAvailable(cfg); cerr != nil {
		// No frps instance is running at this point (callers stop first), so
		// a bind conflict here identifies the exact occupied port field.
		return m.failStartLockedWithField(cerr.Field, "frps 启动失败："+cerr.Message)
	}
	m.status = StatusStarting
	logDir := filepath.Join(m.dataDir, "logs")
	if err := os.MkdirAll(logDir, 0o700); err != nil {
		return m.failStartLocked("无法创建 frps 日志目录：" + err.Error())
	}
	logPath := filepath.Join(logDir, "frps.log")
	// frp's default logger writes to stdout, which is the IPC channel. Route
	// its logs to a file before building the service, keeping ownership of
	// the file so it can be closed when frps stops.
	m.openFRPLogLocked(logPath)

	adminPort, err := freeLocalPort()
	if err != nil {
		return m.failStartLocked("无法分配管理端口：" + err.Error())
	}
	adminUser := "egomcp"
	adminPass, err := randomSecret()
	if err != nil {
		return m.failStartLocked("无法生成管理凭据：" + err.Error())
	}
	svrCfg, err := buildServerConfig(cfg, logPath, adminPort, adminUser, adminPass)
	if err != nil {
		return m.failStartLocked("frps 配置无效：" + err.Error())
	}
	svc, err := frpserver.NewService(svrCfg)
	if err != nil {
		return m.failStartLocked("frps 启动失败：" + sanitizeAdminError(err))
	}
	// frp keeps proxy statistics in a process-global in-memory store. Clear
	// offline history left over from previous runs so a restart starts clean.
	mem.StatsCollector.ClearOfflineProxies()
	ctx, cancel := context.WithCancel(context.Background())
	startedAt := m.now()
	m.svc = svc
	m.cancel = cancel
	m.adminPort = adminPort
	m.adminUser = adminUser
	m.adminPass = adminPass
	m.admin = newAdminClient(adminPort, adminUser, adminPass)
	m.startedAt = startedAt
	m.runningCfg = &cfg
	m.proxyMeta = map[string]proxyMeta{}
	m.clientCache = map[string]ClientView{}
	m.proxies = []ProxyView{}
	m.clients = []ClientView{}
	m.metrics = MetricsView{}
	m.snapshotAt = time.Time{}
	m.stale = false
	m.snapshotErr = ""
	m.version = ""
	m.lastError = ""
	m.status = StatusRunning
	go svc.Run(ctx)
	// Give the dashboard goroutine a moment to start serving; the listener is
	// already bound by NewService so this normally succeeds immediately.
	adminReady := false
	for i := 0; i < 40; i++ {
		if info, err := m.admin.systemInfo(); err == nil {
			m.version = info.Version
			adminReady = true
			break
		}
		time.Sleep(25 * time.Millisecond)
	}
	if !adminReady {
		return m.failStartLocked("frps 管理接口未就绪，无法确认服务状态")
	}
	m.refreshLocked()
	return nil
}

func (m *Manager) failStartLocked(message string) *Error {
	return m.failStartLockedWithField("", message)
}

func (m *Manager) failStartLockedWithField(field, message string) *Error {
	m.status = StatusFailed
	m.lastError = message
	if m.svc != nil {
		if m.cancel != nil {
			m.cancel()
		}
		_ = m.svc.Close()
	}
	m.closeFRPLogLocked()
	m.svc = nil
	m.cancel = nil
	m.admin = nil
	m.runningCfg = nil
	m.version = ""
	m.addEventLocked("start_failed", message)
	m.emitLocked("start_failed")
	return &Error{Code: "frp_start_failed", Field: field, Message: message}
}

func (m *Manager) stopLocked(emit bool) {
	if m.svc == nil {
		return
	}
	if m.cancel != nil {
		m.cancel()
	}
	_ = m.svc.Close()
	m.closeFRPLogLocked()
	m.svc = nil
	m.cancel = nil
	m.admin = nil
	m.adminPort = 0
	m.adminPass = ""
	m.runningCfg = nil
	m.version = ""
	m.startedAt = time.Time{}
	m.snapshotAt = time.Time{}
	m.stale = false
	m.snapshotErr = ""
	m.proxies = []ProxyView{}
	m.clients = []ClientView{}
	m.metrics = MetricsView{}
	m.proxyMeta = map[string]proxyMeta{}
	m.clientCache = map[string]ClientView{}
	if m.applied != nil {
		m.status = StatusStopped
	} else {
		m.status = StatusDisabled
	}
	m.lastError = ""
	if emit {
		m.emitLocked("state_changed")
	}
}

func (m *Manager) eventParamsLocked(action string) string {
	data := map[string]any{"actor": "local_user", "action": action}
	if m.runningCfg != nil {
		data["listen_host"] = m.runningCfg.ListenHost
		data["listen_port"] = m.runningCfg.ListenPort
		data["tls_force"] = m.runningCfg.TLSForce
		data["external_address_count"] = len(EffectiveAddresses(m.runningCfg))
	} else if m.applied != nil {
		data["listen_host"] = m.applied.ListenHost
		data["listen_port"] = m.applied.ListenPort
		data["external_address_count"] = len(EffectiveAddresses(m.applied))
	}
	raw, _ := json.Marshal(data)
	return string(raw)
}

func (m *Manager) stateLocked() StateView {
	proxies := make([]ProxyView, len(m.proxies))
	copy(proxies, m.proxies)
	clients := make([]ClientView, len(m.clients))
	copy(clients, m.clients)
	events := make([]EventView, len(m.events))
	copy(events, m.events)
	var applied *PublicConfig
	if m.applied != nil {
		p := m.applied.Public()
		applied = &p
	}
	st := StateView{
		Status:          m.status,
		Running:         m.svc != nil,
		Applied:         applied,
		Draft:           m.draft.Public(),
		TokenConfigured: TokenConfigured(m.draft.Token),
		TokenMasked:     MaskToken(m.draft.Token),
		Version:         m.version,
		LastError:       m.lastError,
		Stale:           m.stale,
		SnapshotError:   m.snapshotErr,
		Proxies:         proxies,
		Clients:         clients,
		Metrics:         m.metrics,
		Events:          events,
	}
	if m.applied != nil {
		st.Dirty = !reflect.DeepEqual(Normalize(m.draft), Normalize(*m.applied))
	}
	if !m.startedAt.IsZero() {
		st.StartedAt = m.startedAt.UTC().Format(time.RFC3339)
	}
	if !m.snapshotAt.IsZero() {
		st.SnapshotAt = m.snapshotAt.UTC().Format(time.RFC3339)
	}
	return st
}

// refreshLocked queries the loopback frps admin API and updates the cached
// snapshot; on failure the previous snapshot is kept and marked stale.
func (m *Manager) refreshLocked() {
	if m.admin == nil || m.svc == nil || m.runningCfg == nil {
		return
	}
	info, err := m.admin.systemInfo()
	if err != nil {
		m.stale = true
		m.snapshotErr = sanitizeAdminError(err)
		return
	}
	clientItems, err := m.admin.listClients()
	if err != nil {
		m.stale = true
		m.snapshotErr = sanitizeAdminError(err)
		return
	}
	proxyItems, err := m.admin.listProxies()
	if err != nil {
		m.stale = true
		m.snapshotErr = sanitizeAdminError(err)
		return
	}
	cfg := *m.runningCfg
	startUnix := m.startedAt.Unix()
	nowUnix := m.now().Unix()
	clients := make([]ClientView, 0, len(clientItems))
	seenCache := map[string]bool{}
	for _, c := range clientItems {
		name := strings.TrimSpace(c.Hostname)
		if name == "" {
			name = strings.TrimSpace(c.ClientID)
		}
		if name == "" {
			name = strings.TrimSpace(c.RunID)
		}
		if name == "" {
			name = strings.TrimSpace(c.Key)
		}
		view := ClientView{
			Key:              c.Key,
			Name:             name,
			User:             c.User,
			ClientID:         c.ClientID,
			RunID:            c.RunID,
			Hostname:         c.Hostname,
			Version:          c.Version,
			ClientIP:         c.ClientIP,
			WireProtocol:     c.WireProtocol,
			Online:           c.Online,
			FirstConnectedAt: c.FirstConnectedAt,
			LastConnectedAt:  c.LastConnectedAt,
			DisconnectedAt:   c.DisconnectedAt,
		}
		// A new frps service has a fresh registry; drop any offline record
		// that predates this run just in case.
		if !view.Online && view.DisconnectedAt > 0 && view.DisconnectedAt < startUnix {
			continue
		}
		ck := clientCacheKey(c)
		seenCache[ck] = true
		clients = append(clients, view)
		cached := view
		cached.Total = 0
		cached.Registered = 0
		m.clientCache[ck] = cached
	}
	// frp removes clients without an explicit clientID from its registry on
	// disconnect. Keep the last observed metadata for this run so disconnected
	// clients stay visible as offline until the next restart.
	if len(m.clientCache) > 0 {
		keys := make([]string, 0, len(m.clientCache))
		for k := range m.clientCache {
			keys = append(keys, k)
		}
		sort.Strings(keys)
		for _, ck := range keys {
			if seenCache[ck] {
				continue
			}
			cv := m.clientCache[ck]
			if cv.Online {
				cv.Online = false
				cv.Registered = 0
				cv.Total = 0
				if cv.DisconnectedAt == 0 {
					cv.DisconnectedAt = nowUnix
				}
				m.clientCache[ck] = cv
			}
			clients = append(clients, cv)
		}
	}
	clientByKey := map[string]ClientView{}
	clientPairIdx := map[string]int{}
	for i := range clients {
		clientByKey[clients[i].Key] = clients[i]
		if clients[i].ClientID != "" {
			clientByKey[composeClientKey(clients[i].User, clients[i].ClientID)] = clients[i]
			clientPairIdx[clients[i].User+"\x00"+clients[i].ClientID] = i
		}
	}
	proxies := make([]ProxyView, 0, len(proxyItems))
	onlineClients := 0
	for i := range clients {
		if clients[i].Online {
			onlineClients++
		}
	}
	for _, p := range proxyItems {
		typ := strings.ToLower(p.Spec.Type)
		online := p.Status.State == "online"
		if !online {
			// Offline history is kept only for this frps run; a restart clears it.
			// Stale entries from previous runs are cleared at startup; anything
			// closed before this run's start second is also skipped defensively.
			if p.Status.LastCloseAt == 0 || p.Status.LastCloseAt < startUnix {
				continue
			}
		}
		meta, knownMeta := m.proxyMeta[p.Name]
		entry := meta.entry
		remotePort := meta.remotePort
		domains := meta.domains
		private := meta.private
		if online {
			newMeta := deriveProxyMeta(typ, p, cfg)
			m.proxyMeta[p.Name] = newMeta
			meta = newMeta
			entry = newMeta.entry
			remotePort = newMeta.remotePort
			domains = newMeta.domains
			private = newMeta.private
		} else if !knownMeta {
			// Never observed online in this run: derive what we can.
			derived := deriveProxyMeta(typ, p, cfg)
			if derived.entry == "" {
				entry = ""
			}
			private = derived.private
			domains = derived.domains
		}
		clientKey := composeClientKey(p.User, p.ClientID)
		matchedIdx := -1
		if idx, ok := clientPairIdx[p.User+"\x00"+p.ClientID]; ok {
			matchedIdx = idx
		} else if client, ok := clientByKey[clientKey]; ok {
			for i := range clients {
				if clients[i].Key == client.Key {
					matchedIdx = i
					break
				}
			}
		}
		clientKnown := matchedIdx >= 0
		clientOnline := false
		if clientKnown {
			clientKey = clients[matchedIdx].Key
			clientOnline = clients[matchedIdx].Online
			clients[matchedIdx].Total++
			if online {
				clients[matchedIdx].Registered++
			}
		}
		view := ProxyView{
			Name:            p.Name,
			Type:            typ,
			Entry:           entry,
			EntryAvailable:  entry != "" && online && !private,
			Private:         private,
			RemotePort:      remotePort,
			Domains:         domains,
			ClientID:        p.ClientID,
			ClientKey:       clientKey,
			ClientOnline:    clientOnline,
			ClientKnown:     clientKnown,
			State:           "offline",
			Registered:      online,
			LastStartAt:     p.Status.LastStartAt,
			LastCloseAt:     p.Status.LastCloseAt,
			Conns:           p.Status.CurConns,
			TodayTrafficIn:  p.Status.TodayTrafficIn,
			TodayTrafficOut: p.Status.TodayTrafficOut,
		}
		if online {
			view.State = "online"
		}
		proxies = append(proxies, view)
	}
	sort.SliceStable(clients, func(i, j int) bool {
		if clients[i].Online != clients[j].Online {
			return clients[i].Online
		}
		return clients[i].Name < clients[j].Name
	})
	sort.SliceStable(proxies, func(i, j int) bool { return proxies[i].Name < proxies[j].Name })
	registered := 0
	offline := 0
	for _, p := range proxies {
		if p.Registered {
			registered++
		} else {
			offline++
		}
	}
	m.clients = clients
	m.proxies = proxies
	m.metrics = MetricsView{
		OnlineClients:     onlineClients,
		RegisteredProxies: registered,
		OfflineProxies:    offline,
	}
	if info.Version != "" {
		m.version = info.Version
	}
	m.snapshotAt = m.now()
	m.stale = false
	m.snapshotErr = ""
}

func composeClientKey(user, clientID string) string {
	switch {
	case user == "":
		return clientID
	case clientID == "":
		return user
	default:
		return user + "." + clientID
	}
}

// clientCacheKey picks a stable identity for the offline-client cache. An
// explicit clientID is stable across reconnects and wins. When no clientID is
// configured frps uses the per-connection runID as the effective clientID
// (and keeps it on that client's proxy stats), so key the cache by runID as
// well. Never fall back to hostname for those clients: multiple frpc instances
// on one host share a hostname and would overwrite each other's cache entry.
func clientCacheKey(c adminClientItem) string {
	if c.ClientID != "" && c.ClientID != c.RunID {
		return "id:" + c.User + "\x00" + c.ClientID
	}
	if c.RunID != "" {
		return "run:" + c.User + "\x00" + c.RunID
	}
	if c.ClientID != "" {
		return "run:" + c.User + "\x00" + c.ClientID
	}
	if key := strings.TrimSpace(c.Key); key != "" {
		return "key:" + c.User + "\x00" + key
	}
	return "host:" + c.User + "\x00" + strings.TrimSpace(c.Hostname)
}

func deriveProxyMeta(typ string, p adminProxyItem, cfg Config) proxyMeta {
	meta := proxyMeta{private: false}
	bindHost := cfg.ProxyBindHost
	if bindHost == "" {
		bindHost = cfg.ListenHost
	}
	switch typ {
	case "tcp", "udp":
		if p.Spec.TCP != nil && p.Spec.TCP.RemotePort != nil {
			meta.remotePort = *p.Spec.TCP.RemotePort
		} else if p.Spec.UDP != nil && p.Spec.UDP.RemotePort != nil {
			meta.remotePort = *p.Spec.UDP.RemotePort
		}
		if meta.remotePort > 0 {
			meta.entry = net.JoinHostPort(bindHost, strconv.Itoa(meta.remotePort))
		}
	case "http":
		host := ""
		var domains []string
		port := cfg.HTTPPort
		if p.Spec.HTTP != nil {
			domains = append(domains, p.Spec.HTTP.CustomDomains...)
			host = strings.TrimSpace(p.Spec.HTTP.Subdomain)
		}
		if len(domains) > 0 {
			host = domains[0]
		}
		meta.domains = domains
		if host != "" && port > 0 {
			meta.entry = net.JoinHostPort(host, strconv.Itoa(port))
		} else if host != "" {
			meta.entry = host
		}
	case "https":
		host := ""
		var domains []string
		port := cfg.HTTPSPort
		if p.Spec.HTTPS != nil {
			domains = append(domains, p.Spec.HTTPS.CustomDomains...)
			host = strings.TrimSpace(p.Spec.HTTPS.Subdomain)
		}
		if len(domains) > 0 {
			host = domains[0]
		}
		meta.domains = domains
		if host != "" && port > 0 {
			meta.entry = net.JoinHostPort(host, strconv.Itoa(port))
		} else if host != "" {
			meta.entry = host
		}
	default:
		// stcp/sudp/xtcp are private proxies without a public entry.
		meta.private = typ == "stcp" || typ == "sudp" || typ == "xtcp"
	}
	return meta
}

func buildServerConfig(cfg Config, logPath string, adminPort int, adminUser, adminPass string) (*v1.ServerConfig, error) {
	allowPorts, err := types.NewPortsRangeSliceFromString(cfg.AllowedPorts)
	if err != nil {
		return nil, err
	}
	c := &v1.ServerConfig{
		BindAddr:       cfg.ListenHost,
		BindPort:       cfg.ListenPort,
		ProxyBindAddr:  cfg.ProxyBindHost,
		VhostHTTPPort:  cfg.HTTPPort,
		VhostHTTPSPort: cfg.HTTPSPort,
		AllowPorts:     allowPorts,
		Auth: v1.AuthServerConfig{
			Method: "token",
			Token:  cfg.Token,
		},
		Transport: v1.ServerTransportConfig{
			TLS: v1.TLSServerConfig{Force: cfg.TLSForce},
		},
		Log: v1.LogConfig{
			To:                logPath,
			Level:             "info",
			MaxDays:           7,
			DisablePrintColor: true,
		},
		WebServer: v1.WebServerConfig{
			Addr:     "127.0.0.1",
			Port:     adminPort,
			User:     adminUser,
			Password: adminPass,
		},
	}
	if err := c.Complete(); err != nil {
		return nil, err
	}
	return c, nil
}

func freeLocalPort() (int, error) {
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		return 0, err
	}
	defer ln.Close()
	return ln.Addr().(*net.TCPAddr).Port, nil
}

func randomSecret() (string, error) {
	b := make([]byte, 18)
	if _, err := rand.Read(b); err != nil {
		return "", err
	}
	return base64.RawURLEncoding.EncodeToString(b), nil
}

func checkPortsAvailable(cfg Config) *Error {
	proxyHost := cfg.ProxyBindHost
	if proxyHost == "" {
		proxyHost = cfg.ListenHost
	}
	checks := []struct {
		field string
		host  string
		port  int
	}{{"listen_port", cfg.ListenHost, cfg.ListenPort}}
	if cfg.HTTPPort > 0 {
		checks = append(checks, struct {
			field string
			host  string
			port  int
		}{"http_port", proxyHost, cfg.HTTPPort})
	}
	if cfg.HTTPSPort > 0 {
		checks = append(checks, struct {
			field string
			host  string
			port  int
		}{"https_port", proxyHost, cfg.HTTPSPort})
	}
	for _, c := range checks {
		addr := net.JoinHostPort(c.host, strconv.Itoa(c.port))
		ln, err := net.Listen("tcp", addr)
		if err != nil {
			return &Error{Code: "frp_port_in_use", Field: c.field, Message: fmt.Sprintf("监听端口 %s（%s）已被占用：%v", c.field, addr, err)}
		}
		_ = ln.Close()
	}
	return nil
}

func asError(err error) *Error {
	if err == nil {
		return nil
	}
	if fe, ok := err.(*Error); ok {
		return fe
	}
	return &Error{Code: "invalid_frp_config", Message: err.Error()}
}
