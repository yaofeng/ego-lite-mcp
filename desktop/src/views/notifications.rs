//! Notification toasts (floating top-right, max 3) and the right-side message
//! center drawer. All state lives in `AppModel.notifications` / `AppView` UI
//! flags.

use gpui::{AnyElement, Context, FontWeight, IntoElement, div, prelude::*, px, rgb};

use super::{badge, card_bg, faint, heading, muted, named_id};
use crate::app::AppView;
use crate::model::AppModel;
use crate::notifications::{NotificationItem, NotificationLevel};
use crate::theme::Theme;

fn level_colors(theme: &Theme, level: NotificationLevel) -> (u32, u32) {
    match level {
        NotificationLevel::Success => (theme.success, theme.success_soft),
        NotificationLevel::Info => (theme.accent, theme.accent_soft),
        NotificationLevel::Warning => (theme.warning, theme.warning_soft),
        NotificationLevel::Error => (theme.danger, theme.danger_soft),
    }
}

fn local_hms_ms(ts_ms: i64, utc_offset_seconds: i64) -> String {
    let local = ts_ms / 1000 + utc_offset_seconds;
    let rem = local.rem_euclid(86_400);
    format!("{:02}:{:02}:{:02}", rem / 3600, (rem % 3600) / 60, rem % 60)
}

fn toast_card(
    view: &AppView,
    item: &NotificationItem,
    offset: i64,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let id = item.id;
    let (fg, bg) = level_colors(theme, item.level);
    div()
        .id(named_id("toast", &id.to_string()))
        .p(px(10.0))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(fg))
        .rounded(px(11.0))
        .flex()
        .flex_row()
        .items_start()
        .gap(px(8.0))
        .child(badge(item.level.label(), fg, bg).flex_none())
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.text))
                                .truncate()
                                .child(item.source.clone()),
                        )
                        .child(faint(
                            local_hms_ms(item.created_at_ms, offset),
                            theme,
                        )),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme.text_muted))
                        .child(item.body.clone()),
                ),
        )
        .child(view.record_control_flex_none(
            format!("toast-dismiss-{id}"),
            div()
                .id(named_id("toast-dismiss", &id.to_string()))
                .occlude()
                .flex_none()
                .w(px(20.0))
                .h(px(20.0))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(6.0))
                .cursor_pointer()
                .text_size(px(13.0))
                .text_color(rgb(theme.text_muted))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.dismiss_notification(cx, id)
                }))
                .child("×"),
        ))
}

pub(crate) fn render_toasts(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let now_ms = model.now_unix_ms();
    let offset = model.utc_offset_seconds();
    let toasts = model.notifications.toasts(now_ms);
    if toasts.is_empty() {
        return div().into_any_element();
    }
    let mut stack = div()
        .absolute()
        .top(px(74.0))
        .right(px(18.0))
        .w(px(340.0))
        .flex()
        .flex_col()
        .gap(px(8.0));
    for item in toasts {
        stack = stack.child(toast_card(view, item, offset, theme, cx));
    }
    #[cfg(feature = "acceptance")]
    {
        // Record the first toast card's bounds (same top/right/width as the
        // floating stack) so layout tests can assert the old top-right style.
        let controls = view.control_bounds.clone();
        stack = stack.on_children_prepainted(move |children, _window, _cx| {
            if let Some(bounds) = children.first() {
                controls
                    .borrow_mut()
                    .insert("notification-toasts".to_string(), *bounds);
            }
        });
    }
    stack.into_any_element()
}

