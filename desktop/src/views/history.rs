//! 活动历史与会话 workspace (scheme B desktop default, folding to scheme A
//! below 760px): fixed-viewport layout where only the request-record list
//! scrolls. Stats and the merged filter toolbar adapt to content height, the
//! request detail expands inline inside the list, and sessions/approvals live
//! in the right-hand panel (wide) or below the list (narrow).

use gpui::{Context, FontWeight, IntoElement, div, img, prelude::*, px, rgb};

use super::{
    card_bg, error_box, faint, info_box, labeled_field, muted, named_id,
    secondary_button, selectable_chip, status_pill, subheading,
};
use crate::app::AppView;
use crate::model::audit::{AUDIT_DECISION_VALUES, AUDIT_STATUS_VALUES, audit_status_label};
use crate::model::overview as ov;
use crate::model::{AppModel, AuditRecord, StatusTone, TextFieldId};
use crate::theme::Theme;

fn stat_tile(label: &str, value: String, tone: StatusTone, theme: &Theme) -> impl IntoElement {
    let (fg, _) = super::tone_colors(theme, tone);
    div()
        .flex_1()
        .min_w(px(0.0))
        .overflow_hidden()
        .px(px(10.0))
        .py(px(6.0))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(11.0))
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(faint(label, theme).truncate())
        .child(
            div()
                .text_size(px(17.0))
                .font_weight(FontWeight::BOLD)
                .font_features(gpui::FontFeatures(std::sync::Arc::new(vec![(
                    "tnum".to_string(),
                    1,
                )])))
                .text_color(rgb(if tone == StatusTone::Neutral { theme.text } else { fg }))
                .truncate()
                .child(value),
        )
}

fn local_hms_ms(ts_ms: i64, utc_offset_seconds: i64) -> String {
    let local = ts_ms / 1000 + utc_offset_seconds;
    let rem = local.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", rem / 3600, (rem % 3600) / 60, rem % 60)
}

fn audit_tone(row: &AuditRecord) -> StatusTone {
    if row.decision == "deny" || row.result_status == "denied" {
        StatusTone::Danger
    } else if row.result_status == "success" {
        StatusTone::Success
    } else if row.result_status == "error"
        || row.result_status == "timeout"
        || row.result_status == "interrupted_unknown"
    {
        StatusTone::Danger
    } else {
        StatusTone::Warning
    }
}

