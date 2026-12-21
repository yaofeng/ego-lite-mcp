// Package policy holds the tool catalog, key permission filtering, domain
// matcher, CDP allowlist and file path rules (R-ADV / R-DOMAIN).
package policy

import (
	"encoding/json"
	"sort"
	"strings"
)

// Standard core scopes.
const (
	ScopeSession = "session"
	ScopeRead    = "read"
	ScopeAction  = "action"
	ScopeBatch   = "batch"
	ScopeHandoff = "handoff"
)

// Advanced capability names. The first four gate one advanced tool each;
// frp_credentials allows callers of the read-scope frp_access_info tool to
// receive the frps auth token (credential) instead of null.
const (
	CapPageScript     = "page_script"
	CapCDP            = "cdp"
	CapFileUpload     = "file_upload"
	CapFileDownload   = "file_download"
	CapFRPCredentials = "frp_credentials"
)

// ToolError is a structured tool-level error returned as MCP isError result.
type ToolError struct {
	Code    string `json:"code"`
	Message string `json:"message"`
}

func (e *ToolError) Error() string {
	if e == nil {
		return ""
	}
	return e.Code + ": " + e.Message
}

// ToolErr builds a ToolError.
func ToolErr(code, message string) *ToolError {
	return &ToolError{Code: code, Message: message}
}

// Advanced holds the per-key advanced capability switches (all default off).
type Advanced struct {
	PageScript     bool `json:"page_script"`
	CDP            bool `json:"cdp"`
	FileUpload     bool `json:"file_upload"`
	FileDownload   bool `json:"file_download"`
	FRPCredentials bool `json:"frp_credentials"`
}

// Permission is the effective permission for a key.
type Permission struct {
	Scopes         []string `json:"scopes"`
	Advanced       Advanced `json:"advanced"`
	AllowedDomains []string `json:"allowed_domains"`
	Profile        string   `json:"profile"`
}

// StandardScopes returns the five core scope names.
func StandardScopes() []string {
	return []string{ScopeSession, ScopeRead, ScopeAction, ScopeBatch, ScopeHandoff}
}

// DefaultPermission returns the new-key template: all core scopes, all
// advanced capabilities disabled, no domain restrictions.
func DefaultPermission(profile string) Permission {
	return Permission{
		Scopes:         StandardScopes(),
		Advanced:       Advanced{},
		AllowedDomains: []string{},
		Profile:        profile,
	}
}

func hasScope(p Permission, scope string) bool {
	for _, s := range p.Scopes {
		if s == scope {
			return true
		}
	}
	return false
}

func capabilityEnabled(a Advanced, capability string) bool {
	switch capability {
	case CapPageScript:
		return a.PageScript
	case CapCDP:
		return a.CDP
	case CapFileUpload:
		return a.FileUpload
	case CapFileDownload:
		return a.FileDownload
	case CapFRPCredentials:
		return a.FRPCredentials
	default:
		return false
	}
}

// EffectiveTools returns the tools visible to the permission, in catalog order.
func EffectiveTools(p Permission) []ToolSpec {
	var out []ToolSpec
	for _, spec := range AllTools() {
		if spec.Scope != "" {
			if hasScope(p, spec.Scope) {
				out = append(out, spec)
			}
			continue
		}
		if spec.Capability != "" && capabilityEnabled(p.Advanced, spec.Capability) {
			out = append(out, spec)
		}
	}
	return out
}

// CheckTool validates whether the permission may call name.
func CheckTool(name string, p Permission) error {
	spec, ok := ToolByName(name)
	if !ok {
		return ToolErr("tool_not_found", "unknown tool "+name)
	}
	if spec.Scope != "" {
		if !hasScope(p, spec.Scope) {
			return ToolErr("permission_denied", "missing scope "+spec.Scope+" for tool "+name)
		}
		return nil
	}
	if !capabilityEnabled(p.Advanced, spec.Capability) {
		return ToolErr("advanced_disabled", "advanced capability "+spec.Capability+" is disabled for this key")
	}
	return nil
}

// ValidatePermission checks scopes, domains and profile.
func ValidatePermission(p Permission) error {
	if strings.TrimSpace(p.Profile) == "" {
		return ToolErr("invalid_profile", "profile must not be empty")
	}
	standard := map[string]bool{}
	for _, s := range StandardScopes() {
		standard[s] = true
	}
	for _, s := range p.Scopes {
		if !standard[s] {
			return ToolErr("invalid_scope", "unknown scope "+s)
		}
	}
	for _, pattern := range p.AllowedDomains {
		if err := ValidateDomainPattern(pattern); err != nil {
			return ToolErr("invalid_domain", err.Error())
		}
	}
	return nil
}

// ParseStoredPermission decodes the JSON columns stored with a key. Missing or
// empty advanced fields default to false; missing scopes default to empty.
func ParseStoredPermission(scopesJSON, advancedJSON, domainsJSON, profile string) (Permission, error) {
	p := Permission{Profile: profile, Scopes: []string{}, AllowedDomains: []string{}}
	if strings.TrimSpace(scopesJSON) != "" {
		if err := json.Unmarshal([]byte(scopesJSON), &p.Scopes); err != nil {
			return p, err
		}
	}
	if strings.TrimSpace(advancedJSON) != "" {
		if err := json.Unmarshal([]byte(advancedJSON), &p.Advanced); err != nil {
			return p, err
		}
	}
	if strings.TrimSpace(domainsJSON) != "" {
		if err := json.Unmarshal([]byte(domainsJSON), &p.AllowedDomains); err != nil {
			return p, err
		}
	}
	return p, nil
}

// MarshalPermission encodes the permission JSON columns.
func MarshalPermission(p Permission) (scopesJSON, advancedJSON, domainsJSON string, err error) {
	scopes := p.Scopes
	if scopes == nil {
		scopes = []string{}
	}
	domains := p.AllowedDomains
	if domains == nil {
		domains = []string{}
	}
	sb, err := json.Marshal(scopes)
	if err != nil {
		return "", "", "", err
	}
	ab, err := json.Marshal(p.Advanced)
	if err != nil {
		return "", "", "", err
	}
	db, err := json.Marshal(domains)
	if err != nil {
		return "", "", "", err
	}
	return string(sb), string(ab), string(db), nil
}

// ToolNames returns the names of tools (helper for tests/docs).
func ToolNames(tools []ToolSpec) []string {
	names := make([]string, 0, len(tools))
	for _, t := range tools {
		names = append(names, t.Name)
	}
	sort.Strings(names)
	return names
}
