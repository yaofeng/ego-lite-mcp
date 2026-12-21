package frp

import (
	"context"
	"encoding/json"
	"fmt"
	"io"
	"net"
	"os"
	"path/filepath"
	"strconv"
	"strings"
	"testing"
	"time"

	frpclient "github.com/fatedier/frp/client"
	frpconfig "github.com/fatedier/frp/pkg/config"
	"github.com/fatedier/frp/pkg/config/source"

	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

func TestConfigValidation(t *testing.T) {
	cfg := DefaultConfig()
	if err := ValidateDraft(cfg); err != nil {
		t.Fatalf("default draft must be valid: %v", err)
	}
	if err := ValidateApplied(cfg); err == nil || err.(*Error).Code != "frp_token_required" || err.(*Error).Field != "token" {
		t.Fatalf("missing token err = %v", err)
	}
	cfg.Token = "egofrp_test"
	if err := ValidateApplied(cfg); err == nil || err.(*Error).Code != "frp_allowed_ports_required" {
		t.Fatalf("missing allowed ports err = %v", err)
	}
	cfg.AllowedPorts = "6000-6100"
	if err := ValidateApplied(cfg); err != nil {
		t.Fatalf("complete config rejected: %v", err)
	}

	wild := cfg
	wild.ListenHost = "0.0.0.0"
	if err := ValidateDraft(wild); err == nil || err.(*Error).Code != "invalid_frp_listen_host" {
		t.Errorf("wildcard listen host must be rejected: %v", err)
	}
	conflict := cfg
	conflict.HTTPPort = conflict.ListenPort
	if err := ValidateDraft(conflict); err == nil || err.(*Error).Code != "frp_port_conflict" {
		t.Errorf("listen/http port conflict must be rejected: %v", err)
	}
	allowedConflict := cfg
	allowedConflict.AllowedPorts = "6999-7001"
	if err := ValidateDraft(allowedConflict); err == nil || err.(*Error).Code != "frp_port_conflict" || err.(*Error).Field != "allowed_ports" {
		t.Errorf("allowed ports covering listen port must be rejected: %v", err)
	}
	badRange := cfg
	badRange.AllowedPorts = "6100-6000"
	if err := ValidateDraft(badRange); err == nil || err.(*Error).Code != "invalid_frp_allowed_ports" {
		t.Errorf("reversed port range must be rejected: %v", err)
	}

	withAddrs := cfg
	withAddrs.ExternalAddresses = []ExternalAddress{
		{Label: "公网 A", Host: "203.0.113.10", Port: 7000, Enabled: true},
		{Label: "域名 B", Host: "frp.example.com", Port: 7443, Enabled: false},
	}
	if err := ValidateDraft(withAddrs); err != nil {
		t.Fatalf("multiple external addresses rejected: %v", err)
	}
	dup := withAddrs
	dup.ExternalAddresses = []ExternalAddress{
		{Host: "203.0.113.10", Port: 7000, Enabled: true},
		{Host: "203.0.113.10", Port: 7000, Enabled: true},
	}
	if err := ValidateDraft(dup); err == nil || err.(*Error).Code != "invalid_frp_external_address" {
		t.Errorf("duplicate external address must be rejected: %v", err)
	}
	scheme := withAddrs
	scheme.ExternalAddresses = []ExternalAddress{{Host: "http://frp.example.com", Port: 7000, Enabled: true}}
	if err := ValidateDraft(scheme); err == nil || err.(*Error).Code != "invalid_frp_external_address" {
		t.Errorf("external address with scheme must be rejected: %v", err)
	}
	badPort := withAddrs
	badPort.ExternalAddresses = []ExternalAddress{{Host: "frp.example.com", Port: 70000, Enabled: true}}
	if err := ValidateDraft(badPort); err == nil || err.(*Error).Code != "invalid_frp_external_address" {
		t.Errorf("external address with invalid port must be rejected: %v", err)
	}

	norm := Normalize(withAddrs)
	for i, a := range norm.ExternalAddresses {
		if !strings.HasPrefix(a.ID, "addr_") {
			t.Errorf("address %d missing generated id: %+v", i, a)
		}
	}
	if got := EffectiveAddresses(&norm); len(got) != 1 || got[0].Label != "公网 A" {
		t.Errorf("effective addresses = %+v", got)
	}
	if got := EffectiveAddresses(nil); len(got) != 0 {
		t.Errorf("effective addresses(nil) = %+v", got)
	}

	ports, err := NormalizeAllowedPorts(" 6000-6002 , 6100 ")
	if err != nil || ports != "6000-6002,6100" {
		t.Errorf("normalize allowed ports = %q, %v", ports, err)
	}
	for _, bad := range []string{"", "abc", "1-", "0-10", "10-5", "1-2-3", "6000,,6100"} {
		if _, err := NormalizeAllowedPorts(bad); err == nil {
			t.Errorf("allowed ports %q must be rejected", bad)
		}
	}
}

func TestTokenHelpers(t *testing.T) {
	tok, err := GenerateToken()
	if err != nil {
		t.Fatalf("generate: %v", err)
	}
	if !IsValidTokenShape(tok) {
		t.Fatalf("token shape invalid: %q", tok)
	}
	tok2, _ := GenerateToken()
	if tok == tok2 {
		t.Fatalf("tokens must be unique")
	}
	if TokenConfigured("") || !TokenConfigured(tok) {
		t.Errorf("TokenConfigured mismatch")
	}
	if MaskToken("") != "" || MaskToken(tok) != MaskedToken {
		t.Errorf("MaskToken mismatch: %q", MaskToken(tok))
	}
	if strings.Contains(MaskToken(tok), tok) {
		t.Errorf("mask must not contain token")
	}
	if IsValidTokenShape("egomcp_abc") || IsValidTokenShape("egofrp_short") {
		t.Errorf("invalid shapes accepted")
	}
}

func newTestManager(t *testing.T, dir string, st *store.Store) *Manager {
	t.Helper()
	m := NewManager(Options{DataDir: dir, Store: st})
	t.Cleanup(m.Close)
	return m
}

func TestManagerDraftAppliedLifecycle(t *testing.T) {
	dir := t.TempDir()
	st, err := store.Open(filepath.Join(dir, "state.db"))
	if err != nil {
		t.Fatalf("store: %v", err)
	}
	defer st.Close()
	m := newTestManager(t, dir, st)
	state := m.Get()
	if state.Status != StatusDisabled || state.Running || state.Dirty || state.TokenConfigured || state.TokenMasked != "" {
		t.Fatalf("fresh state = %+v", state)
	}
	if state.Applied != nil {
		t.Errorf("fresh applied must be nil")
	}
	if info := m.AccessInfo(true); info.OK || info.Code != "frp_not_configured" {
		t.Errorf("access info before configure = %+v", info)
	}

	listenPort := freePort(t)
	input := DraftInput{
		ListenHost: "127.0.0.1", ListenPort: listenPort, ProxyBindHost: "127.0.0.1",
		TLSForce: true, AllowedPorts: "6000-6100",
		ExternalAddresses: []ExternalAddress{
			{ID: "addr_a", Label: "公网 A", Host: "203.0.113.10", Port: listenPort, Enabled: true},
			{ID: "addr_b", Label: "备用", Host: "frp.example.com", Port: 7443, Enabled: false},
		},
	}
	if _, ferr := m.Apply(input, false); ferr == nil || ferr.Code != "frp_token_required" || ferr.Field != "token" {
		t.Fatalf("apply without token error = %v", ferr)
	}
	if _, ferr := m.SaveDraft(input); ferr != nil {
		t.Fatalf("save draft: %v", ferr)
	}
	state, token, ferr := m.GenerateToken()
	if ferr != nil {
		t.Fatalf("generate token: %v", ferr)
	}
	if !IsValidTokenShape(token) || !state.TokenConfigured || state.TokenMasked != MaskedToken {
		t.Fatalf("token state = %+v", state)
	}
	// SaveDraft must preserve token and never require it from input.
	state, ferr = m.SaveDraft(input)
	if ferr != nil || !state.TokenConfigured {
		t.Fatalf("save draft after token: %v", ferr)
	}
	if state.Dirty {
		t.Errorf("draft with no applied config must not be dirty")
	}
	// State JSON must never leak the token.
	rawState, _ := json.Marshal(state)
	if strings.Contains(string(rawState), token) {
		t.Fatalf("state JSON leaked token: %s", rawState)
	}
	// Draft is not effective until applied.
	if info := m.AccessInfo(true); info.OK {
		t.Errorf("draft must not be effective: %+v", info)
	}

	// Apply (without start) becomes effective.
	state, ferr = m.Apply(input, false)
	if ferr != nil {
		t.Fatalf("apply: %v", ferr)
	}
	if state.Status != StatusStopped || state.Applied == nil || state.Dirty {
		t.Fatalf("state after apply = %+v", state)
	}
	if state.Applied.TokenConfigured != true || len(state.Applied.ExternalAddresses) != 2 {
		t.Errorf("applied public config = %+v", state.Applied)
	}
	rawApplied, _ := json.Marshal(state.Applied)
	if strings.Contains(string(rawApplied), token) || strings.Contains(string(rawApplied), "token\"") {
		t.Errorf("public config leaked token field: %s", rawApplied)
	}

	// Persistence: a fresh manager loads draft and applied.
	st2, err := store.Open(filepath.Join(dir, "state.db"))
	if err != nil {
		t.Fatalf("store reopen: %v", err)
	}
	defer st2.Close()
	m2 := newTestManager(t, dir, st2)
	s2 := m2.Get()
	if s2.Status != StatusStopped || s2.Applied == nil || !s2.TokenConfigured || s2.Draft.ListenPort != listenPort {
		t.Fatalf("reloaded state = %+v", s2)
	}

	// Edit draft only: applied addresses stay effective.
	edited := input
	edited.ExternalAddresses = []ExternalAddress{{ID: "addr_c", Label: "新入口", Host: "198.51.100.7", Port: 7001, Enabled: true}}
	if _, ferr := m.SaveDraft(edited); ferr != nil {
		t.Fatalf("save edited draft: %v", ferr)
	}
	info := m.AccessInfo(false)
	if !info.OK || len(info.AccessAddresses) != 1 || info.AccessAddresses[0].Host != "203.0.113.10" {
		t.Fatalf("access info must reflect applied config: %+v", info)
	}
	state = m.Get()
	if !state.Dirty {
		t.Errorf("edited draft must be dirty")
	}
	if info := m.AccessInfo(true); info.Auth.Token == nil || *info.Auth.Token != token {
		t.Errorf("authorized caller must receive applied token")
	} else if info.Frpc.Configs[0].ConfigTOML == "" || !strings.Contains(info.Frpc.Configs[0].ConfigTOML, "auth.token = "+strconv.Quote(token)) {
		t.Errorf("authorized TOML missing token: %q", info.Frpc.Configs[0].ConfigTOML)
	}
	infoRestricted := m.AccessInfo(false)
	if infoRestricted.Auth.Token != nil || infoRestricted.Frpc.AuthToken != nil || !infoRestricted.TokenRestricted || infoRestricted.CredentialAccess {
		t.Errorf("restricted access info = %+v", infoRestricted)
	}
	rawRestricted, _ := json.Marshal(infoRestricted)
	if strings.Contains(string(rawRestricted), token) {
		t.Fatalf("restricted access info leaked token: %s", rawRestricted)
	}
	if !strings.Contains(infoRestricted.Frpc.Configs[0].ConfigTOML, "<restricted>") {
		t.Errorf("restricted TOML = %q", infoRestricted.Frpc.Configs[0].ConfigTOML)
	}

	// Discard draft returns to applied.
	state, ferr = m.DiscardDraft()
	if ferr != nil || state.Dirty || len(state.Draft.ExternalAddresses) != 2 {
		t.Fatalf("discard draft = %+v, %v", state, ferr)
	}

	// Validation errors point at the offending field.
	bad := input
	bad.ListenHost = "0.0.0.0"
	if _, ferr := m.SaveDraft(bad); ferr == nil || ferr.Field != "listen_host" {
		t.Errorf("bad listen host err = %v", ferr)
	}
	// Rotating token marks draft dirty but leaves applied token in effect.
	_, newToken, ferr := m.GenerateToken()
	if ferr != nil || newToken == token {
		t.Fatalf("rotate token: %v", ferr)
	}
	state = m.Get()
	if !state.Dirty {
		t.Errorf("regenerated token must be a dirty draft")
	}
	if info := m.AccessInfo(true); info.Auth.Token == nil || *info.Auth.Token != token {
		t.Errorf("token rotation must not affect applied config before apply")
	}
}

func TestRestoreAndStartAfterFailedApply(t *testing.T) {
	dir := t.TempDir()
	st, err := store.Open(filepath.Join(dir, "state.db"))
	if err != nil {
		t.Fatalf("store: %v", err)
	}
	defer st.Close()
	m := newTestManager(t, dir, st)
	listenPort := freePort(t)
	base := DraftInput{
		ListenHost: "127.0.0.1", ListenPort: listenPort, ProxyBindHost: "127.0.0.1",
		TLSForce: true, AllowedPorts: "6000-6100",
		ExternalAddresses: []ExternalAddress{{Label: "入口", Host: "203.0.113.10", Port: listenPort, Enabled: true}},
	}
	if _, ferr := m.SaveDraft(base); ferr != nil {
		t.Fatalf("save draft: %v", ferr)
	}
	if _, _, ferr := m.GenerateToken(); ferr != nil {
		t.Fatalf("token: %v", ferr)
	}
	if state, ferr := m.Apply(base, true); ferr != nil || state.Status != StatusRunning {
		t.Fatalf("apply+start: %+v %v", state, ferr)
	}
	// Occupy a port and try to apply a new config using it while running:
	// apply must stop the old server, fail, keep the new draft and retain the
	// previous applied config for recovery.
	blocker, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("blocker: %v", err)
	}
	defer blocker.Close()
	busyPort := blocker.Addr().(*net.TCPAddr).Port
	broken := base
	broken.ListenPort = busyPort
	state, ferr := m.Apply(broken, true)
	if ferr == nil || ferr.Code != "frp_apply_failed" {
		t.Fatalf("apply to busy port err = %v", ferr)
	}
	if ferr.Field != "listen_port" {
		t.Fatalf("running apply busy listen port field = %q, want listen_port (err=%+v)", ferr.Field, ferr)
	}
	if !strings.Contains(ferr.Message, "listen_port") || !strings.Contains(ferr.Message, strconv.Itoa(busyPort)) {
		t.Fatalf("running apply error must name the occupied listen port: %q", ferr.Message)
	}
	if state.Status != StatusFailed || state.Running {
		t.Fatalf("state after failed apply = %+v", state)
	}
	if state.LastError == "" || !strings.Contains(state.LastError, "listen_port") {
		t.Fatalf("state last_error must preserve the port conflict reason: %q", state.LastError)
	}
	if !strings.Contains(ferr.Message, state.LastError) {
		t.Fatalf("apply error must contain state last_error so desktop can fold duplicates: err=%q last_error=%q", ferr.Message, state.LastError)
	}
	if state.Applied == nil || state.Applied.ListenPort != listenPort {
		t.Fatalf("failed apply must keep previous applied config: %+v", state.Applied)
	}
	if state.Draft.ListenPort != busyPort || !state.Dirty {
		t.Fatalf("failed apply must keep new draft: %+v", state.Draft)
	}
	restored, ferr := m.RestoreAndStart()
	if ferr != nil {
		t.Fatalf("restore and start: %v", ferr)
	}
	if restored.Status != StatusRunning || !restored.Running || restored.Dirty || restored.Draft.ListenPort != listenPort {
		t.Fatalf("state after restore = %+v", restored)
	}
	if restored.LastError != "" || restored.Applied == nil || restored.Applied.ListenPort != listenPort {
		t.Fatalf("restore must clear last_error and keep previous applied config: %+v", restored)
	}
	final, ferr := m.Stop()
	if ferr != nil || final.Status != StatusStopped || final.Running {
		t.Fatalf("stop: %+v %v", final, ferr)
	}
}

