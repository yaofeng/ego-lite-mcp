//! 监听与数据 workspace: address/port/mode risk warnings, retention, screenshot
//! policy, file roots, actual URL and error display.

use gpui::{Context, FontWeight, IntoElement, div, prelude::*, rgb};

use super::{
    button, card, error_box, heading, info_box, labeled_field, muted, ok_box, risk_badge,
    secondary_button, subheading,
};
use crate::app::AppView;
use crate::model::{AppModel, NETWORK_MODES, TextFieldId, network_mode_risk};
use crate::theme;

pub(crate) fn render(view: &AppView, model: &AppModel, cx: &mut Context<AppView>) -> impl IntoElement {
    let settings = &model.settings;
    let mut content = div().flex().flex_col().gap_3().child(
        div()
            .flex()
            .flex_row()
            .items_center()
            .justify_between()
            .child(heading("监听与数据"))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_2()
                    .child(
                        secondary_button("settings-refresh", "重新加载")
                            .on_click(cx.listener(|view, _, _, cx| view.settings_refresh(cx))),
                    )
                    .child(
                        button("settings-save", "保存并应用")
                            .on_click(cx.listener(|view, _, _, cx| view.settings_save(cx))),
                    ),
            ),
    );
    if let Some(err) = &settings.error {
        content = content.child(error_box(err));
    }
    if let Some(ok) = &settings.last_result {
        content = content.child(ok_box(ok));
    }

    // Actual URL card.
    let effective_url = settings.effective_url();
    content = content.child(
        card()
            .flex()
            .flex_col()
            .gap_2()
            .child(subheading("实际接入 URL"))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap_2()
                    .child(
                        div()
                            .px_2()
                            .py_1()
                            .bg(rgb(theme::MONO_BG))
                            .rounded_md()
                            .child(if effective_url.is_empty() {
                                "（尚未加载）".to_string()
                            } else {
                                effective_url.clone()
                            }),
                    )
                    .child(
                        secondary_button("settings-copy-url", "复制 URL")
                            .on_click(cx.listener(|view, _, _, cx| view.copy_url(cx))),
                    ),
            )
            .child(muted(if settings.listen_addr.is_empty() {
                "保存后设置与监听地址会立即生效，下一次调用使用新配置。".to_string()
            } else {
                format!("当前监听：{}", settings.listen_addr)
            })),
    );

    // Listen address & mode.
    let risk = network_mode_risk(&settings.form.network_mode);
    let mut listen = card()
        .flex()
        .flex_col()
        .gap_2()
        .child(subheading("监听地址与网络模式"))
        .child(
            div()
                .flex()
                .flex_row()
                .gap_3()
                .child(labeled_field(
                    "监听地址（IP）",
                    view,
                    model,
                    TextFieldId::SettingsHost,
                    "127.0.0.1",
                    cx,
                ))
                .child(labeled_field(
                    "监听端口",
                    view,
                    model,
                    TextFieldId::SettingsPort,
                    "38471",
                    cx,
                )),
        );
    let mut modes = div().flex().flex_row().gap_2();
    for mode in NETWORK_MODES {
        let selected = settings.form.network_mode == mode;
        let m = mode.to_string();
        modes = modes.child(super::selectable_chip(
            super::named_id("net-mode", mode),
            network_mode_risk(mode).title,
            selected,
            cx.listener(move |view, _, _, cx| view.set_network_mode(cx, &m)),
        ));
    }
    listen = listen.child(modes).child(
        div()
            .p_2()
            .bg(rgb(match risk.level {
                crate::model::RiskLevel::Info => theme::ACCENT_SOFT,
                crate::model::RiskLevel::Warning => theme::WARNING_SOFT,
                crate::model::RiskLevel::Danger => theme::DANGER_SOFT,
            }))
            .border_1()
            .border_color(rgb(match risk.level {
                crate::model::RiskLevel::Info => theme::ACCENT,
                crate::model::RiskLevel::Warning => theme::WARNING,
                crate::model::RiskLevel::Danger => theme::DANGER,
            }))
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
                    .child(risk_badge(risk.level))
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(risk.title)),
            )
            .child(div().child(risk.body)),
    );
    if settings.form.network_mode == "dev_plaintext" {
        listen = listen.child(super::checkbox_row(
            "dev-allow-remote",
            "我确认允许非回环地址上的开发明文 HTTP（dev_allow_plaintext_remote）",
            settings.form.dev_allow_plaintext_remote,
            cx,
            |view, cx| view.toggle_dev_allow(cx),
        ));
    }
    content = content.child(listen);

    // Data policy.
    let data = card()
        .flex()
        .flex_col()
        .gap_2()
        .child(subheading("保留期、截图策略与文件根目录"))
        .child(
            div()
                .flex()
                .flex_row()
                .gap_3()
                .child(labeled_field(
                    "审计/持久截图保留天数（1..365）",
                    view,
                    model,
                    TextFieldId::SettingsRetention,
                    "30",
                    cx,
                ))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap_1()
                        .child(div().text_color(rgb(theme::MUTED)).child("截图存储策略"))
                        .child(
                            div()
                                .flex()
                                .flex_row()
                                .gap_2()
                                .child(super::selectable_chip(
                                    "shot-mode-session_cache",
                                    "session_cache（内存，关闭会话清空）",
                                    settings.form.screenshot_storage == "session_cache",
                                    cx.listener(|view, _, _, cx| {
                                        view.set_screenshot_storage(cx, "session_cache")
                                    }),
                                ))
                                .child(super::selectable_chip(
                                    "shot-mode-persistent",
                                    "persistent（落盘）",
                                    settings.form.screenshot_storage == "persistent",
                                    cx.listener(|view, _, _, cx| {
                                        view.set_screenshot_storage(cx, "persistent")
                                    }),
                                ))
                                .child(super::selectable_chip(
                                    "shot-mode-none",
                                    "none（禁用截图）",
                                    settings.form.screenshot_storage == "none",
                                    cx.listener(|view, _, _, cx| {
                                        view.set_screenshot_storage(cx, "none")
                                    }),
                                )),
                        ),
                ),
        )
        .child(labeled_field(
            "上传根目录（每行/逗号分隔，绝对路径）",
            view,
            model,
            TextFieldId::SettingsUploadRoots,
            "/path/to/uploads",
            cx,
        ))
        .child(labeled_field(
            "下载根目录（绝对路径）",
            view,
            model,
            TextFieldId::SettingsDownloadRoot,
            "/path/to/downloads",
            cx,
        ))
        .child(
            div()
                .flex()
                .flex_row()
                .gap_3()
                .child(labeled_field(
                    "最大上传字节",
                    view,
                    model,
                    TextFieldId::SettingsMaxUpload,
                    "104857600",
                    cx,
                ))
                .child(labeled_field(
                    "单文件下载上限",
                    view,
                    model,
                    TextFieldId::SettingsMaxDownloadFile,
                    "104857600",
                    cx,
                ))
                .child(labeled_field(
                    "每会话下载上限",
                    view,
                    model,
                    TextFieldId::SettingsMaxDownloadSession,
                    "524288000",
                    cx,
                )),
        );
    content = content.child(data);

    // Hosts / origins whitelist.
    content = content.child(
        card()
            .flex()
            .flex_col()
            .gap_2()
            .child(subheading("Host / Origin 白名单（可选，逗号或换行分隔）"))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap_3()
                    .child(labeled_field(
                        "allowed_hosts",
                        view,
                        model,
                        TextFieldId::SettingsAllowedHosts,
                        "mcp.example.test",
                        cx,
                    ))
                    .child(labeled_field(
                        "allowed_origins",
                        view,
                        model,
                        TextFieldId::SettingsAllowedOrigins,
                        "https://app.example.test",
                        cx,
                    )),
            ),
    );

    // Current persisted summary.
    if let Some(current) = &settings.current {
        content = content.child(
            card()
                .flex()
                .flex_col()
                .gap_1()
                .child(subheading("当前已生效配置"))
                .child(muted(format!(
                    "{}:{} · 模式 {} · 保留 {} 天 · 截图 {} · 上传根 {} · 下载根 {}",
                    current.listen_host,
                    current.listen_port,
                    current.network_mode,
                    current.retention_days,
                    current.screenshot_storage,
                    current.upload_roots.join(", "),
                    current.download_root
                ))),
        );
    } else {
        content = content.child(info_box("尚未加载设置；点击“重新加载”从 sidecar 读取当前配置。"));
    }
    content
}