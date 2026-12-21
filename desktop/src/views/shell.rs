//! Scheme-1 shell: 208px sidebar + 66px page header + content chrome.

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, div, img, prelude::*, px, rgb,
};

use super::{button, faint, named_id, secondary_button, status_pill};
use crate::app::AppView;
use crate::model::{AppModel, StatusTone, Workspace};
use crate::theme::{Theme, ThemePreference};

#[cfg(target_os = "macos")]
const SIDEBAR_TOP_PAD: f32 = 0.0;
#[cfg(not(target_os = "macos"))]
const SIDEBAR_TOP_PAD: f32 = 18.0;

fn network_mode_label(mode: &str) -> &'static str {
    match mode {
        "loopback" => "仅本机访问",
        "vpn" => "VPN 访问",
        "reverse_proxy" => "反向代理",
        "dev_plaintext" => "开发明文",
        _ => "仅本机访问",
    }
}

fn connection_state(model: &AppModel) -> (StatusTone, String, String) {
    let doctor = model.overview.doctor.as_ref();
    if !model.sidecar_running {
        return (
            StatusTone::Danger,
            "ego-browser 不可用".into(),
            "sidecar 已停止".into(),
        );
    }
    match doctor {
        None => (
            StatusTone::Neutral,
            "ego-browser 检查中".into(),
            "正在通过 Doctor 检查 CLI 与指南".into(),
        ),
        Some(d) if !d.cli_available => (
            StatusTone::Danger,
            "ego-browser 不可用".into(),
            "未找到本机 ego-browser CLI".into(),
        ),
        Some(d) if d.compatible => (
            StatusTone::Success,
            "ego-browser 已连接".into(),
            format!(
                "{} · 指南 {}",
                if d.run_version.is_empty() { "?" } else { &d.run_version },
                if d.skill_version.is_empty() { "?" } else { &d.skill_version }
            ),
        ),
        Some(d) => (
            StatusTone::Warning,
            "ego-browser 版本不匹配".into(),
            format!(
                "CLI {} · 指南 {}",
                if d.run_version.is_empty() { "?" } else { &d.run_version },
                if d.skill_version.is_empty() { "?" } else { &d.skill_version }
            ),
        ),
    }
}

fn nav_icon(ws: Workspace) -> &'static str {
    match ws {
        Workspace::Overview => "▦",
        Workspace::Keys => "◇",
        Workspace::Settings => "☰",
        Workspace::Tunnel => "⇄",
        Workspace::History => "◔",
    }
}

/// Version string rendered in the sidebar footer (and checked by acceptance).
pub(crate) fn displayed_version() -> &'static str {
    crate::build_info::VERSION
}

