// Package frp integrates the embedded frps server into the EgoLite MCP
// sidecar: persisted draft/applied configuration, validated server settings,
// multiple manual frpc access addresses, in-process frps lifecycle and the
// sanitized status/access views consumed by IPC and the MCP tool.
package frp

import (
	"crypto/rand"
	"encoding/hex"
	"fmt"
	"net"
	"strconv"
	"strings"
)

// Default frps configuration values used for a fresh draft.
const (
	DefaultListenHost = "127.0.0.1"
	DefaultListenPort = 7000
	MaxLabelLen       = 80
)

// Error is a validation or lifecycle error with a stable machine-readable code.
type Error struct {
	Code    string
	Message string
	Field   string
}

func (e *Error) Error() string {
	if e == nil {
		return ""
	}
	return e.Code + ": " + e.Message
}

func errf(code, field, format string, args ...any) *Error {
	return &Error{Code: code, Field: field, Message: fmt.Sprintf(format, args...)}
}

// ExternalAddress is one manually configured address that frpc clients may
// use to reach this frps server. These addresses are managed independently
// from the frps local listen address (which only determines where frps binds).
type ExternalAddress struct {
	ID      string `json:"id"`
	Label   string `json:"label"`
	Host    string `json:"host"`
	Port    int    `json:"port"`
	Enabled bool   `json:"enabled"`
}

// Config is the user-editable frps configuration. Token is a credential and
// must never be returned to unprivileged callers, written to logs or stored
// in audit summaries.
type Config struct {
	ListenHost        string            `json:"listen_host"`
	ListenPort        int               `json:"listen_port"`
	ProxyBindHost     string            `json:"proxy_bind_host"`
	Token             string            `json:"token,omitempty"`
	TLSForce          bool              `json:"tls_force"`
	AllowedPorts      string            `json:"allowed_ports"`
	HTTPPort          int               `json:"http_port"`
	HTTPSPort         int               `json:"https_port"`
	ExternalAddresses []ExternalAddress `json:"external_addresses"`
}

// PublicConfig is Config without any credential; it is what IPC responses
// expose to the desktop UI.
type PublicConfig struct {
	ListenHost        string            `json:"listen_host"`
	ListenPort        int               `json:"listen_port"`
	ProxyBindHost     string            `json:"proxy_bind_host"`
	TokenConfigured   bool              `json:"token_configured"`
	TLSForce          bool              `json:"tls_force"`
	AllowedPorts      string            `json:"allowed_ports"`
	HTTPPort          int               `json:"http_port"`
	HTTPSPort         int               `json:"https_port"`
	ExternalAddresses []ExternalAddress `json:"external_addresses"`
}

// DefaultConfig returns the first-run draft defaults.
func DefaultConfig() Config {
	return Config{
		ListenHost:        DefaultListenHost,
		ListenPort:        DefaultListenPort,
		ProxyBindHost:     DefaultListenHost,
		TLSForce:          true,
		AllowedPorts:      "",
		HTTPPort:          0,
		HTTPSPort:         0,
		ExternalAddresses: []ExternalAddress{},
	}
}

// Public returns the credential-free view of cfg.
func (c Config) Public() PublicConfig {
	addrs := make([]ExternalAddress, len(c.ExternalAddresses))
	copy(addrs, c.ExternalAddresses)
	return PublicConfig{
		ListenHost:        c.ListenHost,
		ListenPort:        c.ListenPort,
		ProxyBindHost:     c.ProxyBindHost,
		TokenConfigured:   strings.TrimSpace(c.Token) != "",
		TLSForce:          c.TLSForce,
		AllowedPorts:      c.AllowedPorts,
		HTTPPort:          c.HTTPPort,
		HTTPSPort:         c.HTTPSPort,
		ExternalAddresses: addrs,
	}
}

