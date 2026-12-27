package tools

import (
	"context"
	"crypto/rand"
	"encoding/base64"
	"encoding/hex"
	"encoding/json"
	"errors"
	"os"
	"strconv"
	"strings"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/audit"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/session"
	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

func toolNewID(prefix string) string {
	b := make([]byte, 8)
	_, _ = rand.Read(b)
	return prefix + hex.EncodeToString(b)
}

func (r *Registry) toolNavigate(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		URL string `json:"url"`
	}
	if err := json.Unmarshal(raw, &a); err != nil {
		return ErrorResult("invalid_params", "invalid navigate arguments")
	}
	if _, terr := policy.ValidateURL(a.URL, lease.Permission.AllowedDomains); terr != nil {
		return errorResult(terr)
	}
	if _, terr := lease.RunOp(ctx, "navigate", map[string]any{"url": a.URL}, TimeoutNavigate); terr != nil {
		return errorResult(terr)
	}
	// A 302/redirect performed while navigating may land on a disallowed host.
	// Verify all tab URLs before reporting success and before persisting the
	// navigated URL/session state.
	if terr := lease.VerifyDomainsAfterAction(ctx); terr != nil {
		lease.InvalidateSnapshot()
		return errorResult(terr)
	}
	lease.Session.CurrentURL = a.URL
	lease.InvalidateSnapshot()
	return OKResult(map[string]any{"session_id": lease.Session.ID, "url": a.URL})
}

func (r *Registry) toolPageInfo(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	res, terr := lease.RunOp(ctx, "page_info", nil, TimeoutDefault)
	if terr != nil {
		return errorResult(terr)
	}
	currentURL := lease.Session.CurrentURL
	title := lease.Session.Title
	if len(res.Data) > 0 {
		var info struct {
			URL   string `json:"url"`
			Title string `json:"title"`
		}
		if json.Unmarshal(res.Data, &info) == nil {
			if info.URL != "" {
				currentURL = info.URL
				lease.Session.CurrentURL = info.URL
			}
			if info.Title != "" {
				title = info.Title
				lease.Session.Title = info.Title
			}
		}
	}
	return OKResult(map[string]any{
		"session_id": lease.Session.ID,
		"url":        currentURL,
		"title":      title,
		"state":      lease.Session.State,
	})
}

func (r *Registry) toolSnapshot(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		Scope string `json:"scope"`
		Root  string `json:"root"`
	}
	_ = json.Unmarshal(raw, &a)
	args := map[string]any{}
	if a.Scope != "" {
		args["scope"] = a.Scope
	}
	if a.Root != "" {
		args["root"] = a.Root
	}
	res, terr := lease.RunOp(ctx, "snapshot", args, TimeoutDefault)
	if terr != nil {
		return errorResult(terr)
	}
	snapID := toolNewID("snap_")
	lease.Session.SnapshotID = snapID
	lease.Session.FreshReadRequired = false
	fields := map[string]any{
		"session_id":  lease.Session.ID,
		"snapshot_id": snapID,
	}
	if len(res.Data) > 0 {
		var data any
		if json.Unmarshal(res.Data, &data) == nil {
			fields["snapshot"] = data
		}
	} else {
		fields["snapshot"] = map[string]any{}
	}
	return OKResult(fields)
}

func (r *Registry) toolTabsList(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	res, terr := lease.RunOp(ctx, "tabs_list", nil, TimeoutDefault)
	if terr != nil {
		return errorResult(terr)
	}
	var tabs any = []any{}
	if len(res.Data) > 0 {
		var data any
		if json.Unmarshal(res.Data, &data) == nil {
			tabs = data
		}
	}
	return OKResult(map[string]any{"session_id": lease.Session.ID, "tabs": tabs})
}

type tabOpData struct {
	TabID    string `json:"tab_id"`
	TargetID string `json:"target_id"`
	Label    string `json:"label"`
	Closed   bool   `json:"closed"`
	Selected bool   `json:"selected"`
}

func parseTabOpData(data json.RawMessage) tabOpData {
	var td tabOpData
	if len(data) > 0 {
		_ = json.Unmarshal(data, &td)
	}
	return td
}

func firstNonEmpty(vals ...string) string {
	for _, v := range vals {
		if v != "" {
			return v
		}
	}
	return ""
}

