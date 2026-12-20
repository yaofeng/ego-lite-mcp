package audit

import (
	"context"
	"crypto/rand"
	"encoding/hex"
	"encoding/json"
	"sync"
	"time"

	"github.com/yaofeng/ego-lite-mcp/internal/store"
)

// PurgeResult reports retention purge effects.
type PurgeResult struct {
	Requests    int64 `json:"requests"`
	Screenshots int   `json:"screenshots"`
}

// Recorder wraps store audit operations with redaction and retention.
type Recorder struct {
	st        *store.Store
	now       func() time.Time
	mu        sync.RWMutex
	retention time.Duration

	onTerminalMu sync.RWMutex
	onTerminal   func(data map[string]any)
}

// SetOnTerminal registers a callback invoked whenever an audit record reaches a
// terminal state (FinalizeRequest success or RecordEvent insert). Used by the
// sidecar to emit `audit.updated` IPC events.
func (r *Recorder) SetOnTerminal(fn func(data map[string]any)) {
	r.onTerminalMu.Lock()
	r.onTerminal = fn
	r.onTerminalMu.Unlock()
}

func (r *Recorder) notifyTerminal(data map[string]any) {
	r.onTerminalMu.RLock()
	fn := r.onTerminal
	r.onTerminalMu.RUnlock()
	if fn != nil {
		fn(data)
	}
}

// SetRetentionDays updates the retention window for subsequent purges.
func (r *Recorder) SetRetentionDays(days int) {
	if days <= 0 {
		days = 30
	}
	r.mu.Lock()
	r.retention = time.Duration(days) * 24 * time.Hour
	r.mu.Unlock()
}

// NewRecorder builds a recorder. retentionDays <= 0 defaults to 30.
func NewRecorder(st *store.Store, retentionDays int, now func() time.Time) *Recorder {
	if now == nil {
		now = time.Now
	}
	if retentionDays <= 0 {
		retentionDays = 30
	}
	return &Recorder{st: st, now: now, retention: time.Duration(retentionDays) * 24 * time.Hour}
}

// Now returns the recorder clock.
func (r *Recorder) Now() time.Time { return r.now() }

// Store exposes the underlying store.
func (r *Recorder) Store() *store.Store { return r.st }

// NewID generates a random prefixed id.
func NewID(prefix string) string {
	b := make([]byte, 8)
	_, _ = rand.Read(b)
	return prefix + hex.EncodeToString(b)
}

// BeginRequest inserts an in_progress audit row. Missing ID/TS are filled in.
func (r *Recorder) BeginRequest(rec store.AuditRequest) (store.AuditRequest, error) {
	if rec.ID == "" {
		rec.ID = NewID("req_")
	}
	if rec.TS == 0 {
		rec.TS = r.now().UnixMilli()
	}
	rec.ResultStatus = "in_progress"
	if rec.Decision == "" {
		rec.Decision = "na"
	}
	err := r.st.BeginRequest(rec)
	return rec, err
}

// FinalizeRequest transitions a request to its terminal state, sanitising
// summary/error text.
func (r *Recorder) FinalizeRequest(f store.FinalizeData) error {
	f.ResultSummary = Truncate(SanitizeErrorText(f.ResultSummary), MaxAuditFieldBytes)
	f.ErrorCode = Truncate(f.ErrorCode, 128)
	if err := r.st.FinalizeRequest(f); err != nil {
		return err
	}
	r.notifyTerminal(map[string]any{
		"id":            f.ID,
		"tool":          f.Tool,
		"mcp_method":    f.MCPMethod,
		"result_status": f.ResultStatus,
		"decision":      f.Decision,
		"session_id":    f.BrowserSessionID,
		"key_id":        f.KeyID,
		"error_code":    f.ErrorCode,
	})
	return nil
}

// RecordStep appends a redacted batch step.
func (r *Recorder) RecordStep(step store.AuditStep) error {
	if step.TS == 0 {
		step.TS = r.now().UnixMilli()
	}
	step.ResultSummary = Truncate(SanitizeErrorText(step.ResultSummary), MaxAuditFieldBytes)
	step.ErrorCode = Truncate(step.ErrorCode, 128)
	return r.st.AppendAuditStep(step)
}