pub(crate) fn render(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
    window_width: f32,
) -> impl IntoElement {
    let audit = &model.audit;
    let wide = window_width >= 760.0;
    let compact_header = window_width < 900.0;
    let offset = model.utc_offset_seconds();
    let now_ms = model.now_unix_ms();
    let fresh_ids = audit.fresh_ids(now_ms);
    // Content width after the 208px sidebar and 22px horizontal padding on each
    // side. Scheme B keeps a 300px side panel on desktop but narrows it down to
    // 210px for 760-900px windows so the record column stays usable.
    let content_width = (window_width - 208.0 - 44.0).max(0.0);
    let side_width = (content_width * 0.34).clamp(210.0, 300.0);

    let mut root = div()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .overflow_hidden();

    if let Some(err) = &audit.error {
        root = root.child(error_box(err, theme).w_full().min_w(px(0.0)));
    }

    // ---- Realtime header line ----
    let last_updated = if audit.last_refreshed_ms > 0 {
        format!("最近更新 {}", local_hms_ms(audit.last_refreshed_ms, offset))
    } else {
        "等待刷新".to_string()
    };
    let header_meta = if compact_header {
        last_updated.clone()
    } else {
        format!("{last_updated} · 最近 500 条")
    };
    root = root.child(
        div()
            .flex_none()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .min_w(px(0.0))
                    .child(subheading("活动历史与会话", theme).flex_none())
                    .child(status_pill("实时", StatusTone::Success, theme).flex_none())
                    .child(faint(header_meta, theme).truncate()),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .flex_none()
                    .gap(px(6.0))
                    .child(view.record_control_flex_none(
                        "audit-refresh",
                        secondary_button("audit-refresh", "刷新", theme)
                            .on_click(cx.listener(|view, _, _, cx| view.history_refresh(cx))),
                    ))
                    .child(view.record_control_flex_none(
                        "audit-stats-refresh",
                        secondary_button("audit-stats-refresh", "刷新统计", theme)
                            .on_click(cx.listener(|view, _, _, cx| view.audit_stats(cx))),
                    )),
            ),
    );

    // ---- Stats tiles ----
    let stats = audit
        .stats
        .clone()
        .unwrap_or_else(|| audit.aggregate_visible_stats());
    let avg = if stats.total > 0 {
        format!("{:.1} ms", stats.avg_duration_ms)
    } else {
        "—".to_string()
    };
    let by_status = stats
        .by_status
        .iter()
        .map(|(k, v)| format!("{k}: {v}"))
        .collect::<Vec<_>>()
        .join(" · ");
    root = root.child(
        div()
            .flex_none()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(stat_tile(
                        "记录总数",
                        format!("{}", stats.total),
                        StatusTone::Neutral,
                        theme,
                    ))
                    .child(stat_tile(
                        "错误",
                        format!("{}", stats.error_count),
                        StatusTone::Danger,
                        theme,
                    ))
                    .child(stat_tile(
                        "拒绝",
                        format!("{}", stats.denied_count),
                        StatusTone::Warning,
                        theme,
                    ))
                    .child(stat_tile("平均耗时", avg, StatusTone::Neutral, theme)),
            )
            .child(
                faint(
                    if by_status.is_empty() {
                        "状态分布：—".to_string()
                    } else {
                        format!("状态分布：{by_status}")
                    },
                    theme,
                )
                .w_full()
                .min_w(px(0.0))
                .truncate(),
            ),
    );

    // ---- Merged filter toolbar (single row, wraps when width is tight) ----
    let filter = &audit.filter_form;
    let mut toolbar = card_bg(theme)
        .flex_none()
        .w_full()
        .min_w(px(0.0))
        .p(px(8.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .flex_wrap()
                .items_end()
                .gap(px(6.0))
                .child(labeled_field(
                    "工具名",
                    view,
                    model,
                    theme,
                    TextFieldId::AuditTool,
                    "如 navigate / fill",
                    cx,
                ))
                .child(labeled_field(
                    "Key ID",
                    view,
                    model,
                    theme,
                    TextFieldId::AuditKeyId,
                    "key id",
                    cx,
                ))
                .child(labeled_field(
                    "会话 ID",
                    view,
                    model,
                    theme,
                    TextFieldId::AuditSessionId,
                    "sess_...",
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .child(faint("状态（多选）", theme))
                        .child(view.record_control(
                            "audit-status-dropdown",
                            secondary_button(
                                "audit-status-dropdown",
                                format!("{} ⌄", filter.status_label()),
                                theme,
                            )
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.toggle_audit_status_menu(cx)
                            })),
                        )),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(5.0))
                        .child(faint("决策（多选）", theme))
                        .child(view.record_control(
                            "audit-decision-dropdown",
                            secondary_button(
                                "audit-decision-dropdown",
                                format!("{} ⌄", filter.decision_label()),
                                theme,
                            )
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.toggle_audit_decision_menu(cx)
                            })),
                        )),
                )
                .child(view.record_control_flex_none(
                    "audit-query",
                    super::button("audit-query", "查询", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.audit_query(cx))),
                ))
                .child(view.record_control_flex_none(
                    "audit-clear",
                    secondary_button("audit-clear", "清除", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.audit_clear_filters(cx))),
                ))
                .child(faint(format!("匹配 {} 条", audit.page.total), theme)),
        );

    if view.audit_status_menu_open {
        let mut options = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(faint("状态多选：", theme));
        for value in AUDIT_STATUS_VALUES {
            let selected = filter.statuses.iter().any(|v| v == value);
            let v = value.to_string();
            options = options.child(view.record_control_flex_none(
                format!("audit-status-option-{value}"),
                selectable_chip(
                    named_id("audit-status-option", value),
                    audit_status_label(value),
                    selected,
                    theme,
                    cx.listener(move |view, _, _, cx| view.toggle_audit_status(cx, &v)),
                ),
            ));
        }
        toolbar = toolbar.child(options);
    }
    if view.audit_decision_menu_open {
        let mut options = div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .flex_wrap()
            .items_center()
            .gap(px(6.0))
            .child(faint("决策多选：", theme));
        for value in AUDIT_DECISION_VALUES {
            let selected = filter.decisions.iter().any(|v| v == value);
            let v = value.to_string();
            options = options.child(view.record_control_flex_none(
                format!("audit-decision-option-{value}"),
                selectable_chip(
                    named_id("audit-decision-option", value),
                    value,
                    selected,
                    theme,
                    cx.listener(move |view, _, _, cx| view.toggle_audit_decision(cx, &v)),
                ),
            ));
        }
        toolbar = toolbar.child(options);
    }
    root = root.child(toolbar);

    // ---- Workspace: scheme B (left/right) or scheme A (stacked) ----
    let min_list_h = if wide { 220.0 } else { 0.0 };
    let tool_max_w = if window_width >= 1000.0 { 220.0 } else { 160.0 };
    let records_panel = render_records(
        view,
        model,
        theme,
        cx,
        &fresh_ids,
        offset,
        min_list_h,
        if wide { px(11.0) } else { px(8.0) },
        tool_max_w,
    );
    let sessions_panel = super::sessions::render(view, model, theme, cx, wide);
    let mut workspace = div()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .w_full()
        .flex()
        .gap(px(8.0))
        .overflow_hidden();
    if wide {
        workspace = workspace
            .flex_row()
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(records_panel),
            )
            .child(
                div()
                    .w(px(side_width))
                    .flex_none()
                    .min_w(px(0.0))
                    .min_h(px(0.0))
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(sessions_panel),
            );
    } else {
        workspace = workspace
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .min_w(px(0.0))
                    .w_full()
                    .flex()
                    .flex_col()
                    .overflow_hidden()
                    .child(records_panel),
            )
            .child(
                div()
                    .w_full()
                    .flex_none()
                    .min_w(px(0.0))
                    .min_h(px(142.0))
                    .flex()
                    .flex_col()
                    .child(sessions_panel),
            );
    }
    root = root.child(workspace);
    root
}