func freePort(t *testing.T) int {
	t.Helper()
	ln, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("free port: %v", err)
	}
	defer ln.Close()
	return ln.Addr().(*net.TCPAddr).Port
}

// TestEmbeddedFrpsWithGeneratedFrpcConfig verifies the full path: generated
// frpc TOML from frp_access_info connects a real embedded frpc client to the
// managed frps, registers proxies, carries TCP traffic, and the snapshot views
// expose clients/proxies and clear offline history on restart.
func TestEmbeddedFrpsWithGeneratedFrpcConfig(t *testing.T) {
	dir := t.TempDir()
	db, err := store.Open(filepath.Join(dir, "state.db"))
	if err != nil {
		t.Fatalf("store: %v", err)
	}
	defer db.Close()
	m := newTestManager(t, dir, db)

	// Local echo target for the TCP proxy.
	echoLn, err := net.Listen("tcp", "127.0.0.1:0")
	if err != nil {
		t.Fatalf("echo listen: %v", err)
	}
	defer echoLn.Close()
	go func() {
		for {
			c, err := echoLn.Accept()
			if err != nil {
				return
			}
			go func(conn net.Conn) {
				defer conn.Close()
				_, _ = io.Copy(conn, conn)
			}(c)
		}
	}()
	echoPort := echoLn.Addr().(*net.TCPAddr).Port

	listenPort := freePort(t)
	remotePort := freePort(t)
	allowed := fmt.Sprintf("%d", remotePort)
	input := DraftInput{
		ListenHost: "127.0.0.1", ListenPort: listenPort, ProxyBindHost: "127.0.0.1",
		TLSForce: true, AllowedPorts: allowed,
		ExternalAddresses: []ExternalAddress{
			{ID: "addr_primary", Label: "本机入口", Host: "127.0.0.1", Port: listenPort, Enabled: true},
			{ID: "addr_backup", Label: "备用入口", Host: "frp.example.com", Port: 7443, Enabled: true},
		},
	}
	if _, ferr := m.SaveDraft(input); ferr != nil {
		t.Fatalf("save draft: %v", ferr)
	}
	_, token, ferr := m.GenerateToken()
	if ferr != nil || !IsValidTokenShape(token) {
		t.Fatalf("token: %v", ferr)
	}
	state, ferr := m.Apply(input, true)
	if ferr != nil {
		t.Fatalf("apply+start: %v", ferr)
	}
	if state.Status != StatusRunning || !state.Running || state.Version == "" {
		t.Fatalf("running state = %+v", state)
	}
	// frps log must be written to a file, not stdout, and must not contain token.
	logData, _ := os.ReadFile(filepath.Join(dir, "logs", "frps.log"))
	if len(logData) == 0 {
		t.Errorf("expected frps log file to be written")
	}

	info := m.AccessInfo(true)
	if !info.OK || len(info.AccessAddresses) != 2 || info.AddressCount != 2 {
		t.Fatalf("access info addresses = %+v", info)
	}
	if info.AccessAddresses[0].Address != net.JoinHostPort("127.0.0.1", strconv.Itoa(listenPort)) {
		t.Errorf("first address = %+v", info.AccessAddresses[0])
	}
	if info.Auth.Method != "token" || info.Auth.Token == nil || *info.Auth.Token != token {
		t.Errorf("auth = %+v", info.Auth)
	}
	if !info.TLS.Enabled || !info.TLS.Force || !info.Frpc.TLSEnable {
		t.Errorf("tls info = %+v", info.TLS)
	}
	if len(info.Frpc.Configs) != 2 {
		t.Fatalf("frpc configs = %+v", info.Frpc.Configs)
	}
	cfg0 := info.Frpc.Configs[0]
	if cfg0.ServerAddr != "127.0.0.1" || cfg0.ServerPort != listenPort || cfg0.AuthToken == nil || *cfg0.AuthToken != token {
		t.Errorf("frpc config[0] = %+v", cfg0)
	}
	for _, want := range []string{
		fmt.Sprintf("serverAddr = %q", "127.0.0.1"),
		fmt.Sprintf("serverPort = %d", listenPort),
		`auth.method = "token"`,
		"auth.token = " + strconv.Quote(token),
		"transport.tls.enable = true",
	} {
		if !strings.Contains(cfg0.ConfigTOML, want) {
			t.Errorf("generated TOML missing %q:\n%s", want, cfg0.ConfigTOML)
		}
	}

	// Append a TCP proxy section to the generated TOML and load it with frp's
	// own parser, then run a real frpc service against the managed frps.
	proxyName := fmt.Sprintf("echo-%d", remotePort)
	tomlText := cfg0.ConfigTOML + fmt.Sprintf(`
[[proxies]]
name = %q
type = "tcp"
localIP = "127.0.0.1"
localPort = %d
remotePort = %d
`, proxyName, echoPort, remotePort)
	cfgPath := filepath.Join(t.TempDir(), "frpc.toml")
	if err := os.WriteFile(cfgPath, []byte(tomlText), 0o600); err != nil {
		t.Fatalf("write frpc config: %v", err)
	}
	common, proxyCfgs, visitorCfgs, _, err := frpconfig.LoadClientConfig(cfgPath, false)
	if err != nil {
		t.Fatalf("generated TOML rejected by frp parser: %v\n%s", err, tomlText)
	}
	if common.Auth.Token != token || common.Transport.TLS.Enable == nil || !*common.Transport.TLS.Enable {
		t.Errorf("parsed client config auth/tls mismatch: tokenMatch=%v tls=%v", common.Auth.Token == token, common.Transport.TLS.Enable)
	}
	if len(proxyCfgs) != 1 {
		t.Fatalf("parsed proxies = %d", len(proxyCfgs))
	}
	csrc := source.NewConfigSource()
	if err := csrc.ReplaceAll(proxyCfgs, visitorCfgs); err != nil {
		t.Fatalf("config source: %v", err)
	}
	agg := source.NewAggregator(csrc)
	clientSvc, err := frpclient.NewService(frpclient.ServiceOptions{
		Common:                 common,
		ConfigSourceAggregator: agg,
	})
	if err != nil {
		t.Fatalf("frpc service: %v", err)
	}
	cctx, ccancel := context.WithCancel(context.Background())
	clientDone := make(chan struct{})
	go func() {
		_ = clientSvc.Run(cctx)
		close(clientDone)
	}()
	clientStopped := false
	stopClient := func() {
		if clientStopped {
			return
		}
		clientStopped = true
		clientSvc.Close()
		ccancel()
		select {
		case <-clientDone:
		case <-time.After(3 * time.Second):
		}
	}
	defer stopClient()

	waitFor(t, 8*time.Second, "proxy online", func() bool {
		st := m.Get()
		for _, p := range st.Proxies {
			if p.Name == proxyName && p.State == "online" && p.Registered && p.ClientOnline && len(st.Clients) == 1 && st.Clients[0].Online {
				return true
			}
		}
		return false
	})
	st := m.Get()
	if st.Metrics.OnlineClients != 1 || st.Metrics.RegisteredProxies != 1 || st.Metrics.OfflineProxies != 0 {
		t.Errorf("metrics = %+v", st.Metrics)
	}
	if len(st.Proxies) != 1 {
		t.Fatalf("proxies = %+v", st.Proxies)
	}
	p := st.Proxies[0]
	if p.Type != "tcp" || p.Entry != net.JoinHostPort("127.0.0.1", strconv.Itoa(remotePort)) || !p.EntryAvailable || p.Private || p.RemotePort != remotePort {
		t.Errorf("proxy view = %+v", p)
	}
	if len(st.Clients) != 1 {
		t.Fatalf("clients = %+v", st.Clients)
	}
	c := st.Clients[0]
	if !c.Online || c.Total != 1 || c.Registered != 1 || c.Name == "" {
		t.Errorf("client view = %+v", c)
	}
	if st.Stale || st.SnapshotError != "" || st.SnapshotAt == "" {
		t.Errorf("snapshot flags = stale:%v err:%q at:%q", st.Stale, st.SnapshotError, st.SnapshotAt)
	}

	// Traffic through the proxy reaches the local echo service.
	conn, err := net.DialTimeout("tcp", net.JoinHostPort("127.0.0.1", strconv.Itoa(remotePort)), 3*time.Second)
	if err != nil {
		t.Fatalf("dial proxy entry: %v", err)
	}
	_ = conn.SetDeadline(time.Now().Add(5 * time.Second))
	if _, err := conn.Write([]byte("ping-through-frp")); err != nil {
		t.Fatalf("write proxied conn: %v", err)
	}
	buf := make([]byte, len("ping-through-frp"))
	if _, err := io.ReadFull(conn, buf); err != nil {
		t.Fatalf("read proxied conn: %v", err)
	}
	_ = conn.Close()
	if string(buf) != "ping-through-frp" {
		t.Fatalf("echo payload = %q", buf)
	}

	// Disconnect the client: the proxy goes offline and stays in the observed
	// list for this run.
	stopClient()
	waitFor(t, 8*time.Second, "proxy offline record", func() bool {
		st := m.Get()
		for _, p := range st.Proxies {
			if p.Name == proxyName && p.State == "offline" && !p.Registered {
				return true
			}
		}
		return false
	})
	st = m.Get()
	if st.Metrics.RegisteredProxies != 0 || st.Metrics.OfflineProxies != 1 {
		t.Errorf("offline metrics = %+v", st.Metrics)
	}
	if len(st.Clients) != 1 || st.Clients[0].Online {
		t.Errorf("offline client = %+v", st.Clients)
	}
	if got := st.Clients[0]; got.DisconnectedAt == 0 {
		t.Errorf("offline client missing disconnectedAt: %+v", got)
	}

	// Restart clears offline records.
	restarted, ferr := m.Restart()
	if ferr != nil {
		t.Fatalf("restart: %v", ferr)
	}
	if restarted.Status != StatusRunning || len(restarted.Proxies) != 0 || len(restarted.Clients) != 0 || restarted.Metrics.OfflineProxies != 0 {
		t.Fatalf("state after restart = %+v", restarted)
	}
	// Token never appears in any state snapshot or log file.
	rawState, _ := json.Marshal(restarted)
	if strings.Contains(string(rawState), token) {
		t.Errorf("restarted state leaked token")
	}
	logData, _ = os.ReadFile(filepath.Join(dir, "logs", "frps.log"))
	if strings.Contains(string(logData), token) {
		t.Errorf("frps.log leaked token")
	}
	if _, err := os.Stat(filepath.Join(dir, "logs", "frps.log")); err != nil {
		t.Errorf("frps.log missing: %v", err)
	}
}