func (r *Registry) toolTabNew(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		URL string `json:"url"`
	}
	_ = json.Unmarshal(raw, &a)
	if a.URL != "" {
		if _, terr := policy.ValidateURL(a.URL, lease.Permission.AllowedDomains); terr != nil {
			return errorResult(terr)
		}
	}
	res, terr := lease.RunOp(ctx, "tab_new", map[string]any{"url": a.URL}, TimeoutDefault)
	if terr != nil {
		return errorResult(terr)
	}
	lease.InvalidateSnapshot()
	if terr := lease.VerifyDomainsAfterAction(ctx); terr != nil {
		return errorResult(terr)
	}
	td := parseTabOpData(res.Data)
	target := firstNonEmpty(td.TargetID, td.TabID, td.Label)
	if target != "" {
		lease.Session.SelectedTab = target
	}
	if a.URL != "" {
		lease.Session.CurrentURL = a.URL
	}
	fields := map[string]any{"session_id": lease.Session.ID, "url": a.URL}
	if target != "" {
		fields["tab_id"] = target
		fields["target_id"] = target
		if td.Label != "" {
			fields["label"] = td.Label
		}
	}
	return OKResult(fields)
}

func (r *Registry) toolTabSelect(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		TabID string `json:"tab_id"`
	}
	_ = json.Unmarshal(raw, &a)
	if a.TabID == "" {
		return ErrorResult("invalid_params", "tab_id is required")
	}
	res, terr := lease.RunOp(ctx, "tab_select", map[string]any{"tab_id": a.TabID}, TimeoutDefault)
	if terr != nil {
		return errorResult(terr)
	}
	td := parseTabOpData(res.Data)
	selected := firstNonEmpty(td.TargetID, td.TabID, td.Label, a.TabID)
	lease.Session.SelectedTab = selected
	lease.InvalidateSnapshot()
	if terr := lease.VerifyDomainsAfterAction(ctx); terr != nil {
		return errorResult(terr)
	}
	fields := map[string]any{"session_id": lease.Session.ID, "tab_id": a.TabID, "target_id": selected}
	if td.Label != "" {
		fields["label"] = td.Label
	}
	return OKResult(fields)
}

func (r *Registry) toolTabClose(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		TabID string `json:"tab_id"`
	}
	_ = json.Unmarshal(raw, &a)
	res, terr := lease.RunOp(ctx, "tab_close", map[string]any{"tab_id": a.TabID}, TimeoutDefault)
	if terr != nil {
		return errorResult(terr)
	}
	td := parseTabOpData(res.Data)
	closedID := firstNonEmpty(td.TargetID, td.TabID, td.Label, a.TabID)
	// If the closed tab was the session's selected target (or tab_close was
	// called without an id, meaning the selected/active tab), clear the stored
	// selection so subsequent page ops follow the runtime's remaining active
	// tab. Closing a different tab keeps the selected target intact.
	prevSelected := lease.Session.SelectedTab
	closingTrackedCurrent := a.TabID == "" || prevSelected == closedID || prevSelected == a.TabID ||
		(td.Label != "" && prevSelected == td.Label)
	lease.NoteTabClosed(prevSelected, closedID, a.TabID, td.Label, closingTrackedCurrent)
	if a.TabID == "" || prevSelected == "" || prevSelected == closedID || prevSelected == a.TabID ||
		(td.Label != "" && prevSelected == td.Label) {
		lease.Session.SelectedTab = ""
	}
	lease.InvalidateSnapshot()
	if terr := lease.VerifyDomainsAfterAction(ctx); terr != nil {
		return errorResult(terr)
	}
	fields := map[string]any{"session_id": lease.Session.ID, "tab_id": a.TabID}
	if closedID != "" {
		fields["tab_id"] = firstNonEmpty(a.TabID, closedID)
		fields["closed_tab_id"] = closedID
	}
	if td.Label != "" {
		fields["label"] = td.Label
	}
	return OKResult(fields)
}

