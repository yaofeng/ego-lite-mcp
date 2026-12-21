package frp

import (
	"fmt"
	"net"
	"strconv"
	"strings"
)

// AccessAddress is one effective (enabled) external access address that frpc
// clients can use to reach this frps server.
type AccessAddress struct {
	ID      string `json:"id"`
	Label   string `json:"label"`
	Host    string `json:"host"`
	Port    int    `json:"port"`
	Address string `json:"address"`
}

// AccessAuth describes how frpc authenticates to frps. Token is nil unless the
// caller is permitted to read the stored credential.
type AccessAuth struct {
	Method string  `json:"method"`
	Token  *string `json:"token"`
}

// AccessTLS describes the TLS requirement frpc must satisfy.
type AccessTLS struct {
	Enabled bool `json:"enabled"`
	Force   bool `json:"force"`
}

// FrpcConfigInfo is a ready-to-use frpc TOML configuration for one access
// address. AuthToken and the token line in ConfigTOML are only populated for
// callers allowed to read the credential.
type FrpcConfigInfo struct {
	AddressID  string  `json:"address_id"`
	Label      string  `json:"label,omitempty"`
	ServerAddr string  `json:"server_addr"`
	ServerPort int     `json:"server_port"`
	ServerName string  `json:"server_name,omitempty"`
	AuthMethod string  `json:"auth_method"`
	AuthToken  *string `json:"auth_token"`
	TLSEnable  bool    `json:"tls_enable"`
	ConfigTOML string  `json:"config_toml"`
}

// FrpcAccessInfo groups the parameters and generated configs needed to build
// a working frpc client configuration.
type FrpcAccessInfo struct {
	AuthMethod string           `json:"auth_method"`
	AuthToken  *string          `json:"auth_token"`
	TLSEnable  bool             `json:"tls_enable"`
	Configs    []FrpcConfigInfo `json:"configs"`
}

// AccessInfo is the payload of the frp_access_info MCP tool. It is derived
// from the applied configuration (never the draft) so callers only ever see
// addresses that are actually in effect.
type AccessInfo struct {
	OK               bool            `json:"ok"`
	Code             string          `json:"code,omitempty"`
	Message          string          `json:"message,omitempty"`
	FrpsStatus       string          `json:"frps_status"`
	FrpsRunning      bool            `json:"frps_running"`
	FrpsVersion      string          `json:"frps_version,omitempty"`
	AddressCount     int             `json:"address_count"`
	ListenHost       string          `json:"listen_host,omitempty"`
	ListenPort       int             `json:"listen_port,omitempty"`
	AccessAddresses  []AccessAddress `json:"access_addresses"`
	Auth             AccessAuth      `json:"auth"`
	TLS              AccessTLS       `json:"tls"`
	ProxyBindHost    string          `json:"proxy_bind_host,omitempty"`
	AllowedPorts     string          `json:"allowed_ports,omitempty"`
	HTTPPort         int             `json:"http_port"`
	HTTPSPort        int             `json:"https_port"`
	CredentialAccess bool            `json:"credential_access"`
	TokenRestricted  bool            `json:"token_restricted"`
	TokenConfigured  bool            `json:"token_configured"`
	Frpc             FrpcAccessInfo  `json:"frpc"`
	Warnings         []string        `json:"warnings,omitempty"`
}

// AccessInfo builds the frpc access summary from the applied configuration.
// When includeToken is false the token is returned as JSON null everywhere and
// generated TOML uses a placeholder instead of the secret.
func (m *Manager) AccessInfo(includeToken bool) AccessInfo {
	m.mu.Lock()
	defer m.mu.Unlock()
	info := AccessInfo{
		FrpsStatus:       m.status,
		FrpsRunning:      m.svc != nil,
		FrpsVersion:      m.version,
		AccessAddresses:  []AccessAddress{},
		Auth:             AccessAuth{Method: "token"},
		CredentialAccess: includeToken,
		TokenRestricted:  !includeToken,
		Frpc: FrpcAccessInfo{
			AuthMethod: "token",
			TLSEnable:  true,
			Configs:    []FrpcConfigInfo{},
		},
	}
	if m.applied == nil {
		info.Code = "frp_not_configured"
		info.Message = "尚未应用 frps 配置，暂无已生效的接入地址"
		return info
	}
	cfg := *m.applied
	info.OK = true
	info.ListenHost = cfg.ListenHost
	info.ListenPort = cfg.ListenPort
	info.ProxyBindHost = cfg.ProxyBindHost
	info.AllowedPorts = cfg.AllowedPorts
	info.HTTPPort = cfg.HTTPPort
	info.HTTPSPort = cfg.HTTPSPort
	info.TLS = AccessTLS{Enabled: true, Force: cfg.TLSForce}
	info.TokenConfigured = TokenConfigured(cfg.Token)
	var tokenPtr *string
	if includeToken && info.TokenConfigured {
		t := cfg.Token
		tokenPtr = &t
	}
	info.Auth.Token = tokenPtr
	info.Frpc.AuthToken = tokenPtr
	for _, a := range EffectiveAddresses(&cfg) {
		addr := net.JoinHostPort(a.Host, strconv.Itoa(a.Port))
		info.AccessAddresses = append(info.AccessAddresses, AccessAddress{
			ID:      a.ID,
			Label:   a.Label,
			Host:    a.Host,
			Port:    a.Port,
			Address: addr,
		})
		info.Frpc.Configs = append(info.Frpc.Configs, FrpcConfigInfo{
			AddressID:  a.ID,
			Label:      a.Label,
			ServerAddr: a.Host,
			ServerPort: a.Port,
			AuthMethod: "token",
			AuthToken:  tokenPtr,
			TLSEnable:  true,
			ConfigTOML: buildFrpcTOML(a.Host, a.Port, cfg, tokenPtr),
		})
	}
	info.AddressCount = len(info.AccessAddresses)
	if len(info.AccessAddresses) == 0 {
		info.Warnings = append(info.Warnings, "已生效配置中没有启用的对外接入地址，请先在桌面端「内网穿透 - 服务端配置」中添加并启用")
	}
	if !cfg.TLSForce {
		info.Warnings = append(info.Warnings, "frps 当前未强制 TLS，建议 frpc 仍启用 transport.tls.enable=true")
	}
	if !info.TokenConfigured {
		info.Warnings = append(info.Warnings, "已生效配置缺少 Token，frps 将无法认证客户端")
	}
	return info
}

func buildFrpcTOML(host string, port int, cfg Config, token *string) string {
	var b strings.Builder
	fmt.Fprintf(&b, "serverAddr = %s\n", strconv.Quote(host))
	fmt.Fprintf(&b, "serverPort = %d\n", port)
	b.WriteString("auth.method = \"token\"\n")
	if token != nil {
		fmt.Fprintf(&b, "auth.token = %s\n", strconv.Quote(*token))
	} else {
		b.WriteString("auth.token = \"<restricted>\"\n")
	}
	// frpc always speaks TLS to frps; the server uses an auto-generated
	// self-signed certificate, so skip verification unless a trustedCA is set.
	b.WriteString("transport.tls.enable = true\n")
	return b.String()
}
