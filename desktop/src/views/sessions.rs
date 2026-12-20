//! Sessions and approvals panel (shown in the 活动历史与会话 workspace, either
//! as the right-hand column of scheme B or the bottom panel of scheme A).
//!
//! Rows are kept ultra-compact and width-constrained so the whole panel fits
//! the fixed viewport without its own scroll container: only the request
//! record list scrolls.

use gpui::{Context, ElementId, FontWeight, IntoElement, Stateful, div, prelude::*, px, rgb};

use super::{
    card_bg, error_box, faint, format_remaining, muted, named_id, status_pill, subheading,
};
use crate::app::AppView;
use crate::model::overview as ov;
use crate::model::AppModel;
use crate::theme::Theme;

fn compact_button(
    id: impl Into<ElementId>,
    label: &str,
    primary: bool,
    theme: &Theme,
) -> Stateful<gpui::Div> {
    let (bg, fg, border) = if primary {
        (
            theme.approval_primary,
            theme.approval_primary_text,
            theme.approval_primary,
        )
    } else {
        (theme.surface, theme.text, theme.border_strong)
    };
    div()
        .id(id)
        .flex_none()
        .px(px(6.0))
        .py(px(3.0))
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .text_size(px(11.0))
        .font_weight(FontWeight::SEMIBOLD)
        .border_1()
        .border_color(rgb(border))
        .rounded(px(6.0))
        .cursor_pointer()
        .child(label.to_string())
}

pub(crate) fn render(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
    dense: bool,
) -> impl IntoElement {
    let sessions = &model.sessions;
    let now_unix = model.now_unix();
    let pad = if dense { px(7.0) } else { px(6.0) };

    let header = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(6.0))
        .flex_none()
        .child(subheading("会话 / 审批", theme).flex_none())
        .child(
            faint(
                format!(
                    "{} 待处理 · {} 会话",
                    sessions.pending_approvals().len(),
                    sessions.sessions.len()
                ),
                theme,
            )
            .truncate(),
        );

    let mut content = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(3.0));

    if let Some(err) = &sessions.error {
        content = content.child(error_box(err, theme).w_full().min_w(px(0.0)));
    }

    // Pending approvals: compact cards. The wide scheme-B side column uses
    // two rows (title/countdown + reason/actions); the scheme-A bottom panel
    // has full width and uses a single row to keep low-height windows usable.
    let pending = sessions.pending_approvals();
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
        let countdown = if remaining == 0 {
            "已过期".to_string()
        } else {
            format!("{} 后失效", format_remaining(remaining))
        };
        let reason = if approval.reason.is_empty() {
            "（无）".to_string()
        } else {
            approval.reason.clone()
        };
        let key_line = format!("{key_name} · {}", approval.id);
        let card = div()
            .w_full()
            .min_w(px(0.0))
            .p(px(5.0))
            .bg(rgb(theme.approval_bg))
            .border_1()
            .border_color(rgb(theme.approval_border))
            .rounded(px(9.0))
            .flex()
            .flex_col()
            .gap(px(2.0));
        if dense {
            content = content.child(
                card.child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.approval_title))
                                .truncate()
                                .child(format!("{title} · {key_line}")),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(if remaining == 0 {
                                    theme.danger
                                } else {
                                    theme.approval_title
                                }))
                                .child(countdown),
                        ),
                )
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(11.0))
                                .text_color(rgb(theme.approval_reason))
                                .truncate()
                                .child(reason),
                        )
                        .child(
                            view.record_control_flex_none(
                                "approval-view-session-list",
                                compact_button("approval-view-session-list", "查看会话", false, theme)
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.open_session(cx, &session_id);
                                    })),
                            ),
                        )
                        .child(
                            view.record_control_flex_none(
                                format!("approval-open-{}", approval.id),
                                compact_button(
                                    named_id("approval-open", &approval.id),
                                    "打开授权确认框",
                                    true,
                                    theme,
                                )
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.approval_open(cx, &approval_id);
                                })),
                            ),
                        ),
                ),
            );
        } else {
            content = content.child(
                card.child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(4.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.approval_title))
                                .truncate()
                                .child(format!("{title} · {reason}")),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(if remaining == 0 {
                                    theme.danger
                                } else {
                                    theme.approval_title
                                }))
                                .child(countdown),
                        )
                        .child(
                            view.record_control_flex_none(
                                "approval-view-session-list",
                                compact_button("approval-view-session-list", "查看会话", false, theme)
                                    .on_click(cx.listener(move |view, _, _, cx| {
                                        view.open_session(cx, &session_id);
                                    })),
                            ),
                        )
                        .child(
                            view.record_control_flex_none(
                                format!("approval-open-{}", approval.id),
                                compact_button(
                                    named_id("approval-open", &approval.id),
                                    "打开授权确认框",
                                    true,
                                    theme,
                                )
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.approval_open(cx, &approval_id);
                                })),
                            ),
                        ),
                ),
            );
        }
    }

    if sessions.sessions.is_empty() {
        content = content.child(muted("暂无会话。", theme));
    }
    for sess in &sessions.sessions {
        let sid = sess.id.clone();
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
        let label = if key_name.is_empty() {
            title
        } else {
            format!("{title} · {key_name}")
        };
        let select = view.record_control_in_wrapper(
            format!("session-select-{}", sess.id),
            div().w_full().min_w(px(0.0)).flex().flex_col(),
            div()
                .id(named_id("session-select", &sess.id))
                .w_full()
                .min_w(px(0.0))
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.open_session(cx, &sid);
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.5))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.text))
                        .truncate()
                        .child(label),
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
        );
        let row_card = div()
            .id(named_id("session-row", &sess.id))
            .w_full()
            .min_w(px(0.0))
            .p(px(3.0))
            .bg(rgb(row_bg))
            .border_1()
            .border_color(rgb(border))
            .rounded(px(8.0))
            .flex()
            .flex_col()
            .child(select);
        content = content.child(view.track_row_bounds(&sess.id, row_card));
    }

    card_bg(theme)
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .p(pad)
        .overflow_hidden()
        .child(header)
        .child(content)
}