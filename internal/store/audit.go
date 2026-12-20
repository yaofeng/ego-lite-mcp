package store

import (
	"encoding/base64"
	"fmt"
	"strings"
)

// AuditRequest is one row of audit_requests (one per HTTP request).
type AuditRequest struct {
	ID               string `json:"id"`
	TS               int64  `json:"ts"`
	MCPRequestID     string `json:"mcp_request_id"`
	MCPMethod        string `json:"mcp_method"`
	Tool             string `json:"tool"`
	KeyID            string `json:"key_id"`
	KeyName          string `json:"key_name"`
	BrowserSessionID string `json:"browser_session_id"`
	SpaceID          string `json:"space_id"`
	Profile          string `json:"profile"`
	ProtocolVersion  string `json:"protocol_version"`
	TransportMode    string `json:"transport_mode"`
	RemoteAddr       string `json:"remote_addr"`
	Decision         string `json:"decision"`
	ResultStatus     string `json:"result_status"`
	ErrorCode        string `json:"error_code"`
	DurationMs       int64  `json:"duration_ms"`
	ParamsRedacted   string `json:"params_redacted"`
	ResultSummary    string `json:"result_summary"`
	ScreenshotID     string `json:"screenshot_id"`
}

// AuditStep is one batch step row.
type AuditStep struct {
	RequestID      string `json:"request_id"`
	StepIndex      int    `json:"step_index"`
	TS             int64  `json:"ts"`
	Tool           string `json:"tool"`
	Decision       string `json:"decision"`
	ResultStatus   string `json:"result_status"`
	ErrorCode      string `json:"error_code"`
	DurationMs     int64  `json:"duration_ms"`
	ParamsRedacted string `json:"params_redacted"`
	ResultSummary  string `json:"result_summary"`
}

// FinalizeData carries the terminal state of an audit request.
type FinalizeData struct {
	ID               string
	MCPRequestID     string
	MCPMethod        string
	Tool             string
	KeyID            string
	KeyName          string
	BrowserSessionID string
	SpaceID          string
	Profile          string
	ProtocolVersion  string
	TransportMode    string
	Decision         string
	ResultStatus     string
	ErrorCode        string
	ResultSummary    string
	DurationMs       int64
	ScreenshotID     string
}

const auditColumns = `id, ts, mcp_request_id, mcp_method, tool, key_id, key_name, browser_session_id, space_id, profile, protocol_version, transport_mode, remote_addr, decision, result_status, error_code, duration_ms, params_redacted, result_summary, screenshot_id`

