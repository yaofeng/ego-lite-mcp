//! Sessions and approvals section (shown in the 活动历史与会话 workspace).

use gpui::{Context, FontWeight, IntoElement, div, prelude::*, rgb};

use super::{button, card, danger_button, error_box, info_box, muted, named_id, secondary_button, subheading};
use crate::app::AppView;
use crate::model::AppModel;
use crate::theme;

pub(crate) fn state_color(state: &str) -> u32 {
    match state {
        "active" => theme::SUCCESS,
        "waiting_user" => theme::ORANGE,
        "interrupted" => theme::WARNING,
        "domain_blocked" | "revoked" => theme::DANGER,
        "closed" => theme::MUTED,
        _ => theme::MUTED,
    }
}

pub(crate) fn render(_view: &AppView, model: &AppModel, cx: &mut Context<AppView>) -> impl IntoElement {
    let sessions = &model.sessions;
    let mut content = card()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(subheading("会话与恢复授权"))
                .child(
                    secondary_button("sessions-refresh", "刷新会话与授权")
                        .on_click(cx.listener(|view, _, _, cx| view.sessions_refresh(cx))),
                ),
        );
    if let Some(err) = &sessions.error {
        content = content.child(error_box(err));
    }
    if let Some(ok) = &sessions.last_result {
        content = content.child(info_box(ok));
    }

    // Pending approvals.
    let pending = sessions.pending_approvals();
    content = content.child(
        div()
            .font_weight(FontWeight::SEMIBOLD)
            .child(format!("待处理授权请求：{} 个", pending.len())),
    );
    if pending.is_empty() {
        content = content.child(muted("暂无待处理的恢复授权请求。"));
    }
    for approval in pending {
        let approval_id = approval.id.clone();
        content = content.child(
            div()
                .p_2()
                .bg(rgb(theme::ORANGE_SOFT))
                .border_1()
                .border_color(rgb(theme::ORANGE))
                .rounded_md()
                .flex()
                .flex_col()
                .gap_1()
                .child(div().font_weight(FontWeight::SEMIBOLD).child(format!(
                    "审批 {} · 会话 {} · 状态 {}",
                    approval.id, approval.session_id, approval.status
                )))
                .child(muted(format!(
                    "原因：{} · 过期时间：{}",
                    if approval.reason.is_empty() { "（无）" } else { &approval.reason },
                    approval.expires_at
                )))
                .child(
                    button("approval-open", "打开授权确认框")
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.approval_open(cx, &approval_id)
                        })),
                ),
        );
    }

    // Sessions list.
    content = content.child(subheading(format!("会话列表（{} 个）", sessions.sessions.len())));
    if sessions.sessions.is_empty() {
        content = content.child(muted("暂无会话。"));
    }
    for sess in &sessions.sessions {
        let sid = sess.id.clone();
        let selected = sessions.selected_session_id.as_deref() == Some(sess.id.as_str());
        let waiting = sess.is_waiting_user();
        let row_bg = if waiting {
            theme::ORANGE_SOFT
        } else if selected {
            theme::ACCENT_SOFT
        } else {
            theme::WHITE
        };
        let border = if waiting {
            theme::ORANGE
        } else if selected {
            theme::ACCENT
        } else {
            theme::BORDER
        };
        let sid_cancel = sess.id.clone();
        let sid_close = sess.id.clone();
        let sid_recover = sess.id.clone();
        content = content.child(
            div()
                .id(named_id("session-row", &sess.id))
                .p_2()
                .bg(rgb(row_bg))
                .border_1()
                .border_color(rgb(border))
                .rounded_md()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap_2()
                        .child(
                            div()
                                .id(named_id("session-select", &sess.id))
                                .cursor_pointer()
                                .font_weight(FontWeight::SEMIBOLD)
                                .on_click(cx.listener(move |view, _, _, cx| view.session_open(cx, &sid)))
                                .child(format!("{} · {}", sess.id, sess.state_label())),
                        )
                        .child(div().text_color(rgb(state_color(&sess.state))).child(if waiting {
                            "等待用户授权（高亮）"
                        } else {
                            ""
                        }))
                        .child(muted(format!(
                            "profile={} ownership={} fresh_read={}",
                            sess.profile, sess.ownership, sess.fresh_read_required
                        ))),
                )
                .child(muted(format!(
                    "url={} · title={}",
                    if sess.current_url.is_empty() { "-" } else { &sess.current_url },
                    if sess.title.is_empty() { "-" } else { &sess.title }
                )))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(
                            secondary_button("session-cancel", "取消在途调用")
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.session_cancel(cx, &sid_cancel)
                                })),
                        )
                        .child(
                            danger_button("session-close", "关闭会话")
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.session_close(cx, &sid_close)
                                })),
                        )
                        .child(
                            secondary_button("session-recover", "恢复会话")
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.session_recover(cx, &sid_recover)
                                })),
                        ),
                ),
        );
    }

    // Selected session detail + redacted audit rows.
    if let Some(detail) = &sessions.selected_session {
        let mut d = div()
            .flex()
            .flex_col()
            .gap_2()
            .p_2()
            .bg(rgb(theme::SURFACE_ALT))
            .border_1()
            .border_color(rgb(theme::BORDER))
            .rounded_md()
            .child(subheading(format!("会话详情：{}", detail.id)))
            .child(muted(format!(
                "state={} ownership={} profile={} space={} fresh_read_required={} snapshot_id={}",
                detail.state,
                detail.ownership,
                detail.profile,
                detail.space_id,
                detail.fresh_read_required,
                if detail.snapshot_id.is_empty() { "-" } else { &detail.snapshot_id }
            )))
            .child(muted(format!(
                "created={} updated={} closed={}",
                detail.created_at,
                detail.updated_at,
                detail.closed_at.as_deref().unwrap_or("-")
            )));
        if detail.is_waiting_user() {
            d = d.child(info_box("此会话正在等待用户授权恢复（waiting_user）；Agent 调用被阻断，必须由用户显式批准。"));
        }
        d = d.child(subheading(format!(
            "会话审计记录（{} 条，脱敏参数）",
            sessions.audit_rows.len()
        )));
        if sessions.audit_rows.is_empty() {
            d = d.child(muted("点击会话行的 ID 加载详情与审计记录。"));
        }
        for row in &sessions.audit_rows {
            let shot_id = row.screenshot_id.clone();
            let mut r = div()
                .p_2()
                .bg(rgb(theme::WHITE))
                .border_1()
                .border_color(rgb(theme::BORDER))
                .rounded_md()
                .flex()
                .flex_col()
                .gap_1()
                .child(format!(
                    "{} {} · {} · {} · {}ms",
                    if row.tool.is_empty() { &row.mcp_method } else { &row.tool },
                    row.result_status,
                    row.decision,
                    row.error_code,
                    row.duration_ms
                ))
                .child(muted(format!("params_redacted: {}", row.params_redacted)))
                .child(muted(format!("result_summary: {}", row.result_summary)));
            if row.has_screenshot() {
                r = r.child(
                    secondary_button("session-audit-shot", "加载截图")
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.audit_screenshot(cx, &shot_id)
                        })),
                );
            }
            d = d.child(r);
        }
        if let Some(preview) = &model.audit.screenshot {
            d = d.child(
                div()
                    .flex()
                    .flex_col()
                    .gap_1()
                    .child(info_box(&format!(
                        "截图预览 {} · {} 字节",
                        preview.id, preview.size_bytes
                    )))
                    .child(gpui::img(preview.path.clone()).max_w(gpui::px(520.0))),
            );
        }
        content = content.child(d);
    }
    content
}