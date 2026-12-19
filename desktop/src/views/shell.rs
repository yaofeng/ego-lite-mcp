//! Scheme-1 shell: 208px sidebar + 66px page header + content chrome.

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, div, linear_gradient, linear_color_stop,
    prelude::*, px, rgb,
};

use super::{button, faint, named_id, secondary_button, status_pill};
use crate::app::AppView;
use crate::model::{AppModel, StatusTone, Workspace};
use crate::theme::{Theme, ThemePreference};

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
    let _ = view;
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
        .pt(px(18.0))
        .pb(px(14.0))
        .flex_none();

    // Brand.
    sidebar = sidebar.child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .w(px(32.0))
                    .h(px(32.0))
                    .rounded(px(9.0))
                    .bg(linear_gradient(
                        135.0,
                        linear_color_stop(rgb(theme.brand_from), 0.0),
                        linear_color_stop(rgb(theme.brand_to), 1.0),
                    ))
                    .text_color(rgb(theme.primary_text))
                    .font_weight(FontWeight::BOLD)
                    .text_size(px(14.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child("E"),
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
        nav = nav.child(item);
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
    let _ = view;
    let ws = model.workspace;
    let stopped = !model.sidecar_running && model.sidecar_line.contains("已停止");
    let mut actions = div().flex().flex_row().items_center().gap(px(8.0));
    match ws {
        Workspace::Overview => {
            actions = actions
                .child(
                    secondary_button("hdr-copy-url", "复制 URL", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.copy_url(cx))),
                )
                .child(
                    secondary_button("hdr-refresh", "全部刷新", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.refresh_all(cx))),
                );
            if stopped {
                actions = actions.child(
                    status_pill("服务已停止", StatusTone::Danger, theme),
                );
            }
        }
        Workspace::Keys => {
            actions = actions
                .child(
                    secondary_button("keys-refresh", "刷新列表", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.keys_refresh(cx))),
                )
                .child(
                    button(
                        "keys-toggle-wizard",
                        if model.keys.show_wizard { "收起新建向导" } else { "新建 Key" },
                        theme,
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.toggle_key_wizard(cx))),
                );
        }
        Workspace::Settings => {
            actions = actions
                .child(
                    secondary_button("settings-refresh", "重新加载", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.settings_refresh(cx))),
                )
                .child(
                    button("settings-save", "保存并应用", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.settings_save(cx))),
                );
        }
        Workspace::History => {
            actions = actions.child(
                secondary_button("sessions-refresh", "刷新会话", theme)
                    .on_click(cx.listener(|view, _, _, cx| view.sessions_refresh(cx))),
            );
        }
    }

    div()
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
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .text_size(px(10.5))
                        .text_color(rgb(theme.text_faint))
                        .child(format!("工作区 / {}", ws.label())),
                )
                .child(super::heading(ws.label(), theme)),
        )
        .child(actions)
        .into_any_element()
}