func (r *Registry) toolClick(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		Ref        string `json:"ref"`
		Selector   string `json:"selector"`
		SnapshotID string `json:"snapshot_id"`
		TimeoutMS  int    `json:"timeout_ms"`
	}
	_ = json.Unmarshal(raw, &a)
	if a.Ref == "" && a.Selector == "" {
		return ErrorResult("invalid_params", "click requires ref or selector")
	}
	if terr := lease.CheckSnapshotRef(a.Ref, a.SnapshotID); terr != nil {
		return errorResult(terr)
	}
	args := map[string]any{"timeout_ms": a.TimeoutMS}
	if a.Ref != "" {
		args["ref"] = a.Ref
		args["snapshot_id"] = a.SnapshotID
	}
	if a.Selector != "" {
		args["selector"] = a.Selector
	}
	res, terr := lease.RunOp(ctx, "click", args, TimeoutDefault)
	if terr != nil {
		return errorResult(terr)
	}
	lease.InvalidateSnapshot()
	if terr := lease.VerifyDomainsAfterAction(ctx); terr != nil {
		return errorResult(terr)
	}
	fields := map[string]any{"session_id": lease.Session.ID, "action": "click"}
	if a.Ref != "" {
		fields["ref"] = a.Ref
	}
	if a.Selector != "" {
		fields["selector"] = a.Selector
	}
	if len(res.Data) > 0 {
		var data any
		if json.Unmarshal(res.Data, &data) == nil {
			fields["result"] = data
		}
	}
	return OKResult(fields)
}

func (r *Registry) toolFill(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		Ref        string `json:"ref"`
		Selector   string `json:"selector"`
		SnapshotID string `json:"snapshot_id"`
		Value      string `json:"value"`
		Submit     bool   `json:"submit"`
		TimeoutMS  int    `json:"timeout_ms"`
	}
	_ = json.Unmarshal(raw, &a)
	if a.Ref == "" && a.Selector == "" {
		return ErrorResult("invalid_params", "fill requires ref or selector")
	}
	if terr := lease.CheckSnapshotRef(a.Ref, a.SnapshotID); terr != nil {
		return errorResult(terr)
	}
	args := map[string]any{"value": a.Value, "submit": a.Submit, "timeout_ms": a.TimeoutMS}
	if a.Ref != "" {
		args["ref"] = a.Ref
		args["snapshot_id"] = a.SnapshotID
	}
	if a.Selector != "" {
		args["selector"] = a.Selector
	}
	if _, terr := lease.RunOp(ctx, "fill", args, TimeoutDefault); terr != nil {
		return errorResult(terr)
	}
	lease.InvalidateSnapshot()
	if a.Submit {
		if terr := lease.VerifyDomainsAfterAction(ctx); terr != nil {
			return errorResult(terr)
		}
	}
	fields := map[string]any{"session_id": lease.Session.ID, "action": "fill", "submitted": a.Submit}
	if a.Ref != "" {
		fields["ref"] = a.Ref
	}
	if a.Selector != "" {
		fields["selector"] = a.Selector
	}
	return OKResult(fields)
}

func (r *Registry) toolWaitFor(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		Selector    string `json:"selector"`
		Text        string `json:"text"`
		URLContains string `json:"url_contains"`
		LoadState   string `json:"load_state"`
		TimeoutMS   int    `json:"timeout_ms"`
	}
	_ = json.Unmarshal(raw, &a)
	if a.Selector == "" && a.Text == "" && a.URLContains == "" && a.LoadState == "" {
		return ErrorResult("invalid_params", "wait_for requires selector, text, url_contains or load_state")
	}
	timeoutMS := a.TimeoutMS
	if timeoutMS <= 0 {
		timeoutMS = int(TimeoutWait / time.Millisecond)
	}
	if timeoutMS > int(TimeoutWait/time.Millisecond) {
		timeoutMS = int(TimeoutWait / time.Millisecond)
	}
	args := map[string]any{"timeout_ms": timeoutMS}
	if a.Selector != "" {
		args["selector"] = a.Selector
	}
	if a.Text != "" {
		args["text"] = a.Text
	}
	if a.URLContains != "" {
		args["url_contains"] = a.URLContains
	}
	if a.LoadState != "" {
		args["load_state"] = a.LoadState
	}
	runTimeout := time.Duration(timeoutMS)*time.Millisecond + 3*time.Second
	_, terr := lease.RunOp(ctx, "wait_for", args, runTimeout)
	// A delayed redirect may complete while waiting — including when wait_for
	// itself times out or fails. Check domains on every return path so an
	// off-domain redirect blocks this call (domain_not_allowed) instead of
	// surfacing only a generic timeout; a same-domain timeout keeps its
	// original upstream error unchanged.
	if ctx.Err() == nil {
		if verr := lease.VerifyDomainsAfterAction(ctx); verr != nil {
			return errorResult(verr)
		}
	}
	if terr != nil {
		return errorResult(terr)
	}
	return OKResult(map[string]any{"session_id": lease.Session.ID, "waited": true})
}

func encodeExtractCursor(offset int) string {
	return base64.RawURLEncoding.EncodeToString([]byte("offset:" + strconv.Itoa(offset)))
}