func startEmbeddedFrpc(t *testing.T, tomlText string) func() {
	t.Helper()
	cfgPath := filepath.Join(t.TempDir(), "frpc.toml")
	if err := os.WriteFile(cfgPath, []byte(tomlText), 0o600); err != nil {
		t.Fatalf("write frpc config: %v", err)
	}
	common, proxyCfgs, visitorCfgs, _, err := frpconfig.LoadClientConfig(cfgPath, false)
	if err != nil {
		t.Fatalf("frpc config rejected by frp parser: %v\n%s", err, tomlText)
	}
	csrc := source.NewConfigSource()
	if err := csrc.ReplaceAll(proxyCfgs, visitorCfgs); err != nil {
		t.Fatalf("config source: %v", err)
	}
	agg := source.NewAggregator(csrc)
	clientSvc, err := frpclient.NewService(frpclient.ServiceOptions{
		Common:                 common,
		ConfigSourceAggregator: agg,
	})
	if err != nil {
		t.Fatalf("frpc service: %v", err)
	}
	cctx, ccancel := context.WithCancel(context.Background())
	clientDone := make(chan struct{})
	go func() {
		_ = clientSvc.Run(cctx)
		close(clientDone)
	}()
	stopped := false
	stop := func() {
		if stopped {
			return
		}
		stopped = true
		clientSvc.Close()
		ccancel()
		select {
		case <-clientDone:
		case <-time.After(3 * time.Second):
		}
	}
	t.Cleanup(stop)
	return stop
}

