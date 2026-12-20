package config

import (
	"path/filepath"
	"strings"
	"testing"
)

func TestSettingsDefaults(t *testing.T) {
	dataDir := t.TempDir()
	s := Default(dataDir)

	checks := []struct {
		name string
		got  any
		want any
	}{
		{"ListenHost", s.ListenHost, "127.0.0.1"},
		{"ListenPort", s.ListenPort, 38471},
		{"NetworkMode", s.NetworkMode, "loopback"},
		{"DevAllowPlaintextRemote", s.DevAllowPlaintextRemote, false},
		{"ExternalURL", s.ExternalURL, ""},
		{"RetentionDays", s.RetentionDays, 30},
		{"ScreenshotStorage", s.ScreenshotStorage, "session_cache"},
		{"MaxUploadBytes", s.MaxUploadBytes, int64(100 << 20)},
		{"MaxDownloadFileBytes", s.MaxDownloadFileBytes, int64(100 << 20)},
		{"MaxDownloadSessionBytes", s.MaxDownloadSessionBytes, int64(500 << 20)},
		{"MaxRequestBodyBytes", s.MaxRequestBodyBytes, int64(1 << 20)},
		{"EgoBrowserPath", s.EgoBrowserPath, ""},
		{"HandoffApprovalTTLSeconds", s.HandoffApprovalTTLSeconds, 120},
		{"MCPSessionIdleMinutes", s.MCPSessionIdleMinutes, 30},
		{"MaxSessionsPerKey", s.MaxSessionsPerKey, 4},
		{"MaxSessionsTotal", s.MaxSessionsTotal, 8},
		{"ListenAddr", s.ListenAddr(), "127.0.0.1:38471"},
	}
	for _, c := range checks {
		if c.got != c.want {
			t.Errorf("%s = %v, want %v", c.name, c.got, c.want)
		}
	}
	if len(s.AllowedHosts) != 0 || len(s.AllowedOrigins) != 0 {
		t.Errorf("allowed lists should be empty: %v %v", s.AllowedHosts, s.AllowedOrigins)
	}
	if len(s.UploadRoots) != 1 || s.UploadRoots[0] != filepath.Join(dataDir, "uploads") {
		t.Errorf("UploadRoots = %v, want [<dataDir>/uploads]", s.UploadRoots)
	}
	if s.DownloadRoot != filepath.Join(dataDir, "downloads") {
		t.Errorf("DownloadRoot = %q", s.DownloadRoot)
	}
	if err := s.Validate(dataDir); err != nil {
		t.Errorf("default settings must validate: %v", err)
	}
}