func decodeExtractCursor(cursor string) (int, error) {
	if cursor == "" {
		return 0, nil
	}
	raw, err := base64.RawURLEncoding.DecodeString(cursor)
	if err != nil {
		return 0, err
	}
	parts := string(raw)
	if len(parts) <= len("offset:") || parts[:len("offset:")] != "offset:" {
		return 0, errors.New("bad cursor")
	}
	n, err := strconv.Atoi(parts[len("offset:"):])
	if err != nil || n < 0 {
		return 0, errors.New("bad cursor")
	}
	return n, nil
}

func (r *Registry) toolExtract(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		Mode     string `json:"mode"`
		Selector string `json:"selector"`
		Cursor   string `json:"cursor"`
		Limit    int    `json:"limit"`
	}
	_ = json.Unmarshal(raw, &a)
	offset, err := decodeExtractCursor(a.Cursor)
	if err != nil {
		return ErrorResult("invalid_params", "invalid cursor")
	}
	limit := a.Limit
	if limit <= 0 {
		limit = 50
	}
	args := map[string]any{"mode": a.Mode, "selector": a.Selector, "cursor": strconv.Itoa(offset), "offset": offset, "limit": limit}
	res, terr := lease.RunOp(ctx, "extract", args, TimeoutDefault)
	if terr != nil {
		return errorResult(terr)
	}
	var payload struct {
		Items      []any  `json:"items"`
		Total      *int   `json:"total"`
		NextCursor string `json:"next_cursor"`
	}
	items := []any{}
	nextCursor := ""
	if len(res.Data) > 0 {
		if json.Unmarshal(res.Data, &payload) == nil {
			if payload.Items != nil {
				items = payload.Items
			}
			nextCursor = payload.NextCursor
			if nextCursor == "" && payload.Total != nil && offset+len(items) < *payload.Total {
				nextCursor = encodeExtractCursor(offset + len(items))
			}
		} else {
			var v any
			if json.Unmarshal(res.Data, &v) == nil {
				items = []any{v}
			}
		}
	}
	fields := map[string]any{"session_id": lease.Session.ID, "mode": a.Mode, "items": items}
	if nextCursor != "" {
		fields["next_cursor"] = nextCursor
	}
	return OKResult(fields)
}

// extractScreenshotBytes turns the runtime screenshot payload into raw PNG
// bytes. Real ego-lite returns the PNG file path as a string; test doubles may
// return {data_base64} or {path}. Production never substitutes placeholder
// images: unreadable/absent payloads are reported as explicit errors.
func extractScreenshotBytes(data json.RawMessage) ([]byte, string, string) {
	trimmed := strings.TrimSpace(string(data))
	if trimmed == "" {
		return nil, "screenshot_read_failed", "runtime returned no screenshot payload"
	}
	var path string
	if err := json.Unmarshal(data, &path); err == nil {
		if strings.TrimSpace(path) == "" {
			return nil, "screenshot_read_failed", "runtime returned an empty screenshot path"
		}
		return readScreenshotFile(path)
	}
	var obj map[string]any
	if err := json.Unmarshal(data, &obj); err != nil {
		return nil, "screenshot_read_failed", "screenshot payload was not a path string or object"
	}
	for _, key := range []string{"path", "file", "png_path"} {
		if p, ok := obj[key].(string); ok && strings.TrimSpace(p) != "" {
			return readScreenshotFile(p)
		}
	}
	for _, key := range []string{"data_base64", "image_base64", "png_base64", "data"} {
		if encoded, ok := obj[key].(string); ok && encoded != "" {
			decoded, err := base64.StdEncoding.DecodeString(encoded)
			if err != nil {
				decoded, err = base64.RawStdEncoding.DecodeString(encoded)
			}
			if err != nil {
				return nil, "screenshot_read_failed", "screenshot base64 payload is invalid"
			}
			if len(decoded) == 0 {
				return nil, "screenshot_read_failed", "screenshot payload is empty"
			}
			return decoded, "", ""
		}
	}
	return nil, "screenshot_read_failed", "runtime screenshot payload has no path or image data"
}