// TestEmbeddedFrpsSameHostClientsWithoutClientID reproduces the two-frpc
// scenario where both instances run on the same host with no explicit
// clientID. frps assigns each connection a distinct runID as its effective
// clientID; disconnecting one must retain its offline client record and keep
// its offline proxy associated with that client while the other stays online.
func TestEmbeddedFrpsSameHostClientsWithoutClientID(t *testing.T) {
	dir := t.TempDir()
	db, err := store.Open(filepath.Join(dir, "state.db"))
	if err != nil {
		t.Fatalf("store: %v", err)
	}
	defer db.Close()
	m := newTestManager(t, dir, db)

	listenPort := freePort(t)
	remoteMain := freePort(t)
	remoteBackup := freePort(t)
	for remoteBackup == remoteMain || remoteBackup == listenPort {
		remoteBackup = freePort(t)
	}
	for remoteMain == listenPort {
		remoteMain = freePort(t)
	}
	input := DraftInput{
		ListenHost: "127.0.0.1", ListenPort: listenPort, ProxyBindHost: "127.0.0.1",
		TLSForce: true, AllowedPorts: fmt.Sprintf("%d,%d", remoteMain, remoteBackup),
		ExternalAddresses: []ExternalAddress{
			{ID: "addr_primary", Label: "本机入口", Host: "127.0.0.1", Port: listenPort, Enabled: true},
		},
	}
	if _, ferr := m.SaveDraft(input); ferr != nil {
		t.Fatalf("save draft: %v", ferr)
	}
	if _, _, ferr := m.GenerateToken(); ferr != nil {
		t.Fatalf("token: %v", ferr)
	}
	state, ferr := m.Apply(input, true)
	if ferr != nil || state.Status != StatusRunning {
		t.Fatalf("apply+start: %+v %v", state, ferr)
	}
	info := m.AccessInfo(true)
	if !info.OK || len(info.Frpc.Configs) != 1 {
		t.Fatalf("access info = %+v", info)
	}
	baseTOML := info.Frpc.Configs[0].ConfigTOML
	if strings.Contains(baseTOML, "clientID") {
		t.Fatalf("generated frpc config must not configure clientID:\n%s", baseTOML)
	}
	localMain := freePort(t)
	localBackup := freePort(t)
	tomlMain := baseTOML + fmt.Sprintf(`
[[proxies]]
name = "echo-main"
type = "tcp"
localIP = "127.0.0.1"
localPort = %d
remotePort = %d
`, localMain, remoteMain)
	tomlBackup := baseTOML + fmt.Sprintf(`
[[proxies]]
name = "echo-backup"
type = "tcp"
localIP = "127.0.0.1"
localPort = %d
remotePort = %d
`, localBackup, remoteBackup)
	stopMain := startEmbeddedFrpc(t, tomlMain)
	defer stopMain()
	stopBackup := startEmbeddedFrpc(t, tomlBackup)

	waitFor(t, 8*time.Second, "both same-host clients online", func() bool {
		st := m.Get()
		if len(st.Clients) != 2 || len(st.Proxies) != 2 {
			return false
		}
		if st.Metrics.OnlineClients != 2 || st.Metrics.RegisteredProxies != 2 || st.Metrics.OfflineProxies != 0 {
			return false
		}
		onlineClients := 0
		for _, c := range st.Clients {
			if c.Online {
				onlineClients++
			}
		}
		onlineProxies := 0
		for _, p := range st.Proxies {
			if p.State == "online" && p.Registered && p.ClientKnown && p.ClientOnline {
				onlineProxies++
			}
		}
		return onlineClients == 2 && onlineProxies == 2
	})
	st := m.Get()
	var mainClientID, backupClientID string
	for _, p := range st.Proxies {
		switch p.Name {
		case "echo-main":
			mainClientID = p.ClientID
		case "echo-backup":
			backupClientID = p.ClientID
		}
	}
	if mainClientID == "" || backupClientID == "" || mainClientID == backupClientID {
		t.Fatalf("expected distinct per-connection client IDs, main=%q backup=%q", mainClientID, backupClientID)
	}

	// Disconnect only echo-backup.
	stopBackup()
	waitFor(t, 8*time.Second, "backup client retained offline", func() bool {
		st := m.Get()
		if len(st.Clients) != 2 || len(st.Proxies) != 2 {
			return false
		}
		var backupProxy, mainProxy *ProxyView
		for i := range st.Proxies {
			switch st.Proxies[i].Name {
			case "echo-backup":
				backupProxy = &st.Proxies[i]
			case "echo-main":
				mainProxy = &st.Proxies[i]
			}
		}
		return backupProxy != nil && mainProxy != nil &&
			backupProxy.State == "offline" && !backupProxy.Registered &&
			backupProxy.ClientKnown && !backupProxy.ClientOnline &&
			mainProxy.State == "online" && mainProxy.Registered &&
			mainProxy.ClientKnown && mainProxy.ClientOnline &&
			st.Metrics.OnlineClients == 1 && st.Metrics.RegisteredProxies == 1 && st.Metrics.OfflineProxies == 1
	})
	st = m.Get()
	if len(st.Clients) != 2 {
		t.Fatalf("clients after disconnect = %+v", st.Clients)
	}
	var onlineClient, offlineClient *ClientView
	for i := range st.Clients {
		if st.Clients[i].Online {
			onlineClient = &st.Clients[i]
		} else {
			offlineClient = &st.Clients[i]
		}
	}
	if onlineClient == nil || offlineClient == nil {
		t.Fatalf("expected one online and one offline client: %+v", st.Clients)
	}
	if onlineClient.ClientID != mainClientID {
		t.Errorf("online client id = %q, want main proxy client id %q", onlineClient.ClientID, mainClientID)
	}
	if offlineClient.ClientID != backupClientID {
		t.Errorf("offline client id = %q, want backup proxy client id %q", offlineClient.ClientID, backupClientID)
	}
	if offlineClient.Key == "" || offlineClient.Key == onlineClient.Key {
		t.Errorf("offline client key must be distinct and retained: online=%+v offline=%+v", onlineClient, offlineClient)
	}
	if offlineClient.Name == "" {
		t.Errorf("offline client missing display name: %+v", offlineClient)
	}
	if offlineClient.DisconnectedAt == 0 {
		t.Errorf("offline client missing disconnectedAt: %+v", offlineClient)
	}
	if offlineClient.Registered != 0 || offlineClient.Total != 1 {
		t.Errorf("offline client proxy counts = %+v, want total=1 registered=0", offlineClient)
	}
	if onlineClient.Registered != 1 || onlineClient.Total != 1 {
		t.Errorf("online client proxy counts = %+v, want total=1 registered=1", onlineClient)
	}
	var mainProxy, backupProxy *ProxyView
	for i := range st.Proxies {
		switch st.Proxies[i].Name {
		case "echo-main":
			mainProxy = &st.Proxies[i]
		case "echo-backup":
			backupProxy = &st.Proxies[i]
		}
	}
	if mainProxy == nil || backupProxy == nil {
		t.Fatalf("proxies after disconnect = %+v", st.Proxies)
	}
	if backupProxy.ClientKey != offlineClient.Key {
		t.Errorf("offline proxy owner = %q, want offline client key %q", backupProxy.ClientKey, offlineClient.Key)
	}
	if mainProxy.ClientKey != onlineClient.Key {
		t.Errorf("online proxy owner = %q, want online client key %q", mainProxy.ClientKey, onlineClient.Key)
	}
	if !backupProxy.ClientKnown || backupProxy.ClientOnline {
		t.Errorf("offline proxy client association = known:%v online:%v", backupProxy.ClientKnown, backupProxy.ClientOnline)
	}
	if !mainProxy.ClientKnown || !mainProxy.ClientOnline {
		t.Errorf("online proxy client association = known:%v online:%v", mainProxy.ClientKnown, mainProxy.ClientOnline)
	}
	if st.Metrics.OnlineClients != 1 || st.Metrics.RegisteredProxies != 1 || st.Metrics.OfflineProxies != 1 {
		t.Errorf("metrics after disconnect = %+v", st.Metrics)
	}
}

func waitFor(t *testing.T, timeout time.Duration, what string, cond func() bool) {
	t.Helper()
	deadline := time.Now().Add(timeout)
	for time.Now().Before(deadline) {
		if cond() {
			return
		}
		time.Sleep(50 * time.Millisecond)
	}
	t.Fatalf("timed out waiting for %s", what)
}