fn render_records(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
    fresh_ids: &[String],
    offset: i64,
    min_list_h: f32,
    card_pad: gpui::Pixels,
    tool_max_w: f32,
) -> gpui::AnyElement {
    let audit = &model.audit;
    let mut list = div()
        .id("audit-list")
        .w_full()
        .min_w(px(0.0))
        .flex_1()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(4.0))
        .pr(px(4.0));
    if audit.page.items.is_empty() {
        list = list.child(
            div()
                .w_full()
                .min_w(px(0.0))
                .py(px(24.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(3.0))
                .child(muted("暂无记录", theme))
                .child(faint("调整筛选条件后点击“查询”，或等待新的调用产生。", theme)),
        );
    }
    for row in &audit.page.items {
        let row = row.clone();
        let selected = audit.selected_id.as_deref() == Some(row.id.as_str());
        let fresh = fresh_ids.iter().any(|id| id == &row.id);
        let rid = row.id.clone();
        let tone = audit_tone(&row);
        let key_label = if !row.key_name.is_empty() {
            row.key_name.clone()
        } else if !row.key_id.is_empty() {
            ov::short_token(&row.key_id)
        } else {
            "—".to_string()
        };
        let session_label = if row.browser_session_id.is_empty() {
            "—".to_string()
        } else {
            row.browser_session_id.clone()
        };
        let remote = if row.remote_addr.is_empty() {
            "—".to_string()
        } else {
            row.remote_addr.clone()
        };
        let transport = match (
            row.transport_mode.is_empty(),
            row.protocol_version.is_empty(),
        ) {
            (false, false) => format!("{} / {}", row.transport_mode, row.protocol_version),
            (false, true) => row.transport_mode.clone(),
            (true, false) => row.protocol_version.clone(),
            (true, true) => "—".to_string(),
        };
        let tool_label = if row.tool.is_empty() {
            row.mcp_method.clone()
        } else {
            row.tool.clone()
        };
        let (bg, border) = if selected {
            (theme.accent_soft, theme.accent)
        } else if fresh {
            (theme.success_soft, theme.success)
        } else {
            (theme.surface, theme.border)
        };
        let row_el = div()
            .id(named_id("audit-row", &row.id))
            .w_full()
            .min_w(px(0.0))
            .p(px(7.0))
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(border))
            .rounded(px(9.0))
            .cursor_pointer()
            .on_click(cx.listener(move |view, _, _, cx| view.audit_select(cx, &rid)))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(6.0))
                    .child(view.record_control_in_wrapper(
                        format!("audit-row-time-{}", row.id),
                        div().flex_none(),
                        div()
                            .flex_none()
                            .whitespace_nowrap()
                            .text_size(px(10.5))
                            .font_family(crate::theme::mono_font_family())
                            .text_color(rgb(theme.text_muted))
                            .child(ov::format_local_hms(&ts_to_rfc3339(row.ts), offset)),
                    ))
                    .child(view.record_control_in_wrapper(
                        format!("audit-row-tool-{}", row.id),
                        div().flex_none().max_w(px(tool_max_w)),
                        div()
                            .flex_none()
                            .max_w(px(tool_max_w))
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .font_family(crate::theme::mono_font_family())
                            .text_color(rgb(theme.text))
                            .truncate()
                            .child(tool_label),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(48.0))
                            .text_size(px(10.5))
                            .font_family(crate::theme::mono_font_family())
                            .text_color(rgb(theme.text_muted))
                            .truncate()
                            .child(format!("id {}", row.id)),
                    )
                    .child(
                        status_pill(
                            if row.result_status.is_empty() {
                                "—"
                            } else {
                                &row.result_status
                            },
                            tone,
                            theme,
                        )
                        .flex_none(),
                    )
                    .child(faint(format!("{} ms", row.duration_ms), theme).flex_none()),
            )
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        faint(format!("Key {key_label}"), theme)
                            .max_w(px(220.0))
                            .truncate(),
                    )
                    .child(
                        faint(format!("会话 {session_label}"), theme)
                            .max_w(px(220.0))
                            .truncate(),
                    )
                    .child(
                        faint(format!("远端 {remote}"), theme)
                            .max_w(px(220.0))
                            .truncate(),
                    )
                    .child(
                        faint(format!("协议/传输 {transport}"), theme)
                            .max_w(px(220.0))
                            .truncate(),
                    )
                    .when(!row.error_code.is_empty(), |d| {
                        d.child(
                            faint(format!("错误 {}", row.error_code), theme)
                                .max_w(px(220.0))
                                .truncate(),
                        )
                    }),
            );
        list = list.child(row_el);
        if selected {
            list = list.child(render_detail(view, model, &row, theme, cx));
        }
    }
    let list = list.track_scroll(&view.audit_scroll);
    let list_wrapped = view.record_control_in_wrapper(
        "audit-list",
        div()
            .w_full()
            .min_w(px(0.0))
            .flex_1()
            .min_h(px(min_list_h))
            .flex()
            .flex_col()
            .overflow_hidden(),
        list,
    );
    card_bg(theme)
        .w_full()
        .min_w(px(0.0))
        .flex_1()
        .min_h(px(0.0))
        .overflow_hidden()
        .p(card_pad)
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(
                    subheading("请求记录（参数/结果摘要已脱敏）", theme)
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate(),
                )
                .child(faint(
                    format!(
                        "显示 {} / 匹配 {} 条",
                        audit.page.items.len(),
                        audit.page.total
                    ),
                    theme,
                )
                .flex_none()),
        )
        .child(list_wrapped)
        .into_any_element()
}