func readScreenshotFile(path string) ([]byte, string, string) {
	info, err := os.Stat(path)
	if err != nil {
		return nil, "screenshot_read_failed", "screenshot file cannot be read: " + err.Error()
	}
	if !info.Mode().IsRegular() {
		return nil, "screenshot_read_failed", "screenshot path is not a regular file"
	}
	if info.Size() > audit.MaxScreenshotBytes {
		return nil, "screenshot_too_large", "screenshot exceeds 10 MiB limit"
	}
	data, err := os.ReadFile(path)
	if err != nil {
		return nil, "screenshot_read_failed", "screenshot file cannot be read: " + err.Error()
	}
	if len(data) == 0 {
		return nil, "screenshot_read_failed", "screenshot file is empty"
	}
	return data, "", ""
}

func (r *Registry) toolScreenshot(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		FullPage bool   `json:"full_page"`
		Selector string `json:"selector"`
	}
	_ = json.Unmarshal(raw, &a)
	if r.deps.Screenshots == nil || r.deps.Screenshots.Mode() == "none" {
		return ErrorResult("screenshot_storage_disabled", "screenshot storage is disabled")
	}
	res, terr := lease.RunOp(ctx, "screenshot", map[string]any{"full_page": a.FullPage, "selector": a.Selector}, TimeoutScreenshot)
	if terr != nil {
		return errorResult(terr)
	}
	data, code, msg := extractScreenshotBytes(res.Data)
	if code != "" {
		return ErrorResult(code, msg)
	}
	id, err := r.deps.Screenshots.Save(call.RequestID, lease.Session.ID, "image/png", data)
	if err != nil {
		switch {
		case errors.Is(err, audit.ErrScreenshotTooLarge):
			return ErrorResult("screenshot_too_large", "screenshot exceeds 10 MiB limit")
		case errors.Is(err, audit.ErrScreenshotDisabled):
			return ErrorResult("screenshot_storage_disabled", "screenshot storage is disabled")
		default:
			return ErrorResult("screenshot_storage_failed", "failed to store screenshot")
		}
	}
	out := OKResult(map[string]any{
		"session_id":    lease.Session.ID,
		"screenshot_id": id,
		"mime":          "image/png",
		"size_bytes":    len(data),
		"storage_mode":  r.deps.Screenshots.Mode(),
	})
	// Return the real PNG to the MCP client as an image content block so the
	// model can see the screenshot directly. The metadata stays in the text
	// block and structuredContent; the image is never written to the audit log.
	out.Content = append(out.Content, Content{
		Type:     "image",
		Data:     base64.StdEncoding.EncodeToString(data),
		MimeType: "image/png",
	})
	out.ScreenshotID = id
	return out
}

func (r *Registry) toolBatchSteps(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		Steps []struct {
			Tool string          `json:"tool"`
			Args json.RawMessage `json:"args"`
		} `json:"steps"`
		StopOnError *bool `json:"stop_on_error"`
	}
	if err := json.Unmarshal(raw, &a); err != nil {
		return ErrorResult("invalid_params", "invalid batch_steps arguments")
	}
	if len(a.Steps) == 0 || len(a.Steps) > 20 {
		return ErrorResult("invalid_params", "batch_steps requires 1..20 steps")
	}
	stopOnError := true
	if a.StopOnError != nil {
		stopOnError = *a.StopOnError
	}
	ctx, cancel := context.WithTimeout(ctx, TimeoutBatch)
	defer cancel()

	stepResults := make([]map[string]any, 0, len(a.Steps))
	succeeded, failed, skipped := 0, 0, 0
	stoppedEarly := false
	firstErrorCode, firstErrorMessage := "", ""
	var overallDecision = "allow"

	for i, step := range a.Steps {
		start := r.deps.Now()
		res := r.executeBatchStep(ctx, call, lease, step.Tool, step.Args)
		status := "success"
		if res.IsError {
			status = "error"
			if res.Decision == "deny" {
				status = "denied"
				overallDecision = "deny"
			}
		}
		if err := r.deps.Audit.RecordStep(store.AuditStep{
			RequestID:      call.RequestID,
			StepIndex:      i,
			TS:             start.UnixMilli(),
			Tool:           step.Tool,
			Decision:       res.Decision,
			ResultStatus:   status,
			ErrorCode:      res.ErrorCode,
			DurationMs:     r.deps.Now().Sub(start).Milliseconds(),
			ParamsRedacted: audit.RedactAuditStepParams(step.Tool, step.Args),
			ResultSummary:  audit.RedactResultSummary(step.Tool, res.StructuredContent),
		}); err != nil {
			// Audit failures must not silently drop step records.
			return ErrorResult("internal_error", "failed to record batch step audit")
		}
		stepView := map[string]any{"index": i, "tool": step.Tool, "ok": !res.IsError}
		if res.IsError {
			failed++
			stepView["error_code"] = res.ErrorCode
			if firstErrorCode == "" {
				firstErrorCode, firstErrorMessage = res.ErrorCode, stringField(res.StructuredContent, "message")
			}
		} else {
			succeeded++
			if sc := res.StructuredContent; sc != nil {
				if data, ok := sc["result"]; ok {
					stepView["result"] = data
				}
			}
		}
		stepResults = append(stepResults, stepView)

		if res.IsError && stopOnError {
			// Record remaining steps as skipped and stop executing.
			for j := i + 1; j < len(a.Steps); j++ {
				skipped++
				_ = r.deps.Audit.RecordStep(store.AuditStep{
					RequestID:      call.RequestID,
					StepIndex:      j,
					TS:             r.deps.Now().UnixMilli(),
					Tool:           a.Steps[j].Tool,
					Decision:       "na",
					ResultStatus:   "skipped",
					ParamsRedacted: audit.RedactAuditStepParams(a.Steps[j].Tool, a.Steps[j].Args),
				})
				stepResults = append(stepResults, map[string]any{"index": j, "tool": a.Steps[j].Tool, "ok": false, "skipped": true})
			}
			stoppedEarly = true
			break
		}
	}

	fields := map[string]any{
		"session_id":    lease.Session.ID,
		"total":         len(a.Steps),
		"succeeded":     succeeded,
		"failed":        failed,
		"skipped":       skipped,
		"stopped_early": stoppedEarly,
		"steps":         stepResults,
	}
	if failed > 0 {
		fields["ok"] = false
		fields["error_code"] = firstErrorCode
		fields["message"] = firstErrorMessage
		res := OKResult(fields)
		res.IsError = true
		res.Decision = overallDecision
		res.ErrorCode = firstErrorCode
		return res
	}
	return OKResult(fields)
}

