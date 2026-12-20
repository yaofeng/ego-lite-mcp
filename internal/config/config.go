// Package config defines the persisted settings model, defaults and the
// R-NET listen/network validation rules.
package config

import (
	"errors"
	"fmt"
	"net"
	"net/url"
	"os"
	"path/filepath"
	"runtime"
	"strconv"
	"strings"
)

const (
	DefaultListenHost              = "127.0.0.1"
	DefaultListenPort              = 38471
	DefaultNetworkMode             = "loopback"
	DefaultRetentionDays           = 30
	DefaultScreenshotStorage       = "session_cache"
	DefaultMaxUploadBytes          = 100 << 20
	DefaultMaxDownloadFileBytes    = 100 << 20
	DefaultMaxDownloadSessionBytes = 500 << 20
	DefaultMaxRequestBodyBytes     = 1 << 20
	DefaultHandoffApprovalTTL      = 120
	DefaultMCPSessionIdleMinutes   = 30
	DefaultMaxSessionsPerKey       = 4
	DefaultMaxSessionsTotal        = 8
	MinRetentionDays               = 1
	MaxRetentionDays               = 365
)

// Error is a validation error with a stable machine-readable code.
type Error struct {
	Code    string
	Message string
}

func (e *Error) Error() string { return e.Code + ": " + e.Message }

// ErrorCode extracts the stable code of a validation error ("" if not one).
func ErrorCode(err error) string {
	var ce *Error
	if errors.As(err, &ce) {
		return ce.Code
	}
	return ""
}

// Settings is the complete runtime configuration persisted in state.db.
type Settings struct {
	ListenHost                string   `json:"listen_host"`
	ListenPort                int      `json:"listen_port"`
	NetworkMode               string   `json:"network_mode"`
	ExternalURL               string   `json:"external_url"`
	DevAllowPlaintextRemote   bool     `json:"dev_allow_plaintext_remote"`
	AllowedHosts              []string `json:"allowed_hosts"`
	AllowedOrigins            []string `json:"allowed_origins"`
	RetentionDays             int      `json:"retention_days"`
	ScreenshotStorage         string   `json:"screenshot_storage"`
	UploadRoots               []string `json:"upload_roots"`
	DownloadRoot              string   `json:"download_root"`
	MaxUploadBytes            int64    `json:"max_upload_bytes"`
	MaxDownloadFileBytes      int64    `json:"max_download_file_bytes"`
	MaxDownloadSessionBytes   int64    `json:"max_download_session_bytes"`
	MaxRequestBodyBytes       int64    `json:"max_request_body_bytes"`
	EgoBrowserPath            string   `json:"ego_browser_path"`
	HandoffApprovalTTLSeconds int      `json:"handoff_approval_ttl_seconds"`
	MCPSessionIdleMinutes     int      `json:"mcp_session_idle_minutes"`
	MaxSessionsPerKey         int      `json:"max_sessions_per_key"`
	MaxSessionsTotal          int      `json:"max_sessions_total"`
}

// Default returns the documented defaults with paths rooted at dataDir.
func Default(dataDir string) Settings {
	return Settings{
		ListenHost:                DefaultListenHost,
		ListenPort:                DefaultListenPort,
		NetworkMode:               DefaultNetworkMode,
		ExternalURL:               "",
		DevAllowPlaintextRemote:   false,
		AllowedHosts:              []string{},
		AllowedOrigins:            []string{},
		RetentionDays:             DefaultRetentionDays,
		ScreenshotStorage:         DefaultScreenshotStorage,
		UploadRoots:               []string{filepath.Join(dataDir, "uploads")},
		DownloadRoot:              filepath.Join(dataDir, "downloads"),
		MaxUploadBytes:            DefaultMaxUploadBytes,
		MaxDownloadFileBytes:      DefaultMaxDownloadFileBytes,
		MaxDownloadSessionBytes:   DefaultMaxDownloadSessionBytes,
		MaxRequestBodyBytes:       DefaultMaxRequestBodyBytes,
		EgoBrowserPath:            "",
		HandoffApprovalTTLSeconds: DefaultHandoffApprovalTTL,
		MCPSessionIdleMinutes:     DefaultMCPSessionIdleMinutes,
		MaxSessionsPerKey:         DefaultMaxSessionsPerKey,
		MaxSessionsTotal:          DefaultMaxSessionsTotal,
	}
}

// ListenAddr returns host:port for net.Listen.
func (s Settings) ListenAddr() string {
	return net.JoinHostPort(s.ListenHost, strconv.Itoa(s.ListenPort))
}

// IsLoopbackListen reports whether ListenHost is a loopback IP.
func (s Settings) IsLoopbackListen() bool {
	ip := net.ParseIP(strings.TrimSpace(s.ListenHost))
	return ip != nil && ip.IsLoopback()
}

// Validate enforces R-NET and value range rules for a settings update.
func (s Settings) Validate(dataDir string) error {
	return s.validate(dataDir, true)
}

// ValidateStored validates settings loaded from state.db at startup. Legacy
// reverse_proxy configs saved before external_url existed are accepted (the
// GUI shows the external URL as pending instead of blocking startup); any
// non-empty external_url is still validated.
func (s Settings) ValidateStored(dataDir string) error {
	return s.validate(dataDir, false)
}

