//! 监听与权限 workspace: actual URL, listen address/port/mode risk warnings,
//! retention, screenshot policy, file roots and whitelist. Draft logic and
//! ElementIds are unchanged; only layout/theme are updated.

use gpui::{Context, FontWeight, IntoElement, div, prelude::*, px, rgb};

use super::{
    card_bg, checkbox_row, error_box, faint, info_box, labeled_field, ok_box, risk_badge,
    secondary_button, selectable_chip, subheading,
};
use crate::app::AppView;
use crate::model::{AppModel, NETWORK_MODES, RiskLevel, TextFieldId, network_mode_risk};
use crate::theme::Theme;

pub(crate) fn render(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let settings = &model.settings;
    let mut content = div().flex().flex_col().gap(px(14.0)).w_full();

    if let Some(err) = &settings.error {
        content = content.child(error_box(err, theme));
    }
    if let Some(ok) = &settings.last_result {
        content = content.child(ok_box(ok, theme));
    }

    // Actual URL card.
    let effective_url = settings.effective_url();
    content = content.child(
        card_bg(theme)
            .p(px(15.0))
            .flex()
            .flex_col()
            .gap(px(8.0))
            .child(subheading("实际接入 URL", theme))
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
                            .text_color(rgb(theme.text))
                            .truncate()
                            .child(if effective_url.is_empty() {
                                "（尚未加载）".to_string()
                            } else {
                                effective_url.clone()
                            }),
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
                if settings.listen_addr.is_empty() {
                    "保存后设置与监听地址会立即生效，下一次调用使用新配置。".to_string()
                } else {
                    format!("当前监听：{}", settings.listen_addr)
                },
                theme,
            )),
    );

    // Listen address & mode card.
    let risk = network_mode_risk(&settings.form.network_mode);
    let (risk_bg, risk_fg, risk_border) = match risk.level {
        RiskLevel::Info => (theme.accent_soft, theme.accent, theme.accent),
        RiskLevel::Warning => (theme.warning_soft, theme.warning, theme.warning_border),
        RiskLevel::Danger => (theme.danger_soft, theme.danger, theme.danger),
    };
    let mut listen = card_bg(theme)
        .p(px(15.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(subheading("监听地址与网络模式", theme))
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(12.0))
                .child(labeled_field(
                    "监听地址（IP）",
                    view,
                    model,
                    theme,
                    TextFieldId::SettingsHost,
                    "127.0.0.1",
                    cx,
                ))
                .child(labeled_field(
                    "监听端口",
                    view,
                    model,
                    theme,
                    TextFieldId::SettingsPort,
                    "38471",
                    cx,
                )),
        );
    let mut modes = div().flex().flex_row().flex_wrap().gap(px(6.0));
    for mode in NETWORK_MODES {
        let selected = settings.form.network_mode == mode;
        let m = mode.to_string();
        modes = modes.child(selectable_chip(
            super::named_id("net-mode", mode),
            network_mode_risk(mode).title,
            selected,
            theme,
            cx.listener(move |view, _, _, cx| view.set_network_mode(cx, &m)),
        ));
    }
    listen = listen.child(modes).child(
        div()
            .p(px(11.0))
            .bg(rgb(risk_bg))
            .border_1()
            .border_color(rgb(risk_border))
            .rounded(px(10.0))
            .flex()
            .flex_col()
            .gap(px(5.0))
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
            ),
    );
    if settings.form.network_mode == "dev_plaintext" {
        listen = listen.child(checkbox_row(
            "dev-allow-remote",
            "我确认允许非回环地址上的开发明文 HTTP（dev_allow_plaintext_remote）",
            settings.form.dev_allow_plaintext_remote,
            theme,
            cx,
            |view, cx| view.toggle_dev_allow(cx),
        ));
    }
    content = content.child(listen);

    // Data policy card.
    let shot_row = div()
        .flex()
        .flex_col()
        .gap(px(5.0))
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
        .gap(px(10.0))
        .child(subheading("保留期、截图策略与文件根目录", theme))
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .items_end()
                .gap(px(12.0))
                .child(labeled_field(
                    "审计/持久截图保留天数（1..365）",
                    view,
                    model,
                    theme,
                    TextFieldId::SettingsRetention,
                    "30",
                    cx,
                ))
                .child(shot_row),
        )
        .child(labeled_field(
            "上传根目录（每行/逗号分隔，绝对路径）",
            view,
            model,
            theme,
            TextFieldId::SettingsUploadRoots,
            "/path/to/uploads",
            cx,
        ))
        .child(labeled_field(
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
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(12.0))
                .child(labeled_field(
                    "最大上传字节",
                    view,
                    model,
                    theme,
                    TextFieldId::SettingsMaxUpload,
                    "104857600",
                    cx,
                ))
                .child(labeled_field(
                    "单文件下载上限",
                    view,
                    model,
                    theme,
                    TextFieldId::SettingsMaxDownloadFile,
                    "104857600",
                    cx,
                ))
                .child(labeled_field(
                    "每会话下载上限",
                    view,
                    model,
                    theme,
                    TextFieldId::SettingsMaxDownloadSession,
                    "524288000",
                    cx,
                )),
        );
    content = content.child(data);

    // Hosts / origins whitelist.
    content = content.child(
        card_bg(theme)
            .p(px(15.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(subheading("Host / Origin 白名单（可选，逗号或换行分隔）", theme))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .flex_wrap()
                    .gap(px(12.0))
                    .child(labeled_field(
                        "allowed_hosts",
                        view,
                        model,
                        theme,
                        TextFieldId::SettingsAllowedHosts,
                        "mcp.example.test",
                        cx,
                    ))
                    .child(labeled_field(
                        "allowed_origins",
                        view,
                        model,
                        theme,
                        TextFieldId::SettingsAllowedOrigins,
                        "https://app.example.test",
                        cx,
                    )),
            ),
    );

    // Current persisted summary.
    if let Some(current) = &settings.current {
        content = content.child(
            card_bg(theme)
                .p(px(15.0))
                .flex()
                .flex_col()
                .gap(px(5.0))
                .child(subheading("当前已生效配置", theme))
                .child(faint(
                    format!(
                        "{}:{} · 模式 {} · 保留 {} 天 · 截图 {} · 上传根 {} · 下载根 {}",
                        current.listen_host,
                        current.listen_port,
                        current.network_mode,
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
