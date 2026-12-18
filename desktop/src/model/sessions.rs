//! Sessions, approvals and explicit resume-authorization state model (Task 17).
//!
//! Approvals never auto-decide from sidecar events: only an explicit user
//! action (opening the confirmation dialog and clicking 授权恢复 / 拒绝恢复)
//! produces `approvals.decide`, and an expired approval cannot be submitted.

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::audit::AuditRecord;
use crate::ipc::Event;

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, Default)]
pub struct SessionRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub key_id: String,
    #[serde(default)]
    pub space_id: String,
    #[serde(default)]
    pub space_name: String,
    #[serde(default)]
    pub profile: String,
    #[serde(default)]
    pub state: String,
    #[serde(default)]
    pub ownership: String,
    #[serde(default)]
    pub fresh_read_required: bool,
    #[serde(default)]
    pub snapshot_id: String,
    #[serde(default)]
    pub current_url: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub updated_at: String,
    #[serde(default)]
    pub closed_at: Option<String>,
}

/// List-row highlight label shown for sessions that are waiting for the user.
pub const WAITING_HIGHLIGHT_LABEL: &str = "等待用户授权（高亮）";
/// Detail notice shown for sessions that are actively waiting for the user.
pub const WAITING_DETAIL_NOTICE: &str =
    "此会话正在等待用户授权恢复（waiting_user）；Agent 调用被阻断，必须由用户显式批准。";

impl SessionRecord {
    /// Terminal session state (`closed` / `revoked`) always wins over stale
    /// `ownership` values. The real browser ownership value is preserved in
    /// `ownership` for audit/display, but it must not make a terminal session
    /// look like it is waiting for user authorization.
    pub fn is_waiting_user(&self) -> bool {
        if self.is_terminal() {
            return false;
        }
        self.state == "waiting_user" || self.ownership == "agentDelegatedToUser"
    }

    pub fn is_terminal(&self) -> bool {
        matches!(self.state.as_str(), "closed" | "revoked")
    }

    /// Unified list indicator: Some("等待用户授权（高亮）") only when the
    /// session is actually waiting for the user; None for closed/revoked even
    /// if the preserved ownership field says `agentDelegatedToUser`.
    pub fn waiting_indicator(&self) -> Option<&'static str> {
        if self.is_waiting_user() {
            Some(WAITING_HIGHLIGHT_LABEL)
        } else {
            None
        }
    }

    /// Unified detail notice; None for terminal sessions.
    pub fn waiting_detail_notice(&self) -> Option<&'static str> {
        if self.is_waiting_user() {
            Some(WAITING_DETAIL_NOTICE)
        } else {
            None
        }
    }

    pub fn state_label(&self) -> &str {
        if self.state.is_empty() {
            "unknown"
        } else {
            self.state.as_str()
        }
    }
}

#[derive(Debug, Clone, Deserialize, Serialize, PartialEq, Eq, Default)]
pub struct ApprovalRecord {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub session_id: String,
    #[serde(default)]
    pub key_id: String,
    #[serde(default)]
    pub reason: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub created_at: String,
    #[serde(default)]
    pub expires_at: String,
    #[serde(default)]
    pub decided_at: Option<String>,
}

impl ApprovalRecord {
    pub fn is_pending(&self) -> bool {
        self.status == "awaiting_user_approval"
    }
}

/// Explicit user-confirmation dialog for one pending approval. It carries a
/// countdown derived from `expires_at`; nothing is sent until the user clicks
/// 授权恢复 or 拒绝恢复.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalDialog {
    pub approval_id: String,
    pub session_id: String,
    pub reason: String,
    pub expires_at: String,
    pub remaining_seconds: i64,
    pub expired: bool,
}

