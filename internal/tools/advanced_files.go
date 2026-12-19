package tools

import (
	"context"
	"encoding/json"
	"errors"
	"os"
	"path/filepath"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/files"
	"github.com/yaofeng/ego-lite-mcp/internal/policy"
	"github.com/yaofeng/ego-lite-mcp/internal/session"
)

func (r *Registry) toolFileUpload(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		LocalPath  string `json:"local_path"`
		Selector   string `json:"selector"`
		Ref        string `json:"ref"`
		SnapshotID string `json:"snapshot_id"`
	}
	if err := json.Unmarshal(raw, &a); err != nil {
		return ErrorResult("invalid_params", "invalid file_upload arguments")
	}
	if a.Selector == "" && a.Ref == "" {
		return ErrorResult("invalid_params", "file_upload requires selector or ref")
	}
	if terr := lease.CheckSnapshotRef(a.Ref, a.SnapshotID); terr != nil {
		return errorResult(terr)
	}
	uploadRoots, _, maxUpload, _, _ := r.fileSettings()
	upload, ferr := policy.ResolveUploadPath(a.LocalPath, uploadRoots, maxUpload)
	if ferr != nil {
		return ErrorResult(ferr.Code, ferr.Message)
	}
	stagedPath, sha, cleanup, err := files.StageUpload(r.deps.DataDir, call.RequestID, upload)
	if err != nil {
		return ErrorResult("file_staging_failed", "failed to stage upload file")
	}
	// Remove the staging copy when this request finishes, then keep a bounded
	// late-write cleanup timer only after completion. Never schedule a timer
	// while RunOp is still using the staged path.
	defer cleanup()
	defer files.ScheduleCleanup(filepath.Dir(stagedPath), r.deps.CleanupDelay)
	args := map[string]any{
		"staged_path": stagedPath,
		"space_name":  lease.Session.SpaceName,
	}
	if a.Selector != "" {
		args["selector"] = a.Selector
	}
	if a.Ref != "" {
		args["ref"] = a.Ref
		args["snapshot_id"] = a.SnapshotID
	}
	if _, terr := lease.RunOp(ctx, "upload", args, TimeoutFile); terr != nil {
		return errorResult(terr)
	}
	lease.InvalidateSnapshot()
	return OKResult(map[string]any{
		"session_id": lease.Session.ID,
		"name":       upload.Basename,
		"root_label": upload.RootLabel,
		"size_bytes": upload.SizeBytes,
		"sha256":     sha,
	})
}

