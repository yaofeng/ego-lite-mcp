//! Activity history / audit state model (Task 17).
//!
//! The filter JSON matches the Go `store.AuditFilter` fields used by the
//! real sidecar (`key_id`, `tool`, `statuses`, `decisions`, `session_id`,
//! `from_ms`, `to_ms`, `limit`, `cursor`). The desktop queries up to 500
//! records in one page; cursor pagination helpers are retained for backend
//! compatibility/tests.

use std::path::{Path, PathBuf};

use base64::Engine as _;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AuditRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub ts: i64,
    #[serde(default)]
    pub mcp_request_id: String,
    #[serde(default)]
    pub mcp_method: String,
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub key_id: String,
    #[serde(default)]
    pub key_name: String,
    #[serde(default)]
    pub browser_session_id: String,
    #[serde(default)]
    pub space_id: String,
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub protocol_version: String,
    #[serde(default)]
    pub transport_mode: String,
    #[serde(default)]
    pub remote_addr: String,
    #[serde(default)]
    pub decision: String,
    #[serde(default)]
    pub result_status: String,
    #[serde(default)]
    pub error_code: String,
    #[serde(default)]
    pub duration_ms: i64,
    #[serde(default)]
    pub params_redacted: String,
    #[serde(default)]
    pub result_summary: String,
    #[serde(default)]
    pub screenshot_id: String,
}

impl AuditRecord {
    pub fn is_terminal(&self) -> bool {
        self.result_status != "in_progress"
    }

    pub fn has_screenshot(&self) -> bool {
        !self.screenshot_id.is_empty()
    }
}

pub const AUDIT_STATUS_VALUES: [&str; 4] = ["success", "error", "denied", "timeout"];
pub const AUDIT_DECISION_VALUES: [&str; 2] = ["allow", "deny"];

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AuditFilter {
    #[serde(default)]
    pub key_id: String,
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub statuses: Vec<String>,
    #[serde(default)]
    pub decisions: Vec<String>,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub from_ms: i64,
    #[serde(default)]
    pub to_ms: i64,
}

impl AuditFilter {
    pub fn is_empty(&self) -> bool {
        self.key_id.trim().is_empty()
            && self.tool.trim().is_empty()
            && self.statuses.is_empty()
            && self.decisions.is_empty()
            && self.session_id.trim().is_empty()
            && self.from_ms == 0
            && self.to_ms == 0
    }

    pub fn insert_params(&self, map: &mut Map<String, Value>) {
        if !self.key_id.trim().is_empty() {
            map.insert("key_id".into(), json!(self.key_id.trim()));
        }
        if !self.tool.trim().is_empty() {
            map.insert("tool".into(), json!(self.tool.trim()));
        }
        if !self.statuses.is_empty() {
            map.insert("statuses".into(), json!(self.statuses));
        }
        if !self.decisions.is_empty() {
            map.insert("decisions".into(), json!(self.decisions));
        }
        if !self.session_id.trim().is_empty() {
            map.insert("session_id".into(), json!(self.session_id.trim()));
        }
        if self.from_ms > 0 {
            map.insert("from_ms".into(), json!(self.from_ms));
        }
        if self.to_ms > 0 {
            map.insert("to_ms".into(), json!(self.to_ms));
        }
    }
}

/// Editable filter form buffers.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AuditFilterForm {
    pub tool: String,
    pub key_id: String,
    pub session_id: String,
    pub statuses: Vec<String>,
    pub decisions: Vec<String>,
}

impl AuditFilterForm {
    pub fn to_filter(&self) -> AuditFilter {
        AuditFilter {
            key_id: self.key_id.trim().to_string(),
            tool: self.tool.trim().to_string(),
            statuses: self.statuses.clone(),
            decisions: self.decisions.clone(),
            session_id: self.session_id.trim().to_string(),
            from_ms: 0,
            to_ms: 0,
        }
    }

    fn ordered_after_toggle(current: &[String], value: &str, order: &[&str]) -> Vec<String> {
        if !order.contains(&value) {
            return current.to_vec();
        }
        let mut next: Vec<String> = current
            .iter()
            .filter(|v| v.as_str() != value)
            .cloned()
            .collect();
        if next.len() == current.len() {
            next.push(value.to_string());
        }
        next.sort_by_key(|v| order.iter().position(|o| *o == v).unwrap_or(usize::MAX));
        next
    }

    /// Toggle one status option; returns true when the selection changed.
    pub fn toggle_status(&mut self, value: &str) -> bool {
        let next = Self::ordered_after_toggle(&self.statuses, value, &AUDIT_STATUS_VALUES);
        let changed = next != self.statuses;
        self.statuses = next;
        changed
    }