/// Parse a Go RFC3339 UTC timestamp (e.g. `2026-12-18T15:40:35Z`) to Unix
/// seconds. Supports `Z` and `+00:00` offsets; fractional seconds ignored.
pub fn parse_rfc3339_utc(text: &str) -> Option<i64> {
    let s = text.trim();
    let core = s
        .strip_suffix('Z')
        .or_else(|| s.strip_suffix("+00:00"))
        .unwrap_or(s);
    let (date, time) = core.split_once('T')?;
    let mut d = date.split('-');
    let year: i64 = d.next()?.parse().ok()?;
    let month: i64 = d.next()?.parse().ok()?;
    let day: i64 = d.next()?.parse().ok()?;
    if d.next().is_some() || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let mut t = time.split(':');
    let hour: i64 = t.next()?.parse().ok()?;
    let minute: i64 = t.next()?.parse().ok()?;
    let sec_part = t.next()?;
    if t.next().is_some() {
        return None;
    }
    let sec_text = sec_part.split('.').next().unwrap_or(sec_part);
    let second: i64 = sec_text.parse().ok()?;
    if hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    // Days from civil date (Howard Hinnant's algorithm).
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = (month + 9) % 12;
    let doy = (153 * mp + 2) / 5 + day - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146097 + doe - 719468;
    Some(days * 86400 + hour * 3600 + minute * 60 + second)
}

#[derive(Debug, Clone, PartialEq)]
pub struct SessionsState {
    pub sessions: Vec<SessionRecord>,
    pub approvals: Vec<ApprovalRecord>,
    pub selected_session_id: Option<String>,
    pub selected_session: Option<SessionRecord>,
    pub audit_rows: Vec<AuditRecord>,
    pub dialog: Option<ApprovalDialog>,
    pub last_result: Option<String>,
    pub error: Option<String>,
}

impl Default for SessionsState {
    fn default() -> Self {
        Self {
            sessions: Vec::new(),
            approvals: Vec::new(),
            selected_session_id: None,
            selected_session: None,
            audit_rows: Vec::new(),
            dialog: None,
            last_result: None,
            error: None,
        }
    }
}

impl SessionsState {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn upsert_session(&mut self, session: SessionRecord) {
        if let Some(existing) = self.sessions.iter_mut().find(|s| s.id == session.id) {
            *existing = session.clone();
        } else {
            self.sessions.push(session.clone());
        }
        if self.selected_session_id.as_deref() == Some(session.id.as_str()) {
            self.selected_session = Some(session);
        }
    }

    pub fn upsert_approval(&mut self, approval: ApprovalRecord) {
        if let Some(existing) = self.approvals.iter_mut().find(|a| a.id == approval.id) {
            *existing = approval;
        } else {
            self.approvals.push(approval);
        }
    }

    pub fn apply_sessions_list(&mut self, value: &Value) -> Result<(), String> {
        let arr = value
            .get("sessions")
            .and_then(Value::as_array)
            .ok_or_else(|| "sessions.list response missing sessions".to_string())?;
        let mut sessions = Vec::with_capacity(arr.len());
        for item in arr {
            sessions.push(
                serde_json::from_value::<SessionRecord>(item.clone())
                    .map_err(|e| format!("invalid session: {e}"))?,
            );
        }
        self.sessions = sessions;
        if let Some(sel) = self.selected_session_id.clone() {
            self.selected_session = self.sessions.iter().find(|s| s.id == sel).cloned();
        }
        self.error = None;
        self.last_result = Some(format!("已加载会话：{} 个", self.sessions.len()));
        Ok(())
    }

    pub fn apply_approvals_list(&mut self, value: &Value) -> Result<(), String> {
        let arr = value
            .get("approvals")
            .and_then(Value::as_array)
            .ok_or_else(|| "approvals.list response missing approvals".to_string())?;
        let mut approvals = Vec::with_capacity(arr.len());
        for item in arr {
            approvals.push(
                serde_json::from_value::<ApprovalRecord>(item.clone())
                    .map_err(|e| format!("invalid approval: {e}"))?,
            );
        }
        self.approvals = approvals;
        if let Some(dialog) = self.dialog.clone() {
            if !self.approvals.iter().any(|a| a.id == dialog.approval_id && a.is_pending()) {
                self.dialog = None;
            }
        }
        self.error = None;
        Ok(())
    }