func (r *Registry) toolFileDownload(ctx context.Context, call Call, lease *session.Lease, raw json.RawMessage) Result {
	var a struct {
		URL        string `json:"url"`
		Selector   string `json:"selector"`
		Ref        string `json:"ref"`
		SnapshotID string `json:"snapshot_id"`
		TimeoutMS  int    `json:"timeout_ms"`
	}
	if err := json.Unmarshal(raw, &a); err != nil {
		return ErrorResult("invalid_params", "invalid file_download arguments")
	}
	if a.URL == "" && a.Selector == "" && a.Ref == "" {
		return ErrorResult("invalid_params", "file_download requires url, selector or ref")
	}
	if a.URL != "" {
		if _, terr := policy.ValidateURL(a.URL, lease.Permission.AllowedDomains); terr != nil {
			return errorResult(terr)
		}
	}
	if terr := lease.CheckSnapshotRef(a.Ref, a.SnapshotID); terr != nil {
		return errorResult(terr)
	}
	stagingDir, stagingFile, err := files.PrepareDownloadStaging(r.deps.DataDir, call.RequestID)
	if err != nil {
		return ErrorResult("file_staging_failed", "failed to prepare download staging")
	}
	// Start the bounded late-write cleanup timer only when this request returns
	// (success, failure or cancellation). Scheduling it before RunOp let the
	// timer delete an in-flight download's staging file on slow runtimes.
	defer files.ScheduleCleanup(stagingDir, r.deps.CleanupDelay)

	if a.TimeoutMS <= 0 || time.Duration(a.TimeoutMS)*time.Millisecond > TimeoutFile {
		a.TimeoutMS = int(TimeoutFile / time.Millisecond)
	}
	args := map[string]any{
		"save_to":    stagingFile,
		"space_name": lease.Session.SpaceName,
		"timeout_ms": a.TimeoutMS,
	}
	if a.URL != "" {
		args["url"] = a.URL
	}
	if a.Selector != "" {
		args["selector"] = a.Selector
	}
	if a.Ref != "" {
		args["ref"] = a.Ref
		args["snapshot_id"] = a.SnapshotID
	}
	res, terr := lease.RunOp(ctx, "download", args, time.Duration(a.TimeoutMS)*time.Millisecond)
	if terr != nil {
		_ = os.RemoveAll(stagingDir)
		requestCanceled := terr.Code == "canceled" || terr.Code == "upstream_timeout" || terr.Code == "key_revoked" || terr.Code == "key_disabled" || ctx.Err() != nil
		underlying := "unknown"
		switch terr.Code {
		case "upstream_error", "upstream_protocol_error", "invalid_params":
			underlying = "failed"
		}
		return errorResultWith(terr.Code, terr.Message, map[string]any{
			"request_canceled":    requestCanceled,
			"underlying_transfer": underlying,
			"delivered":           false,
		})
	}

	_, downloadRoot, _, maxDownloadFile, maxDownloadSession := r.fileSettings()
	// Gate delivery on: not canceled AND still authorized (fresh key check).
	if ctx.Err() != nil {
		_ = os.RemoveAll(stagingDir)
		return errorResultWith("canceled", "download request was canceled before delivery", map[string]any{
			"request_canceled": true, "underlying_transfer": "completed", "delivered": false,
		})
	}
	if ferr := lease.CheckToolFresh("file_download"); ferr != nil {
		_ = os.RemoveAll(stagingDir)
		return errorResultWith(ferr.Code, ferr.Message, map[string]any{
			"request_canceled": true, "underlying_transfer": "completed", "delivered": false,
		})
	}
	if terr := lease.VerifyDomainsAfterAction(ctx); terr != nil {
		_ = os.RemoveAll(stagingDir)
		return errorResultWith(terr.Code, terr.Message, map[string]any{
			"request_canceled": false, "underlying_transfer": "completed", "delivered": false,
		})
	}

	suggested := "download.bin"
	if len(res.Data) > 0 {
		var d struct {
			SuggestedName string `json:"suggested_name"`
		}
		if json.Unmarshal(res.Data, &d) == nil && d.SuggestedName != "" {
			suggested = d.SuggestedName
		}
	}
	info, statErr := os.Stat(stagingFile)
	if statErr != nil || !info.Mode().IsRegular() {
		_ = os.RemoveAll(stagingDir)
		return errorResultWith("file_download_failed", "runtime produced no download file", map[string]any{
			"request_canceled": false, "underlying_transfer": "failed", "delivered": false,
		})
	}
	if maxDownloadFile > 0 && info.Size() > maxDownloadFile {
		_ = os.RemoveAll(stagingDir)
		return errorResultWith("file_too_large", "download exceeds per-file size limit", map[string]any{
			"request_canceled": false, "underlying_transfer": "completed", "delivered": false,
		})
	}
	// Final pre-delivery re-check immediately before the atomic rename: the
	// request must still be live and the key must still hold file_download.
	if ctx.Err() != nil || lease.CheckToolFresh("file_download") != nil {
		_ = os.RemoveAll(stagingDir)
		code, msg := "canceled", "download request was canceled before delivery"
		requestCanceled := true
		if ctx.Err() == nil {
			if ferr := lease.CheckToolFresh("file_download"); ferr != nil {
				code, msg = ferr.Code, ferr.Message
			}
		}
		return errorResultWith(code, msg, map[string]any{
			"request_canceled": requestCanceled, "underlying_transfer": "completed", "delivered": false,
		})
	}
	if qerr := r.reserveDownloadBytes(lease.Session.ID, info.Size(), maxDownloadSession); qerr != nil {
		_ = os.RemoveAll(stagingDir)
		return errorResultWith(qerr.Code, qerr.Message, map[string]any{
			"request_canceled": false, "underlying_transfer": "completed", "delivered": false,
		})
	}
	name, relativePath, size, sha, err := files.DeliverDownload(stagingFile, stagingDir, downloadRoot, lease.Session.ID, suggested)
	if err != nil {
		_ = os.RemoveAll(stagingDir)
		return errorResultWith("file_delivery_failed", "failed to deliver download atomically", map[string]any{
			"request_canceled": false, "underlying_transfer": "completed", "delivered": false,
		})
	}
	lease.InvalidateSnapshot()
	return OKResult(map[string]any{
		"session_id":          lease.Session.ID,
		"name":                name,
		"relative_path":       relativePath,
		"size_bytes":          size,
		"sha256":              sha,
		"request_canceled":    false,
		"underlying_transfer": "completed",
		"delivered":           true,
	})
}

func (r *Registry) reserveDownloadBytes(sessionID string, size, maxSession int64) *policy.ToolError {
	q := r.deps.quota
	q.mu.Lock()
	defer q.mu.Unlock()
	if q.bytes == nil {
		q.bytes = map[string]int64{}
	}
	if maxSession <= 0 {
		maxSession = 500 << 20
	}
	if q.bytes[sessionID]+size > maxSession {
		return policy.ToolErr("file_download_limit_exceeded", "per-session download quota exceeded")
	}
	q.bytes[sessionID] += size
	return nil
}

func errorResultWith(code, message string, extra map[string]any) Result {
	res := ErrorResult(code, message)
	for k, v := range extra {
		res.StructuredContent[k] = v
	}
	return res
}

var _ = errors.Is
