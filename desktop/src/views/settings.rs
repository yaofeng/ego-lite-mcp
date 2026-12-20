//! 监听与权限 workspace: unified 「监听模式与接入配置」 panel (mode cards with
//! constraint summaries, live field linkage, URL preview, pre-validation,
//! whitelists), plus data policy and persisted summary.

use gpui::{Context, FontWeight, IntoElement, div, prelude::*, px, rgb};

use super::{
    card_bg, checkbox_row, error_box, faint, info_box, risk_badge,
    secondary_button, selectable_chip, subheading,
};
use crate::app::AppView;
use crate::model::{
    AppModel, NETWORK_MODES, RiskLevel, TextFieldId, network_mode_risk, network_mode_summary,
};
use crate::theme::Theme;

fn risk_colors(theme: &Theme, level: RiskLevel) -> (u32, u32, u32) {
    match level {
        RiskLevel::Info => (theme.accent_soft, theme.accent, theme.accent),
        RiskLevel::Warning => (theme.warning_soft, theme.warning, theme.warning_border),
        RiskLevel::Danger => (theme.danger_soft, theme.danger, theme.danger),
    }
}

fn display_list_value(value: &str) -> String {
    if value.trim().is_empty() {
        "（空）".to_string()
    } else {
        value.to_string()
    }
}

/// Unified settings field: label + input with consistent vertical spacing,
/// full-width input, and recorded bounds (`field-{key}`) for acceptance.
fn settings_field(
    label: &str,
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    id: TextFieldId,
    placeholder: &str,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(faint(label, theme))
        .child(view.record_control_in_wrapper(
            format!("field-{}", id.key()),
            div().w_full().min_w(px(0.0)).flex().flex_col(),
            super::text_field(view, model, theme, id, placeholder, cx).w_full(),
        ))
}

