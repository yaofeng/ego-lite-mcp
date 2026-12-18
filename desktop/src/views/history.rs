//! 活动历史与会话 workspace: audit stats, filters, cursor pagination, redacted
//! detail with screenshot preview, plus the sessions/approval section.

use gpui::{Context, FontWeight, IntoElement, div, img, prelude::*, px, rgb};

use super::{button, card, error_box, heading, info_box, muted, named_id, ok_box, secondary_button, subheading};
use crate::app::AppView;
use crate::model::{AppModel, AuditRecord, TextFieldId};
use crate::theme;

fn statuses(active: &str) -> Vec<(&'static str, &'static str)> {
    vec![
        ("", "全部状态"),
        ("success", "成功"),
        ("error", "错误"),
        ("denied", "拒绝"),
        ("timeout", "超时"),
    ]
    .into_iter()
    .map(|(v, label)| if v == active { (v, label) } else { (v, label) })
    .collect()
}

pub(crate) fn render(view: &AppView, model: &AppModel, cx: &mut Context<AppView>) -> impl IntoElement {
    let audit = &model.audit;
    let mut content = div()
        .flex()
        .flex_col()
        .gap_3()
        .child(heading("活动历史与会话"));

    if let Some(err) = &audit.error {
        content = content.child(error_box(err));
    }
    if let Some(ok) = &audit.last_result {
        content = content.child(ok_box(ok));
    }

    // Stats card (authoritative sidecar audit.stats when loaded, plus local
    // aggregation of the visible page).
    let mut stats_card = card()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(subheading("统计"))
                .child(
                    secondary_button("audit-stats-refresh", "刷新统计")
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
        let by_tool = stats
            .by_tool
            .iter()
            .map(|(k, v)| format!("{k}: {v}"))
            .collect::<Vec<_>>()
            .join(" · ");
        stats_card = stats_card
            .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                "总计 {} · 错误 {} · 拒绝 {} · 平均耗时 {:.1} ms",
                stats.total, stats.error_count, stats.denied_count, stats.avg_duration_ms
            )))
            .child(muted(format!("状态分布：{by_status}")))
            .child(muted(format!("工具分布：{by_tool}")));
    } else {
        let local = audit.aggregate_visible_stats();
        stats_card = stats_card.child(muted(format!(
            "尚未加载 sidecar 统计；当前页聚合：{} 条，错误 {}，拒绝 {}",
            local.total, local.error_count, local.denied_count
        )));
    }
    content = content.child(stats_card);

    // Filter card.
    let filter = &audit.filter_form;
    let mut filter_card = card()
        .flex()
        .flex_col()
        .gap_2()
        .child(subheading("筛选与分页"))
        .child(
            div()
                .flex()
                .flex_row()
                .gap_3()
                .child(super::labeled_field(
                    "工具名",
                    view,
                    model,
                    TextFieldId::AuditTool,
                    "如 navigate / fill",
                    cx,
                ))
                .child(super::labeled_field(
                    "Key ID",
                    view,
                    model,
                    TextFieldId::AuditKeyId,
                    "key id",
                    cx,
                ))
                .child(super::labeled_field(
                    "会话 ID",
                    view,
                    model,
                    TextFieldId::AuditSessionId,
                    "sess_...",
                    cx,
                )),
        );
    let mut status_chips = div().flex().flex_row().gap_2().items_center().child(muted("状态："));
    for (value, label) in statuses(&filter.status) {
        let selected = filter.status == value;
        let v = value.to_string();
        status_chips = status_chips.child(super::selectable_chip(
            named_id("audit-status", if value.is_empty() { "all" } else { value }),
            label,
            selected,
            cx.listener(move |view, _, _, cx| view.set_audit_status_filter(cx, &v)),
        ));
    }
    let mut decision_chips = div().flex().flex_row().gap_2().items_center().child(muted("决策："));
    for (value, label) in [("", "全部"), ("allow", "allow"), ("deny", "deny")] {
        let selected = filter.decision == value;
        let v = value.to_string();
        decision_chips = decision_chips.child(super::selectable_chip(
            named_id("audit-decision", if value.is_empty() { "all" } else { value }),
            label,
            selected,
            cx.listener(move |view, _, _, cx| view.set_audit_decision_filter(cx, &v)),
        ));
    }
    filter_card = filter_card.child(status_chips).child(decision_chips).child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap_2()
            .child(
                button("audit-query", "查询")
                    .on_click(cx.listener(|view, _, _, cx| view.audit_query(cx))),
            )
            .child(
                secondary_button("audit-prev", "上一页")
                    .on_click(cx.listener(|view, _, _, cx| view.audit_prev(cx))),
            )
            .child(
                secondary_button("audit-next", "下一页")
                    .on_click(cx.listener(|view, _, _, cx| view.audit_next(cx))),
            )
            .child(muted(format!(
                "第 {} 条起 · 每页 {} · 共 {} 条{}",
                audit.page.current_cursor.as_deref().map(|_| "（游标）").unwrap_or("1"),
                audit.page_size,
                audit.page.total,
                if audit.page.next_cursor.is_some() { " · 有下一页" } else { "" }
            ))),
    );
    content = content.child(filter_card);

    // Rows.
    let mut rows_card = card().flex().flex_col().gap_1().child(subheading("请求记录（参数/结果摘要已脱敏）"));
    if audit.page.items.is_empty() {
        rows_card = rows_card.child(muted("暂无记录；设置条件后点击“查询”。"));
    }
    for row in &audit.page.items {
        let row = row.clone();
        let selected = audit.selected_id.as_deref() == Some(row.id.as_str());
        let rid = row.id.clone();
        rows_card = rows_card.child(
            div()
                .id(named_id("audit-row", &row.id))
                .p_2()
                .bg(rgb(if selected { theme::ACCENT_SOFT } else { theme::WHITE }))
                .border_1()
                .border_color(rgb(if selected { theme::ACCENT } else { theme::BORDER }))
                .rounded_md()
                .cursor_pointer()
                .on_click(cx.listener(move |view, _, _, cx| view.audit_select(cx, &rid)))
                .child(format!(
                    "{} · {} {} · {} · {} · {} ms{}",
                    row.ts,
                    if row.mcp_method.is_empty() { "-" } else { &row.mcp_method },
                    if row.tool.is_empty() { "-" } else { &row.tool },
                    row.decision,
                    row.result_status,
                    row.duration_ms,
                    if row.error_code.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", row.error_code)
                    }
                ))
                .child(muted(format!(
                    "key={} session={}{}",
                    row.key_id,
                    row.browser_session_id,
                    if row.screenshot_id.is_empty() {
                        String::new()
                    } else {
                        format!(" · screenshot={}", row.screenshot_id)
                    }
                ))),
        );
    }
    content = content.child(rows_card);

    // Selected row detail.
    if let Some(row) = audit.selected_record() {
        let row = row.clone();
        content = content.child(render_detail(view, model, &row, cx));
    }

    // Sessions + approvals section.
    content = content.child(super::sessions::render(view, model, cx));
    content
}

