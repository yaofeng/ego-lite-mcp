//! Pure presentation calculations for the scheme-1 overview page.
//!
//! No GPUI or IPC types here: everything is derived from `AppModel` state and
//! deterministic clocks/offsets so the calculations are unit-testable on any
//! host (Intel Mac rendering simply maps these structs to `Theme` tokens).

use std::collections::BTreeMap;

use super::app::AppModel;
use super::audit::{AuditRecord, AuditStats};
use super::sessions::{SessionRecord, parse_rfc3339_utc};

pub const DAY_MS: i64 = 86_400_000;

/// Status colour tone shared by overview rows, session detail pills and the
/// history session list. Views map tones to semantic theme tokens.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StatusTone {
    Success,
    Warning,
    Danger,
    Neutral,
}

/// Compute the local-day [start, end) bounds in Unix milliseconds for the
/// timestamp `now_unix_ms` and a fixed UTC offset in seconds. Day boundaries
/// follow the supplied offset (DST transitions are handled by callers passing
/// the offset that applies at `now_unix_ms`).
pub fn local_day_bounds_ms(now_unix_ms: i64, utc_offset_seconds: i64) -> (i64, i64) {
    let off_ms = utc_offset_seconds.saturating_mul(1000);
    let local = now_unix_ms.saturating_add(off_ms);
    let day = local.div_euclid(DAY_MS);
    let start = day.saturating_mul(DAY_MS).saturating_sub(off_ms);
    (start, start.saturating_add(DAY_MS))
}

/// Current UTC offset in seconds for `now_unix` using the OS local timezone.
#[cfg(unix)]
pub fn local_utc_offset_seconds(now_unix: i64) -> i64 {
    unsafe {
        let t = now_unix as libc::time_t;
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return 0;
        }
        tm.tm_gmtoff as i64
    }
}

#[cfg(target_os = "windows")]
pub fn local_utc_offset_seconds(_now_unix: i64) -> i64 {
    use windows_sys::Win32::System::Time::{GetTimeZoneInformation, TIME_ZONE_INFORMATION};
    // Win32 TIME_ZONE_ID_DAYLIGHT (Win32_System_SystemServices in windows-sys).
    const TIME_ZONE_ID_DAYLIGHT: u32 = 2;
    unsafe {
        let mut tz: TIME_ZONE_INFORMATION = std::mem::zeroed();
        let id = GetTimeZoneInformation(&mut tz);
        let minutes = if id == TIME_ZONE_ID_DAYLIGHT {
            tz.Bias.saturating_add(tz.DaylightBias)
        } else {
            tz.Bias.saturating_add(tz.StandardBias)
        };
        -(minutes as i64) * 60
    }
}

#[cfg(not(any(unix, target_os = "windows")))]
pub fn local_utc_offset_seconds(_now_unix: i64) -> i64 {
    0
}

/// Format an RFC3339 UTC timestamp as local `HH:MM:SS` with a fixed offset.
pub fn format_local_hms(rfc3339: &str, utc_offset_seconds: i64) -> String {
    let Some(utc) = parse_rfc3339_utc(rfc3339) else {
        return "--:--:--".to_string();
    };
    let local = utc.saturating_add(utc_offset_seconds);
    let rem = local.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", rem / 3600, (rem % 3600) / 60, rem % 60)
}

/// Short identifier used when a session/Key has no display name.
pub fn short_token(id: &str) -> String {
    let chars: Vec<char> = id.chars().collect();
    if chars.len() <= 8 {
        return id.to_string();
    }
    let head: String = chars[..4].iter().collect();
    let tail: String = chars[chars.len() - 4..].iter().collect();
    format!("{head}···{tail}")
}

/// Extract only the host (without scheme/userinfo/port/path/query) from a URL.
pub fn url_host(url: &str) -> String {
    let trimmed = url.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let after_scheme = trimmed
        .split_once("://")
        .map(|(_, rest)| rest)
        .unwrap_or(trimmed);
    let authority = after_scheme
        .split(['/', '?', '#'])
        .next()
        .unwrap_or(after_scheme);
    let host_port = authority
        .rsplit_once('@')
        .map(|(_, host)| host)
        .unwrap_or(authority);
    if host_port.starts_with('[') {
        // IPv6 literal: keep the bracketed host without the port.
        if let Some(end) = host_port.find(']') {
            return host_port[..=end].to_string();
        }
        return host_port.to_string();
    }
    host_port
        .split(':')
        .next()
        .unwrap_or(host_port)
        .to_string()
}

pub fn session_display_title(session: &SessionRecord, key_name: Option<&str>) -> String {
    if !session.title.trim().is_empty() {
        return session.title.trim().to_string();
    }
    if !session.space_name.trim().is_empty() {
        return session.space_name.trim().to_string();
    }
    if let Some(name) = key_name.filter(|s| !s.trim().is_empty()) {
        return format!("{} 的浏览器会话", name.trim());
    }
    format!("会话 {}", short_token(&session.id))
}