// DraftInput is the IPC payload used to edit the draft without ever carrying
// the token. The stored draft token is preserved across saves.
type DraftInput struct {
	ListenHost        string            `json:"listen_host"`
	ListenPort        int               `json:"listen_port"`
	ProxyBindHost     string            `json:"proxy_bind_host"`
	TLSForce          bool              `json:"tls_force"`
	AllowedPorts      string            `json:"allowed_ports"`
	HTTPPort          int               `json:"http_port"`
	HTTPSPort         int               `json:"https_port"`
	ExternalAddresses []ExternalAddress `json:"external_addresses"`
}

// Normalize trims user input and fills stable defaults (proxy bind host and
// external address ids). It never changes the token.
func Normalize(c Config) Config {
	c.ListenHost = strings.TrimSpace(c.ListenHost)
	c.ProxyBindHost = strings.TrimSpace(c.ProxyBindHost)
	if c.ProxyBindHost == "" {
		c.ProxyBindHost = c.ListenHost
	}
	c.AllowedPorts = strings.TrimSpace(c.AllowedPorts)
	c.Token = strings.TrimSpace(c.Token)
	if c.ExternalAddresses == nil {
		c.ExternalAddresses = []ExternalAddress{}
	}
	seen := map[string]bool{}
	for i := range c.ExternalAddresses {
		a := &c.ExternalAddresses[i]
		a.ID = strings.TrimSpace(a.ID)
		a.Label = strings.TrimSpace(a.Label)
		a.Host = strings.TrimSpace(a.Host)
		a.Host = strings.TrimPrefix(strings.TrimSuffix(a.Host, "]"), "[")
		if a.ID == "" || seen[a.ID] {
			a.ID = newAddressID(seen)
		}
		seen[a.ID] = true
	}
	return c
}

func newAddressID(existing map[string]bool) string {
	for {
		b := make([]byte, 6)
		_, _ = rand.Read(b)
		id := "addr_" + hex.EncodeToString(b)
		if !existing[id] {
			return id
		}
	}
}

