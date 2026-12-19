//! 活动历史与会话 workspace: audit stats, filters, cursor pagination, redacted
//! detail with screenshot preview, plus the sessions/approval section.

use gpui::{Context, FontWeight, IntoElement, div, img, prelude::*, px, rgb};

use super::{
    card_bg, error_box, faint, info_box, labeled_field, muted, named_id, ok_box,
    secondary_button, selectable_chip, status_pill, subheading,
};
use crate::app::AppView;
use crate::model::overview as ov;
use crate::model::{AppModel, AuditRecord, StatusTone, TextFieldId};
use crate::theme::Theme;

fn stat_tile(label: &str, value: String, tone: StatusTone, theme: &Theme) -> impl IntoElement {
    let (fg, _) = super::tone_colors(theme, tone);
    div()
        .flex_1()
        .px(px(13.0))
        .py(px(10.0))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(12.0))
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(faint(label, theme))
        .child(
            div()
                .text_size(px(18.0))
                .font_weight(FontWeight::BOLD)
                .font_features(gpui::FontFeatures(std::sync::Arc::new(vec![(
                    "tnum".to_string(),
                    1,
                )])))
                .text_color(rgb(if tone == StatusTone::Neutral { theme.text } else { fg }))
                .child(value),
        )
}

pub(crate) fn render(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let audit = &model.audit;
    let mut content = div().flex().flex_col().gap(px(14.0)).w_full();

    if let Some(err) = &audit.error {
        content = content.child(error_box(err, theme));
    }
    if let Some(ok) = &audit.last_result {
        content = content.child(ok_box(ok, theme));
    }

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
    content = content.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(12.0))
            .child(stat_tile("记录总数", format!("{}", stats.total), StatusTone::Neutral, theme))
            .child(stat_tile("错误", format!("{}", stats.error_count), StatusTone::Danger, theme))
            .child(stat_tile("拒绝", format!("{}", stats.denied_count), StatusTone::Warning, theme))
            .child(stat_tile("平均耗时", avg, StatusTone::Neutral, theme))
            .child(
                secondary_button("audit-stats-refresh", "刷新统计", theme)
                    .on_click(cx.listener(|view, _, _, cx| view.audit_stats(cx))),
            ),
    );
    if let Some(stats) = &audit.stats {
        let by_status = stats
            .by_status
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join(" · ");
        content = content.child(
            div()
                .px(px(2.0))
                .child(faint(format!("状态分布：{by_status}"), theme)),
        );
    }

    // ---- Filter card ----
    let filter = &audit.filter_form;
    let mut filter_card = card_bg(theme)
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(subheading("筛选与分页", theme))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(10.0))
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
                )),
        );
    let mut status_chips = div().flex().flex_row().gap(px(6.0)).items_center().child(faint("状态：", theme));
    for (value, label) in [
        ("", "全部状态"),
        ("success", "成功"),
        ("error", "错误"),
        ("denied", "拒绝"),
        ("timeout", "超时"),
    ] {
        let selected = filter.status == value;
        let v = value.to_string();
        status_chips = status_chips.child(selectable_chip(
            named_id("audit-status", if value.is_empty() { "all" } else { value }),
            label,
            selected,
            theme,
            cx.listener(move |view, _, _, cx| view.set_audit_status_filter(cx, &v)),
        ));
    }
    let mut decision_chips = div().flex().flex_row().gap(px(6.0)).items_center().child(faint("决策：", theme));
    for (value, label) in [("", "全部"), ("allow", "allow"), ("deny", "deny")] {
        let selected = filter.decision == value;
        let v = value.to_string();
        decision_chips = decision_chips.child(selectable_chip(
            named_id("audit-decision", if value.is_empty() { "all" } else { value }),
            label,
            selected,
            theme,
            cx.listener(move |view, _, _, cx| view.set_audit_decision_filter(cx, &v)),
        ));
    }
    filter_card = filter_card.child(status_chips).child(decision_chips).child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                super::button("audit-query", "查询", theme)
                    .on_click(cx.listener(|view, _, _, cx| view.audit_query(cx))),
            )
            .child(
                secondary_button("audit-prev", "上一页", theme)
                    .on_click(cx.listener(|view, _, _, cx| view.audit_prev(cx))),
            )
            .child(
                secondary_button("audit-next", "下一页", theme)
                    .on_click(cx.listener(|view, _, _, cx| view.audit_next(cx))),
            )
            .child(faint(
                format!(
                    "第 {} 条起 · 每页 {} · 共 {} 条{}",
                    audit
                        .page
                        .current_cursor
                        .as_deref()
                        .map(|_| "（游标）")
                        .unwrap_or("1"),
                    audit.page_size,
                    audit.page.total,
                    if audit.page.next_cursor.is_some() { " · 有下一页" } else { "" }
                ),
                theme,
            )),
    );
    content = content.child(filter_card);

    // ---- Rows ----
    let mut rows_card = card_bg(theme)
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(subheading("请求记录（参数/结果摘要已脱敏）", theme));
    if audit.page.items.is_empty() {
        rows_card = rows_card.child(
            div()
                .py(px(16.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(3.0))
                .child(muted("暂无记录", theme))
                .child(faint("调整筛选条件后点击“查询”，或等待新的调用产生。", theme)),
        );
    }
    let offset = model.utc_offset_seconds();
    for row in &audit.page.items {
        let row = row.clone();
        let selected = audit.selected_id.as_deref() == Some(row.id.as_str());
        let rid = row.id.clone();
        let tone = if row.decision == "deny" || row.result_status == "denied" {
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
        };
        rows_card = rows_card.child(
            div()
                .id(named_id("audit-row", &row.id))
                .p(px(9.0))
                .bg(rgb(if selected { theme.accent_soft } else { theme.surface }))
                .border_1()
                .border_color(rgb(if selected { theme.accent } else { theme.border }))
                .rounded(px(10.0))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _, _, cx| view.audit_select(cx, &rid)))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(10.0))
                .child(
                    div()
                        .w(px(54.0))
                        .text_size(px(10.5))
                        .font_family(crate::theme::mono_font_family())
                        .text_color(rgb(theme.text_muted))
                        .child(ov::format_local_hms(&ts_to_rfc3339(row.ts), offset)),
                )
                .child(
                    div()
                        .w(px(88.0))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .font_family(crate::theme::mono_font_family())
                        .text_color(rgb(theme.text))
                        .truncate()
                        .child(if row.tool.is_empty() {
                            row.mcp_method.clone()
                        } else {
                            row.tool.clone()
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .text_color(rgb(theme.text_muted))
                                .truncate()
                                .child(format!(
                                    "key={} session={}{}",
                                    if row.key_id.is_empty() { "—" } else { &row.key_id },
                                    if row.browser_session_id.is_empty() { "—" } else { &row.browser_session_id },
                                    if row.screenshot_id.is_empty() {
                                        String::new()
                                    } else {
                                        format!(" · screenshot={}", row.screenshot_id)
                                    }
                                )),
                        ),
                )
                .child(
                    status_pill(
                        if row.result_status.is_empty() { "—" } else { &row.result_status },
                        tone,
                        theme,
                    )
                    .flex_none(),
                )
                .child(faint(format!("{} ms", row.duration_ms), theme).flex_none()),
        );
    }
    content = content.child(rows_card);

    // ---- Selected row detail ----
    if let Some(row) = audit.selected_record() {
        let row = row.clone();
        content = content.child(render_detail(view, model, &row, theme, cx));
    }

    // ---- Sessions + approvals section ----
    content = content.child(super::sessions::render(view, model, theme, cx));
    content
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
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(subheading(format!("记录详情：{}", row.id), theme))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(14.0))
                .child(faint(format!("method {}", if row.mcp_method.is_empty() { "—" } else { &row.mcp_method }), theme))
                .child(faint(format!("tool {}", if row.tool.is_empty() { "—" } else { &row.tool }), theme))
                .child(faint(format!("decision {}", if row.decision.is_empty() { "—" } else { &row.decision }), theme))
                .child(faint(format!("status {}", if row.result_status.is_empty() { "—" } else { &row.result_status }), theme))
                .child(faint(format!("error {}", if row.error_code.is_empty() { "—" } else { &row.error_code }), theme))
                .child(faint(format!("duration {} ms", row.duration_ms), theme)),
        )
        .child(faint(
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
        ))
        .child(subheading("脱敏参数（params_redacted）", theme))
        .child(
            div()
                .p(px(9.0))
                .bg(rgb(theme.mono_bg))
                .rounded(px(8.0))
                .text_size(px(11.0))
                .font_family(crate::theme::mono_font_family())
                .text_color(rgb(theme.text_muted))
                .child(if row.params_redacted.is_empty() {
                    "{}".to_string()
                } else {
                    row.params_redacted.clone()
                }),
        )
        .child(subheading("结果摘要（result_summary，白名单元数据）", theme))
        .child(
            div()
                .p(px(9.0))
                .bg(rgb(theme.mono_bg))
                .rounded(px(8.0))
                .text_size(px(11.0))
                .font_family(crate::theme::mono_font_family())
                .text_color(rgb(theme.text_muted))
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
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    secondary_button("audit-load-shot", "加载截图预览", theme)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.audit_screenshot(cx, &shot_id)
                        })),
                )
                .child(faint(format!("screenshot_id={}", row.screenshot_id), theme)),
        );
    }
    if let Some(preview) = &model.audit.screenshot {
        if row.screenshot_id.is_empty() || row.screenshot_id == preview.id {
            detail = detail
                .child(info_box(
                    &format!("截图 {} · {} · {} 字节", preview.id, preview.mime, preview.size_bytes),
                    theme,
                ))
                .child(
                    div()
                        .border_1()
                        .border_color(rgb(theme.border))
                        .rounded(px(9.0))
                        .p(px(4.0))
                        .child(img(preview.path.clone()).max_w(px(520.0))),
                );
        }
    }
    detail
}
