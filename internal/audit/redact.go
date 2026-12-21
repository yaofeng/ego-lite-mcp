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

var (
	egomcpTokenPattern = regexp.MustCompile(`egomcp_[A-Za-z0-9_-]+`)
	egofrpTokenPattern = regexp.MustCompile(`egofrp_[A-Za-z0-9_-]+`)
)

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

// SanitizeErrorText removes API tokens and frps access tokens and truncates to
// 1024 bytes.
func SanitizeErrorText(s string) string {
	s = egomcpTokenPattern.ReplaceAllString(s, "egomcp_<redacted>")
	s = egofrpTokenPattern.ReplaceAllString(s, "egofrp_<redacted>")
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
	case "batch_steps":
		var typed struct {
			Steps []struct {
				Tool string          `json:"tool"`
				Args json.RawMessage `json:"args"`
			} `json:"steps"`
			StopOnError *bool `json:"stop_on_error"`
		}
		red := map[string]any{}
		if err := json.Unmarshal(raw, &typed); err == nil {
			steps := make([]map[string]any, 0, len(typed.Steps))
			for _, st := range typed.Steps {
				stepRed := map[string]any{"tool": st.Tool}
				// Surface tool redaction errors as a safe placeholder.
				if len(strings.TrimSpace(string(st.Args))) == 0 {
					stepRed["args_redacted"] = "{}"
				} else {
					stepRed["args_redacted"] = RedactParams(st.Tool, st.Args)
				}
				steps = append(steps, stepRed)
			}
			red["step_count"] = len(typed.Steps)
			red["steps"] = steps
			red["stop_on_error"] = true
			if typed.StopOnError != nil {
				red["stop_on_error"] = *typed.StopOnError
			}
		} else {
			red["redacted"] = "<unparseable>"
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

// resultSummaryAllowlist is the per-tool allowlist of metadata fields that may
// be persisted in audit result_summary. Page-derived content (snapshot trees,
// evaluation results, extracted items, batch step results, action "result"
// payloads, page titles, error messages and any unknown fields) is never
// copied; only the listed metadata (plus derived counts/hashes) is stored.
var resultSummaryAllowlist = map[string][]string{
	"session_create": {"session_id", "space_id", "space_name", "profile", "state", "ownership", "fresh_read_required"},
	"session_list":   {"session_count"},
	"session_close":  {"session_id", "state"},
	"handoff":        {"session_id", "state", "ownership"},
	"resume_request": {"session_id", "approval_id", "status", "expires_in_seconds"},
	"navigate":       {"session_id", "url"},
	"page_info":      {"session_id", "state", "url", "title_len"},
	"snapshot":       {"session_id", "snapshot_id", "snapshot_len"},
	"tabs_list":      {"session_id", "tab_count", "active_tab_id"},
	"tab_new":        {"session_id", "url", "tab_id"},
	"tab_select":     {"session_id", "tab_id", "target_id", "label"},
	"tab_close":      {"session_id", "tab_id", "target_id", "label", "closed"},
	"click":          {"session_id", "action", "ref", "selector"},
	"fill":           {"session_id", "action", "submitted", "ref", "selector"},
	"wait_for":       {"session_id", "waited"},
	"extract":        {"session_id", "mode", "item_count", "next_cursor"},
	"screenshot":     {"stored", "session_id", "screenshot_id", "mime", "size_bytes", "storage_mode"},
	"page_evaluate":  {"session_id", "size_bytes", "await_promise", "result_sha256", "result_bytes"},
	"cdp_command":    {"session_id", "method", "size_bytes"},
	"file_upload":    {"session_id", "name", "root_label", "size_bytes", "sha256"},
	"file_download":  {"session_id", "name", "size_bytes", "sha256", "request_canceled", "underlying_transfer", "delivered"},
	"batch_steps":    {"session_id", "total", "succeeded", "failed", "skipped", "stopped_early", "ok", "error_code"},
	// frp_access_info never stores the token or generated frpc configs; only
	// safe status/count scalars.
	"frp_access_info": {"ok", "code", "frps_status", "frps_running", "address_count", "credential_access", "token_restricted", "token_configured", "frps_version"},
}

func summaryScalar(v any) bool {
	switch v.(type) {
	case string, bool, float64, float32, int, int64, int32, uint64:
		return true
	default:
		return false
	}
}

func firstString(m map[string]any, keys ...string) string {
	for _, k := range keys {
		if s, ok := m[k].(string); ok && s != "" {
			return s
		}
	}
	return ""
}

// RedactResultSummary produces a compact <= 8 KiB summary of a tool result
// containing only the per-tool allowlisted metadata. It never stores page
// body/content (snapshot text, evaluation values, extracted items, batch step
// results, action result payloads or error messages).
func RedactResultSummary(tool string, result any) string {
	if result == nil {
		return ""
	}
	m, ok := result.(map[string]any)
	if !ok {
		return "{}"
	}
	allow, known := resultSummaryAllowlist[tool]
	if !known {
		return "{}"
	}
	allowed := make(map[string]bool, len(allow)+1)
	for _, k := range allow {
		allowed[k] = true
	}
	// error_code is common metadata for every tool (including error paths).
	allowed["error_code"] = true
	isError := false
	if ec, ok := m["error_code"].(string); ok && ec != "" {
		isError = true
	}
	out := make(map[string]any)
	copyAllowed := func(keys ...string) {
		for _, k := range keys {
			if !allowed[k] {
				continue
			}
			v, ok := m[k]
			if !ok || v == nil || !summaryScalar(v) {
				continue
			}
			if s, isStr := v.(string); isStr {
				if s == "" {
					continue
				}
				if k == "url" {
					s = RedactURL(s)
				}
				v = SanitizeErrorText(s)
			}
			out[k] = v
		}
	}
	copyAllowed(allow...)
	copyAllowed("error_code")

	// Derived metadata (never raw content). Error results skip content-derived
	// metadata (counts/hashes) so error paths only carry allowlisted scalars.
	if !isError {
		switch tool {
		case "snapshot":
			if s, ok := m["snapshot"].(string); ok {
				out["snapshot_len"] = len([]rune(s))
			}
		case "page_evaluate":
			if v, ok := m["result"]; ok && v != nil {
				if b, err := json.Marshal(v); err == nil {
					sum := sha256.Sum256(b)
					out["result_sha256"] = hex.EncodeToString(sum[:])
					out["result_bytes"] = len(b)
				}
			}
		case "extract":
			if items, ok := m["items"].([]any); ok {
				out["item_count"] = len(items)
			}
		case "tabs_list":
			if tabs, ok := m["tabs"].([]any); ok {
				out["tab_count"] = len(tabs)
				active := ""
				for _, t := range tabs {
					if tm, ok := t.(map[string]any); ok && tm["active"] == true {
						active = firstString(tm, "targetId", "id", "tabId", "label")
						if active != "" {
							break
						}
					}
				}
				if active != "" {
					out["active_tab_id"] = SanitizeErrorText(active)
				}
			}
		case "session_list":
			if sessions, ok := m["sessions"].([]any); ok {
				out["session_count"] = len(sessions)
			}
		case "page_info":
			if t, ok := m["title"].(string); ok {
				out["title_len"] = len([]rune(t))
			}
		}
	}
	// Ensure only allowlisted keys survive.
	for k := range out {
		if !allowed[k] {
			delete(out, k)
		}
	}
	data, err := json.Marshal(out)
	if err != nil {
		return "{}"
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