func stringField(m map[string]any, key string) string {
	if m == nil {
		return ""
	}
	s, _ := m[key].(string)
	return s
}

func (r *Registry) executeBatchStep(ctx context.Context, call Call, lease *session.Lease, tool string, stepArgs json.RawMessage) Result {
	// Only the six allowed batch tools; nested batch/advanced/ref are rejected.
	switch tool {
	case "navigate", "click", "fill", "wait_for", "extract", "screenshot":
	default:
		return ErrorResult("invalid_params", "tool "+tool+" is not allowed in batch_steps")
	}
	argsMap := map[string]any{}
	if len(stepArgs) > 0 && string(stepArgs) != "null" {
		if err := json.Unmarshal(stepArgs, &argsMap); err != nil {
			return ErrorResult("invalid_params", "step args must be an object")
		}
	}
	if tool == "click" || tool == "fill" {
		if ref, _ := argsMap["ref"].(string); ref != "" {
			return ErrorResult("invalid_params", "batch steps must not use ref locators")
		}
		if sid, _ := argsMap["snapshot_id"].(string); sid != "" {
			return ErrorResult("invalid_params", "batch steps must not use snapshot_id")
		}
	}
	argsMap["browser_session_id"] = lease.Session.ID
	merged, _ := json.Marshal(argsMap)
	spec, _ := policy.ToolByName(tool)
	if terr := policy.ValidateArgs(spec, merged); terr != nil {
		return errorResult(terr)
	}
	// Step-by-step fresh permission check: revoking a scope or disabling the
	// key mid-batch blocks the next queued step immediately.
	if terr := lease.CheckToolFresh(tool); terr != nil {
		return errorResult(terr)
	}
	if terr := lease.CheckState(tool); terr != nil {
		return errorResult(terr)
	}
	// Re-verify the current tab domains before every batch step, including
	// reads, so a delayed redirect cannot leak page content or perform an
	// action on a disallowed page.
	if terr := lease.VerifyDomainsAfterAction(ctx); terr != nil {
		return errorResult(terr)
	}
	switch tool {
	case "navigate":
		return r.toolNavigate(ctx, call, lease, merged)
	case "click":
		return r.toolClick(ctx, call, lease, merged)
	case "fill":
		return r.toolFill(ctx, call, lease, merged)
	case "wait_for":
		return r.toolWaitFor(ctx, call, lease, merged)
	case "extract":
		return r.toolExtract(ctx, call, lease, merged)
	case "screenshot":
		return r.toolScreenshot(ctx, call, lease, merged)
	}
	return ErrorResult("invalid_params", "unsupported batch step")
}