fn ts_to_rfc3339(ts_ms: i64) -> String {
    let secs = ts_ms / 1000;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        if m <= 2 { y + 1 } else { y },
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

pub(crate) fn render_detail(
    _view: &AppView,
    model: &AppModel,
    row: &AuditRecord,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let mut detail = card_bg(theme)
        .w_full()
        .min_w(px(0.0))
        .p(px(10.0))
        .bg(rgb(theme.surface_alt))
        .flex()
        .flex_col()
        .gap(px(7.0))
        .overflow_hidden()
        .child(
            subheading(format!("记录详情：{}", row.id), theme)
                .w_full()
                .min_w(px(0.0))
                .truncate(),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(10.0))
                .child(faint(
                    format!(
                        "method {}",
                        if row.mcp_method.is_empty() {
                            "—"
                        } else {
                            &row.mcp_method
                        }
                    ),
                    theme,
                ))
                .child(faint(
                    format!("tool {}", if row.tool.is_empty() { "—" } else { &row.tool }),
                    theme,
                ))
                .child(faint(
                    format!(
                        "decision {}",
                        if row.decision.is_empty() { "—" } else { &row.decision }
                    ),
                    theme,
                ))
                .child(faint(
                    format!(
                        "status {}",
                        if row.result_status.is_empty() {
                            "—"
                        } else {
                            &row.result_status
                        }
                    ),
                    theme,
                ))
                .child(faint(
                    format!(
                        "error {}",
                        if row.error_code.is_empty() {
                            "—"
                        } else {
                            &row.error_code
                        }
                    ),
                    theme,
                ))
                .child(faint(format!("duration {} ms", row.duration_ms), theme)),
        )
        .child(
            faint(
                format!(
                    "key={}（{}） session={} profile={} protocol={} transport={} remote={}",
                    row.key_id,
                    row.key_name,
                    row.browser_session_id,
                    row.profile,
                    row.protocol_version,
                    row.transport_mode,
                    row.remote_addr
                ),
                theme,
            )
            .w_full()
            .min_w(px(0.0))
            .truncate(),
        )
        .child(subheading("脱敏参数（params_redacted）", theme))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .p(px(8.0))
                .bg(rgb(theme.mono_bg))
                .rounded(px(8.0))
                .text_size(px(11.0))
                .font_family(crate::theme::mono_font_family())
                .text_color(rgb(theme.text_muted))
                .overflow_hidden()
                .child(if row.params_redacted.is_empty() {
                    "{}".to_string()
                } else {
                    row.params_redacted.clone()
                }),
        )
        .child(subheading("结果摘要（result_summary，白名单元数据）", theme))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .p(px(8.0))
                .bg(rgb(theme.mono_bg))
                .rounded(px(8.0))
                .text_size(px(11.0))
                .font_family(crate::theme::mono_font_family())
                .text_color(rgb(theme.text_muted))
                .overflow_hidden()
                .child(if row.result_summary.is_empty() {
                    "{}".to_string()
                } else {
                    row.result_summary.clone()
                }),
        );
    if row.has_screenshot() {
        let shot_id = row.screenshot_id.clone();
        detail = detail.child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(8.0))
                .child(
                    secondary_button("audit-load-shot", "加载截图预览", theme)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.audit_screenshot(cx, &shot_id)
                        })),
                )
                .child(
                    faint(format!("screenshot_id={}", row.screenshot_id), theme)
                        .truncate(),
                ),
        );
    }
    if let Some(preview) = &model.audit.screenshot {
        if row.screenshot_id.is_empty() || row.screenshot_id == preview.id {
            detail = detail
                .child(
                    info_box(
                        &format!(
                            "截图 {} · {} · {} 字节",
                            preview.id, preview.mime, preview.size_bytes
                        ),
                        theme,
                    )
                    .w_full()
                    .min_w(px(0.0)),
                )
                .child(
                    div()
                        .border_1()
                        .border_color(rgb(theme.border))
                        .rounded(px(9.0))
                        .p(px(4.0))
                        .child(img(preview.path.clone()).max_w(px(260.0))),
                );
        }
    }
    detail
}