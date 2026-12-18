//! 概览 workspace: live sidecar status, doctor versions/issues, copy URL,
//! global pause/resume and recent events.

use gpui::{Context, FontWeight, IntoElement, div, prelude::*, rgb};

use super::{button, card, error_box, heading, info_box, muted, secondary_button, subheading};
use crate::app::AppView;
use crate::model::AppModel;
use crate::theme;

pub(crate) fn render(_view: &AppView, model: &AppModel, cx: &mut Context<AppView>) -> impl IntoElement {
    let mut content = div().flex().flex_col().gap_3().child(heading("概览"));

    let stopped = !model.sidecar_running && model.sidecar_line.contains("已停止");
    let mut status_card = card()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(subheading("服务状态"))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .gap_2()
                        .child(
                            button("ov-refresh", "刷新状态")
                                .on_click(cx.listener(|view, _, _, cx| view.refresh_overview(cx))),
                        )
                        .child(
                            secondary_button("ov-doctor", "运行 Doctor")
                                .on_click(cx.listener(|view, _, _, cx| view.run_doctor(cx))),
                        )
                        .when(stopped, |el| {
                            el.child(
                                button("ov-restart", "重新启动服务")
                                    .on_click(cx.listener(|view, _, _, cx| view.restart_sidecar(cx))),
                            )
                        }),
                ),
        )
        .child(div().font_weight(FontWeight::SEMIBOLD).child(model.sidecar_line.clone()))
        .child(div().child(model.status_line.clone()));
    if let Some(status) = &model.overview.status {
        status_card = status_card
            .child(muted(format!("接入 URL：{}", status.url)))
            .child(muted(format!(
                "监听地址：{} · 网络模式：{} · 数据目录：{}",
                status.listen_addr, status.network_mode, status.data_dir
            )))
            .child(muted(format!(
                "Go：{} · commit：{}",
                status.go_version, status.commit
            )));
    }
    if let Some(err) = &model.overview.error {
        status_card = status_card.child(error_box(err));
    }
    content = content.child(status_card);

    // Copy URL card.
    let url = model.current_url();
    let mut url_card = card()
        .flex()
        .flex_col()
        .gap_2()
        .child(subheading("接入 URL"))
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
                        .child(if url.is_empty() {
                            "（尚未获取）".to_string()
                        } else {
                            url.clone()
                        }),
                )
                .child(
                    secondary_button("ov-copy-url", "复制 URL")
                        .on_click(cx.listener(|view, _, _, cx| view.copy_url(cx))),
                ),
        );
    if let Some(notice) = &model.clipboard_notice {
        url_card = url_card.child(info_box(notice));
    }
    content = content.child(url_card);

    // Pause control.
    let paused = model.overview.status.as_ref().map(|s| s.paused).unwrap_or(false);
    content = content.child(
        card()
            .flex()
            .flex_col()
            .gap_2()
            .child(subheading("全局暂停"))
            .child(muted(if paused {
                "当前已暂停：新的 MCP 调用将被拒绝，在途调用已取消。"
            } else {
                "当前运行中；暂停会拒绝新的 MCP 调用并取消在途调用，可随时恢复。"
            }))
            .child(
                if paused {
                    button("ov-pause", "恢复服务")
                } else {
                    secondary_button("ov-pause", "全局暂停")
                }
                .on_click(cx.listener(|view, _, _, cx| view.toggle_pause(cx))),
            ),
    );

    // Doctor card.
    let mut doctor_card = card().flex().flex_col().gap_2().child(subheading("Doctor 版本与兼容性"));
    if let Some(doc) = &model.overview.doctor {
        doctor_card = doctor_card
            .child(div().font_weight(FontWeight::SEMIBOLD).child(doc.summary()))
            .child(muted(format!(
                "CLI 路径：{} · 运行版本：{} · 磁盘版本：{} · 指南版本：{}",
                doc.cli_path,
                if doc.run_version.is_empty() { "?" } else { &doc.run_version },
                if doc.disk_version.is_empty() { "（未知）" } else { &doc.disk_version },
                if doc.skill_version.is_empty() { "?" } else { &doc.skill_version },
            )));
        let mut failed_checks = Vec::new();
        for check in &doc.checks {
            if !check.ok {
                failed_checks.push(format!("{}: {}", check.name, check.detail));
            }
        }
        let issues = doc.issues();
        if !issues.is_empty() {
            doctor_card = doctor_card.child(error_box(&format!(
                "发现 {} 项问题：\n{}",
                issues.len(),
                issues.join("\n")
            )));
        } else if doc.compatible {
            doctor_card = doctor_card.child(info_box("CLI、skill 版本与 probe 均通过。"));
        }
        if !failed_checks.is_empty() && issues.is_empty() {
            doctor_card = doctor_card.child(error_box(&failed_checks.join("\n")));
        }
    } else {
        doctor_card = doctor_card.child(muted("尚未运行 Doctor；点击“运行 Doctor”检查 CLI/指南/probe。"));
    }
    if let Some(err) = &model.overview.error {
        doctor_card = doctor_card.child(error_box(err));
    }
    content = content.child(doctor_card);

    // Recent sidecar events.
    let lines = model.events.lines();
    let mut events_card = card()
        .flex()
        .flex_col()
        .gap_1()
        .child(subheading("最近事件（sidecar 事件，按 seq 去重排序）"));
    if lines.is_empty() {
        events_card = events_card.child(muted("（暂无）"));
    } else {
        for line in lines.iter().rev().take(10) {
            events_card = events_card.child(div().text_color(rgb(theme::MUTED)).child(line.clone()));
        }
    }
    content = content.child(events_card);
    content
}