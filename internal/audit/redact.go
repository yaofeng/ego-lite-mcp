// Package audit records redacted request/step history, retention and
// screenshot storage (R-AUDIT).
package audit

import (
	"crypto/sha256"
	"encoding/hex"
	"encoding/json"
	"fmt"
	"net/url"
	"path/filepath"
	"regexp"
	"sort"
	"strings"

	"github.com/yaofeng/ego-lite-mcp/internal/policy"
)

const (
	// MaxAuditFieldBytes caps each stored audit JSON/text field.
	MaxAuditFieldBytes = 8 * 1024
	// MaxErrorTextBytes caps error text before storing.
	MaxErrorTextBytes = 1024
)

var egomcpTokenPattern = regexp.MustCompile(`egomcp_[A-Za-z0-9_-]+`)

// Truncate limits s to at most maxBytes bytes without splitting a UTF-8 rune.
func Truncate(s string, maxBytes int) string {
	if maxBytes <= 0 || len(s) <= maxBytes {
		return s
	}
	cut := maxBytes
	for cut > 0 && (s[cut]&0xC0) == 0x80 {
		cut--
	}
	return s[:cut]
}

// SanitizeErrorText removes API tokens and truncates to 1024 bytes.
func SanitizeErrorText(s string) string {
	s = egomcpTokenPattern.ReplaceAllString(s, "egomcp_<redacted>")
	return Truncate(s, MaxErrorTextBytes)
}

// RedactURL keeps scheme+host+path and replaces query/fragment with counts.
func RedactURL(raw string) string {
	u, err := url.Parse(strings.TrimSpace(raw))
	if err != nil || u.Scheme == "" {
		return "<invalid-url>"
	}
	out := u.Scheme + "://" + u.Host + u.Path
	if u.RawQuery != "" {
		count := 0
		if vals, err := url.ParseQuery(u.RawQuery); err == nil {
			for _, v := range vals {
				count += len(v)
			}
			if len(vals) == 0 {
				count = len(u.RawQuery)
			}
		} else {
			count = len(u.RawQuery)
		}
		out += fmt.Sprintf("?<redacted:%d_params>", count)
	}
	if u.Fragment != "" {
		out += fmt.Sprintf("#<redacted:%d_chars>", len(u.Fragment))
	}
	return out
}

func copyStringMap(in map[string]any) map[string]any {
	out := make(map[string]any, len(in))
	for k, v := range in {
		out[k] = v
	}
	return out
}

func scrubAny(v any) any {
	switch x := v.(type) {
	case string:
		return SanitizeErrorText(x)
	case map[string]any:
		m := make(map[string]any, len(x))
		for k, val := range x {
			m[k] = scrubAny(val)
		}
		return m
	case []any:
		out := make([]any, len(x))
		for i, val := range x {
			out[i] = scrubAny(val)
		}
		return out
	default:
		return v
	}
}

// RedactParams returns the redacted parameter JSON string for one tool call.
// Output is always <= 8 KiB and never contains tokens or raw sensitive values.
func RedactParams(tool string, raw json.RawMessage) string {
	if len(strings.TrimSpace(string(raw))) == 0 {
		return "{}"
	}
	var m map[string]any
	if err := json.Unmarshal(raw, &m); err != nil {
		return `{"redacted":"<unparseable>"}`
	}
	out := copyStringMap(m)
	switch tool {
	case "fill":
		if v, ok := out["value"]; ok {
			s, _ := v.(string)
			out["value"] = fmt.Sprintf("<redacted:%d_chars>", len([]rune(s)))
			out["value_len"] = len([]rune(s))
		}
	case "page_evaluate":
		if v, ok := out["expression"].(string); ok {
			sum := sha256.Sum256([]byte(v))
			delete(out, "expression")
			out["expression_sha256"] = hex.EncodeToString(sum[:])
			out["expression_len"] = len([]rune(v))
		}
	case "cdp_command":
		red := map[string]any{}
		if method, ok := out["method"].(string); ok {
			red["method"] = method
		}
		keys := []string{}
		size := 0
		if rawParams, ok := out["params"]; ok {
			if pm, ok := rawParams.(map[string]any); ok {
				for k := range pm {
					keys = append(keys, k)
				}
				sort.Strings(keys)
				if b, err := json.Marshal(pm); err == nil {
					size = len(b)
				}
			}
		}
		red["param_keys"] = keys
		red["params_bytes"] = size
		out = red
	case "file_upload":
		red := map[string]any{}
		if p, ok := out["local_path"].(string); ok {
			red["local_path_basename"] = filepath.Base(p)
		}
		for _, k := range []string{"selector", "ref", "snapshot_id"} {
			if v, ok := out[k]; ok {
				red[k] = v
			}
		}
		out = red
	case "file_download":
		red := map[string]any{}
		if u, ok := out["url"].(string); ok {
			red["url"] = RedactURL(u)
		}
		for _, k := range []string{"selector", "ref", "snapshot_id"} {
			if v, ok := out[k]; ok {
				red[k] = v
			}
		}
		out = red
	default:
		if u, ok := out["url"].(string); ok {
			out["url"] = RedactURL(u)
		}
		if uc, ok := out["url_contains"].(string); ok {
			out["url_contains"] = RedactURL(uc)
		}
	}
	scrubbed := scrubAny(out)
	data, err := json.Marshal(scrubbed)
	if err != nil {
		return `{"redacted":"<encode-error>"}`
	}
	if len(data) > MaxAuditFieldBytes {
		return string(data[:MaxAuditFieldBytes-32]) + `,"_truncated":true}`
	}
	return string(data)
}

// RedactResultSummary produces a compact <= 8 KiB summary of a tool result.
func RedactResultSummary(tool string, result any) string {
	if result == nil {
		return ""
	}
	var v any
	switch tool {
	case "screenshot":
		v = map[string]any{"stored": true}
	default:
		v = scrubAny(result)
	}
	data, err := json.Marshal(v)
	if err != nil {
		return ""
	}
	s := string(data)
	if len(s) > MaxAuditFieldBytes {
		s = Truncate(s, MaxAuditFieldBytes)
	}
	return s
}

// RedactAuditStepParams redacts batch step arguments using the step tool name.
func RedactAuditStepParams(tool string, raw json.RawMessage) string {
	return RedactParams(tool, raw)
}

// FileUploadResultSummary builds the audit-safe upload result summary (no
// absolute paths or contents).
func FileUploadResultSummary(upload policy.UploadFile, sha256Hex string) string {
	m := map[string]any{
		"name":       upload.Basename,
		"root_label": upload.RootLabel,
		"size_bytes": upload.SizeBytes,
		"sha256":     sha256Hex,
	}
	b, _ := json.Marshal(m)
	return string(b)
}