// RecordEvent writes a terminal audit row for a local IPC/system event (e.g.
// key.permissions_changed, session.resumed).
func (r *Recorder) RecordEvent(eventName, keyID, keyName, decision, resultSummary, paramsJSON string) error {
	if decision == "" {
		decision = "allow"
	}
	rec := store.AuditRequest{
		ID:             NewID("req_"),
		TS:             r.now().UnixMilli(),
		MCPRequestID:   NewID("evt_"),
		MCPMethod:      "ipc",
		Tool:           eventName,
		KeyID:          keyID,
		KeyName:        keyName,
		Decision:       decision,
		ResultStatus:   "success",
		ParamsRedacted: Truncate(SanitizeErrorText(paramsJSON), MaxAuditFieldBytes),
		ResultSummary:  Truncate(SanitizeErrorText(resultSummary), MaxAuditFieldBytes),
	}
	if err := r.st.BeginRequest(rec); err != nil {
		return err
	}
	r.notifyTerminal(map[string]any{
		"id":            rec.ID,
		"tool":          eventName,
		"mcp_method":    "ipc",
		"result_status": rec.ResultStatus,
		"decision":      decision,
		"session_id":    "",
		"key_id":        keyID,
		"error_code":    "",
	})
	return nil
}

// Query executes a cursor-paginated audit query.
func (r *Recorder) Query(f store.AuditFilter) (store.AuditPage, error) {
	return r.st.QueryAudit(f)
}

// Stats returns aggregate audit statistics.
func (r *Recorder) Stats(f store.AuditFilter) (store.AuditStats, error) {
	return r.st.AuditStats(f)
}

// Steps returns batch steps for a request.
func (r *Recorder) Steps(requestID string) ([]store.AuditStep, error) {
	return r.st.ListAuditSteps(requestID)
}

// PurgeExpired deletes audit rows and persistent screenshots older than the
// retention window. Rows at exactly cutoff are kept.
func (r *Recorder) PurgeExpired(now time.Time, shots *ScreenshotStore) (PurgeResult, error) {
	r.mu.RLock()
	retention := r.retention
	r.mu.RUnlock()
	cutoff := now.Add(-retention)
	ms := cutoff.UnixMilli()
	res := PurgeResult{}
	tx, err := r.st.DB().Begin()
	if err != nil {
		return res, err
	}
	if _, err := tx.Exec(`DELETE FROM audit_steps WHERE request_id IN (SELECT id FROM audit_requests WHERE ts < ?)`, ms); err != nil {
		tx.Rollback()
		return res, err
	}
	stepRes, err := tx.Exec(`DELETE FROM audit_requests WHERE ts < ?`, ms)
	if err != nil {
		tx.Rollback()
		return res, err
	}
	res.Requests, _ = stepRes.RowsAffected()
	if err := tx.Commit(); err != nil {
		return res, err
	}
	if shots != nil {
		n, err := shots.PurgeOlderThan(cutoff)
		if err != nil {
			return res, err
		}
		res.Screenshots = n
	}
	return res, nil
}

// StartRetentionLoop runs PurgeExpired immediately and then every interval
// until ctx is cancelled.
func (r *Recorder) StartRetentionLoop(ctx context.Context, interval time.Duration, shots *ScreenshotStore) {
	if interval <= 0 {
		interval = 6 * time.Hour
	}
	go func() {
		ticker := time.NewTicker(interval)
		defer ticker.Stop()
		_, _ = r.PurgeExpired(r.now(), shots)
		for {
			select {
			case <-ctx.Done():
				return
			case <-ticker.C:
				_, _ = r.PurgeExpired(r.now(), shots)
			}
		}
	}()
}

// MustJSON marshals v or returns "null".
func MustJSON(v any) string {
	b, err := json.Marshal(v)
	if err != nil {
		return "null"
	}
	return string(b)
}