pub(crate) fn render_drawer(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> AnyElement {
    if !view.notifications_open {
        return div().into_any_element();
    }
    view.record_icon_hint("notifications-mark-all-read", "全部标记已读");
    view.record_icon_hint("notifications-clear", "清空历史");
    view.record_icon_hint("notifications-close", "关闭消息中心");
    let offset = model.utc_offset_seconds();
    let filter = view.notification_filter;
    let unread = model.notifications.unread_count();
    let items: Vec<NotificationItem> = model
        .notifications
        .filtered(filter)
        .into_iter()
        .cloned()
        .collect();

    let backdrop = div()
        .id("notifications-backdrop")
        .flex_1()
        .h_full()
        .on_click(cx.listener(|view, _, _, cx| view.close_notifications_drawer(cx)));

    let mut drawer = card_bg(theme)
        .id("notifications-drawer")
        .w(px(380.0))
        .flex_none()
        .h_full()
        .rounded(px(0.0))
        .border_l_1()
        .flex()
        .flex_col()
        .overflow_hidden();

    drawer = drawer.child(
        div()
            .px(px(16.0))
            .py(px(14.0))
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .border_b_1()
            .border_color(rgb(theme.border))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(heading("消息中心", theme))
                    .child(
                        div()
                            .px(px(7.0))
                            .py(px(1.0))
                            .rounded(px(999.0))
                            .bg(rgb(theme.accent_soft))
                            .text_color(rgb(theme.accent))
                            .text_size(px(10.0))
                            .font_weight(FontWeight::BOLD)
                            .child(format!("未读 {unread}")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(4.0))
                    .flex_none()
                    .child(view.record_control_flex_none(
                        "notifications-mark-all-read",
                        super::icon_button(
                            "notifications-mark-all-read",
                            "☑",
                            "全部标记已读",
                            theme,
                        )
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.mark_all_notifications_read(cx)
                        })),
                    ))
                    .child(view.record_control_flex_none(
                        "notifications-clear",
                        super::icon_button("notifications-clear", "⌫", "清空历史", theme)
                            .on_click(cx.listener(|view, _, _, cx| view.clear_notifications(cx))),
                    ))
                    .child(view.record_control_flex_none(
                        "notifications-close",
                        super::icon_button("notifications-close", "×", "关闭消息中心", theme)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.close_notifications_drawer(cx)
                            })),
                    )),
            ),
    );

    // Coloured, right-aligned status filter chips (wrap stays right-aligned).
    let filter_specs = [
        (
            "notifications-filter-all",
            "全部",
            "≡",
            theme.text_muted,
            theme.surface_alt,
            None,
        ),
        (
            "notifications-filter-success",
            "成功",
            "✓",
            theme.success,
            theme.success_soft,
            Some(NotificationLevel::Success),
        ),
        (
            "notifications-filter-info",
            "信息",
            "ⓘ",
            theme.accent,
            theme.accent_soft,
            Some(NotificationLevel::Info),
        ),
        (
            "notifications-filter-warning",
            "警告",
            "⚠",
            theme.warning,
            theme.warning_soft,
            Some(NotificationLevel::Warning),
        ),
        (
            "notifications-filter-error",
            "错误",
            "✕",
            theme.danger,
            theme.danger_soft,
            Some(NotificationLevel::Error),
        ),
    ];
    let mut filters = div()
        .w_full()
        .min_w(px(0.0))
        .px(px(16.0))
        .py(px(10.0))
        .flex()
        .flex_row()
        .flex_wrap()
        .justify_end()
        .gap(px(6.0));
    for (id, label, icon, color, soft_bg, level) in filter_specs {
        let selected = filter == level;
        let text_color = if selected {
            if level.is_none() {
                theme.text
            } else {
                color
            }
        } else {
            theme.text_muted
        };
        let chip = div()
            .id(id)
            .flex_none()
            .px(px(9.0))
            .py(px(5.0))
            .bg(rgb(if selected { soft_bg } else { theme.surface }))
            .border_1()
            .border_color(rgb(if selected { color } else { theme.border }))
            .rounded(px(9.0))
            .cursor_pointer()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .on_click(cx.listener(move |view, _, _, cx| {
                view.set_notification_filter(cx, level)
            }))
            .child(
                div()
                    .flex_none()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(color))
                    .child(icon),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(text_color))
                    .child(label),
            );
        filters = filters.child(view.record_control_flex_none(id, chip));
    }
    drawer = drawer.child(filters);

    let mut list = div()
        .id("notifications-list")
        .flex_1()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .px(px(16.0))
        .pb(px(16.0))
        .flex()
        .flex_col()
        .gap(px(8.0));
    if items.is_empty() {
        list = list.child(
            div()
                .py(px(24.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.0))
                .child(muted("暂无消息", theme))
                .child(faint("成功、错误与实时请求通知会保留在这里（最近 100 条）。", theme)),
        );
    }
    for item in items {
        let id = item.id;
        let (fg, bg) = level_colors(theme, item.level);
        list = list.child(
            div()
                .id(named_id("notification-item", &id.to_string()))
                .p(px(10.0))
                .bg(rgb(if item.read {
                    theme.surface
                } else {
                    theme.surface_alt
                }))
                .border_1()
                .border_color(rgb(if item.read { theme.border } else { fg }))
                .rounded(px(10.0))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.mark_notification_read(cx, id)
                }))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(badge(item.level.label(), fg, bg).flex_none())
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(11.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.text))
                                .truncate()
                                .child(item.source.clone()),
                        )
                        .child(faint(
                            local_hms_ms(item.created_at_ms, offset),
                            theme,
                        ))
                        .when(!item.read, |d| {
                            d.child(
                                div()
                                    .w(px(7.0))
                                    .h(px(7.0))
                                    .rounded(px(999.0))
                                    .bg(rgb(theme.accent)),
                            )
                        }),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme.text_muted))
                        .child(item.body.clone()),
                ),
        );
    }
    drawer = drawer.child(list);

    div()
        .id("notifications-overlay")
        .absolute()
        .inset_0()
        .occlude()
        .flex()
        .flex_row()
        .child(backdrop)
        .child(drawer)
        .into_any_element()
}