pub(crate) fn sidebar(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let mode = model
        .overview
        .status
        .as_ref()
        .map(|s| s.network_mode.as_str())
        .unwrap_or("loopback");
    // GUI version comes from the compile-time tag injection (falling back to
    // the Cargo package version for internal/local builds), so tag builds show
    // e.g. 0.1.0 even before the sidecar status arrives.
    let version = displayed_version();
    let (dot_tone, conn_title, conn_sub) = connection_state(model);
    let (dot_fg, _) = super::tone_colors(theme, dot_tone);

    let mut sidebar = div()
        .id("sidebar")
        .w(px(208.0))
        .h_full()
        .flex()
        .flex_col()
        .bg(rgb(theme.sidebar))
        .border_r_1()
        .border_color(rgb(theme.border))
        .px(px(16.0))
        .pt(px(SIDEBAR_TOP_PAD))
        .pb(px(14.0))
        .flex_none();

    // macOS scheme A: 34px top row reserved for native traffic lights (left)
    // and a drag hot zone to their right (avoids lights + window edges).
    // The brand/workspace/nav group below shifts down 16px relative to the
    // Windows/native-titlebar layout; the bottom connection/theme/version
    // group stays anchored by the flex spacer.
    #[cfg(target_os = "macos")]
    {
        #[allow(unused_mut)]
        let mut sidebar_drag = div().w(px(108.0)).h(px(28.0)).rounded(px(6.0));
        #[cfg(feature = "acceptance")]
        {
            let controls = view.control_bounds.clone();
            sidebar_drag = sidebar_drag
                .on_children_prepainted(move |children, _, _| {
                    if let Some(bounds) = children.first() {
                        controls.borrow_mut().insert("drag-sidebar".to_string(), *bounds);
                    }
                })
                .child(div().size_full());
        }
        let sidebar_drag = sidebar_drag
            .id("drag-sidebar")
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|view, event, window, cx| {
                view.window_drag_mouse_down("drag-sidebar", event, window, cx);
            }));
        sidebar = sidebar.child(
            div()
                .h(px(34.0))
                .w_full()
                .flex()
                .flex_row()
                .items_center()
                .justify_end()
                .child(sidebar_drag),
        );
    }

    // Brand: the confirmed Remote Window icon (full-color embedded PNG).
    sidebar = sidebar.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .w(px(crate::brand::SIDEBAR_ICON_PX))
                    .h(px(crate::brand::SIDEBAR_ICON_PX))
                    .flex_none()
                    .child(
                        img(crate::brand::sidebar_icon_image())
                            .w(px(crate::brand::SIDEBAR_ICON_PX))
                            .h(px(crate::brand::SIDEBAR_ICON_PX)),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::BOLD)
                            .text_color(rgb(theme.text))
                            .child("EgoLite MCP"),
                    )
                    .child(faint("桌面控制台", theme)),
            ),
    );

    // Workspace card.
    sidebar = sidebar.child(
        div().mt(px(18.0)).child(
            div()
                .p(px(10.0))
                .bg(rgb(theme.surface))
                .border_1()
                .border_color(rgb(theme.border))
                .rounded(px(11.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(9.0))
                .child(
                    div()
                        .w(px(26.0))
                        .h(px(26.0))
                        .rounded(px(8.0))
                        .bg(rgb(theme.accent_soft))
                        .text_color(rgb(theme.accent))
                        .text_size(px(12.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child("▣"),
                )
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.text))
                                .child("本机工作区"),
                        )
                        .child(faint(network_mode_label(mode), theme)),
                ),
        ),
    );

    sidebar = sidebar.child(
        div().mt(px(16.0)).child(
            div()
                .px(px(8.0))
                .text_size(px(10.5))
                .text_color(rgb(theme.text_faint))
                .child("工作区"),
        ),
    );

    let pending = model.sessions.pending_approvals().len();
    let mut nav = div().mt(px(6.0)).flex().flex_col().gap(px(4.0));
    for ws in Workspace::ALL {
        let selected = model.workspace == ws
            || (ws == Workspace::History && model.sessions.detail_open);
        let (fg, bg) = if selected {
            (theme.accent, theme.accent_soft)
        } else {
            (theme.text_muted, 0u32)
        };
        let mut item = div()
            .id(named_id("workspace", ws.id()))
            .w_full()
            .h(px(36.0))
            .px(px(10.0))
            .rounded(px(9.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(9.0))
            .cursor_pointer()
            .on_click(cx.listener(move |view, _, _, cx| {
                view.select_workspace(cx, ws);
            }));
        if selected {
            item = item.bg(rgb(bg));
        }
        item = item
            .child(
                div()
                    .w(px(16.0))
                    .text_size(px(12.0))
                    .text_color(rgb(if selected { theme.accent } else { theme.text_faint }))
                    .child(nav_icon(ws)),
            )
            .child(
                div()
                    .flex_1()
                    .text_size(px(12.5))
                    .font_weight(if selected {
                        FontWeight::SEMIBOLD
                    } else {
                        FontWeight::MEDIUM
                    })
                    .text_color(rgb(fg))
                    .child(ws.label()),
            );
        if ws == Workspace::History && pending > 0 {
            item = item.child(
                div()
                    .px(px(6.0))
                    .py(px(1.0))
                    .rounded(px(999.0))
                    .bg(rgb(theme.warning_soft))
                    .text_color(rgb(theme.warning))
                    .text_size(px(10.0))
                    .font_weight(FontWeight::BOLD)
                    .child(format!("{pending}")),
            );
        }
        nav = nav.child(view.record_control(format!("nav-{}", ws.id()), item));
    }
    sidebar = sidebar.child(nav);

    sidebar = sidebar.child(div().flex_1());

    // Connection card.
    sidebar = sidebar.child(
        div()
            .p(px(10.0))
            .bg(rgb(theme.surface))
            .border_1()
            .border_color(rgb(theme.border))
            .rounded(px(11.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(7.0))
                    .child(
                        div()
                            .w(px(8.0))
                            .h(px(8.0))
                            .rounded(px(999.0))
                            .bg(rgb(dot_fg)),
                    )
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .child(conn_title),
                    ),
            )
            .child(faint(conn_sub, theme)),
    );

    // Theme preference: 跟随系统 / 浅色 / 深色.
    let mut theme_row = div().mt(px(12.0)).flex().flex_row().items_center().gap(px(4.0));
    for (pref, key, label) in [
        (ThemePreference::System, "system", "跟随系统"),
        (ThemePreference::Light, "light", "浅色"),
        (ThemePreference::Dark, "dark", "深色"),
    ] {
        let selected = view.theme_preference() == pref;
        let (fg, bg, border) = if selected {
            (theme.accent, theme.accent_soft, theme.accent)
        } else {
            (theme.text_muted, theme.sidebar, theme.border)
        };
        theme_row = theme_row.child(
            div()
                .id(format!("theme-{key}"))
                .flex_1()
                .py(px(5.0))
                .bg(rgb(bg))
                .text_color(rgb(fg))
                .text_size(px(10.5))
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .border_1()
                .border_color(rgb(border))
                .rounded(px(7.0))
                .cursor_pointer()
                .flex()
                .items_center()
                .justify_center()
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.set_theme_preference(cx, pref);
                }))
                .child(label),
        );
    }
    sidebar = sidebar.child(theme_row);

    sidebar = sidebar.child(
        div()
            .mt(px(8.0))
            .flex()
            .flex_row()
            .justify_between()
            .child(faint("EgoLite MCP 桌面端", theme))
            .child(faint(version, theme)),
    );

    sidebar.into_any_element()
}

