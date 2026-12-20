//! Global explicit-confirmation modal for resume authorization (scheme 1).
//!
//! Only an explicit click on “授权并继续” / “拒绝恢复” sends `approvals.decide`;
//! closing via X or the expired “关闭” button never decides. The modal is
//! rendered as the last absolute layer of the app root so it stays open across
//! workspace and theme changes.

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, div, linear_color_stop, linear_gradient,
    prelude::*, px, rgb,
};

use super::{
    approval_primary_button, faint, format_remaining, muted, overlay, secondary_button,
};
use crate::app::AppView;
use crate::model::AppModel;
use crate::theme::Theme;

fn detail_item(label: &str, value: String, theme: &Theme) -> impl IntoElement {
    div()
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(faint(label, theme))
        .child(
            div()
                .text_size(px(12.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.text))
                .child(value),
        )
}

pub(crate) fn render_dialog(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let Some(dialog) = &model.sessions.dialog else {
        return div().into_any_element();
    };
    let view_model = model.approval_dialog_view();
    let expired = dialog.expired;
    let remaining = dialog.remaining_seconds;
    let key_display = view_model
        .as_ref()
        .map(|v| v.key_display.clone())
        .unwrap_or_else(|| "—".into());
    let session_id = view_model
        .as_ref()
        .map(|v| v.session_id.clone())
        .unwrap_or_else(|| dialog.session_id.clone());
    let profile = view_model
        .as_ref()
        .map(|v| v.profile.clone())
        .unwrap_or_else(|| "—".into());
    let current_page = view_model
        .as_ref()
        .map(|v| v.current_page.clone())
        .unwrap_or_else(|| "—".into());
    let space_name = view_model
        .as_ref()
        .map(|v| v.space_name.clone())
        .unwrap_or_else(|| "—".into());
    let reason = dialog.reason.trim();
    let reason_text = if reason.is_empty() {
        "（未提供原因）".to_string()
    } else {
        reason.to_string()
    };

    // Footer: countdown + actions (buttons only in the non-expired state).
    let mut footer_left = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(if expired { theme.danger } else { theme.approval_primary }))
                .child(if expired {
                    "已过期".to_string()
                } else {
                    format!("{} 后失效", format_remaining(remaining))
                }),
        );
    if expired {
        footer_left = footer_left.child(faint("请关闭对话框并让 Agent 重新发起", theme));
    }
    let footer_right = if expired {
        div().flex().flex_row().gap(px(8.0)).child(view.record_control_flex_none(
            "approval-close-expired",
            secondary_button("approval-close-expired", "关闭", theme)
                .on_click(cx.listener(|view, _, _, cx| view.approval_close(cx))),
        ))
    } else {
        div()
            .flex()
            .flex_row()
            .gap(px(8.0))
            .child(view.record_control_flex_none(
                "approval-reject",
                div()
                    .id("approval-reject")
                    .flex_none()
                    .px(px(18.0))
                    .py(px(9.0))
                    .bg(rgb(theme.dialog_reject_bg))
                    .text_color(rgb(theme.dialog_reject_text))
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .border_1()
                    .border_color(rgb(theme.dialog_reject_border))
                    .rounded(px(8.0))
                    .cursor_pointer()
                    .on_click(cx.listener(|view, _, _, cx| view.approval_decide(cx, false)))
                    .child("拒绝恢复"),
            ))
            .child(
                view.record_control(
                    "approval-approve",
                    approval_primary_button("approval-approve", "授权并继续", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.approval_decide(cx, true))),
                ),
            )
    };

    let modal = div()
        .id("approval-modal")
        .w(px(620.0))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(15.0))
        .overflow_hidden()
        .flex()
        .flex_col()
        // 5px amber gradient bar at the top edge.
        .child(
            div()
                .h(px(5.0))
                .w_full()
                .bg(linear_gradient(
                    90.0,
                    linear_color_stop(rgb(theme.approval_primary), 0.0),
                    linear_color_stop(rgb(theme.warning_border), 1.0),
                )),
        )
        .child(
            div()
                .p(px(20.0))
                .flex()
                .flex_col()
                .gap(px(13.0))
                // Header
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_start()
                        .gap(px(12.0))
                        .child(
                            div()
                                .w(px(38.0))
                                .h(px(38.0))
                                .flex_none()
                                .rounded(px(11.0))
                                .bg(rgb(theme.approval_icon_bg))
                                .text_color(rgb(theme.approval_primary))
                                .text_size(px(18.0))
                                .font_weight(FontWeight::BOLD)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child("⊘"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .flex()
                                .flex_col()
                                .gap(px(2.0))
                                .child(
                                    div()
                                        .text_size(px(18.0))
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(rgb(theme.approval_title))
                                        .child("授权恢复浏览器会话？"),
                                )
                                .child(muted(
                                    "确认你已在浏览器中完成必要操作，再交还 Agent 控制权。",
                                    theme,
                                )),
                        )
                        .child(view.record_control_flex_none(
                            "approval-cancel",
                            div()
                                .id("approval-cancel")
                                .flex_none()
                                .w(px(28.0))
                                .h(px(28.0))
                                .rounded(px(8.0))
                                .bg(rgb(theme.dialog_close_bg))
                                .text_color(rgb(theme.dialog_close_fg))
                                .text_size(px(13.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .on_click(cx.listener(|view, _, _, cx| view.approval_close(cx)))
                                .child("×"),
                        )),
                )
                // Agent reason box
                .child(
                    div()
                        .p(px(12.0))
                        .bg(rgb(theme.dialog_reason_bg))
                        .border_1()
                        .border_color(rgb(theme.dialog_reason_border))
                        .rounded(px(10.0))
                        .flex()
                        .flex_col()
                        .gap(px(4.0))
                        .child(faint("Agent 理由", theme))
                        .child(
                            div()
                                .text_size(px(13.0))
                                .text_color(rgb(theme.text))
                                .child(reason_text),
                        ),
                )
                // 5 detail fields
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(12.0))
                        .child(div().w(px(280.0)).child(detail_item("接入端", key_display, theme)))
                        .child(div().w(px(280.0)).child(detail_item("浏览器会话", session_id, theme)))
                        .child(div().w(px(280.0)).child(detail_item("Profile", profile, theme)))
                        .child(div().w(px(280.0)).child(detail_item("当前页面", current_page, theme)))
                        .child(div().w(px(572.0)).child(detail_item("Space", space_name, theme))),
                )
                // Snapshot warning
                .child(
                    div()
                        .p(px(12.0))
                        .bg(rgb(theme.dialog_snapshot_bg))
                        .text_color(rgb(theme.dialog_snapshot_text))
                        .rounded(px(10.0))
                        .flex()
                        .flex_col()
                        .gap(px(3.0))
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("授权后必须重新获取快照。"),
                        )
                        .child(
                            div()
                                .text_size(px(11.5))
                                .child("Agent 将重新获得此 Space 的控制权，旧快照引用会失效。系统不会自动重放之前的操作。"),
                        ),
                )
                // Divider + footer
                .child(div().h(px(1.0)).w_full().bg(rgb(theme.border)))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(footer_left)
                        .child(footer_right),
                ),
        );

    div()
        .id("approval-overlay")
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .items_center()
        .justify_center()
        .bg(overlay(theme))
        .child(modal)
        .into_any_element()
}
