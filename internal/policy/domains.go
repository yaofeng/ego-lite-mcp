package policy

import (
	"fmt"
	"net"
	"net/url"
	"strings"

	"golang.org/x/net/idna"
)

// NormalizeHost lowercases and IDNA-normalises a hostname (or canonicalises an
// IP address). It rejects empty hosts, ports, paths, credentials and spaces.
func NormalizeHost(host string) (string, error) {
	h := strings.TrimSpace(host)
	if h == "" {
		return "", fmt.Errorf("empty host")
	}
	h = strings.TrimSuffix(strings.ToLower(h), ".")
	if h == "" {
		return "", fmt.Errorf("empty host")
	}
	if strings.ContainsAny(h, " \t\r\n/:@?#") {
		return "", fmt.Errorf("host %q contains invalid characters", host)
	}
	if strings.HasPrefix(h, "[") || strings.HasSuffix(h, "]") {
		return "", fmt.Errorf("host %q must not include brackets", host)
	}
	if ip := net.ParseIP(h); ip != nil {
		return strings.ToLower(ip.String()), nil
	}
	ascii, err := idna.Lookup.ToASCII(h)
	if err != nil {
		return "", fmt.Errorf("invalid host %q: %w", host, err)
	}
	ascii = strings.ToLower(ascii)
	if ascii == "" || strings.ContainsAny(ascii, " /:@?#[]*") {
		return "", fmt.Errorf("invalid host %q", host)
	}
	return ascii, nil
}

// ValidateDomainPattern validates one allowed_domains entry: hostname, IP or
// `*.example.com` wildcard (matches any subdomain, not the apex itself).
func ValidateDomainPattern(pattern string) error {
	p := strings.TrimSpace(pattern)
	if p == "" {
		return fmt.Errorf("empty domain pattern")
	}
	if p != pattern {
		return fmt.Errorf("domain pattern %q has leading/trailing whitespace", pattern)
	}
	if strings.HasPrefix(p, "*.") {
		base := p[2:]
		if base == "" || strings.Contains(base, "*") {
			return fmt.Errorf("invalid wildcard pattern %q", pattern)
		}
		if _, err := NormalizeHost(base); err != nil {
			return err
		}
		if ip := net.ParseIP(base); ip != nil {
			return fmt.Errorf("wildcard pattern %q cannot use an IP address", pattern)
		}
		return nil
	}
	if strings.Contains(p, "*") {
		return fmt.Errorf("wildcard only allowed as leading '*.' in %q", pattern)
	}
	if _, err := NormalizeHost(p); err != nil {
		return err
	}
	return nil
}

// MatchHost checks host against allowed domain patterns. Empty patterns mean
// "no restriction".
func MatchHost(host string, patterns []string) (bool, error) {
	if len(patterns) == 0 {
		return true, nil
	}
	normalized, err := NormalizeHost(host)
	if err != nil {
		return false, err
	}
	for _, pattern := range patterns {
		if err := ValidateDomainPattern(pattern); err != nil {
			continue
		}
		if strings.HasPrefix(pattern, "*.") {
			base, err := NormalizeHost(pattern[2:])
			if err != nil {
				continue
			}
			if normalized != base && strings.HasSuffix(normalized, "."+base) {
				return true, nil
			}
			continue
		}
		exact, err := NormalizeHost(pattern)
		if err != nil {
			continue
		}
		if normalized == exact {
			return true, nil
		}
	}
	return false, nil
}

// ValidateURL validates that rawURL is an allowed http/https URL and that its
// host matches patterns. It returns the normalised host. Policy violations use
// the `domain_not_allowed` code.
func ValidateURL(rawURL string, patterns []string) (string, *ToolError) {
	trimmed := strings.TrimSpace(rawURL)
	if trimmed == "" {
		return "", ToolErr("domain_not_allowed", "empty URL")
	}
	u, err := url.Parse(trimmed)
	if err != nil {
		return "", ToolErr("domain_not_allowed", "invalid URL")
	}
	scheme := strings.ToLower(u.Scheme)
	if scheme != "http" && scheme != "https" {
		return "", ToolErr("domain_not_allowed", "only http/https URLs are allowed")
	}
	if u.User != nil {
		return "", ToolErr("domain_not_allowed", "URLs with credentials are not allowed")
	}
	host := u.Hostname()
	if host == "" {
		return "", ToolErr("domain_not_allowed", "URL has no host")
	}
	normalized, err := NormalizeHost(host)
	if err != nil {
		return "", ToolErr("domain_not_allowed", "invalid URL host")
	}
	ok, err := MatchHost(normalized, patterns)
	if err != nil {
		return "", ToolErr("domain_not_allowed", "invalid host")
	}
	if !ok {
		return "", ToolErr("domain_not_allowed", "host "+normalized+" is not allowed")
	}
	return normalized, nil
}