pub fn session_state_label(session: &SessionRecord) -> &'static str {
    match session.state.as_str() {
        "closed" => "已关闭",
        "revoked" => "已撤销",
        "domain_blocked" => "域名阻断",
        "interrupted" => "已中断",
        "waiting_user" => "等待授权",
        "active" if session.ownership == "agentDelegatedToUser" => "等待授权",
        "active" => "运行中",
        "" => "未知",
        _ => "运行中",
    }
}

pub fn session_tone(session: &SessionRecord) -> StatusTone {
    if session.is_waiting_user() && !session.is_terminal() {
        return StatusTone::Warning;
    }
    match session.state.as_str() {
        "active" => StatusTone::Success,
        "waiting_user" | "interrupted" | "domain_blocked" => StatusTone::Warning,
        "revoked" => StatusTone::Danger,
        "closed" => StatusTone::Neutral,
        _ => StatusTone::Neutral,
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct OverviewMetrics {
    pub active_sessions: usize,
    pub pending_approvals: usize,
    pub today_calls: usize,
    /// Success percentage rounded to one decimal (e.g. 98.4); None when there
    /// are no calls today.
    pub success_rate: Option<f64>,
    /// Average duration in ms today; None when there are no calls today.
    pub avg_ms: Option<f64>,
    /// Rounded percent change of today's average vs yesterday's average;
    /// None when yesterday has no data (displays "—").
    pub delta_pct: Option<i64>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRowView {
    pub id: String,
    pub title: String,
    pub key_name: String,
    pub profile: String,
    pub state_label: &'static str,
    pub tone: StatusTone,
    pub last_active: String,
    pub waiting: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalCardView {
    pub approval_id: String,
    pub session_id: String,
    pub title: String,
    pub subtitle: String,
    pub reason: String,
    pub remaining_seconds: i64,
    pub expired: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClientCount {
    pub key_id: String,
    pub name: String,
    pub sessions: usize,
}

fn key_name_for<'a>(model: &'a AppModel, key_id: &str) -> Option<&'a str> {
    model
        .keys
        .keys
        .iter()
        .find(|k| k.id == key_id)
        .map(|k| k.name.as_str())
}

pub fn compute_metrics_from_stats(
    active_sessions: usize,
    pending_approvals: usize,
    today: Option<&AuditStats>,
    yesterday: Option<&AuditStats>,
) -> OverviewMetrics {
    let mut metrics = OverviewMetrics {
        active_sessions,
        pending_approvals,
        ..OverviewMetrics::default()
    };
    if let Some(t) = today {
        metrics.today_calls = t.total;
        if t.total > 0 {
            let success = t.by_status.get("success").copied().unwrap_or(0);
            metrics.success_rate = Some(((success as f64 / t.total as f64) * 1000.0).round() / 10.0);
            metrics.avg_ms = Some(t.avg_duration_ms);
        }
    }
    if let (Some(t), Some(y)) = (today, yesterday) {
        if t.total > 0 && y.total > 0 && y.avg_duration_ms > 0.0 {
            let delta = (t.avg_duration_ms - y.avg_duration_ms) / y.avg_duration_ms * 100.0;
            metrics.delta_pct = Some(delta.round() as i64);
        }
    }
    metrics
}

pub fn metrics(model: &AppModel) -> OverviewMetrics {
    let active_sessions = model
        .sessions
        .sessions
        .iter()
        .filter(|s| !s.is_terminal())
        .count();
    compute_metrics_from_stats(
        active_sessions,
        model.sessions.pending_approvals().len(),
        model.overview.today_stats.as_ref(),
        model.overview.yesterday_stats.as_ref(),
    )
}

pub fn session_rows(model: &AppModel, utc_offset_seconds: i64) -> Vec<SessionRowView> {
    let mut rows: Vec<(i64, SessionRowView)> = model
        .sessions
        .sessions
        .iter()
        .filter(|s| !s.is_terminal())
        .map(|s| {
            let key_name = key_name_for(model, &s.key_id).unwrap_or(if s.key_id.is_empty() { "—" } else { &s.key_id });
            let profile = if s.profile.is_empty() {
                model
                    .keys
                    .keys
                    .iter()
                    .find(|k| k.id == s.key_id)
                    .map(|k| k.profile.as_str())
                    .filter(|p| !p.is_empty())
                    .unwrap_or("—")
                    .to_string()
            } else {
                s.profile.clone()
            };
            let ts = parse_rfc3339_utc(&s.updated_at).unwrap_or(0);
            (
                ts,
                SessionRowView {
                    id: s.id.clone(),
                    title: session_display_title(s, None),
                    key_name: key_name.to_string(),
                    profile,
                    state_label: session_state_label(s),
                    tone: session_tone(s),
                    last_active: format_local_hms(&s.updated_at, utc_offset_seconds),
                    waiting: s.is_waiting_user(),
                },
            )
        })
        .collect();
    rows.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.id.cmp(&b.1.id)));
    rows.into_iter().map(|(_, row)| row).collect()
}

pub fn approval_cards(model: &AppModel, now_unix: i64) -> Vec<ApprovalCardView> {
    let mut out: Vec<(i64, ApprovalCardView)> = model
        .sessions
        .pending_approvals()
        .into_iter()
        .map(|a| {
            let session = model.sessions.sessions.iter().find(|s| s.id == a.session_id);
            let key_name = key_name_for(model, &a.key_id).unwrap_or(if a.key_id.is_empty() { "—" } else { &a.key_id });
            let title = session
                .map(|s| session_display_title(s, None))
                .unwrap_or_else(|| format!("会话 {}", short_token(&a.session_id)));
            let profile = session
                .map(|s| s.profile.as_str())
                .filter(|p| !p.is_empty())
                .or_else(|| {
                    model
                        .keys
                        .keys
                        .iter()
                        .find(|k| k.id == a.key_id)
                        .map(|k| k.profile.as_str())
                })
                .filter(|p| !p.is_empty())
                .unwrap_or("—");
            let expires = parse_rfc3339_utc(&a.expires_at).unwrap_or(now_unix);
            let remaining = (expires - now_unix).max(0);
            (
                expires,
                ApprovalCardView {
                    approval_id: a.id.clone(),
                    session_id: a.session_id.clone(),
                    title,
                    subtitle: format!("{key_name} · {profile}"),
                    reason: a.reason.clone(),
                    remaining_seconds: remaining,
                    expired: remaining <= 0,
                },
            )
        })
        .collect();
    out.sort_by(|a, b| a.0.cmp(&b.0).then_with(|| a.1.approval_id.cmp(&b.1.approval_id)));
    out.into_iter().map(|(_, c)| c).collect()
}

pub fn client_counts(model: &AppModel) -> Vec<ClientCount> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for s in model.sessions.sessions.iter().filter(|s| !s.is_terminal()) {
        *counts.entry(s.key_id.clone()).or_insert(0) += 1;
    }
    let mut out: Vec<ClientCount> = counts
        .into_iter()
        .map(|(key_id, sessions)| ClientCount {
            name: key_name_for(model, &key_id)
                .map(|n| n.to_string())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| {
                    if key_id.is_empty() {
                        "—".into()
                    } else {
                        short_token(&key_id)
                    }
                }),
            key_id,
            sessions,
        })
        .collect();
    out.sort_by(|a, b| b.sessions.cmp(&a.sessions).then_with(|| a.name.cmp(&b.name)));
    out
}