// ValidateDraft validates the structural fields that are present. A draft may
// still be incomplete (no token, no allowed ports); ValidateApplied enforces
// those requirements before starting the server.
func ValidateDraft(c Config) error {
	host := strings.TrimSpace(c.ListenHost)
	if host == "" {
		return errf("invalid_frp_listen_host", "listen_host", "frps 接入监听地址不能为空")
	}
	if err := validateExplicitIP(host); err != nil {
		return errf("invalid_frp_listen_host", "listen_host", "frps 接入监听地址 %q 无效：%s", host, err)
	}
	if c.ListenPort < 1 || c.ListenPort > 65535 {
		return errf("invalid_frp_listen_port", "listen_port", "frpc 接入端口 %d 超出范围 1..65535", c.ListenPort)
	}
	proxyHost := strings.TrimSpace(c.ProxyBindHost)
	if proxyHost == "" {
		proxyHost = host
	}
	if err := validateExplicitIP(proxyHost); err != nil {
		return errf("invalid_frp_proxy_bind_host", "proxy_bind_host", "代理监听地址 %q 无效：%s", proxyHost, err)
	}
	if c.HTTPPort < 0 || c.HTTPPort > 65535 {
		return errf("invalid_frp_http_port", "http_port", "HTTP 入口端口 %d 超出范围 0..65535", c.HTTPPort)
	}
	if c.HTTPSPort < 0 || c.HTTPSPort > 65535 {
		return errf("invalid_frp_https_port", "https_port", "HTTPS 入口端口 %d 超出范围 0..65535", c.HTTPSPort)
	}
	// Listening ports must be distinct.
	type portField struct {
		field string
		port  int
	}
	ports := []portField{{"listen_port", c.ListenPort}}
	if c.HTTPPort > 0 {
		ports = append(ports, portField{"http_port", c.HTTPPort})
	}
	if c.HTTPSPort > 0 {
		ports = append(ports, portField{"https_port", c.HTTPSPort})
	}
	for i := 0; i < len(ports); i++ {
		for j := i + 1; j < len(ports); j++ {
			if ports[i].port == ports[j].port {
				return errf("frp_port_conflict", ports[j].field, "监听端口冲突：%s 与 %s 同为 %d", ports[i].field, ports[j].field, ports[i].port)
			}
		}
	}
	if strings.TrimSpace(c.AllowedPorts) != "" {
		normalized, err := NormalizeAllowedPorts(c.AllowedPorts)
		if err != nil {
			return errf("invalid_frp_allowed_ports", "allowed_ports", "%s", err.Error())
		}
		for _, pf := range ports {
			if rangeContainsPort(normalized, pf.port) {
				return errf("frp_port_conflict", "allowed_ports", "允许映射的端口范围包含监听端口 %s=%d", pf.field, pf.port)
			}
		}
	}
	ids := map[string]bool{}
	seen := map[string]bool{}
	for i, a := range c.ExternalAddresses {
		field := fmt.Sprintf("external_addresses[%d]", i)
		id := strings.TrimSpace(a.ID)
		if id != "" {
			if ids[id] {
				return errf("invalid_frp_external_address", field+".id", "接入地址 ID %q 重复", id)
			}
			ids[id] = true
		}
		if len([]rune(a.Label)) > MaxLabelLen {
			return errf("invalid_frp_external_address", field+".label", "接入地址名称不能超过 %d 个字符", MaxLabelLen)
		}
		host := strings.TrimSpace(a.Host)
		if host == "" {
			return errf("invalid_frp_external_address", field+".host", "接入地址主机名不能为空")
		}
		if strings.ContainsAny(host, " \t\r\n/\\@") || strings.Contains(host, "://") {
			return errf("invalid_frp_external_address", field+".host", "接入地址主机名 %q 无效", host)
		}
		host = strings.TrimPrefix(strings.TrimSuffix(host, "]"), "[")
		if net.ParseIP(host) == nil {
			if err := validateHostname(host); err != nil {
				return errf("invalid_frp_external_address", field+".host", "接入地址主机名 %q 无效：%s", a.Host, err)
			}
		}
		if a.Port < 1 || a.Port > 65535 {
			return errf("invalid_frp_external_address", field+".port", "接入地址端口 %d 超出范围 1..65535", a.Port)
		}
		key := strings.ToLower(host) + ":" + strconv.Itoa(a.Port)
		if seen[key] {
			return errf("invalid_frp_external_address", field, "接入地址 %s 重复", key)
		}
		seen[key] = true
	}
	return nil
}

// ValidateApplied additionally enforces the minimum requirements for starting
// frps: a generated token and a non-empty allowed port range.
func ValidateApplied(c Config) error {
	if err := ValidateDraft(c); err != nil {
		return err
	}
	if strings.TrimSpace(c.Token) == "" {
		return errf("frp_token_required", "token", "请先生成接入令牌 Token 再应用配置")
	}
	if strings.TrimSpace(c.AllowedPorts) == "" {
		return errf("frp_allowed_ports_required", "allowed_ports", "请填写允许映射的端口范围，例如 6000-6100")
	}
	return nil
}

func validateExplicitIP(host string) error {
	ip := net.ParseIP(host)
	if ip == nil {
		return fmt.Errorf("不是 IP 地址")
	}
	if ip.IsUnspecified() {
		return fmt.Errorf("不能使用通配地址，请明确选择本机网卡地址")
	}
	return nil
}

func validateHostname(host string) error {
	if len(host) == 0 || len(host) > 253 {
		return fmt.Errorf("长度无效")
	}
	labels := strings.Split(host, ".")
	for _, label := range labels {
		if len(label) == 0 || len(label) > 63 {
			return fmt.Errorf("标签长度无效")
		}
		for i := 0; i < len(label); i++ {
			c := label[i]
			if !(c >= 'a' && c <= 'z' || c >= 'A' && c <= 'Z' || c >= '0' && c <= '9' || c == '-' || c == '_') {
				return fmt.Errorf("包含非法字符")
			}
		}
	}
	return nil
}