    pub fn apply_session_detail(&mut self, value: &Value) -> Result<(), String> {
        let session_value = value
            .get("session")
            .ok_or_else(|| "sessions.get response missing session".to_string())?;
        let session: SessionRecord = serde_json::from_value(session_value.clone())
            .map_err(|e| format!("invalid session: {e}"))?;
        self.selected_session_id = Some(session.id.clone());
        self.selected_session = Some(session.clone());
        self.upsert_session(session);
        self.error = None;
        self.last_result = Some("已加载会话详情".into());
        Ok(())
    }

    pub fn apply_audit_page(&mut self, value: &Value) -> Result<(), String> {
        let arr = value
            .get("items")
            .and_then(Value::as_array)
            .ok_or_else(|| "audit.session response missing items".to_string())?;
        let mut rows = Vec::with_capacity(arr.len());
        for item in arr {
            rows.push(
                serde_json::from_value::<AuditRecord>(item.clone())
                    .map_err(|e| format!("invalid session audit row: {e}"))?,
            );
        }
        self.audit_rows = rows;
        self.error = None;
        Ok(())
    }

    pub fn apply_cancel_result(&mut self, value: &Value) -> Result<(), String> {
        let id = value
            .get("session_id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let canceled = value
            .get("canceled")
            .and_then(Value::as_u64)
            .unwrap_or(0);
        self.error = None;
        self.last_result = Some(format!("已取消会话 {id} 的在途调用（{canceled} 个）"));
        Ok(())
    }

    pub fn apply_close_result(&mut self, value: &Value) -> Result<(), String> {
        let session_value = value
            .get("session")
            .ok_or_else(|| "sessions.close response missing session".to_string())?;
        let session: SessionRecord = serde_json::from_value(session_value.clone())
            .map_err(|e| format!("invalid session: {e}"))?;
        let id = session.id.clone();
        self.upsert_session(session);
        self.error = None;
        self.last_result = Some(format!("已关闭会话 {id}"));
        Ok(())
    }

    pub fn apply_recover_result(&mut self, value: &Value) -> Result<(), String> {
        let session_value = value
            .get("session")
            .ok_or_else(|| "sessions.recover response missing session".to_string())?;
        let session: SessionRecord = serde_json::from_value(session_value.clone())
            .map_err(|e| format!("invalid session: {e}"))?;
        let label = format!("已恢复会话 {}（state={}）", session.id, session.state_label());
        self.upsert_session(session);
        self.error = None;
        self.last_result = Some(label);
        Ok(())
    }

    pub fn open_approval_dialog(&mut self, approval_id: &str, now_unix: i64) -> Result<(), String> {
        let approval = self
            .approvals
            .iter()
            .find(|a| a.id == approval_id)
            .ok_or_else(|| "approval_not_found: 审批不存在".to_string())?;
        if approval.status != "awaiting_user_approval" {
            return Err(format!("approval_already_decided: 审批状态为 {}", approval.status));
        }
        let expires = parse_rfc3339_utc(&approval.expires_at)
            .ok_or_else(|| format!("approval_expired: 无法解析过期时间 {}", approval.expires_at))?;
        let remaining = (expires - now_unix).max(0);
        self.dialog = Some(ApprovalDialog {
            approval_id: approval.id.clone(),
            session_id: approval.session_id.clone(),
            reason: approval.reason.clone(),
            expires_at: approval.expires_at.clone(),
            remaining_seconds: remaining,
            expired: remaining <= 0,
        });
        Ok(())
    }

    pub fn tick_approval(&mut self, now_unix: i64) {
        if let Some(dialog) = self.dialog.as_mut() {
            match parse_rfc3339_utc(&dialog.expires_at) {
                Some(expires) => {
                    let remaining = (expires - now_unix).max(0);
                    dialog.remaining_seconds = remaining;
                    dialog.expired = remaining <= 0;
                }
                None => {
                    dialog.remaining_seconds = 0;
                    dialog.expired = true;
                }
            }
        }
    }

    pub fn close_approval_dialog(&mut self) {
        self.dialog = None;
    }

    /// Build `approvals.decide` params for an explicit user decision. Fails if
    /// there is no open dialog (i.e. the user has not chosen to act) or the
    /// approval has expired.
    pub fn build_decision_params(&self, approve: bool) -> Result<Value, String> {
        let dialog = self
            .dialog
            .as_ref()
            .ok_or_else(|| "approval_not_open: 需要先打开授权确认框并显式选择".to_string())?;
        if dialog.expired {
            return Err("approval_expired: 授权确认已过期，无法提交".into());
        }
        Ok(json!({
            "id": dialog.approval_id,
            "decision": if approve { "approve" } else { "reject" },
        }))
    }

    pub fn apply_decide_result(&mut self, approve: bool, value: &Value) -> Result<(), String> {
        let approval_value = value
            .get("approval")
            .ok_or_else(|| "approvals.decide response missing approval".to_string())?;
        let approval: ApprovalRecord = serde_json::from_value(approval_value.clone())
            .map_err(|e| format!("invalid approval: {e}"))?;
        let session_value = value.get("session");
        if let Some(sv) = session_value {
            if let Ok(session) = serde_json::from_value::<SessionRecord>(sv.clone()) {
                self.upsert_session(session);
            }
        }
        let id = approval.id.clone();
        self.upsert_approval(approval);
        self.dialog = None;
        self.error = None;
        self.last_result = Some(if approve {
            format!("已授权恢复（approval {id}），Agent 需重新 snapshot 后继续")
        } else {
            format!("已拒绝恢复（approval {id}）")
        });
        Ok(())
    }

    /// Sidecar events never decide an approval. They may update cached lists
    /// only on a subsequent explicit refresh; this hook intentionally does not
    /// create dialogs or send `approvals.decide`.
    pub fn observe_event(&mut self, _event: &Event) -> bool {
        false
    }

    pub fn pending_approvals(&self) -> Vec<&ApprovalRecord> {
        self.approvals.iter().filter(|a| a.is_pending()).collect()
    }

    pub fn waiting_user_sessions(&self) -> Vec<&SessionRecord> {
        self.sessions.iter().filter(|s| s.is_waiting_user()).collect()
    }

    pub fn set_error(&mut self, message: impl Into<String>) {
        self.error = Some(message.into());
        self.last_result = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ipc::IPC_VERSION;
    use serde_json::json;

    fn approval_json(id: &str) -> Value {
        json!({
            "id": id, "session_id": "sess_1", "key_id": "k1",
            "reason": "请恢复浏览器控制", "status": "awaiting_user_approval",
            "created_at": "2026-12-18T15:00:00Z", "expires_at": "2026-12-18T15:02:00Z"
        })
    }

    #[test]
    fn rfc3339_parser_matches_known_epoch() {
        assert_eq!(parse_rfc3339_utc("1970-01-01T00:00:00Z"), Some(0));
        assert_eq!(parse_rfc3339_utc("2026-12-18T15:02:00Z"), Some(1_797_606_120));
        assert_eq!(parse_rfc3339_utc("2026-12-18T15:02:00+00:00"), Some(1_797_606_120));
        assert_eq!(parse_rfc3339_utc("bad"), None);
    }

    #[test]
    fn test_approval_requires_explicit_decide() {
        let mut state = SessionsState::new();
        state
            .apply_approvals_list(&json!({"approvals": [approval_json("appr_1")]}))
            .expect("list");
        state
            .apply_sessions_list(&json!({"sessions": [{
                "id": "sess_1", "state": "waiting_user", "ownership": "agentDelegatedToUser",
                "current_url": "http://127.0.0.1:18080/", "profile": "Default"
            }]}))
            .expect("sessions");
        assert_eq!(state.waiting_user_sessions().len(), 1);

        // Events (including approval/session events) must never decide or open
        // an authorization dialog automatically.
        let events = [
            Event { v: IPC_VERSION, event: "session.updated".into(), seq: 1, data: Some(json!({"id": "sess_1", "state": "waiting_user"})) },
            Event { v: IPC_VERSION, event: "approval.requested".into(), seq: 2, data: Some(json!({"id": "appr_1"})) },
            Event { v: IPC_VERSION, event: "approval.decided".into(), seq: 3, data: Some(json!({"id": "appr_1", "status": "approved"})) },
        ];
        for event in &events {
            assert!(!state.observe_event(event), "events never auto-decide");
        }
        assert!(state.dialog.is_none(), "no dialog until explicit user action");
        assert!(state.build_decision_params(true).is_err(), "no decision without open dialog");
        assert_eq!(state.approvals[0].status, "awaiting_user_approval");

        // Explicit dialog open + countdown; expired approvals cannot submit.
        let now = parse_rfc3339_utc("2026-12-18T15:01:00Z").unwrap();
        state.open_approval_dialog("appr_1", now).expect("open dialog");
        let dialog = state.dialog.as_ref().unwrap();
        assert_eq!(dialog.remaining_seconds, 60);
        assert!(!dialog.expired);
        state.tick_approval(now + 30);
        assert_eq!(state.dialog.as_ref().unwrap().remaining_seconds, 30);
        let approve_params = state.build_decision_params(true).expect("explicit approve");
        assert_eq!(approve_params, json!({"id": "appr_1", "decision": "approve"}));
        let reject_params = state.build_decision_params(false).expect("explicit reject");
        assert_eq!(reject_params, json!({"id": "appr_1", "decision": "reject"}));

        // Countdown expiry disables submission; it never auto-rejects either.
        state.tick_approval(now + 120);
        assert!(state.dialog.as_ref().unwrap().expired);
        assert!(state.build_decision_params(true).is_err());
        assert_eq!(state.approvals[0].status, "awaiting_user_approval");

        // User decision result updates approval/session and closes the dialog.
        state.tick_approval(now + 10);
        let decided = json!({
            "approval": {
                "id": "appr_1", "session_id": "sess_1", "key_id": "k1", "reason": "请恢复浏览器控制",
                "status": "approved", "created_at": "2026-12-18T15:00:00Z",
                "expires_at": "2026-12-18T15:02:00Z", "decided_at": "2026-12-18T15:01:10Z"
            },
            "session": {
                "id": "sess_1", "state": "active", "ownership": "agent",
                "fresh_read_required": true, "profile": "Default"
            }
        });
        state.apply_decide_result(true, &decided).expect("apply decide");
        assert!(state.dialog.is_none());
        assert_eq!(state.approvals[0].status, "approved");
        assert_eq!(state.selected_session.as_ref().map(|s| s.state.as_str()), None);
        let sess = state.sessions.iter().find(|s| s.id == "sess_1").unwrap();
        assert_eq!(sess.state, "active");
        assert!(sess.fresh_read_required);
    }

    #[test]
    fn session_detail_and_actions_update_display() {
        let mut state = SessionsState::new();
        state
            .apply_sessions_list(&json!({"sessions": [{"id": "s1", "state": "active", "profile": "Default"}]}))
            .unwrap();
        state
            .apply_session_detail(&json!({"session": {"id": "s1", "state": "active", "current_url": "http://127.0.0.1/"}}))
            .unwrap();
        assert_eq!(state.selected_session.as_ref().unwrap().id, "s1");
        state.apply_audit_page(&json!({"items": [{"id": "r1", "tool": "fill", "params_redacted": "{\"value\":\"<redacted:3_chars>\"}", "result_status": "success"}]})).unwrap();
        assert_eq!(state.audit_rows.len(), 1);
        assert!(state.audit_rows[0].params_redacted.contains("<redacted"));
        state.apply_cancel_result(&json!({"session_id": "s1", "canceled": 1})).unwrap();
        assert!(state.last_result.as_deref().unwrap().contains("1 个"));
        state.apply_close_result(&json!({"session": {"id": "s1", "state": "closed"}})).unwrap();
        assert_eq!(state.selected_session.as_ref().unwrap().state, "closed");
    }

    #[test]
    fn test_terminal_states_override_stale_ownership_for_waiting_display() {
        let mk = |state: &str, ownership: &str| SessionRecord {
            id: "s1".into(),
            state: state.into(),
            ownership: ownership.into(),
            ..SessionRecord::default()
        };

        // closed + stale user-ownership record: terminal wins, ownership kept.
        let closed = mk("closed", "agentDelegatedToUser");
        assert!(!closed.is_waiting_user());
        assert!(closed.is_terminal());
        assert_eq!(closed.ownership, "agentDelegatedToUser");
        assert_eq!(closed.waiting_indicator(), None);
        assert_eq!(closed.waiting_detail_notice(), None);

        // revoked + stale user-ownership record: terminal wins, ownership kept.
        let revoked = mk("revoked", "agentDelegatedToUser");
        assert!(!revoked.is_waiting_user());
        assert!(revoked.is_terminal());
        assert_eq!(revoked.ownership, "agentDelegatedToUser");
        assert_eq!(revoked.waiting_indicator(), None);
        assert_eq!(revoked.waiting_detail_notice(), None);

        // closed with agent ownership is obviously not waiting.
        assert!(!mk("closed", "agent").is_waiting_user());

        // waiting_user still highlights/notices with either ownership value
        // (and with the stale ownership record preserved).
        for ownership in ["agentDelegatedToUser", "agent", ""] {
            let waiting = mk("waiting_user", ownership);
            assert!(waiting.is_waiting_user(), "ownership={ownership}");
            assert_eq!(waiting.waiting_indicator(), Some(WAITING_HIGHLIGHT_LABEL));
            assert_eq!(waiting.waiting_detail_notice(), Some(WAITING_DETAIL_NOTICE));
            assert_eq!(waiting.ownership, ownership, "ownership record preserved");
        }
        // Non-terminal stale user ownership still counts as handed off.
        assert!(mk("active", "agentDelegatedToUser").is_waiting_user());

        // Unified state lists (used by list + detail panels) agree.
        let mut state = SessionsState::new();
        state
            .apply_sessions_list(&json!({"sessions": [
                {"id": "c", "state": "closed", "ownership": "agentDelegatedToUser"},
                {"id": "r", "state": "revoked", "ownership": "agentDelegatedToUser"},
                {"id": "w", "state": "waiting_user", "ownership": "agentDelegatedToUser"}
            ]}))
            .expect("sessions list");
        let waiting_ids: Vec<&str> = state
            .waiting_user_sessions()
            .iter()
            .map(|s| s.id.as_str())
            .collect();
        assert_eq!(waiting_ids, vec!["w"]);
        let closed = state.sessions.iter().find(|s| s.id == "c").unwrap();
        assert_eq!(closed.ownership, "agentDelegatedToUser");
        assert_eq!(closed.waiting_indicator(), None);
        let revoked = state.sessions.iter().find(|s| s.id == "r").unwrap();
        assert_eq!(revoked.ownership, "agentDelegatedToUser");
        assert_eq!(revoked.waiting_detail_notice(), None);
        let waiting = state.sessions.iter().find(|s| s.id == "w").unwrap();
        assert_eq!(waiting.waiting_indicator(), Some(WAITING_HIGHLIGHT_LABEL));
        assert_eq!(waiting.waiting_detail_notice(), Some(WAITING_DETAIL_NOTICE));

        // Detail path preserves ownership and hides the waiting notice for a
        // terminal session even when the list carried stale ownership.
        state
            .apply_session_detail(&json!({"session": {
                "id": "c2", "state": "closed", "ownership": "agentDelegatedToUser"
            }}))
            .expect("detail closed");
        let detail = state.selected_session.as_ref().unwrap();
        assert_eq!(detail.ownership, "agentDelegatedToUser");
        assert_eq!(detail.waiting_detail_notice(), None);
        assert_eq!(detail.waiting_indicator(), None);
        state
            .apply_session_detail(&json!({"session": {
                "id": "w2", "state": "waiting_user", "ownership": "agentDelegatedToUser"
            }}))
            .expect("detail waiting");
        let detail = state.selected_session.as_ref().unwrap();
        assert_eq!(detail.waiting_detail_notice(), Some(WAITING_DETAIL_NOTICE));
        assert_eq!(detail.waiting_indicator(), Some(WAITING_HIGHLIGHT_LABEL));
    }

}