pub(crate) fn render(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
    window_width: f32,
) -> impl IntoElement {
    let two_by_two_modes = window_width < 1100.0;
    let settings = &model.settings;
    let form = &settings.form;
    let preview = form.url_preview();
    let validation = form.pre_validate();
    let summary = network_mode_summary(&form.network_mode);
    let risk = network_mode_risk(&form.network_mode);
    let (risk_bg, risk_fg, risk_border) = risk_colors(theme, risk.level);

    let mut content = div().flex().flex_col().gap(px(14.0)).w_full();

    // ---- Unified listen mode / access config panel ----
    let mut config = card_bg(theme)
        .p(px(15.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_start()
                .gap(px(8.0))
                .child(subheading("监听模式与接入配置", theme).flex_none())
                .child(view.record_control_in_wrapper(
                    "settings-config-description",
                    div().flex_1().min_w(px(0.0)),
                    faint(
                        "选择模式会立即更新监听 IP、Host 白名单、allowed_origins 与外部接入 URL 草稿，保存后生效",
                        theme,
                    )
                    .w_full()
                    .min_w(px(0.0)),
                )),
        );
    if let Some(err) = &settings.error {
        config = config.child(error_box(err, theme));
    }

    // Mode cards with constraint summaries (uniform height, 4x1 on wide
    // screens and 2x2 below 1100px).
    let mut mode_cards: Vec<gpui::AnyElement> = Vec::with_capacity(NETWORK_MODES.len());
    for mode in NETWORK_MODES {
        let selected = form.network_mode == mode;
        let s = network_mode_summary(mode);
        let r = network_mode_risk(mode);
        let (bg, border) = if selected {
            (theme.accent_soft, theme.accent)
        } else {
            (theme.surface_alt, theme.border)
        };
        let m = mode.to_string();
        let card = div()
            .id(super::named_id("net-mode", mode))
            .w_full()
            .min_w(px(0.0))
            .h(px(116.0))
            .p(px(10.0))
            .bg(rgb(bg))
            .border_1()
            .border_color(rgb(border))
            .rounded(px(10.0))
            .overflow_hidden()
            .cursor_pointer()
            .on_click(cx.listener(move |view, _, _, cx| view.set_network_mode(cx, &m)))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(risk_badge(r.level, theme).flex_none())
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .text_size(px(12.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(if selected { theme.accent } else { theme.text }))
                            .truncate()
                            .child(s.title),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme.text_faint))
                    .line_clamp(2)
                    .child(s.allowed_addresses),
            )
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .text_size(px(11.0))
                    .text_color(rgb(theme.text_faint))
                    .line_clamp(2)
                    .child(s.transport),
            );
        let min_card_w = if two_by_two_modes { 140.0 } else { 170.0 };
        mode_cards.push(
            view.record_control_in_wrapper(
                format!("net-mode-{mode}"),
                div().flex_1().min_w(px(min_card_w)).flex().flex_col(),
                card,
            )
            .into_any_element(),
        );
    }
    let modes = if two_by_two_modes {
        let mut iter = mode_cards.into_iter();
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(iter.next().expect("loopback card"))
                    .child(iter.next().expect("vpn card")),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .gap(px(8.0))
                    .child(iter.next().expect("reverse_proxy card"))
                    .child(iter.next().expect("dev_plaintext card")),
            )
    } else {
        let mut row = div().w_full().flex().flex_row().gap(px(8.0));
        for card in mode_cards {
            row = row.child(card);
        }
        row
    };
    config = config.child(modes);

    // Selected mode details + risk.
    config = config.child(
        div()
            .p(px(11.0))
            .bg(rgb(risk_bg))
            .border_1()
            .border_color(rgb(risk_border))
            .rounded(px(10.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(risk_badge(risk.level, theme))
                    .child(
                        div()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(risk_fg))
                            .child(risk.title),
                    ),
            )
            .child(
                div()
                    .text_size(px(11.5))
                    .text_color(rgb(risk_fg))
                    .child(risk.body),
            )
            .child(faint(format!("允许监听地址：{}", summary.allowed_addresses), theme))
            .child(faint(format!("传输方式：{} · URL 来源：{}", summary.transport, summary.url_source), theme))
            .child(faint(format!("Host 白名单：{} · Origin：{}", summary.host_role, summary.origin_role), theme)),
    );

    // Live chain preview.
    let local_display = if preview.local_url.is_empty() {
        "（待填写监听地址与端口）".to_string()
    } else {
        preview.local_url.clone()
    };
    config = config.child(
        div()
            .w_full()
            .min_w(px(0.0))
            .p(px(11.0))
            .bg(rgb(theme.mono_bg))
            .rounded(px(9.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(faint("配置链路预览（保存后生效）", theme))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .text_size(px(11.5))
                    .text_color(rgb(theme.text))
                    .child(form.chain_preview_text()),
            ),
    );

    // Effective + local URL rows.
    let effective_url = settings.effective_url();
    let effective_display = if effective_url.is_empty() {
        "未设置可复制的外部接入 URL".to_string()
    } else {
        effective_url.clone()
    };
    let persisted_local = if !settings.local_url.is_empty() {
        settings.local_url.clone()
    } else if !settings.listen_addr.is_empty() {
        format!("http://{}/mcp", settings.listen_addr)
    } else {
        local_display.clone()
    };
    config = config
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(faint("实际接入 URL（当前已生效）", theme))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .px(px(10.0))
                                .py(px(8.0))
                                .bg(rgb(theme.mono_bg))
                                .rounded(px(8.0))
                                .text_size(px(12.5))
                                .font_family(crate::theme::mono_font_family())
                                .text_color(rgb(if effective_url.is_empty() {
                                    theme.warning
                                } else {
                                    theme.text
                                }))
                                .truncate()
                                .child(effective_display),
                        )
                        .child(
                            view.record_control(
                                "settings-copy-url",
                                secondary_button("settings-copy-url", "复制 URL", theme)
                                    .on_click(cx.listener(|view, _, _, cx| view.copy_url(cx))),
                            ),
                        ),
                )
                .child(faint(
                    if persisted_local.is_empty() {
                        "本机服务地址：等待配置".to_string()
                    } else {
                        format!("本机服务地址：{persisted_local}（sidecar 实际绑定位置）")
                    },
                    theme,
                )),
        )
        .child({
            let listen_row = div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .flex_wrap()
                .items_end()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_grow(1.2)
                        .min_w(px(170.0))
                        .flex()
                        .flex_col()
                        .child(settings_field(
                            "监听地址（IP）",
                            view,
                            model,
                            theme,
                            TextFieldId::SettingsHost,
                            "127.0.0.1",
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex_grow(0.8)
                        .min_w(px(140.0))
                        .flex()
                        .flex_col()
                        .child(settings_field(
                            "监听端口",
                            view,
                            model,
                            theme,
                            TextFieldId::SettingsPort,
                            "38471",
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex_grow(2.0)
                        .min_w(px(280.0))
                        .flex()
                        .flex_col()
                        .gap(px(8.0))
                        .child(faint("快捷监听地址", theme))
                        .child(
                            div()
                                .w_full()
                                .min_w(px(0.0))
                                .min_h(px(33.0))
                                .flex()
                                .flex_row()
                                .flex_wrap()
                                .items_center()
                                .justify_between()
                                .gap(px(6.0))
                                .child(view.record_control_flex_none(
                                    "settings-host-loopback",
                                    selectable_chip(
                                        "settings-host-loopback",
                                        "127.0.0.1",
                                        form.listen_host.trim() == "127.0.0.1",
                                        theme,
                                        cx.listener(|view, _, _, cx| view.set_listen_host(cx, "127.0.0.1")),
                                    ),
                                ))
                                .child(view.record_control_flex_none(
                                    "settings-host-v4-any",
                                    selectable_chip(
                                        "settings-host-v4-any",
                                        "0.0.0.0",
                                        form.listen_host.trim() == "0.0.0.0",
                                        theme,
                                        cx.listener(|view, _, _, cx| view.set_listen_host(cx, "0.0.0.0")),
                                    ),
                                ))
                                .child(view.record_control_flex_none(
                                    "settings-host-v6-any",
                                    selectable_chip(
                                        "settings-host-v6-any",
                                        "::",
                                        form.listen_host.trim() == "::",
                                        theme,
                                        cx.listener(|view, _, _, cx| view.set_listen_host(cx, "::")),
                                    ),
                                )),
                        ),
                );
            view.record_control_in_wrapper(
                "settings-listen-row",
                div().w_full().min_w(px(0.0)).flex().flex_col(),
                listen_row,
            )
        })
        .child(settings_field(
            "外部接入 URL（反向代理必填 HTTPS，其他模式可选）",
            view,
            model,
            theme,
            TextFieldId::SettingsExternalUrl,
            "https://mcp.example.test/mcp",
            cx,
        ));

    if form.network_mode == "dev_plaintext" {
        config = config.child(view.record_control(
            "dev-allow-remote",
            checkbox_row(
                "dev-allow-remote",
                "我确认允许非回环地址上的开发明文 HTTP（dev_allow_plaintext_remote）",
                form.dev_allow_plaintext_remote,
                theme,
                cx,
                |view, cx| view.toggle_dev_allow(cx),
            ),
        ));
    }

    // Host / Origin whitelist with suggestions.
    let host_suggestion = preview.host_suggestion.clone();
    let origin_suggestion = preview.origin_suggestion.clone();
    let has_suggestion = host_suggestion.is_some() || origin_suggestion.is_some();
    let whitelist_row = if window_width >= 900.0 {
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_start()
            .gap(px(12.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(settings_field(
                        "allowed_hosts（可选，逗号或换行分隔）",
                        view,
                        model,
                        theme,
                        TextFieldId::SettingsAllowedHosts,
                        "mcp.example.test",
                        cx,
                    )),
            )
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(settings_field(
                        "allowed_origins（可选，逗号或换行分隔）",
                        view,
                        model,
                        theme,
                        TextFieldId::SettingsAllowedOrigins,
                        "https://app.example.test",
                        cx,
                    )),
            )
    } else {
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(settings_field(
                        "allowed_hosts（可选，逗号或换行分隔）",
                        view,
                        model,
                        theme,
                        TextFieldId::SettingsAllowedHosts,
                        "mcp.example.test",
                        cx,
                    )),
            )
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_col()
                    .child(settings_field(
                        "allowed_origins（可选，逗号或换行分隔）",
                        view,
                        model,
                        theme,
                        TextFieldId::SettingsAllowedOrigins,
                        "https://app.example.test",
                        cx,
                    )),
            )
    };
    config = config.child(view.record_control_in_wrapper(
        "settings-whitelist-row",
        div().w_full().min_w(px(0.0)).flex().flex_col(),
        whitelist_row,
    ));
    if has_suggestion {
        let suggestion_text = format!(
            "URL 建议：Host {} · Origin {}",
            host_suggestion.clone().unwrap_or_else(|| "（无）".to_string()),
            origin_suggestion.clone().unwrap_or_else(|| "（无）".to_string())
        );
        config = config.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .flex_wrap()
                .child(faint(suggestion_text, theme))
                .child(view.record_control_flex_none(
                    "settings-apply-url-suggestions",
                    secondary_button("settings-apply-url-suggestions", "应用 URL 建议到白名单", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.apply_url_suggestions(cx))),
                )),
        );
    }

    // Pre-validation result.
    config = match &validation {
        Ok(()) => config.child(info_box(
            "前端预校验通过；保存时 sidecar 仍会做最终校验并尝试绑定监听地址。",
            theme,
        )),
        Err(err) => config.child(error_box(&format!("前端预校验未通过：{err}"), theme)),
    };

    // Mode switch change summary.
    if !settings.mode_changes.is_empty() {
        let mut changes_box = div()
            .p(px(10.0))
            .bg(rgb(theme.surface_alt))
            .border_1()
            .border_color(rgb(theme.border))
            .rounded(px(9.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(faint("模式切换已更新以下字段（尚未保存）", theme));
        for change in &settings.mode_changes {
            changes_box = changes_box.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme.text))
                    .child(format!(
                        "{}：{} → {}",
                        change.field,
                        display_list_value(&change.before),
                        display_list_value(&change.after)
                    )),
            );
        }
        config = config.child(changes_box);
    }
    content = content.child(view.record_control_in_wrapper(
        "settings-config-panel",
        div().w_full().min_w(px(0.0)),
        config,
    ));

    // Data policy card (unchanged behavior, trimmed layout).
    let shot_row = div()
        .flex_1()
        .min_w(px(300.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(faint("截图存储策略", theme))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(6.0))
                .child(selectable_chip(
                    "shot-mode-session_cache",
                    "session_cache（内存，关闭会话清空）",
                    settings.form.screenshot_storage == "session_cache",
                    theme,
                    cx.listener(|view, _, _, cx| view.set_screenshot_storage(cx, "session_cache")),
                ))
                .child(selectable_chip(
                    "shot-mode-persistent",
                    "persistent（落盘）",
                    settings.form.screenshot_storage == "persistent",
                    theme,
                    cx.listener(|view, _, _, cx| view.set_screenshot_storage(cx, "persistent")),
                ))
                .child(selectable_chip(
                    "shot-mode-none",
                    "none（禁用截图）",
                    settings.form.screenshot_storage == "none",
                    theme,
                    cx.listener(|view, _, _, cx| view.set_screenshot_storage(cx, "none")),
                )),
        );
    let data = card_bg(theme)
        .p(px(15.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(subheading("保留期、截图策略与文件根目录", theme))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .flex_wrap()
                .items_end()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_grow(0.8)
                        .min_w(px(220.0))
                        .flex()
                        .flex_col()
                        .child(settings_field(
                            "审计/持久截图保留天数（1..365）",
                            view,
                            model,
                            theme,
                            TextFieldId::SettingsRetention,
                            "30",
                            cx,
                        )),
                )
                .child(shot_row),
        )
        .child(settings_field(
            "上传根目录（每行/逗号分隔，绝对路径）",
            view,
            model,
            theme,
            TextFieldId::SettingsUploadRoots,
            "/path/to/uploads",
            cx,
        ))
        .child(settings_field(
            "下载根目录（绝对路径）",
            view,
            model,
            theme,
            TextFieldId::SettingsDownloadRoot,
            "/path/to/downloads",
            cx,
        ))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(12.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.0))
                        .flex()
                        .flex_col()
                        .child(settings_field(
                            "最大上传字节",
                            view,
                            model,
                            theme,
                            TextFieldId::SettingsMaxUpload,
                            "104857600",
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.0))
                        .flex()
                        .flex_col()
                        .child(settings_field(
                            "单文件下载上限",
                            view,
                            model,
                            theme,
                            TextFieldId::SettingsMaxDownloadFile,
                            "104857600",
                            cx,
                        )),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(180.0))
                        .flex()
                        .flex_col()
                        .child(settings_field(
                            "每会话下载上限",
                            view,
                            model,
                            theme,
                            TextFieldId::SettingsMaxDownloadSession,
                            "524288000",
                            cx,
                        )),
                ),
        );
    content = content.child(data);

    // Current persisted summary.
    if let Some(current) = &settings.current {
        let ext = if current.external_url.is_empty() {
            "（未设置）"
        } else {
            current.external_url.as_str()
        };
        content = content.child(
            card_bg(theme)
                .p(px(15.0))
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(subheading("当前已生效配置", theme))
                .child(faint(
                    format!(
                        "{}:{} · 模式 {} · 外部接入 URL {} · 保留 {} 天 · 截图 {} · 上传根 {} · 下载根 {}",
                        current.listen_host,
                        current.listen_port,
                        current.network_mode,
                        ext,
                        current.retention_days,
                        current.screenshot_storage,
                        current.upload_roots.join(", "),
                        current.download_root
                    ),
                    theme,
                )),
        );
    } else {
        content = content.child(info_box(
            "尚未加载设置；点击“重新加载”从 sidecar 读取当前配置。",
            theme,
        ));
    }
    content
}