// LocalIPs returns the set of IP addresses assigned to local interfaces.
func LocalIPs() map[string]bool {
	out := map[string]bool{"127.0.0.1": true, "::1": true}
	ifaces, err := net.Interfaces()
	if err != nil {
		return out
	}
	for _, iface := range ifaces {
		addrs, err := iface.Addrs()
		if err != nil {
			continue
		}
		for _, addr := range addrs {
			var ip net.IP
			switch v := addr.(type) {
			case *net.IPNet:
				ip = v.IP
			case *net.IPAddr:
				ip = v.IP
			}
			if ip != nil {
				out[ip.String()] = true
			}
		}
	}
	return out
}

// CheckLocalHost verifies that host is assigned to one of this machine's
// interfaces (so frps can actually bind to it).
func CheckLocalHost(host string) error {
	normalized := net.ParseIP(strings.TrimSpace(host))
	if normalized == nil {
		return fmt.Errorf("不是 IP 地址")
	}
	if !LocalIPs()[normalized.String()] {
		return fmt.Errorf("IP %s 不属于本机任何网卡", normalized.String())
	}
	return nil
}

// NormalizeAllowedPorts validates and canonicalises a port list such as
// "6000-6100, 6200" into "6000-6100,6200".
func NormalizeAllowedPorts(raw string) (string, error) {
	parts := strings.Split(strings.TrimSpace(raw), ",")
	out := make([]string, 0, len(parts))
	for _, part := range parts {
		p := strings.TrimSpace(part)
		if p == "" {
			return "", fmt.Errorf("端口列表包含空项")
		}
		if strings.Contains(p, "-") {
			bounds := strings.Split(p, "-")
			if len(bounds) != 2 {
				return "", fmt.Errorf("端口范围 %q 格式错误，应为 起始-结束", p)
			}
			start, err1 := strconv.Atoi(strings.TrimSpace(bounds[0]))
			end, err2 := strconv.Atoi(strings.TrimSpace(bounds[1]))
			if err1 != nil || err2 != nil {
				return "", fmt.Errorf("端口范围 %q 不是有效数字", p)
			}
			if start < 1 || end > 65535 || start > end {
				return "", fmt.Errorf("端口范围 %q 超出范围 1..65535 或起始大于结束", p)
			}
			out = append(out, fmt.Sprintf("%d-%d", start, end))
			continue
		}
		port, err := strconv.Atoi(p)
		if err != nil {
			return "", fmt.Errorf("端口 %q 不是有效数字", p)
		}
		if port < 1 || port > 65535 {
			return "", fmt.Errorf("端口 %d 超出范围 1..65535", port)
		}
		out = append(out, strconv.Itoa(port))
	}
	return strings.Join(out, ","), nil
}

func rangeContainsPort(normalized string, port int) bool {
	for _, part := range strings.Split(normalized, ",") {
		if strings.Contains(part, "-") {
			bounds := strings.Split(part, "-")
			start, _ := strconv.Atoi(bounds[0])
			end, _ := strconv.Atoi(bounds[1])
			if port >= start && port <= end {
				return true
			}
			continue
		}
		p, _ := strconv.Atoi(part)
		if p == port {
			return true
		}
	}
	return false
}

// EffectiveAddresses returns the enabled external access addresses of cfg in
// their configured order.
func EffectiveAddresses(cfg *Config) []ExternalAddress {
	if cfg == nil {
		return []ExternalAddress{}
	}
	out := make([]ExternalAddress, 0, len(cfg.ExternalAddresses))
	for _, a := range cfg.ExternalAddresses {
		if a.Enabled {
			out = append(out, a)
		}
	}
	return out
}