pub(crate) fn page_header(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let ws = model.workspace;
    let stopped = !model.sidecar_running && model.sidecar_line.contains("已停止");
    let mut actions = div().flex().flex_row().items_center().gap(px(8.0)).flex_none();
    match ws {
        Workspace::Overview => {
            actions = actions
                .child(view.record_control_flex_none(
                    "hdr-copy-url",
                    secondary_button("hdr-copy-url", "复制 URL", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.copy_url(cx))),
                ))
                .child(view.record_control_flex_none(
                    "hdr-refresh",
                    secondary_button("hdr-refresh", "全部刷新", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.refresh_all(cx))),
                ));
            if stopped {
                actions = actions.child(
                    status_pill("服务已停止", StatusTone::Danger, theme),
                );
            }
        }
        Workspace::Keys => {
            actions = actions
                .child(view.record_control_flex_none(
                    "keys-refresh",
                    secondary_button("keys-refresh", "刷新列表", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.keys_refresh(cx))),
                ))
                .child(view.record_control_flex_none(
                    "keys-toggle-wizard",
                    button(
                        "keys-toggle-wizard",
                        if model.keys.show_wizard { "收起新建向导" } else { "新建 Key" },
                        theme,
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.toggle_key_wizard(cx))),
                ));
        }
        Workspace::Tunnel => {
            actions = actions
                .child(view.record_control_flex_none(
                    "frp-refresh",
                    secondary_button("frp-refresh", "刷新状态", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.frp_refresh(cx))),
                ))
                .child(view.record_control_flex_none(
                    "frp-header-config",
                    secondary_button("frp-header-config", "服务端配置", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.frp_open_config(cx))),
                ));
        }
        Workspace::Settings => {
            actions = actions
                .child(view.record_control_flex_none(
                    "settings-refresh",
                    secondary_button("settings-refresh", "重新加载", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.settings_refresh(cx))),
                ))
                .child(view.record_control_flex_none(
                    "settings-save",
                    button("settings-save", "保存并应用", theme)
                        .on_click(cx.listener(|view, _, window, cx| view.settings_save(window, cx))),
                ));
        }
        Workspace::History => {
            actions = actions.child(view.record_control_flex_none(
                "sessions-refresh",
                secondary_button("sessions-refresh", "刷新", theme)
                    .on_click(cx.listener(|view, _, window, cx| view.history_refresh(window, cx))),
            ));
        }
    }
    let unread = model.notifications.unread_count();
    view.record_icon_hint("notifications-bell", "消息中心");
    let mut bell = super::icon_button("notifications-bell", "🔔", "消息中心", theme)
        .relative()
        .on_click(cx.listener(|view, _, _, cx| view.toggle_notifications_drawer(cx)));
    if unread > 0 {
        let badge_text = if unread > 99 {
            "99+".to_string()
        } else {
            unread.to_string()
        };
        bell = bell.child(view.record_control_in_wrapper(
            "notifications-bell-badge",
            div()
                .absolute()
                .top(px(-4.0))
                .right(px(-4.0))
                .flex_none(),
            div()
                .min_w(px(15.0))
                .h(px(15.0))
                .px(px(4.0))
                .rounded(px(999.0))
                .bg(rgb(theme.accent_soft))
                .text_color(rgb(theme.accent))
                .border_1()
                .border_color(rgb(theme.accent))
                .text_size(px(9.0))
                .font_weight(FontWeight::BOLD)
                .flex()
                .items_center()
                .justify_center()
                .child(badge_text),
        ));
    }
    actions = actions.child(view.record_control_flex_none("notifications-bell", bell));

    let title_block = div()
        .flex()
        .flex_col()
        .gap(px(2.0))
        .child(
            div()
                .text_size(px(10.5))
                .text_color(rgb(theme.text_faint))
                .child(format!("工作区 / {}", ws.label())),
        )
        .child(super::heading(ws.label(), theme));
    #[cfg(target_os = "macos")]
    let title_block = title_block.flex_none();
    #[allow(unused_mut)]
    let mut header = div()
        .id("page-header")
        .h(px(66.0))
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .px(px(22.0))
        .bg(rgb(theme.bg))
        .border_b_1()
        .border_color(rgb(theme.border))
        .child(title_block);
    // macOS scheme A: the 66px page header extends to the window top; the
    // flexible whitespace between the page title and the right actions is a
    // drag/double-click hot zone that shrinks with the real control bounds.
    #[cfg(target_os = "macos")]
    {
        #[allow(unused_mut)]
        let mut header_drag = div()
            .flex_1()
            .min_w(px(16.0))
            .h(px(44.0))
            .mx(px(8.0));
        #[cfg(feature = "acceptance")]
        {
            let controls = view.control_bounds.clone();
            header_drag = header_drag
                .on_children_prepainted(move |children, _, _| {
                    if let Some(bounds) = children.first() {
                        controls.borrow_mut().insert("drag-header".to_string(), *bounds);
                    }
                })
                .child(div().size_full());
        }
        let header_drag = header_drag
            .id("drag-header")
            .on_mouse_down(gpui::MouseButton::Left, cx.listener(|view, event, window, cx| {
                view.window_drag_mouse_down("drag-header", event, window, cx);
            }));
        header = header.child(header_drag);
    }
    header.child(actions).into_any_element()
}