    /// Toggle one decision option; returns true when the selection changed.
    pub fn toggle_decision(&mut self, value: &str) -> bool {
        let next = Self::ordered_after_toggle(&self.decisions, value, &AUDIT_DECISION_VALUES);
        let changed = next != self.decisions;
        self.decisions = next;
        changed
    }

    pub fn clear(&mut self) {
        self.tool.clear();
        self.key_id.clear();
        self.session_id.clear();
        self.statuses.clear();
        self.decisions.clear();
    }

    pub fn has_active_filters(&self) -> bool {
        !self.tool.trim().is_empty()
            || !self.key_id.trim().is_empty()
            || !self.session_id.trim().is_empty()
            || !self.statuses.is_empty()
            || !self.decisions.is_empty()
    }

    pub fn select_all_statuses(&mut self) {
        self.statuses = AUDIT_STATUS_VALUES.iter().map(|v| v.to_string()).collect();
    }

    pub fn clear_statuses(&mut self) {
        self.statuses.clear();
    }

    pub fn select_all_decisions(&mut self) {
        self.decisions = AUDIT_DECISION_VALUES
            .iter()
            .map(|v| v.to_string())
            .collect();
    }

    pub fn clear_decisions(&mut self) {
        self.decisions.clear();
    }

    pub fn status_label(&self) -> String {
        if self.statuses.is_empty() {
            "全部状态".to_string()
        } else {
            format!("状态 · {}", self.statuses.len())
        }
    }

    pub fn decision_label(&self) -> String {
        if self.decisions.is_empty() {
            "全部决策".to_string()
        } else {
            format!("决策 · {}", self.decisions.len())
        }
    }
}

/// Toolbar match count label: cap the displayed total at 500+ while keeping
/// the actual `page.total` intact in the model.
pub fn audit_match_count_label(total: usize) -> String {
    if total > 500 {
        "500+".to_string()
    } else {
        total.to_string()
    }
}

pub fn audit_status_label(value: &str) -> &'static str {
    match value {
        "success" => "成功",
        "error" => "错误",
        "denied" => "拒绝",
        "timeout" => "超时",
        _ => "未知",
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Default)]
pub struct AuditStats {
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub by_status: std::collections::BTreeMap<String, usize>,
    #[serde(default)]
    pub by_decision: std::collections::BTreeMap<String, usize>,
    #[serde(default)]
    pub by_tool: std::collections::BTreeMap<String, usize>,
    #[serde(default)]
    pub total_duration_ms: i64,
    #[serde(default)]
    pub avg_duration_ms: f64,
    #[serde(default)]
    pub error_count: usize,
    #[serde(default)]
    pub denied_count: usize,
}

impl AuditStats {
    pub fn from_value(value: &Value) -> Result<Self, String> {
        serde_json::from_value(value.clone()).map_err(|e| format!("invalid audit stats: {e}"))
    }