// BeginRequest inserts an audit request in the initial state.
func (s *Store) BeginRequest(a AuditRequest) error {
	if a.ResultStatus == "" {
		// Caller normally leaves it empty; callers that finalize synchronously
		// may pass a terminal status directly.
		a.ResultStatus = "in_progress"
	}
	if a.Decision == "" {
		a.Decision = "na"
	}
	_, err := s.db.Exec(`INSERT INTO audit_requests(`+auditColumns+`) VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		a.ID, a.TS, a.MCPRequestID, a.MCPMethod, a.Tool, a.KeyID, a.KeyName, a.BrowserSessionID, a.SpaceID,
		a.Profile, a.ProtocolVersion, a.TransportMode, a.RemoteAddr, a.Decision, a.ResultStatus, a.ErrorCode,
		a.DurationMs, a.ParamsRedacted, a.ResultSummary, a.ScreenshotID)
	return err
}

// FinalizeRequest transitions an audit request from in_progress to a terminal
// state exactly once.
func (s *Store) FinalizeRequest(f FinalizeData) error {
	if f.Decision == "" {
		f.Decision = "na"
	}
	res, err := s.db.Exec(`UPDATE audit_requests SET
		mcp_request_id = ?, mcp_method = ?, tool = ?, key_id = ?, key_name = ?,
		browser_session_id = ?, space_id = ?, profile = ?, protocol_version = ?, transport_mode = ?,
		decision = ?, result_status = ?, error_code = ?, duration_ms = ?, result_summary = ?, screenshot_id = ?
		WHERE id = ? AND result_status = 'in_progress'`,
		f.MCPRequestID, f.MCPMethod, f.Tool, f.KeyID, f.KeyName, f.BrowserSessionID, f.SpaceID,
		f.Profile, f.ProtocolVersion, f.TransportMode, f.Decision, f.ResultStatus, f.ErrorCode,
		f.DurationMs, f.ResultSummary, f.ScreenshotID, f.ID)
	if err != nil {
		return err
	}
	if n, _ := res.RowsAffected(); n == 0 {
		var exists int
		if err := s.db.QueryRow(`SELECT COUNT(*) FROM audit_requests WHERE id = ?`, f.ID).Scan(&exists); err != nil {
			return err
		}
		if exists > 0 {
			return ErrAlreadyFinalized
		}
		return ErrNotFound
	}
	return nil
}

// AppendAuditStep inserts one batch step row.
func (s *Store) AppendAuditStep(step AuditStep) error {
	if step.Decision == "" {
		step.Decision = "na"
	}
	_, err := s.db.Exec(`INSERT INTO audit_steps(request_id, step_index, ts, tool, decision, result_status, error_code, duration_ms, params_redacted, result_summary)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)`,
		step.RequestID, step.StepIndex, step.TS, step.Tool, step.Decision, step.ResultStatus, step.ErrorCode,
		step.DurationMs, step.ParamsRedacted, step.ResultSummary)
	return err
}

// AuditFilter selects audit rows.
type AuditFilter struct {
	KeyID     string   `json:"key_id"`
	Tool      string   `json:"tool"`
	Status    string   `json:"status"`
	Statuses  []string `json:"statuses"`
	Decision  string   `json:"decision"`
	Decisions []string `json:"decisions"`
	SessionID string   `json:"session_id"`
	FromMs    int64    `json:"from_ms"`
	ToMs      int64    `json:"to_ms"`
	Limit     int      `json:"limit"`
	Cursor    string   `json:"cursor"`
}

func auditWhere(f AuditFilter) (string, []any) {
	var clauses []string
	var args []any
	add := func(clause string, value any) {
		clauses = append(clauses, clause)
		args = append(args, value)
	}
	if f.KeyID != "" {
		add("key_id = ?", f.KeyID)
	}
	if f.Tool != "" {
		add("tool = ?", f.Tool)
	}
	if len(f.Statuses) > 0 {
		placeholders := make([]string, len(f.Statuses))
		for i, st := range f.Statuses {
			placeholders[i] = "?"
			args = append(args, st)
		}
		clauses = append(clauses, "result_status IN ("+strings.Join(placeholders, ", ")+")")
	} else if f.Status != "" {
		add("result_status = ?", f.Status)
	}
	if len(f.Decisions) > 0 {
		placeholders := make([]string, len(f.Decisions))
		for i, d := range f.Decisions {
			placeholders[i] = "?"
			args = append(args, d)
		}
		clauses = append(clauses, "decision IN ("+strings.Join(placeholders, ", ")+")")
	} else if f.Decision != "" {
		add("decision = ?", f.Decision)
	}
	if f.SessionID != "" {
		add("browser_session_id = ?", f.SessionID)
	}
	if f.FromMs > 0 {
		add("ts >= ?", f.FromMs)
	}
	if f.ToMs > 0 {
		add("ts <= ?", f.ToMs)
	}
	if len(clauses) == 0 {
		return "", nil
	}
	return "WHERE " + strings.Join(clauses, " AND "), args
}

func encodeAuditCursor(ts int64, id string) string {
	return base64.RawURLEncoding.EncodeToString([]byte(fmt.Sprintf("%d|%s", ts, id)))
}

func decodeAuditCursor(cursor string) (int64, string, error) {
	raw, err := base64.RawURLEncoding.DecodeString(cursor)
	if err != nil {
		return 0, "", fmt.Errorf("invalid cursor")
	}
	parts := strings.SplitN(string(raw), "|", 2)
	if len(parts) != 2 {
		return 0, "", fmt.Errorf("invalid cursor")
	}
	var ts int64
	if _, err := fmt.Sscanf(parts[0], "%d", &ts); err != nil {
		return 0, "", fmt.Errorf("invalid cursor")
	}
	return ts, parts[1], nil
}

// AuditPage is a paginated audit query result.
type AuditPage struct {
	Items      []AuditRequest `json:"items"`
	NextCursor string         `json:"next_cursor,omitempty"`
	Total      int            `json:"total"`
}

// QueryAudit returns a stable, cursor-paginated list ordered by (ts,id) DESC.
func (s *Store) QueryAudit(f AuditFilter) (AuditPage, error) {
	limit := f.Limit
	if limit <= 0 {
		limit = 50
	}
	if limit > 500 {
		limit = 500
	}
	where, args := auditWhere(f)
	if f.Cursor != "" {
		ts, id, err := decodeAuditCursor(f.Cursor)
		if err != nil {
			return AuditPage{}, err
		}
		if where == "" {
			where = "WHERE (ts < ? OR (ts = ? AND id < ?))"
		} else {
			where += " AND (ts < ? OR (ts = ? AND id < ?))"
		}
		args = append(args, ts, ts, id)
	}
	// Total ignores cursor/limit.
	var total int
	countWhere, countArgs := auditWhere(f)
	if err := s.db.QueryRow(`SELECT COUNT(*) FROM audit_requests `+countWhere, countArgs...).Scan(&total); err != nil {
		return AuditPage{}, err
	}
	query := `SELECT ` + auditColumns + ` FROM audit_requests ` + where + ` ORDER BY ts DESC, id DESC LIMIT ?`
	args = append(args, limit+1)
	rows, err := s.db.Query(query, args...)
	if err != nil {
		return AuditPage{}, err
	}
	defer rows.Close()
	page := AuditPage{Total: total}
	for rows.Next() {
		var a AuditRequest
		if err := rows.Scan(&a.ID, &a.TS, &a.MCPRequestID, &a.MCPMethod, &a.Tool, &a.KeyID, &a.KeyName,
			&a.BrowserSessionID, &a.SpaceID, &a.Profile, &a.ProtocolVersion, &a.TransportMode, &a.RemoteAddr,
			&a.Decision, &a.ResultStatus, &a.ErrorCode, &a.DurationMs, &a.ParamsRedacted, &a.ResultSummary, &a.ScreenshotID); err != nil {
			return AuditPage{}, err
		}
		page.Items = append(page.Items, a)
	}
	if err := rows.Err(); err != nil {
		return AuditPage{}, err
	}
	if len(page.Items) > limit {
		page.Items = page.Items[:limit]
		last := page.Items[len(page.Items)-1]
		page.NextCursor = encodeAuditCursor(last.TS, last.ID)
	}
	return page, nil
}

// AuditStats aggregates counts and duration for the filtered audit rows.
type AuditStats struct {
	Total           int            `json:"total"`
	ByStatus        map[string]int `json:"by_status"`
	ByDecision      map[string]int `json:"by_decision"`
	ByTool          map[string]int `json:"by_tool"`
	TotalDurationMs int64          `json:"total_duration_ms"`
	AvgDurationMs   float64        `json:"avg_duration_ms"`
	ErrorCount      int            `json:"error_count"`
	DeniedCount     int            `json:"denied_count"`
}

// AuditStats computes counts and duration stats for the filter.
func (s *Store) AuditStats(f AuditFilter) (AuditStats, error) {
	where, args := auditWhere(f)
	rows, err := s.db.Query(`SELECT result_status, decision, tool, duration_ms, error_code FROM audit_requests `+where, args...)
	if err != nil {
		return AuditStats{}, err
	}
	defer rows.Close()
	out := AuditStats{
		ByStatus:   map[string]int{},
		ByDecision: map[string]int{},
		ByTool:     map[string]int{},
	}
	for rows.Next() {
		var status, decision, tool, errCode string
		var duration int64
		if err := rows.Scan(&status, &decision, &tool, &duration, &errCode); err != nil {
			return AuditStats{}, err
		}
		out.Total++
		out.ByStatus[status]++
		out.ByDecision[decision]++
		out.ByTool[tool]++
		out.TotalDurationMs += duration
		if errCode != "" {
			out.ErrorCount++
		}
		if decision == "deny" {
			out.DeniedCount++
		}
	}
	if err := rows.Err(); err != nil {
		return AuditStats{}, err
	}
	if out.Total > 0 {
		out.AvgDurationMs = float64(out.TotalDurationMs) / float64(out.Total)
	}
	return out, nil
}

// StepRow is a stored batch step.
type StepRow struct {
	AuditStep
}

// ListAuditSteps returns steps for a request ordered by step_index.
func (s *Store) ListAuditSteps(requestID string) ([]AuditStep, error) {
	rows, err := s.db.Query(`SELECT request_id, step_index, ts, tool, decision, result_status, error_code, duration_ms, params_redacted, result_summary
		FROM audit_steps WHERE request_id = ? ORDER BY step_index ASC`, requestID)
	if err != nil {
		return nil, err
	}
	defer rows.Close()
	var out []AuditStep
	for rows.Next() {
		var st AuditStep
		if err := rows.Scan(&st.RequestID, &st.StepIndex, &st.TS, &st.Tool, &st.Decision, &st.ResultStatus, &st.ErrorCode, &st.DurationMs, &st.ParamsRedacted, &st.ResultSummary); err != nil {
			return nil, err
		}
		out = append(out, st)
	}
	return out, rows.Err()
}

// GetAuditRequest fetches one audit row by id.
func (s *Store) GetAuditRequest(id string) (AuditRequest, error) {
	var a AuditRequest
	err := s.db.QueryRow(`SELECT `+auditColumns+` FROM audit_requests WHERE id = ?`, id).Scan(
		&a.ID, &a.TS, &a.MCPRequestID, &a.MCPMethod, &a.Tool, &a.KeyID, &a.KeyName, &a.BrowserSessionID,
		&a.SpaceID, &a.Profile, &a.ProtocolVersion, &a.TransportMode, &a.RemoteAddr, &a.Decision,
		&a.ResultStatus, &a.ErrorCode, &a.DurationMs, &a.ParamsRedacted, &a.ResultSummary, &a.ScreenshotID)
	if err != nil {
		return AuditRequest{}, ErrNotFound
	}
	return a, nil
}