/// Top `limit` recent audit records for the overview "最近活动" card.
pub fn recent_rows(model: &AppModel, limit: usize) -> Vec<AuditRecord> {
    let mut rows = model.overview.recent.clone();
    rows.sort_by(|a, b| b.ts.cmp(&a.ts).then_with(|| a.id.cmp(&b.id)));
    rows.truncate(limit);
    rows
}

/// Primary action offered by the overview FRP service card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrpCardAction {
    None,
    ViewDetails,
    OpenSettings,
}

/// Presentation values for the overview 内网穿透（frps） service card.
///
/// Fresh running snapshots show real counts (including a confirmed zero);
/// disabled/stopped/starting/failed states hide the numbers by returning
/// `None` (rendered as `—`). Stale snapshots keep the previous numbers but
/// flag `dimmed` and replace the status pill with 数据已过期.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FrpCardView {
    pub status_label: &'static str,
    pub tone: StatusTone,
    pub stale: bool,
    pub stale_time: String,
    pub headline: String,
    pub detail: String,
    pub action: FrpCardAction,
    pub action_label: &'static str,
    pub dimmed: bool,
    pub online_clients: Option<u32>,
    pub registered_proxies: Option<u32>,
    pub current_connections: Option<i64>,
}

/// Sum of `conns` across registered proxies (concurrent connections observed
/// in the latest snapshot; 0 may simply mean idle).
pub fn frp_current_connections(frp: &super::frp::FrpState) -> i64 {
    frp.proxies
        .iter()
        .filter(|p| p.registered || p.state == "online")
        .map(|p| p.conns.max(0))
        .sum()
}

/// Local `HH:MM:SS` of the last successful FRP snapshot, preferring the
/// server snapshot timestamp and falling back to the desktop apply time.
pub fn frp_stale_time(model: &AppModel, utc_offset_seconds: i64) -> String {
    if let Some(ts) = parse_rfc3339_utc(&model.frp.snapshot_at) {
        return super::frp::format_unix_hms(ts, utc_offset_seconds);
    }
    match model.overview.frp_last_success_unix {
        Some(ts) => super::frp::format_unix_hms(ts, utc_offset_seconds),
        None => "—".to_string(),
    }
}