func TestSettingsValidateNetworkMode(t *testing.T) {
	dataDir := t.TempDir()
	cases := []struct {
		name    string
		mutate  func(*Settings)
		wantErr string
	}{
		{"loopback_default", func(s *Settings) {}, ""},
		{"any_addr_loopback_mode", func(s *Settings) { s.ListenHost = "0.0.0.0" }, "plaintext_remote_forbidden"},
		{"any_addr_dev_switch_off", func(s *Settings) { s.ListenHost = "0.0.0.0"; s.NetworkMode = "dev_plaintext" }, "plaintext_remote_forbidden"},
		{"any_addr_dev_switch_on", func(s *Settings) {
			s.ListenHost = "0.0.0.0"
			s.NetworkMode = "dev_plaintext"
			s.DevAllowPlaintextRemote = true
		}, ""},
		{"non_loopback_vpn", func(s *Settings) { s.ListenHost = "192.168.1.10"; s.NetworkMode = "vpn" }, ""},
		{"loopback_vpn", func(s *Settings) { s.NetworkMode = "vpn" }, ""},
		{"reverse_proxy_non_loopback", func(s *Settings) { s.ListenHost = "192.168.1.10"; s.NetworkMode = "reverse_proxy"; s.ExternalURL = "https://mcp.example.test/mcp" }, "reverse_proxy_requires_loopback"},
		{"reverse_proxy_loopback", func(s *Settings) { s.NetworkMode = "reverse_proxy"; s.ExternalURL = "https://mcp.example.test/mcp" }, ""},
		{"reverse_proxy_missing_external_url", func(s *Settings) { s.NetworkMode = "reverse_proxy" }, "external_url_required"},
		{"reverse_proxy_http_external_url", func(s *Settings) { s.NetworkMode = "reverse_proxy"; s.ExternalURL = "http://mcp.example.test/mcp" }, "invalid_external_url"},
		{"reverse_proxy_invalid_external_url", func(s *Settings) { s.NetworkMode = "reverse_proxy"; s.ExternalURL = "https://" }, "invalid_external_url"},
		{"loopback_custom_https_external_url", func(s *Settings) { s.ExternalURL = "https://mcp.example.test/mcp" }, ""},
		{"loopback_invalid_external_url", func(s *Settings) { s.ExternalURL = "ftp://mcp.example.test/mcp" }, "invalid_external_url"},
		{"invalid_host", func(s *Settings) { s.ListenHost = "not-an-ip" }, "invalid_listen_host"},
		{"empty_host", func(s *Settings) { s.ListenHost = "" }, "invalid_listen_host"},
		{"invalid_port_low", func(s *Settings) { s.ListenPort = 0 }, "invalid_listen_port"},
		{"invalid_port_high", func(s *Settings) { s.ListenPort = 70000 }, "invalid_listen_port"},
		{"invalid_retention_low", func(s *Settings) { s.RetentionDays = 0 }, "invalid_retention_days"},
		{"invalid_retention_high", func(s *Settings) { s.RetentionDays = 366 }, "invalid_retention_days"},
		{"invalid_network_mode", func(s *Settings) { s.NetworkMode = "cloud" }, "invalid_network_mode"},
		{"invalid_screenshot_storage", func(s *Settings) { s.ScreenshotStorage = "disk" }, "invalid_screenshot_storage"},
		{"relative_upload_root", func(s *Settings) { s.UploadRoots = []string{"relative/uploads"} }, "upload_root_not_absolute"},
		{"relative_download_root", func(s *Settings) { s.DownloadRoot = "relative/downloads" }, "download_root_not_absolute"},
		{"invalid_ttl", func(s *Settings) { s.HandoffApprovalTTLSeconds = 0 }, "invalid_approval_ttl"},
		{"invalid_session_limit", func(s *Settings) { s.MaxSessionsPerKey = 0 }, "invalid_session_limit"},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			s := Default(dataDir)
			tc.mutate(&s)
			err := s.Validate(dataDir)
			if tc.wantErr == "" {
				if err != nil {
					t.Fatalf("Validate() = %v, want nil", err)
				}
				return
			}
			if err == nil {
				t.Fatalf("Validate() = nil, want code %s", tc.wantErr)
			}
			if got := ErrorCode(err); got != tc.wantErr {
				t.Errorf("code = %q, want %q (err=%v)", got, tc.wantErr, err)
			}
		})
	}
}

func TestSettingsValidateStoredAllowsLegacyReverseProxy(t *testing.T) {
	dataDir := t.TempDir()
	s := Default(dataDir)
	s.NetworkMode = "reverse_proxy"
	if err := s.Validate(dataDir); ErrorCode(err) != "external_url_required" {
		t.Fatalf("Validate() = %v, want external_url_required", err)
	}
	if err := s.ValidateStored(dataDir); err != nil {
		t.Fatalf("ValidateStored() legacy reverse_proxy = %v, want nil", err)
	}
	s.ExternalURL = "http://mcp.example.test/mcp"
	if err := s.ValidateStored(dataDir); ErrorCode(err) != "invalid_external_url" {
		t.Fatalf("ValidateStored() invalid external URL = %v, want invalid_external_url", err)
	}
	s.ExternalURL = "https://mcp.example.test/mcp"
	if err := s.ValidateStored(dataDir); err != nil {
		t.Fatalf("ValidateStored() valid external URL = %v, want nil", err)
	}
}

func TestResolveDataDirOverride(t *testing.T) {
	dir := filepath.Join(t.TempDir(), "custom-data")
	t.Setenv("EGOMCP_DATA_DIR", dir)
	got, err := ResolveDataDir()
	if err != nil {
		t.Fatalf("ResolveDataDir: %v", err)
	}
	if got != dir {
		t.Errorf("ResolveDataDir = %q, want %q", got, dir)
	}
	if !strings.HasSuffix(got, "custom-data") {
		t.Errorf("unexpected path %q", got)
	}
}