func (s Settings) validate(dataDir string, requireExternalURL bool) error {
	host := strings.TrimSpace(s.ListenHost)
	if host == "" {
		return &Error{Code: "invalid_listen_host", Message: "listen host is empty"}
	}
	ip := net.ParseIP(host)
	if ip == nil {
		return &Error{Code: "invalid_listen_host", Message: fmt.Sprintf("listen host %q is not an IP address", host)}
	}
	loopback := ip.IsLoopback()
	if s.ListenPort < 1 || s.ListenPort > 65535 {
		return &Error{Code: "invalid_listen_port", Message: fmt.Sprintf("listen port %d out of range 1..65535", s.ListenPort)}
	}
	switch s.NetworkMode {
	case "loopback":
		if !loopback {
			return &Error{Code: "plaintext_remote_forbidden", Message: "loopback network mode only allows loopback listen addresses"}
		}
	case "vpn":
		// Loopback is always allowed; non-loopback is allowed in vpn mode.
	case "dev_plaintext":
		if !loopback && !s.DevAllowPlaintextRemote {
			return &Error{Code: "plaintext_remote_forbidden", Message: "non-loopback plaintext requires dev_allow_plaintext_remote=true"}
		}
	case "reverse_proxy":
		if !loopback {
			return &Error{Code: "reverse_proxy_requires_loopback", Message: "reverse_proxy mode must listen on loopback"}
		}
		if requireExternalURL && strings.TrimSpace(s.ExternalURL) == "" {
			return &Error{Code: "external_url_required", Message: "reverse_proxy mode requires external_url (https://host/path)"}
		}
	default:
		return &Error{Code: "invalid_network_mode", Message: fmt.Sprintf("unknown network_mode %q", s.NetworkMode)}
	}
	if ext := strings.TrimSpace(s.ExternalURL); ext != "" {
		if strings.ContainsAny(ext, " \t\r\n") {
			return &Error{Code: "invalid_external_url", Message: fmt.Sprintf("external_url %q contains whitespace", ext)}
		}
		u, err := url.Parse(ext)
		if err != nil || u.Host == "" || (u.Scheme != "http" && u.Scheme != "https") {
			return &Error{Code: "invalid_external_url", Message: fmt.Sprintf("external_url %q must be an http(s) URL with a host", ext)}
		}
		if s.NetworkMode == "reverse_proxy" && u.Scheme != "https" {
			return &Error{Code: "invalid_external_url", Message: fmt.Sprintf("reverse_proxy external_url %q must use https", ext)}
		}
	}
	if s.RetentionDays < MinRetentionDays || s.RetentionDays > MaxRetentionDays {
		return &Error{Code: "invalid_retention_days", Message: fmt.Sprintf("retention_days %d out of range %d..%d", s.RetentionDays, MinRetentionDays, MaxRetentionDays)}
	}
	switch s.ScreenshotStorage {
	case "session_cache", "persistent", "none":
	default:
		return &Error{Code: "invalid_screenshot_storage", Message: fmt.Sprintf("unknown screenshot_storage %q", s.ScreenshotStorage)}
	}
	if s.MaxUploadBytes <= 0 || s.MaxDownloadFileBytes <= 0 || s.MaxDownloadSessionBytes <= 0 || s.MaxRequestBodyBytes <= 0 {
		return &Error{Code: "invalid_size_limit", Message: "size limits must be positive"}
	}
	if s.HandoffApprovalTTLSeconds <= 0 {
		return &Error{Code: "invalid_approval_ttl", Message: "handoff_approval_ttl_seconds must be positive"}
	}
	if s.MCPSessionIdleMinutes <= 0 {
		return &Error{Code: "invalid_session_idle", Message: "mcp_session_idle_minutes must be positive"}
	}
	if s.MaxSessionsPerKey <= 0 || s.MaxSessionsTotal <= 0 {
		return &Error{Code: "invalid_session_limit", Message: "session limits must be positive"}
	}
	for _, root := range s.UploadRoots {
		if strings.TrimSpace(root) == "" || !filepath.IsAbs(root) {
			return &Error{Code: "upload_root_not_absolute", Message: fmt.Sprintf("upload root %q must be an absolute path", root)}
		}
	}
	if s.DownloadRoot != "" && !filepath.IsAbs(s.DownloadRoot) {
		return &Error{Code: "download_root_not_absolute", Message: fmt.Sprintf("download root %q must be an absolute path", s.DownloadRoot)}
	}
	for _, h := range s.AllowedHosts {
		if strings.TrimSpace(h) == "" {
			return &Error{Code: "invalid_allowed_host", Message: "allowed_hosts contains an empty entry"}
		}
	}
	for _, o := range s.AllowedOrigins {
		if strings.TrimSpace(o) == "" {
			return &Error{Code: "invalid_allowed_origin", Message: "allowed_origins contains an empty entry"}
		}
	}
	return nil
}

// ResolveDataDir returns the per-OS data directory. EGOMCP_DATA_DIR overrides
// it (useful for portable/dev runs and tests).
func ResolveDataDir() (string, error) {
	if override := strings.TrimSpace(os.Getenv("EGOMCP_DATA_DIR")); override != "" {
		return filepath.Abs(override)
	}
	switch runtime.GOOS {
	case "darwin":
		home, err := os.UserHomeDir()
		if err != nil {
			return "", err
		}
		return filepath.Join(home, "Library", "Application Support", "EgoLiteMCP"), nil
	case "windows":
		if local := os.Getenv("LOCALAPPDATA"); local != "" {
			return filepath.Join(local, "EgoLiteMCP"), nil
		}
		home, err := os.UserHomeDir()
		if err != nil {
			return "", err
		}
		return filepath.Join(home, "AppData", "Local", "EgoLiteMCP"), nil
	default:
		if xdg := os.Getenv("XDG_DATA_HOME"); xdg != "" {
			return filepath.Join(xdg, "ego-lite-mcp"), nil
		}
		home, err := os.UserHomeDir()
		if err != nil {
			return "", err
		}
		return filepath.Join(home, ".local", "share", "ego-lite-mcp"), nil
	}
}