pub(crate) fn render_detail(
    view: &AppView,
    model: &AppModel,
    row: &AuditRecord,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let _ = view;
    let mut detail = card()
        .flex()
        .flex_col()
        .gap_1()
        .child(subheading(format!("记录详情：{}", row.id)))
        .child(muted(format!(
            "method={} tool={} decision={} status={} error={} duration={}ms",
            row.mcp_method, row.tool, row.decision, row.result_status, row.error_code, row.duration_ms
        )))
        .child(muted(format!(
            "key={}（{}） session={} profile={} protocol={} transport={} remote={}",
            row.key_id,
            row.key_name,
            row.browser_session_id,
            row.profile,
            row.protocol_version,
            row.transport_mode,
            row.remote_addr
        )))
        .child(subheading("脱敏参数（params_redacted）"))
        .child(
            div()
                .p_2()
                .bg(rgb(theme::MONO_BG))
                .rounded_md()
                .child(if row.params_redacted.is_empty() {
                    "{}".to_string()
                } else {
                    row.params_redacted.clone()
                }),
        )
        .child(subheading("结果摘要（result_summary，白名单元数据）"))
        .child(
            div()
                .p_2()
                .bg(rgb(theme::MONO_BG))
                .rounded_md()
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
                .gap_2()
                .child(
                    secondary_button("audit-load-shot", "加载截图预览")
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.audit_screenshot(cx, &shot_id)
                        })),
                )
                .child(muted(format!("screenshot_id={}", row.screenshot_id))),
        );
    }
    if let Some(preview) = &model.audit.screenshot {
        if row.screenshot_id.is_empty() || row.screenshot_id == preview.id {
            detail = detail
                .child(info_box(&format!(
                    "截图 {} · {} · {} 字节",
                    preview.id, preview.mime, preview.size_bytes
                )))
                .child(
                    div()
                        .border_1()
                        .border_color(rgb(theme::BORDER))
                        .rounded_md()
                        .p_1()
                        .child(img(preview.path.clone()).max_w(px(520.0))),
                );
        }
    }
    detail
}