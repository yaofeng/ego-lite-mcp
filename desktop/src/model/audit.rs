//! Activity history / audit state model (Task 17).
//!
//! The filter JSON matches the Go `store.AuditFilter` fields used by the
//! real sidecar (`key_id`, `tool`, `status`, `decision`, `session_id`,
//! `from_ms`, `to_ms`, `limit`, `cursor`). Pagination keeps the cursor stack
//! returned by the sidecar so prev/next requests replay the same cursors.

use std::path::PathBuf;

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

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq, Default)]
pub struct AuditFilter {
    #[serde(default)]
    pub key_id: String,
    #[serde(default)]
    pub tool: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub decision: String,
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
            && self.status.trim().is_empty()
            && self.decision.trim().is_empty()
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
        if !self.status.trim().is_empty() {
            map.insert("status".into(), json!(self.status.trim()));
        }
        if !self.decision.trim().is_empty() {
            map.insert("decision".into(), json!(self.decision.trim()));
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
    pub status: String,
    pub decision: String,
}

impl AuditFilterForm {
    pub fn to_filter(&self) -> AuditFilter {
        AuditFilter {
            key_id: self.key_id.trim().to_string(),
            tool: self.tool.trim().to_string(),
            status: self.status.trim().to_string(),
            decision: self.decision.trim().to_string(),
            session_id: self.session_id.trim().to_string(),
            from_ms: 0,
            to_ms: 0,
        }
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageApplyMode {
    First,
    Next,
    Prev,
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
    pub last_result: Option<String>,
    pub error: Option<String>,
}

impl Default for AuditState {
    fn default() -> Self {
        Self {
            filter: AuditFilter::default(),
            filter_form: AuditFilterForm::default(),
            page: AuditPageState::default(),
            page_size: 20,
            stats: None,
            selected_id: None,
            screenshot: None,
            last_result: None,
            error: None,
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
        self.query_params(&self.filter, None, self.page_size)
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
        match mode {
            PageApplyMode::First => {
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
        let path = std::env::temp_dir().join(format!("egomcp-screenshot-{safe_id}.png"));
        std::fs::write(&path, &bytes).map_err(|e| format!("write screenshot preview: {e}"))?;
        self.screenshot = Some(ScreenshotPreview {
            id: id.to_string(),
            mime,
            size_bytes,
            path,
            bytes,
        });
        self.error = None;
        self.last_result = Some(format!("已加载截图 {id}（{size_bytes} 字节）"));
        Ok(())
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
        audit.filter_form.status = "success".into();
        audit.filter_form.decision = "allow".into();
        audit.filter_form.session_id = "sess_1".into();

        // First page request params use the exact snake_case AuditFilter keys
        // accepted by the Go sidecar.
        let first_params = audit.begin_query();
        assert_eq!(
            first_params,
            json!({
                "tool": "click", "key_id": "k1", "status": "success",
                "decision": "allow", "session_id": "sess_1", "limit": 2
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
                "shot_1",
                &json!({"id": "shot_1", "mime": "image/png", "size_bytes": png.len(), "data_base64": encoded}),
            )
            .expect("preview");
        let preview = audit.screenshot.as_ref().expect("preview set");
        assert_eq!(preview.bytes, png);
        assert_eq!(std::fs::read(&preview.path).unwrap(), png);
        let _ = std::fs::remove_file(&preview.path);
    }
}