//! Explicit user confirmation dialog for resume authorization.

use gpui::{Context, FontWeight, IntoElement, div, prelude::*, rgb};

use super::{danger_button, muted, secondary_button, success_button};
use crate::app::AppView;
use crate::model::AppModel;
use crate::theme;

pub(crate) fn render_dialog(view: &AppView, model: &AppModel, cx: &mut Context<AppView>) -> impl IntoElement {
    let _ = view;
    let Some(dialog) = &model.sessions.dialog else {
        return div();
    };
    let remaining = dialog.remaining_seconds;
    let expired = dialog.expired;
    let mut card = div()
        .p_4()
        .bg(rgb(theme::WHITE))
        .border_1()
        .border_color(rgb(theme::DANGER))
        .rounded_lg()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap_2()
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme::DANGER))
                        .child("授权恢复确认框"),
                )
                .child(muted(format!(
                    "{} {}",
                    if expired { "已过期" } else { "剩余倒计时" },
                    if expired {
                        "0 秒".to_string()
                    } else {
                        format!("{remaining} 秒")
                    }
                ))),
        )
        .child(muted(format!(
            "会话 {} · 审批 {} · 过期时间 {}",
            dialog.session_id, dialog.approval_id, dialog.expires_at
        )))
        .child(muted(format!(
            "Agent 理由：{}",
            if dialog.reason.is_empty() { "（无）" } else { &dialog.reason }
        )))
        .child(muted(
            "批准后 sidecar 将执行一次 takeOverTaskSpace，会话进入 active 且要求重新 snapshot；任何 sidecar 事件都不会自动批准或拒绝。",
        ));
    if expired {
        card = card.child(
            div()
                .p_2()
                .bg(rgb(theme::DANGER_SOFT))
                .text_color(rgb(theme::DANGER))
                .rounded_md()
                .child("授权确认已过期，无法提交；请关闭对话框并让 Agent 重新发起。"),
        );
        card = card.child(
            secondary_button("approval-close-expired", "关闭")
                .on_click(cx.listener(|view, _, _, cx| view.approval_close(cx))),
        );
    } else {
        card = card.child(
            div()
                .flex()
                .flex_row()
                .gap_2()
                .child(
                    success_button("approval-approve", "授权恢复（approve）")
                        .on_click(cx.listener(|view, _, _, cx| view.approval_decide(cx, true))),
                )
                .child(
                    danger_button("approval-reject", "拒绝恢复（reject）")
                        .on_click(cx.listener(|view, _, _, cx| view.approval_decide(cx, false))),
                )
                .child(
                    secondary_button("approval-cancel", "取消")
                        .on_click(cx.listener(|view, _, _, cx| view.approval_close(cx))),
                ),
        );
    }
    card
}