    /// Aggregate stats from a list of audit rows (used for local verification
    /// and tests; sidecar `audit.stats` is authoritative when loaded).
    pub fn aggregate(items: &[AuditRecord]) -> Self {
        let mut stats = AuditStats::default();
        for item in items {
            stats.total += 1;
            *stats
                .by_status
                .entry(if item.result_status.is_empty() {
                    "unknown".into()
                } else {
                    item.result_status.clone()
                })
                .or_insert(0) += 1;
            *stats
                .by_decision
                .entry(if item.decision.is_empty() {
                    "unknown".into()
                } else {
                    item.decision.clone()
                })
                .or_insert(0) += 1;
            if !item.tool.is_empty() {
                *stats.by_tool.entry(item.tool.clone()).or_insert(0) += 1;
            }
            stats.total_duration_ms += item.duration_ms;
            if item.result_status == "error"
                || item.result_status == "timeout"
                || item.result_status == "interrupted_unknown"
            {
                stats.error_count += 1;
            }
            if item.result_status == "denied" || item.decision == "deny" {
                stats.denied_count += 1;
            }
        }
        if stats.total > 0 {
            stats.avg_duration_ms = stats.total_duration_ms as f64 / stats.total as f64;
        }
        stats
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct ScreenshotPreview {
    pub id: String,
    pub mime: String,
    pub size_bytes: usize,
    pub path: PathBuf,
    pub bytes: Vec<u8>,
}

/// Per-record screenshot load failure. Rendered inline inside the matching
/// record; it never raises a global notification or page error banner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScreenshotError {
    pub id: String,
    pub message: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageApplyMode {
    First,
    Next,
    Prev,
    /// Background refresh of the applied filter; marks newly arrived ids for
    /// the temporary top-of-list highlight and preserves selection.
    Refresh,
}

/// Writes a screenshot preview file into `base_dir`, creating the directory if
/// it does not exist. On macOS `std::env::temp_dir()` honours `TMPDIR`, which
/// can point at a directory that has been removed or never existed; writing
/// directly then fails with `No such file or directory (os error 2)`.
fn write_screenshot_preview(base_dir: &Path, file_name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    if !base_dir.as_os_str().is_empty() {
        std::fs::create_dir_all(base_dir)
            .map_err(|e| format!("create screenshot preview directory: {e}"))?;
    }
    let path = base_dir.join(file_name);
    std::fs::write(&path, bytes).map_err(|e| format!("write screenshot preview: {e}"))?;
    Ok(path)
}

fn screenshot_preview_bases() -> Vec<PathBuf> {
    let mut bases = vec![std::env::temp_dir()];
    // Fallback to the desktop data directory (honours EGOMCP_DATA_DIR) when the
    // system temp directory is missing or not writable.
    if let Some(dir) = crate::ui_prefs::default_path().parent() {
        let fallback = dir.join("screenshot-previews");
        if !bases.iter().any(|base| base == &fallback) {
            bases.push(fallback);
        }
    }
    bases
}

fn save_screenshot_preview(safe_id: &str, bytes: &[u8]) -> Result<PathBuf, String> {
    let file_name = format!("egomcp-screenshot-{safe_id}.png");
    let mut last_error = "write screenshot preview: no writable directory".to_string();
    for base in screenshot_preview_bases() {
        match write_screenshot_preview(&base, &file_name, bytes) {
            Ok(path) => return Ok(path),
            Err(err) => last_error = err,
        }
    }
    Err(last_error)
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct AuditPageState {
    pub items: Vec<AuditRecord>,
    pub total: usize,
    pub next_cursor: Option<String>,
    /// Cursor used to fetch the current page (None means first page).
    pub current_cursor: Option<String>,
    /// Stack of cursors for previous pages.
    pub prev_cursors: Vec<Option<String>>,
    pub pending_cursor: Option<String>,
    pub has_loaded: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct AuditState {
    pub filter: AuditFilter,
    pub filter_form: AuditFilterForm,
    pub page: AuditPageState,
    pub page_size: u32,
    pub stats: Option<AuditStats>,
    pub selected_id: Option<String>,
    pub screenshot: Option<ScreenshotPreview>,
    pub screenshot_error: Option<ScreenshotError>,
    pub last_result: Option<String>,
    pub error: Option<String>,
    /// Ids that arrived with the latest refresh (briefly highlighted in UI).
    pub new_ids: Vec<String>,
    pub new_ids_at_ms: i64,
    /// Wall-clock time of the latest successful query/refresh.
    pub last_refreshed_ms: i64,
}

impl Default for AuditState {
    fn default() -> Self {
        Self {
            filter: AuditFilter::default(),
            filter_form: AuditFilterForm::default(),
            page: AuditPageState::default(),
            page_size: 500,
            stats: None,
            selected_id: None,
            screenshot: None,
            screenshot_error: None,
            last_result: None,
            error: None,
            new_ids: Vec::new(),
            new_ids_at_ms: 0,
            last_refreshed_ms: 0,
        }
    }
}

impl AuditState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn query_params(&self, filter: &AuditFilter, cursor: Option<&str>, limit: u32) -> Value {
        let mut map = Map::new();
        filter.insert_params(&mut map);
        if limit > 0 {
            map.insert("limit".into(), json!(limit));
        }
        if let Some(c) = cursor {
            if !c.is_empty() {
                map.insert("cursor".into(), json!(c));
            }
        }
        Value::Object(map)
    }

    pub fn stats_params(&self, filter: &AuditFilter) -> Value {
        let mut map = Map::new();
        filter.insert_params(&mut map);
        Value::Object(map)
    }

    /// Apply the form filter and build the first page request params.
    pub fn begin_query(&mut self) -> Value {
        self.filter = self.filter_form.to_filter();
        self.page = AuditPageState::default();
        self.error = None;
        self.new_ids.clear();
        self.new_ids_at_ms = 0;
        self.query_params(&self.filter, None, self.page_size)
    }

    /// Params for a background refresh of the already-applied filter (never
    /// the unsubmitted form draft).
    pub fn refresh_query_params(&self) -> Value {
        self.query_params(&self.filter, None, self.page_size)
    }

    pub fn mark_refreshed(&mut self, now_ms: i64) {
        self.last_refreshed_ms = now_ms;
        if !self.new_ids.is_empty() {
            self.new_ids_at_ms = now_ms;
        }
    }

    /// Header freshness text: shows the most recent successful refresh time,
    /// or "加载中…" before the first fetch has completed.
    pub fn last_updated_label(&self, utc_offset_seconds: i64) -> String {
        if self.last_refreshed_ms > 0 {
            format!(
                "最近更新 {}",
                super::frp::format_unix_hms(self.last_refreshed_ms / 1000, utc_offset_seconds)
            )
        } else {
            "加载中…".to_string()
        }
    }

    /// Ids that should currently be highlighted (new arrivals for ~8s).
    pub fn fresh_ids(&self, now_ms: i64) -> Vec<String> {
        if self.new_ids.is_empty() {
            return Vec::new();
        }
        if self.new_ids_at_ms == 0
            || now_ms.saturating_sub(self.new_ids_at_ms) <= 8_000
        {
            self.new_ids.clone()
        } else {
            Vec::new()
        }
    }

    pub fn prepare_next(&mut self) -> Result<Value, String> {
        let next = self
            .page
            .next_cursor
            .clone()
            .filter(|c| !c.is_empty())
            .ok_or_else(|| "没有下一页".to_string())?;
        self.page.pending_cursor = Some(next.clone());
        Ok(self.query_params(&self.filter, Some(&next), self.page_size))
    }

    pub fn prepare_prev(&mut self) -> Result<Value, String> {
        let target = self
            .page
            .prev_cursors
            .pop()
            .ok_or_else(|| "已经是第一页".to_string())?;
        self.page.pending_cursor = target.clone();
        let cursor = target.as_deref();
        Ok(self.query_params(&self.filter, cursor, self.page_size))
    }

    pub fn apply_page_result(&mut self, value: &Value, mode: PageApplyMode) -> Result<(), String> {
        let items_value = value
            .get("items")
            .and_then(Value::as_array)
            .ok_or_else(|| "audit query response missing items".to_string())?;
        let mut items = Vec::with_capacity(items_value.len());
        for item in items_value {
            items.push(
                serde_json::from_value::<AuditRecord>(item.clone())
                    .map_err(|e| format!("invalid audit item: {e}"))?,
            );
        }
        let total = value
            .get("total")
            .and_then(Value::as_u64)
            .unwrap_or(items.len() as u64) as usize;
        let next_cursor = value
            .get("next_cursor")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let previous_ids: std::collections::BTreeSet<String> = self
            .page
            .items
            .iter()
            .map(|row| row.id.clone())
            .collect();
        let mut added = Vec::new();
        if matches!(mode, PageApplyMode::Refresh) {
            for item in &items {
                if !previous_ids.contains(&item.id) {
                    added.push(item.id.clone());
                }
            }
        }
        self.new_ids = added;
        self.new_ids_at_ms = 0;
        match mode {
            PageApplyMode::First => {
                self.page.prev_cursors.clear();
                self.page.current_cursor = None;
                self.page.pending_cursor = None;
            }
            PageApplyMode::Refresh => {
                self.page.prev_cursors.clear();
                self.page.current_cursor = None;
                self.page.pending_cursor = None;
            }
            PageApplyMode::Next => {
                let pending = self.page.pending_cursor.take().unwrap_or_default();
                self.page.prev_cursors.push(self.page.current_cursor.take());
                self.page.current_cursor = Some(pending);
            }
            PageApplyMode::Prev => {
                let pending = self.page.pending_cursor.take();
                self.page.current_cursor = pending;
            }
        }
        self.page.items = items;
        self.page.total = total;
        self.page.next_cursor = next_cursor;
        self.page.has_loaded = true;
        if let Some(sel) = self.selected_id.clone() {
            if !self.page.items.iter().any(|r| r.id == sel) {
                self.selected_id = None;
            }
        }
        self.error = None;
        self.last_result = Some(format!("已加载活动历史：{} 条（总计 {}）", self.page.items.len(), self.page.total));
        Ok(())
    }

    pub fn cancel_pending(&mut self) {
        self.page.pending_cursor = None;
    }

    pub fn apply_stats_result(&mut self, value: &Value) -> Result<(), String> {
        let stats = AuditStats::from_value(value)?;
        self.stats = Some(stats);
        self.error = None;
        self.last_result = Some(format!(
            "统计已更新：总计 {}，错误 {}，拒绝 {}",
            self.stats.as_ref().unwrap().total,
            self.stats.as_ref().unwrap().error_count,
            self.stats.as_ref().unwrap().denied_count
        ));
        Ok(())
    }

    pub fn aggregate_visible_stats(&self) -> AuditStats {
        AuditStats::aggregate(&self.page.items)
    }

    pub fn select(&mut self, id: &str) {
        self.selected_id = Some(id.to_string());
    }

    pub fn selected_record(&self) -> Option<&AuditRecord> {
        self.selected_id
            .as_ref()
            .and_then(|id| self.page.items.iter().find(|r| &r.id == id))
    }

    pub fn apply_screenshot_result(&mut self, id: &str, value: &Value) -> Result<(), String> {
        let encoded = value
            .get("data_base64")
            .and_then(Value::as_str)
            .ok_or_else(|| "screenshots.get response missing data_base64".to_string())?;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(encoded)
            .map_err(|e| format!("invalid screenshot base64: {e}"))?;
        let mime = value
            .get("mime")
            .and_then(Value::as_str)
            .unwrap_or("image/png")
            .to_string();
        let size_bytes = value
            .get("size_bytes")
            .and_then(Value::as_u64)
            .map(|n| n as usize)
            .unwrap_or(bytes.len());
        let safe_id: String = id
            .chars()
            .map(|c| if c.is_ascii_alphanumeric() || c == '_' || c == '-' { c } else { '_' })
            .collect();
        let path = save_screenshot_preview(&safe_id, &bytes)?;
        self.screenshot = Some(ScreenshotPreview {
            id: id.to_string(),
            mime,
            size_bytes,
            path,
            bytes,
        });
        if self
            .screenshot_error
            .as_ref()
            .is_some_and(|error| error.id == id)
        {
            self.screenshot_error = None;
        }
        self.error = None;
        self.last_result = Some(format!("已加载截图 {id}（{size_bytes} 字节）"));
        Ok(())
    }

    pub fn set_screenshot_error(&mut self, id: &str, message: impl Into<String>) {
        // Reloading a record whose original disappeared must drop that
        // record's stale preview, while leaving a preview opened for another
        // record untouched.
        if self
            .screenshot
            .as_ref()
            .is_some_and(|preview| preview.id == id)
        {
            self.screenshot = None;
        }
        self.screenshot_error = Some(ScreenshotError {
            id: id.to_string(),
            message: message.into(),
        });
    }

    pub fn screenshot_error_for(&self, id: &str) -> Option<&str> {
        self.screenshot_error
            .as_ref()
            .filter(|error| error.id == id)
            .map(|error| error.message.as_str())
    }

    pub fn set_error(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
        self.last_result = None;
        self.page.pending_cursor = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(id: &str, tool: &str, status: &str, decision: &str, duration: i64) -> AuditRecord {
        AuditRecord {
            id: id.into(),
            tool: tool.into(),
            result_status: status.into(),
            decision: decision.into(),
            duration_ms: duration,
            key_id: "k1".into(),
            ..AuditRecord::default()
        }
    }

    #[test]
    fn test_audit_filter_pagination_matches_sidecar() {
        let mut audit = AuditState::new();
        audit.page_size = 2;
        audit.filter_form.tool = "click".into();
        audit.filter_form.key_id = "k1".into();
        audit.filter_form.statuses = vec!["success".into()];
        audit.filter_form.decisions = vec!["allow".into()];
        audit.filter_form.session_id = "sess_1".into();

        // First page request params use the exact snake_case AuditFilter keys
        // accepted by the Go sidecar.
        let first_params = audit.begin_query();
        assert_eq!(
            first_params,
            json!({
                "tool": "click", "key_id": "k1", "statuses": ["success"],
                "decisions": ["allow"], "session_id": "sess_1", "limit": 2
            })
        );
        audit
            .apply_page_result(
                &json!({
                    "items": [row("r3", "click", "success", "allow", 10), row("r2", "click", "success", "allow", 20)],
                    "total": 5,
                    "next_cursor": "cursor-page-2"
                }),
                PageApplyMode::First,
            )
            .expect("page 1");
        assert_eq!(audit.page.items.len(), 2);
        assert_eq!(audit.page.total, 5);
        assert_eq!(audit.page.next_cursor.as_deref(), Some("cursor-page-2"));
        assert_eq!(audit.page.current_cursor, None);

        // Next page reuses the sidecar-provided cursor and preserves the filter.
        let next_params = audit.prepare_next().expect("next params");
        assert_eq!(next_params["cursor"], "cursor-page-2");
        assert_eq!(next_params["limit"], 2);
        assert_eq!(next_params["tool"], "click");
        audit
            .apply_page_result(
                &json!({
                    "items": [row("r1", "click", "success", "allow", 30)],
                    "total": 5
                }),
                PageApplyMode::Next,
            )
            .expect("page 2");
        assert_eq!(audit.page.items[0].id, "r1");
        assert_eq!(audit.page.current_cursor.as_deref(), Some("cursor-page-2"));
        assert_eq!(audit.page.prev_cursors, vec![None]);
        assert!(audit.prepare_next().is_err(), "no next page");

        // Previous page goes back to the first page (no cursor) and then the
        // next cursor is still available again.
        let prev_params = audit.prepare_prev().expect("prev params");
        assert_eq!(prev_params.get("cursor"), None);
        audit
            .apply_page_result(
                &json!({
                    "items": [row("r3", "click", "success", "allow", 10), row("r2", "click", "success", "allow", 20)],
                    "total": 5,
                    "next_cursor": "cursor-page-2"
                }),
                PageApplyMode::Prev,
            )
            .expect("back to page 1");
        assert_eq!(audit.page.current_cursor, None);
        assert_eq!(audit.page.prev_cursors.len(), 0);
        assert_eq!(audit.page.next_cursor.as_deref(), Some("cursor-page-2"));
    }

    #[test]
    fn test_stats_aggregation() {
        let items = vec![
            row("r1", "click", "success", "allow", 10),
            row("r2", "fill", "success", "allow", 20),
            row("r3", "page_evaluate", "error", "allow", 30),
            row("r4", "navigate", "denied", "deny", 5),
            row("r5", "click", "timeout", "allow", 15),
        ];
        let stats = AuditStats::aggregate(&items);
        assert_eq!(stats.total, 5);
        assert_eq!(stats.by_status.get("success"), Some(&2));
        assert_eq!(stats.by_status.get("error"), Some(&1));
        assert_eq!(stats.by_status.get("denied"), Some(&1));
        assert_eq!(stats.by_status.get("timeout"), Some(&1));
        assert_eq!(stats.by_decision.get("allow"), Some(&4));
        assert_eq!(stats.by_decision.get("deny"), Some(&1));
        assert_eq!(stats.by_tool.get("click"), Some(&2));
        assert_eq!(stats.total_duration_ms, 80);
        assert!((stats.avg_duration_ms - 16.0).abs() < f64::EPSILON);
        assert_eq!(stats.error_count, 2); // error + timeout
        assert_eq!(stats.denied_count, 1);

        // Sidecar stats JSON shape parses and matches the same aggregation.
        let sidecar_json = json!({
            "total": 5,
            "by_status": {"success": 2, "error": 1, "denied": 1, "timeout": 1},
            "by_decision": {"allow": 4, "deny": 1},
            "by_tool": {"click": 2, "fill": 1, "page_evaluate": 1, "navigate": 1},
            "total_duration_ms": 80,
            "avg_duration_ms": 16.0,
            "error_count": 2,
            "denied_count": 1
        });
        let parsed = AuditStats::from_value(&sidecar_json).expect("parse stats");
        assert_eq!(parsed, stats);
    }

    #[test]
    fn screenshot_preview_decodes_base64_to_file() {
        let mut audit = AuditState::new();
        let png = b"\x89PNG\r\n\x1a\npreview-bytes";
        let encoded = base64::engine::general_purpose::STANDARD.encode(png);
        audit
            .apply_screenshot_result(
                "shot_preview_decode",
                &json!({"id": "shot_preview_decode", "mime": "image/png", "size_bytes": png.len(), "data_base64": encoded}),
            )
            .expect("preview");
        let preview = audit.screenshot.as_ref().expect("preview set");
        assert_eq!(preview.bytes, png);
        assert_eq!(std::fs::read(&preview.path).unwrap(), png);
        let _ = std::fs::remove_file(&preview.path);
    }

    #[test]
    fn screenshot_preview_creates_missing_destination_directory() {
        let base = std::env::temp_dir().join(format!(
            "egomcp-missing-preview-dir-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&base);

        let path = write_screenshot_preview(&base, "egomcp-screenshot-shot_missing.png", b"png")
            .expect("preview directory should be created before writing");
        assert_eq!(std::fs::read(&path).unwrap(), b"png");

        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_dir_all(&base);
    }

    #[test]
    fn screenshot_error_is_scoped_and_survives_refresh_until_success() {
        let mut audit = AuditState::new();
        audit.set_screenshot_error("shot_1", "截图原图已不存在");
        assert_eq!(audit.screenshot_error_for("shot_1"), Some("截图原图已不存在"));
        assert_eq!(audit.screenshot_error_for("shot_2"), None);

        // Background refresh preserves both the open preview and a record error.
        audit
            .apply_page_result(
                &json!({"items": [row("r1", "screenshot", "success", "allow", 5)], "total": 1}),
                PageApplyMode::First,
            )
            .expect("first");
        let png = b"png-bytes";
        let encoded = base64::engine::general_purpose::STANDARD.encode(png);
        audit
            .apply_screenshot_result(
                "shot_other",
                &json!({"id": "shot_other", "mime": "image/png", "size_bytes": png.len(), "data_base64": encoded}),
            )
            .expect("preview");
        let preview_path = audit.screenshot.as_ref().unwrap().path.clone();
        audit
            .apply_page_result(
                &json!({"items": [row("r2", "screenshot", "success", "allow", 6)], "total": 2}),
                PageApplyMode::Refresh,
            )
            .expect("refresh");
        assert_eq!(audit.screenshot_error_for("shot_1"), Some("截图原图已不存在"));
        assert_eq!(audit.screenshot.as_ref().unwrap().id, "shot_other");
        assert_eq!(audit.screenshot.as_ref().unwrap().bytes, png);

        // Success for the same record clears only that error and replaces preview.
        audit
            .apply_screenshot_result(
                "shot_1",
                &json!({"id": "shot_1", "mime": "image/png", "size_bytes": png.len(), "data_base64": encoded}),
            )
            .expect("preview shot_1");
        assert_eq!(audit.screenshot_error_for("shot_1"), None);
        assert_eq!(audit.screenshot.as_ref().unwrap().id, "shot_1");
        let _ = std::fs::remove_file(preview_path);
        let _ = std::fs::remove_file(&audit.screenshot.as_ref().unwrap().path);
    }

    #[test]
    fn screenshot_error_clears_matching_preview_only() {
        let mut audit = AuditState::new();
        let png = b"\x89PNG\r\n\x1a\nshared-preview";
        let encoded = base64::engine::general_purpose::STANDARD.encode(png);
        let mut temp_paths = Vec::new();

        audit
            .apply_screenshot_result(
                "shot_a",
                &json!({"id": "shot_a", "mime": "image/png", "size_bytes": png.len(), "data_base64": encoded}),
            )
            .expect("preview shot_a");
        temp_paths.push(audit.screenshot.as_ref().unwrap().path.clone());
        assert_eq!(audit.screenshot.as_ref().unwrap().id, "shot_a");

        // A failure for the record whose preview is open clears that preview
        // and leaves only the inline missing-original error.
        audit.set_screenshot_error("shot_a", "截图原图已不存在");
        assert!(
            audit.screenshot.is_none(),
            "matching screenshot failure must clear the old preview"
        );
        assert_eq!(audit.screenshot_error_for("shot_a"), Some("截图原图已不存在"));
        assert_eq!(audit.screenshot_error_for("shot_b"), None);

        // Another record's preview is shared state (activity history and
        // session detail both render AuditState.screenshot) and must survive a
        // failure for shot_a.
        audit
            .apply_screenshot_result(
                "shot_b",
                &json!({"id": "shot_b", "mime": "image/png", "size_bytes": png.len(), "data_base64": encoded}),
            )
            .expect("preview shot_b");
        temp_paths.push(audit.screenshot.as_ref().unwrap().path.clone());
        audit.set_screenshot_error("shot_a", "截图原图已不存在");
        assert_eq!(audit.screenshot.as_ref().unwrap().id, "shot_b");
        assert_eq!(audit.screenshot_error_for("shot_a"), Some("截图原图已不存在"));
        assert_eq!(audit.screenshot_error_for("shot_b"), None);

        // The failure clears only when the error id matches the open preview.
        audit.set_screenshot_error("shot_b", "截图原图已不存在");
        assert!(audit.screenshot.is_none());
        assert_eq!(audit.screenshot_error_for("shot_b"), Some("截图原图已不存在"));

        for path in temp_paths {
            let _ = std::fs::remove_file(path);
        }
    }

    #[test]
    fn last_updated_label_transitions_from_loading_to_local_time() {
        let mut audit = AuditState::new();
        assert_eq!(audit.last_updated_label(0), "加载中…");
        assert_eq!(audit.last_updated_label(8 * 3600), "加载中…");
        audit.mark_refreshed(52_338_000);
        assert_eq!(audit.last_updated_label(0), "最近更新 14:32:18");
        assert_eq!(audit.last_updated_label(8 * 3600), "最近更新 22:32:18");
    }

    #[test]
    fn filter_form_multi_select_toggle_labels_and_clear() {
        let mut form = AuditFilterForm::default();
        assert_eq!(form.status_label(), "全部状态");
        assert_eq!(form.decision_label(), "全部决策");
        assert!(form.toggle_status("error"));
        assert!(form.toggle_status("success"));
        assert_eq!(form.statuses, vec!["success".to_string(), "error".to_string()]);
        assert_eq!(form.status_label(), "状态 · 2");
        assert!(form.toggle_status("success"));
        assert_eq!(form.statuses, vec!["error".to_string()]);
        assert_eq!(form.status_label(), "状态 · 1");
        assert!(form.toggle_decision("deny"));
        assert!(form.toggle_decision("allow"));
        assert_eq!(form.decisions, vec!["allow".to_string(), "deny".to_string()]);
        assert_eq!(form.decision_label(), "决策 · 2");
        assert!(!form.toggle_status("bogus"));
        assert!(!form.toggle_decision("bogus"));
        form.tool = "click".into();
        form.key_id = "k1".into();
        form.session_id = "s1".into();
        let filter = form.to_filter();
        assert_eq!(filter.statuses, vec!["error".to_string()]);
        assert_eq!(filter.decisions, vec!["allow".to_string(), "deny".to_string()]);
        let mut map = Map::new();
        filter.insert_params(&mut map);
        assert_eq!(map.get("statuses"), Some(&json!(["error"])));
        assert_eq!(map.get("decisions"), Some(&json!(["allow", "deny"])));
        form.clear();
        assert!(form.statuses.is_empty() && form.decisions.is_empty());
        assert!(form.tool.is_empty() && form.key_id.is_empty() && form.session_id.is_empty());
        assert_eq!(form.status_label(), "全部状态");
        assert_eq!(form.decision_label(), "全部决策");
    }

    #[test]
    fn filter_form_select_all_and_clear_for_multi_select_dropdowns() {
        let mut form = AuditFilterForm::default();
        assert!(!form.has_active_filters());
        form.select_all_statuses();
        assert_eq!(form.statuses, AUDIT_STATUS_VALUES);
        assert_eq!(form.status_label(), "状态 · 4");
        form.select_all_decisions();
        assert_eq!(form.decisions, AUDIT_DECISION_VALUES);
        assert_eq!(form.decision_label(), "决策 · 2");
        assert!(form.has_active_filters());
        form.clear_statuses();
        assert!(form.statuses.is_empty());
        assert_eq!(form.status_label(), "全部状态");
        assert!(form.has_active_filters());
        form.clear_decisions();
        assert!(form.decisions.is_empty());
        assert_eq!(form.decision_label(), "全部决策");
        assert!(!form.has_active_filters());
        assert_eq!(audit_match_count_label(0), "0");
        assert_eq!(audit_match_count_label(500), "500");
        assert_eq!(audit_match_count_label(501), "500+");
        assert_eq!(audit_match_count_label(9999), "500+");
    }

    #[test]
    fn default_page_size_is_500_and_begin_query_uses_applied_filter() {
        let mut audit = AuditState::new();
        assert_eq!(audit.page_size, 500);
        audit.filter_form.tool = "navigate".into();
        audit.filter_form.statuses = vec!["success".into(), "error".into()];
        let params = audit.begin_query();
        assert_eq!(params["limit"], 500);
        assert!(params.get("cursor").is_none());
        assert_eq!(params["tool"], "navigate");
        assert_eq!(params["statuses"], json!(["success", "error"]));
    }

    #[test]
    fn refresh_mode_marks_new_ids_and_preserves_selection_and_filter() {
        let mut audit = AuditState::new();
        audit.filter_form.tool = "click".into();
        audit.filter_form.statuses = vec!["success".into()];
        let first = audit.begin_query();
        assert_eq!(first["limit"], 500);
        audit
            .apply_page_result(
                &json!({"items": [row("r2", "click", "success", "allow", 20), row("r1", "click", "success", "allow", 10)], "total": 2}),
                PageApplyMode::First,
            )
            .expect("first");
        audit.select("r1");
        // Editing the draft filter must not leak into background refreshes.
        audit.filter_form.tool = "draft-tool".into();
        let refresh = audit.refresh_query_params();
        assert_eq!(refresh["tool"], "click");
        assert_eq!(refresh["statuses"], json!(["success"]));
        assert_eq!(refresh["limit"], 500);

        audit
            .apply_page_result(
                &json!({"items": [row("r3", "click", "success", "allow", 5), row("r2", "click", "success", "allow", 20), row("r1", "click", "success", "allow", 10)], "total": 3}),
                PageApplyMode::Refresh,
            )
            .expect("refresh");
        assert_eq!(audit.page.items.len(), 3);
        assert_eq!(audit.filter.tool, "click");
        assert_eq!(audit.selected_id.as_deref(), Some("r1"));
        assert_eq!(audit.new_ids, vec!["r3".to_string()]);
        assert_eq!(audit.fresh_ids(0), vec!["r3".to_string()]);
        audit.mark_refreshed(10_000);
        assert_eq!(audit.last_refreshed_ms, 10_000);
        assert_eq!(audit.fresh_ids(12_000), vec!["r3".to_string()]);
        assert!(audit.fresh_ids(20_000).is_empty());
        // A new user query clears the fresh highlight.
        let _ = audit.begin_query();
        assert!(audit.new_ids.is_empty());
    }

}