pub fn frp_card_view(model: &AppModel, utc_offset_seconds: i64) -> FrpCardView {
    let frp = &model.frp;
    let stale_time = frp_stale_time(model, utc_offset_seconds);
    let stale = frp.loaded
        && frp.status != "disabled"
        && (frp.stale || model.overview.frp_refresh_failed);
    let fresh_running = frp.loaded && !stale && frp.status == "running";
    let show_values = fresh_running || (stale && frp.status == "running");
    let (online_clients, registered_proxies, current_connections) = if show_values {
        (
            Some(frp.metrics.online_clients),
            Some(frp.metrics.registered_proxies),
            Some(frp_current_connections(frp)),
        )
    } else {
        (None, None, None)
    };

    let (status_label, tone) = if stale {
        ("数据已过期", StatusTone::Warning)
    } else if !frp.loaded {
        ("未知", StatusTone::Neutral)
    } else {
        (frp.status_label(), frp.status_tone())
    };

    let (headline, detail, action, action_label) = if stale {
        (
            format!("上次成功 {stale_time} · 正在重试"),
            "以下为上次记录，当前状态未知".to_string(),
            FrpCardAction::ViewDetails,
            "查看内网穿透详情 →",
        )
    } else if !frp.loaded {
        (
            "正在读取内网穿透状态…".to_string(),
            "状态与连接数暂不可用".to_string(),
            FrpCardAction::None,
            "",
        )
    } else {
        match frp.status.as_str() {
            "disabled" | "" => (
                "启用后可查看 frpc 客户端和代理连接。".to_string(),
                String::new(),
                FrpCardAction::OpenSettings,
                "前往内网穿透设置 →",
            ),
            "starting" => (
                "frps 启动中…".to_string(),
                "稍候自动刷新状态".to_string(),
                FrpCardAction::ViewDetails,
                "查看内网穿透详情 →",
            ),
            "stopped" => (
                "frps 已停止，客户端无法接入".to_string(),
                if !frp.state_last_error.trim().is_empty() {
                    format!("最近错误：{}", frp.state_last_error.trim())
                } else {
                    "可在内网穿透页启动服务".to_string()
                },
                FrpCardAction::ViewDetails,
                "查看内网穿透详情 →",
            ),
            "failed" => (
                "frps 启动失败".to_string(),
                if !frp.state_last_error.trim().is_empty() {
                    format!("原因：{}", frp.state_last_error.trim())
                } else {
                    "可在内网穿透页恢复上次可用配置并启动".to_string()
                },
                FrpCardAction::ViewDetails,
                "查看内网穿透详情 →",
            ),
            "running" => {
                let online = frp.metrics.online_clients;
                let registered = frp.metrics.registered_proxies;
                let conns = frp_current_connections(frp);
                let headline = if online == 0 {
                    "暂无客户端接入".to_string()
                } else if registered == 0 {
                    "客户端已连接，暂无已注册代理".to_string()
                } else if conns > 0 {
                    format!("代理已注册，当前 {conns} 条连接")
                } else {
                    "代理已注册，当前空闲".to_string()
                };
                (
                    headline,
                    "尚未检测 MCP 入口是否可达".to_string(),
                    FrpCardAction::ViewDetails,
                    "查看内网穿透详情 →",
                )
            }
            _ => (
                "状态未知".to_string(),
                "尚未检测 MCP 入口是否可达".to_string(),
                FrpCardAction::ViewDetails,
                "查看内网穿透详情 →",
            ),
        }
    };

    FrpCardView {
        status_label,
        tone,
        stale,
        stale_time,
        headline,
        detail,
        action,
        action_label,
        dimmed: stale,
        online_clients,
        registered_proxies,
        current_connections,
    }
}

/// Presentation values for the overview browser diagnostic line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrowserCheckView {
    pub label: String,
    pub tone: StatusTone,
    pub compatible: bool,
}

pub fn browser_check_view(model: &AppModel, utc_offset_seconds: i64) -> BrowserCheckView {
    let Some(doctor) = model.overview.doctor.as_ref() else {
        return BrowserCheckView {
            label: "浏览器 · 未检测".to_string(),
            tone: StatusTone::Neutral,
            compatible: false,
        };
    };
    let state_text = if doctor.compatible {
        "检测通过"
    } else {
        "需检查"
    };
    let tone = if doctor.compatible {
        StatusTone::Success
    } else {
        StatusTone::Warning
    };
    let label = match model.overview.doctor_checked_unix {
        Some(ts) => {
            let local = ts.saturating_add(utc_offset_seconds);
            let rem = local.rem_euclid(86_400);
            format!(
                "浏览器 · {:02}:{:02} {}",
                rem / 3600,
                (rem % 3600) / 60,
                state_text
            )
        }
        None => format!("浏览器 · {state_text}"),
    };
    BrowserCheckView {
        label,
        tone,
        compatible: doctor.compatible,
    }
}

/// Status pill text/tone for the Ego-Lite MCP service card.
pub fn mcp_status_view(model: &AppModel) -> (&'static str, StatusTone) {
    let stopped = !model.sidecar_running && model.sidecar_line.contains("已停止");
    let paused = model
        .overview
        .status
        .as_ref()
        .map(|s| s.paused)
        .unwrap_or(false);
    if stopped {
        return ("已停止", StatusTone::Danger);
    }
    if model.overview.mcp_stale && model.overview.status.is_some() {
        return ("数据已过期", StatusTone::Warning);
    }
    if paused {
        return ("已暂停", StatusTone::Warning);
    }
    if !model.sidecar_running || model.overview.status.is_none() {
        return ("启动中", StatusTone::Warning);
    }
    ("运行中", StatusTone::Success)
}

