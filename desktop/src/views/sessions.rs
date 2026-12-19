//! Sessions and approvals section (shown in the 活动历史与会话 workspace).

use gpui::{Context, FontWeight, IntoElement, div, prelude::*, px, rgb};

use super::{
    approval_primary_button, avatar, card_bg, danger_button, error_box, faint, format_remaining,
    info_box, muted, named_id, secondary_button, status_pill, subheading,
};
use crate::app::AppView;
use crate::model::overview as ov;
use crate::model::AppModel;
use crate::theme::Theme;

pub(crate) fn render(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let sessions = &model.sessions;
    let now_unix = model.now_unix();
    let mut content = card_bg(theme)
        .flex()
        .flex_col()
        .gap(px(10.0))
        .p(px(16.0))
        .child(subheading("会话与恢复授权", theme));
    if let Some(err) = &sessions.error {
        content = content.child(error_box(err, theme));
    }
    if let Some(ok) = &sessions.last_result {
        content = content.child(info_box(ok, theme));
    }

    // Pending approvals.
    let pending = sessions.pending_approvals();
    content = content.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.text))
                    .child("待处理授权请求"),
            )
            .child(
                div()
                    .px(px(7.0))
                    .py(px(1.0))
                    .rounded(px(999.0))
                    .bg(rgb(theme.warning_soft))
                    .text_color(rgb(theme.warning))
                    .text_size(px(10.0))
                    .font_weight(FontWeight::BOLD)
                    .child(format!("{}", pending.len())),
            ),
    );
    if pending.is_empty() {
        content = content.child(muted("暂无待处理的恢复授权请求。", theme));
    }
    for approval in pending {
        let approval_id = approval.id.clone();
        let session_id = approval.session_id.clone();
        let session = sessions.sessions.iter().find(|s| s.id == approval.session_id);
        let key_name = model
            .keys
            .keys
            .iter()
            .find(|k| k.id == approval.key_id)
            .map(|k| k.name.as_str())
            .unwrap_or(&approval.key_id);
        let title = session
            .map(|s| ov::session_display_title(s, None))
            .unwrap_or_else(|| format!("会话 {}", ov::short_token(&approval.session_id)));
        let remaining = crate::model::parse_rfc3339_utc(&approval.expires_at)
            .map(|e| (e - now_unix).max(0))
            .unwrap_or(0);
        content = content.child(
            div()
                .p(px(12.0))
                .bg(rgb(theme.approval_bg))
                .border_1()
                .border_color(rgb(theme.approval_border))
                .rounded(px(12.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.approval_title))
                                        .child(title),
                                )
                                .child(faint(format!("{key_name} · 审批 {} · 会话 {}", approval.id, approval.session_id), theme)),
                        )
                        .child(
                            div()
                                .text_size(px(13.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(if remaining == 0 { theme.danger } else { theme.approval_title }))
                                .child(if remaining == 0 { "已过期".to_string() } else { format!("{} 后失效", format_remaining(remaining)) }),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme.approval_reason))
                        .child(if approval.reason.is_empty() { "（无）".to_string() } else { approval.reason.clone() }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap(px(8.0))
                        .child(
                            secondary_button("approval-view-session-list", "查看会话", theme)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.open_session(cx, &session_id);
                                })),
                        )
                        .child(
                            approval_primary_button(
                                named_id("approval-open", &approval.id),
                                "打开授权确认框",
                                theme,
                            )
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.approval_open(cx, &approval_id);
                            })),
                        ),
                ),
        );
    }

    // Sessions list.
    content = content.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.0))
            .child(
                div()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.text))
                    .child("会话列表"),
            )
            .child(faint(format!("{} 个", sessions.sessions.len()), theme)),
    );
    if sessions.sessions.is_empty() {
        content = content.child(muted("暂无会话。", theme));
    }
    for sess in &sessions.sessions {
        let sid = sess.id.clone();
        let select_control_id = format!("session-select-{}", sess.id);
        let sid_cancel = sess.id.clone();
        let sid_close = sess.id.clone();
        let sid_recover = sess.id.clone();
        let selected = sessions.selected_session_id.as_deref() == Some(sess.id.as_str());
        let waiting = sess.is_waiting_user();
        let tone = ov::session_tone(sess);
        let (row_bg, border) = if waiting {
            (theme.warning_soft, theme.warning)
        } else if selected {
            (theme.accent_soft, theme.accent)
        } else {
            (theme.surface, theme.border)
        };
        let key_name = model
            .keys
            .keys
            .iter()
            .find(|k| k.id == sess.key_id)
            .map(|k| k.name.as_str())
            .unwrap_or("");
        let title = ov::session_display_title(sess, Some(key_name));
        let subtitle = format!(
            "{} · {} · state={} · ownership={}",
            if key_name.is_empty() { "—" } else { key_name },
            if sess.profile.is_empty() { "—" } else { &sess.profile },
            sess.state_label(),
            if sess.ownership.is_empty() { "—" } else { &sess.ownership }
        );
        content = content.child(
            div()
                .id(named_id("session-row", &sess.id))
                .p(px(10.0))
                .bg(rgb(row_bg))
                .border_1()
                .border_color(rgb(border))
                .rounded(px(11.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    view.record_control(
                        select_control_id,
                        view.track_row_bounds(
                            &sess.id,
                            div()
                                .id(named_id("session-select", &sess.id))
                            .cursor_pointer()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(9.0))
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.open_session(cx, &sid);
                            }))
                            .child(avatar(theme, if key_name.is_empty() { &sess.key_id } else { key_name }))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .flex()
                                    .flex_col()
                                    .child(
                                        div()
                                            .text_size(px(12.5))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(rgb(theme.text))
                                            .truncate()
                                            .child(title),
                                    )
                                    .child(faint(subtitle, theme)),
                            )
                            .child(
                                status_pill(
                                    if waiting {
                                        "等待授权"
                                    } else {
                                        ov::session_state_label(sess)
                                    },
                                    tone,
                                    theme,
                                )
                                .flex_none(),
                            ),
                        ),
                    ),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(10.5))
                                .font_family(crate::theme::mono_font_family())
                                .text_color(rgb(theme.text_muted))
                                .child(format!(
                                    "url={}",
                                    if sess.current_url.is_empty() { "-" } else { &sess.current_url }
                                )),
                        )
                        .child(
                            div()
                                .flex_none()
                                .flex()
                                .flex_row()
                                .gap(px(6.0))
                                .child(
                                    secondary_button("session-cancel", "取消在途调用", theme)
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            view.session_cancel(cx, &sid_cancel)
                                        })),
                                )
                                .child(
                                    danger_button("session-close", "关闭会话", theme)
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            view.session_close(cx, &sid_close)
                                        })),
                                )
                                .child(
                                    secondary_button("session-recover", "恢复会话", theme)
                                        .on_click(cx.listener(move |view, _, _, cx| {
                                            view.session_recover(cx, &sid_recover)
                                        })),
                                ),
                        ),
                ),
        );
    }
    content
}