pub fn mcp_stale_time(model: &AppModel, utc_offset_seconds: i64) -> String {
    match model.overview.status_last_success_unix {
        Some(ts) => super::frp::format_unix_hms(ts, utc_offset_seconds),
        None => "—".to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{AppModel, RequestKind};
    use serde_json::json;

    fn stats(total: usize, success: usize, avg: f64) -> AuditStats {
        let mut by_status = BTreeMap::new();
        by_status.insert("success".to_string(), success);
        if total > success {
            by_status.insert("error".to_string(), total - success);
        }
        AuditStats {
            total,
            by_status,
            avg_duration_ms: avg,
            total_duration_ms: (avg * total as f64) as i64,
            ..AuditStats::default()
        }
    }

    #[test]
    fn test_overview_metrics_from_audit_stats() {
        let today = stats(128, 126, 246.0);
        let yesterday = stats(120, 118, 280.0);
        let m = compute_metrics_from_stats(3, 2, Some(&today), Some(&yesterday));
        assert_eq!(m.active_sessions, 3);
        assert_eq!(m.pending_approvals, 2);
        assert_eq!(m.today_calls, 128);
        assert_eq!(m.success_rate, Some(98.4));
        assert_eq!(m.avg_ms, Some(246.0));
        assert_eq!(m.delta_pct, Some(-12));

        // Yesterday empty -> no delta (displays "—").
        let empty = AuditStats::default();
        let m2 = compute_metrics_from_stats(3, 2, Some(&today), Some(&empty));
        assert_eq!(m2.delta_pct, None);
        let m3 = compute_metrics_from_stats(3, 2, Some(&today), None);
        assert_eq!(m3.delta_pct, None);
        // No calls today -> no rate/avg/delta.
        let m4 = compute_metrics_from_stats(0, 0, Some(&empty), Some(&yesterday));
        assert_eq!(m4.today_calls, 0);
        assert_eq!(m4.success_rate, None);
        assert_eq!(m4.avg_ms, None);
        assert_eq!(m4.delta_pct, None);
    }

    #[test]
    fn test_local_day_bounds() {
        // 2026-12-19T00:30:00+08:00 is 2026-12-18T16:30:00Z.
        let t = parse_rfc3339_utc("2026-12-18T16:30:00Z").unwrap() * 1000;
        let (start, end) = local_day_bounds_ms(t, 8 * 3600);
        // Local day starts at 2026-12-18T16:00:00Z and ends 24h later.
        assert_eq!(start, parse_rfc3339_utc("2026-12-18T16:00:00Z").unwrap() * 1000);
        assert_eq!(end, parse_rfc3339_utc("2026-12-19T16:00:00Z").unwrap() * 1000);
        assert!(start <= t && t < end);
        // UTC offset 0.
        let (s0, e0) = local_day_bounds_ms(t, 0);
        assert_eq!(s0, parse_rfc3339_utc("2026-12-18T00:00:00Z").unwrap() * 1000);
        assert_eq!(e0, parse_rfc3339_utc("2026-12-19T00:00:00Z").unwrap() * 1000);
        // Negative offsets (e.g. UTC-5): 2026-12-18T03:00Z is still Dec 17 local.
        let t2 = parse_rfc3339_utc("2026-12-18T03:00:00Z").unwrap() * 1000;
        let (sm5, em5) = local_day_bounds_ms(t2, -5 * 3600);
        assert_eq!(sm5, parse_rfc3339_utc("2026-12-17T05:00:00Z").unwrap() * 1000);
        assert_eq!(em5, parse_rfc3339_utc("2026-12-18T05:00:00Z").unwrap() * 1000);
        // DST: the offset changes at the transition; each fixed offset gives a
        // 24h local day for the timestamp supplied.
        let dst_start = parse_rfc3339_utc("2026-03-08T08:30:00Z").unwrap() * 1000; // 03:30 EST
        assert_eq!(local_day_bounds_ms(dst_start, -5 * 3600).1 - local_day_bounds_ms(dst_start, -5 * 3600).0, DAY_MS);
        let dst_after = parse_rfc3339_utc("2026-03-08T08:30:00Z").unwrap() * 1000; // 04:30 EDT
        assert_eq!(local_day_bounds_ms(dst_after, -4 * 3600).1 - local_day_bounds_ms(dst_after, -4 * 3600).0, DAY_MS);
        // Helper formatting & URL host.
        assert_eq!(format_local_hms("2026-12-18T14:32:18Z", 0), "14:32:18");
        assert_eq!(format_local_hms("2026-12-18T06:32:18Z", 8 * 3600), "14:32:18");
        assert_eq!(url_host("https://intranet.example.com/q4/report?token=x"), "intranet.example.com");
        assert_eq!(url_host("http://127.0.0.1:18080/page2"), "127.0.0.1");
        assert_eq!(url_host(""), "");
    }

    #[test]
    fn test_overview_session_rows_join_keys_and_fallback_title() {
        let mut model = AppModel::default();
        model.apply_result(
            RequestKind::KeysList,
            Ok(json!({"keys": [
                {"id": "k_claude", "name": "Claude Code", "profile": "工作"},
                {"id": "k_codex", "name": "Codex", "profile": "工作"}
            ]})),
        );
        model.apply_result(
            RequestKind::SessionsList,
            Ok(json!({"sessions": [
                {"id": "s1", "key_id": "k_claude", "title": "整理 Q4 产品更新", "profile": "工作", "state": "waiting_user", "ownership": "agentDelegatedToUser", "updated_at": "2026-12-18T14:32:18Z"},
                {"id": "s2", "key_id": "k_codex", "title": "", "space_name": "space-codex", "profile": "客户测试", "state": "active", "ownership": "agent", "updated_at": "2026-12-18T14:31:56Z"},
                {"id": "s3", "key_id": "k_codex", "title": "", "space_name": "", "profile": "", "state": "closed", "ownership": "agentDelegatedToUser", "updated_at": "2026-12-18T14:31:21Z"},
                {"id": "sess_1234567890abcdef", "key_id": "k_missing", "title": "", "space_name": "", "profile": "默认", "state": "active", "ownership": "agent", "updated_at": "2026-12-18T14:30:00Z"}
            ]})),
        );
        let rows = session_rows(&model, 8 * 3600);
        // Closed session is not in the active list.
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].id, "s1");
        assert_eq!(rows[0].title, "整理 Q4 产品更新");
        assert_eq!(rows[0].key_name, "Claude Code");
        assert_eq!(rows[0].state_label, "等待授权");
        assert_eq!(rows[0].tone, StatusTone::Warning);
        assert!(rows[0].waiting);
        assert_eq!(rows[0].last_active, "22:32:18");
        assert_eq!(rows[1].id, "s2");
        assert_eq!(rows[1].title, "space-codex");
        assert_eq!(rows[1].state_label, "运行中");
        assert_eq!(rows[1].tone, StatusTone::Success);
        assert!(!rows[1].waiting);
        assert_eq!(rows[2].id, "sess_1234567890abcdef");
        assert_eq!(rows[2].title, "会话 sess···cdef");
        assert_eq!(rows[2].key_name, "k_missing");
        assert_eq!(rows[2].tone, StatusTone::Success);

        // Terminal session keeps terminal tone even with stale ownership.
        let closed = SessionRecord {
            id: "c".into(),
            state: "closed".into(),
            ownership: "agentDelegatedToUser".into(),
            ..Default::default()
        };
        assert_eq!(session_state_label(&closed), "已关闭");
        assert_eq!(session_tone(&closed), StatusTone::Neutral);
        let waiting = SessionRecord {
            id: "w".into(),
            state: "waiting_user".into(),
            ownership: "agent".into(),
            ..Default::default()
        };
        assert_eq!(session_state_label(&waiting), "等待授权");
        assert_eq!(session_tone(&waiting), StatusTone::Warning);
    }

    #[test]
    fn test_overview_approvals_and_clients() {
        let mut model = AppModel::default();
        model.apply_result(
            RequestKind::KeysList,
            Ok(json!({"keys": [
                {"id": "k_claude", "name": "Claude Code", "profile": "工作"},
                {"id": "k_codex", "name": "Codex", "profile": "工作"}
            ]})),
        );
        model.apply_result(
            RequestKind::SessionsList,
            Ok(json!({"sessions": [
                {"id": "s1", "key_id": "k_claude", "title": "整理 Q4 产品更新", "profile": "工作", "state": "waiting_user", "ownership": "agentDelegatedToUser", "updated_at": "2026-12-18T14:32:18Z"},
                {"id": "s2", "key_id": "k_codex", "title": "验证客户登录流程", "profile": "客户测试", "state": "active", "ownership": "agent", "updated_at": "2026-12-18T14:31:56Z"},
                {"id": "s3", "key_id": "k_codex", "title": "核对客户后台订单", "profile": "工作", "state": "waiting_user", "ownership": "agentDelegatedToUser", "updated_at": "2026-12-18T14:31:21Z"},
                {"id": "s4", "key_id": "k_claude", "title": "closed one", "profile": "工作", "state": "closed", "ownership": "agent", "updated_at": "2026-12-18T14:00:00Z"}
            ]})),
        );
        model.apply_result(
            RequestKind::ApprovalsList,
            Ok(json!({"approvals": [
                {"id": "appr_1", "session_id": "s1", "key_id": "k_claude", "reason": "登录已完成，请恢复会话", "status": "awaiting_user_approval", "created_at": "2026-12-18T14:32:00Z", "expires_at": "2026-12-18T15:01:38Z"},
                {"id": "appr_2", "session_id": "s3", "key_id": "k_codex", "reason": "验证码已完成", "status": "awaiting_user_approval", "created_at": "2026-12-18T14:32:00Z", "expires_at": "2026-12-18T15:02:04Z"},
                {"id": "appr_3", "session_id": "s4", "key_id": "k_claude", "reason": "done", "status": "approved", "created_at": "2026-12-18T14:00:00Z", "expires_at": "2026-12-18T14:02:00Z"}
            ]})),
        );
        let now = parse_rfc3339_utc("2026-12-18T15:00:00Z").unwrap();
        let cards = approval_cards(&model, now);
        assert_eq!(cards.len(), 2);
        assert_eq!(cards[0].approval_id, "appr_1");
        assert_eq!(cards[0].title, "整理 Q4 产品更新");
        assert_eq!(cards[0].subtitle, "Claude Code · 工作");
        assert_eq!(cards[0].remaining_seconds, 98);
        assert!(!cards[0].expired);
        assert_eq!(cards[1].approval_id, "appr_2");
        assert_eq!(cards[1].remaining_seconds, 124);
        // Absolute expiry: advancing clock by 100s.
        let cards_later = approval_cards(&model, now + 100);
        assert_eq!(cards_later[0].remaining_seconds, 0);
        assert!(cards_later[0].expired);
        assert_eq!(cards_later[1].remaining_seconds, 24);

        // Client counts group non-terminal sessions by Key, only > 0.
        let clients = client_counts(&model);
        assert_eq!(clients.len(), 2);
        assert_eq!(clients[0], ClientCount { key_id: "k_codex".into(), name: "Codex".into(), sessions: 2 });
        assert_eq!(clients[1], ClientCount { key_id: "k_claude".into(), name: "Claude Code".into(), sessions: 1 });
        // Metrics derive active sessions / pending approvals from the model.
        model.overview.today_stats = Some(stats(128, 126, 246.0));
        model.overview.yesterday_stats = Some(stats(120, 118, 280.0));
        let m = metrics(&model);
        assert_eq!(m.active_sessions, 3);
        assert_eq!(m.pending_approvals, 2);
        assert_eq!(m.today_calls, 128);
        assert_eq!(m.delta_pct, Some(-12));
    }

    #[test]
    fn test_short_token_and_title_fallbacks() {
        assert_eq!(short_token("short"), "short");
        assert_eq!(short_token("key_7f3a91c2e4b89c2e"), "key_···9c2e");
        let s = SessionRecord { id: "sess_abcdef1234567890".into(), ..Default::default() };
        assert_eq!(session_display_title(&s, None), "会话 sess···7890");
        assert_eq!(session_display_title(&s, Some("Claude Code")), "Claude Code 的浏览器会话");
        let s2 = SessionRecord { title: "  ".into(), space_name: "space-x".into(), ..Default::default() };
        assert_eq!(session_display_title(&s2, Some("K")), "space-x");
    }

    fn frp_state(status: &str, stale: bool, online: u32, registered: u32, conns: &[i64]) -> serde_json::Value {
        let proxies: Vec<serde_json::Value> = conns
            .iter()
            .enumerate()
            .map(|(i, c)| {
                json!({
                    "name": format!("p{i}"), "type": "tcp", "entry": format!("frp.example.com:{}", 6000 + i),
                    "registered": true, "state": if status == "running" { "online" } else { "" },
                    "client_id": "c1", "client_key": "c1", "client_online": true, "client_known": true,
                    "conns": c
                })
            })
            .collect();
        json!({
            "state": {
                "status": status,
                "running": status == "running",
                "dirty": false,
                "applied": null,
                "draft": {
                    "listen_host": "127.0.0.1", "listen_port": 7000, "proxy_bind_host": "127.0.0.1",
                    "tls_force": true, "allowed_ports": "6000-6100", "http_port": 0, "https_port": 0,
                    "external_addresses": []
                },
                "token_configured": true, "token_masked": "••••",
                "snapshot_at": "2026-12-18T14:32:03Z",
                "stale": stale,
                "proxies": proxies,
                "clients": [],
                "metrics": {"online_clients": online, "registered_proxies": registered, "offline_proxies": 0},
                "events": []
            }
        })
    }

    #[test]
    fn test_frp_card_view_states_and_metrics() {
        let mut model = AppModel::default();
        let offset = 8 * 3600;
        // Not loaded yet: unknown, no fake zero.
        let v = frp_card_view(&model, offset);
        assert_eq!(v.status_label, "未知");
        assert_eq!(v.tone, StatusTone::Neutral);
        assert_eq!(v.online_clients, None);
        assert_eq!(v.registered_proxies, None);
        assert_eq!(v.current_connections, None);
        assert_eq!(v.action, FrpCardAction::None);

        // Running with clients + registered proxies but 0 connections: idle.
        model.frp.apply_state_value(&frp_state("running", false, 1, 2, &[0, 0]), false).unwrap();
        let v = frp_card_view(&model, offset);
        assert_eq!(v.status_label, "运行中");
        assert_eq!(v.tone, StatusTone::Success);
        assert!(!v.stale);
        assert_eq!(v.headline, "代理已注册，当前空闲");
        assert_eq!(v.detail, "尚未检测 MCP 入口是否可达");
        assert_eq!(v.online_clients, Some(1));
        assert_eq!(v.registered_proxies, Some(2));
        assert_eq!(v.current_connections, Some(0));
        assert_eq!(v.action, FrpCardAction::ViewDetails);
        assert_eq!(v.action_label, "查看内网穿透详情 →");

        // Concurrent connections are summed across registered proxies.
        model.frp.apply_state_value(&frp_state("running", false, 1, 2, &[3, 2]), false).unwrap();
        let v = frp_card_view(&model, offset);
        assert_eq!(v.current_connections, Some(5));
        assert_eq!(v.headline, "代理已注册，当前 5 条连接");

        // No online clients.
        model.frp.apply_state_value(&frp_state("running", false, 0, 0, &[]), false).unwrap();
        let v = frp_card_view(&model, offset);
        assert_eq!(v.headline, "暂无客户端接入");
        assert_eq!(v.online_clients, Some(0));
        assert_eq!(v.registered_proxies, Some(0));

        // Disabled: hide numbers, offer settings entry.
        model.frp.apply_state_value(&frp_state("disabled", false, 1, 2, &[4, 5]), false).unwrap();
        let v = frp_card_view(&model, offset);
        assert_eq!(v.status_label, "未启用");
        assert_eq!(v.tone, StatusTone::Neutral);
        assert_eq!(v.headline, "启用后可查看 frpc 客户端和代理连接。");
        assert_eq!(v.online_clients, None);
        assert_eq!(v.registered_proxies, None);
        assert_eq!(v.current_connections, None);
        assert_eq!(v.action, FrpCardAction::OpenSettings);

        // Stopped / failed withdraw stale numbers and explain why.
        model.frp.apply_state_value(&frp_state("stopped", false, 1, 2, &[4, 5]), false).unwrap();
        let v = frp_card_view(&model, offset);
        assert_eq!(v.status_label, "已停止");
        assert_eq!(v.tone, StatusTone::Warning);
        assert_eq!(v.online_clients, None);
        assert_eq!(v.detail, "可在内网穿透页启动服务");
        model.frp.state_last_error = "端口被占用".into();
        let v = frp_card_view(&model, offset);
        assert_eq!(v.detail, "最近错误：端口被占用");
        model.frp.apply_state_value(&frp_state("failed", false, 1, 2, &[4, 5]), false).unwrap();
        model.frp.state_last_error = "端口被占用".into();
        let v = frp_card_view(&model, offset);
        assert_eq!(v.status_label, "启动失败");
        assert_eq!(v.tone, StatusTone::Danger);
        assert_eq!(v.online_clients, None);
        assert_eq!(v.detail, "原因：端口被占用");

        // Server snapshot stale keeps previous values, dimmed + amber stale pill.
        model.frp.apply_state_value(&frp_state("running", true, 1, 2, &[3, 2]), false).unwrap();
        let v = frp_card_view(&model, offset);
        assert!(v.stale);
        assert_eq!(v.status_label, "数据已过期");
        assert_eq!(v.tone, StatusTone::Warning);
        assert_eq!(v.stale_time, "22:32:03");
        assert_eq!(v.headline, "上次成功 22:32:03 · 正在重试");
        assert_eq!(v.detail, "以下为上次记录，当前状态未知");
        assert!(v.dimmed);
        assert_eq!(v.online_clients, Some(1));
        assert_eq!(v.registered_proxies, Some(2));
        assert_eq!(v.current_connections, Some(5));

        // Request failure also marks the card stale; recovery clears it.
        model.frp.apply_state_value(&frp_state("running", false, 1, 2, &[3, 2]), false).unwrap();
        model.overview.frp_refresh_failed = true;
        model.overview.frp_last_success_unix = Some(parse_rfc3339_utc("2026-12-18T15:00:00Z").unwrap());
        model.frp.snapshot_at.clear();
        let v = frp_card_view(&model, offset);
        assert!(v.stale);
        assert_eq!(v.stale_time, "23:00:00");
        model.overview.frp_refresh_failed = false;
        let v = frp_card_view(&model, offset);
        assert!(!v.stale);
        assert_eq!(v.status_label, "运行中");
    }

    #[test]
    fn test_browser_check_and_mcp_status_views() {
        let mut model = AppModel::default();
        let offset = 8 * 3600;
        let v = browser_check_view(&model, offset);
        assert_eq!(v.label, "浏览器 · 未检测");
        assert_eq!(v.tone, StatusTone::Neutral);

        model.apply_result(
            RequestKind::Doctor,
            Ok(json!({"compatible": true, "cli_available": true, "run_version": "0.6.5", "skill_version": "2.3.1"})),
        );
        model.overview.doctor_checked_unix = Some(parse_rfc3339_utc("2026-12-18T14:32:00Z").unwrap());
        let v = browser_check_view(&model, offset);
        assert_eq!(v.label, "浏览器 · 22:32 检测通过");
        assert_eq!(v.tone, StatusTone::Success);
        assert!(v.compatible);

        model.overview.doctor_checked_unix = None;
        model.overview.doctor = Some(crate::model::DoctorReport { compatible: false, ..Default::default() });
        let v = browser_check_view(&model, offset);
        assert_eq!(v.label, "浏览器 · 需检查");
        assert_eq!(v.tone, StatusTone::Warning);

        assert_eq!(mcp_status_view(&model), ("启动中", StatusTone::Warning));
        model.sidecar_running = true;
        model.apply_result(
            RequestKind::Status,
            Ok(json!({"version": "0.1.0", "pid": 1, "url": "http://127.0.0.1:38471/mcp"})),
        );
        assert_eq!(mcp_status_view(&model), ("运行中", StatusTone::Success));
        model.overview.status.as_mut().unwrap().paused = true;
        assert_eq!(mcp_status_view(&model), ("已暂停", StatusTone::Warning));
        model.overview.status.as_mut().unwrap().paused = false;
        model.overview.mcp_stale = true;
        assert_eq!(mcp_status_view(&model), ("数据已过期", StatusTone::Warning));
        model.overview.mcp_stale = false;
        model.sidecar_running = false;
        model.sidecar_line = "sidecar: 已停止（exit）".into();
        assert_eq!(mcp_status_view(&model), ("已停止", StatusTone::Danger));
    }
}
