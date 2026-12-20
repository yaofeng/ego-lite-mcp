//! 概览 workspace (scheme 1): live service hero, 4 metric cards, active
//! sessions + recent activity, pending approvals + client counts.

use gpui::{Context, FontWeight, IntoElement, div, prelude::*, px, rgb};

use super::{
    approval_primary_button, avatar, card_bg, error_box, faint, format_remaining, muted,
    named_id, secondary_button, status_pill, subheading,
};
use crate::app::AppView;
use crate::model::{AppModel, StatusTone, Workspace, network_mode_risk};
use crate::model::overview as ov;
use crate::theme::Theme;

fn in_card(
    view: &AppView,
    key: &str,
    label: &str,
    value: String,
    helper: String,
    tone: StatusTone,
    highlight: bool,
    theme: &Theme,
) -> impl IntoElement {
    let (hline, hbg, hborder) = if highlight {
        (theme.warning, theme.approval_bg, theme.approval_border)
    } else {
        (theme.text_muted, theme.surface, theme.border)
    };
    let value_color = if highlight { theme.warning } else { theme.text };
    let helper_color = match tone {
        StatusTone::Success => theme.success,
        StatusTone::Warning => theme.warning,
        StatusTone::Danger => theme.danger,
        StatusTone::Neutral => theme.text_muted,
    };
    let value_row = div()
        .flex()
        .flex_row()
        .items_baseline()
        .gap(px(4.0))
        .flex_none()
        .child(
            div()
                .text_size(px(24.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(value_color))
                .child(value),
        )
        .child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme.text_muted))
                .child(match label {
                    "活动会话" => "个",
                    "待审批" => "项",
                    "今日调用" => "次",
                    _ => "ms",
                }),
        );
    let helper_el = view.record_control_in_wrapper(
        format!("overview-metric-{key}-helper"),
        div()
            .flex_1()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .justify_end(),
        div()
            .min_w(px(0.0))
            .text_size(px(10.5))
            .font_weight(FontWeight::MEDIUM)
            .text_color(rgb(helper_color))
            .truncate()
            .child(helper),
    );
    let card = div()
        .w_full()
        .min_w(px(0.0))
        .h(px(78.0))
        .px(px(12.0))
        .py(px(10.0))
        .bg(rgb(hbg))
        .border_1()
        .border_color(rgb(hborder))
        .rounded(px(13.0))
        .flex()
        .flex_col()
        .justify_between()
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .w(px(18.0))
                        .h(px(18.0))
                        .flex_none()
                        .rounded(px(5.0))
                        .bg(rgb(if highlight { theme.warning_soft } else { theme.surface_alt }))
                        .text_color(rgb(hline))
                        .text_size(px(9.5))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(match label {
                            "活动会话" => "▤",
                            "待审批" => "◇",
                            "今日调用" => "▷",
                            _ => "◷",
                        }),
                )
                .child(
                    faint(label, theme)
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate(),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_baseline()
                .justify_between()
                .gap(px(6.0))
                .child(view.record_control_in_wrapper(
                    format!("overview-metric-{key}-value"),
                    div().flex_none(),
                    value_row,
                ))
                .child(helper_el),
        );
    view.record_control_in_wrapper(
        format!("overview-metric-{key}"),
        div().flex_1().min_w(px(0.0)).flex().flex_col(),
        card,
    )
}

pub(crate) fn render(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
    window_width: f32,
) -> impl IntoElement {
    let narrow = window_width < 925.0;
    let now_unix = model.now_unix();
    let offset = model.utc_offset_seconds();
    let metrics = ov::metrics(model);
    let rows = ov::session_rows(model, offset);
    let cards = ov::approval_cards(model, now_unix);
    let clients = ov::client_counts(model);
    let recent = ov::recent_rows(model, 5);

    let stopped = !model.sidecar_running && model.sidecar_line.contains("已停止");
    let paused = model.overview.status.as_ref().map(|s| s.paused).unwrap_or(false);
    let status = model.overview.status.as_ref();
    let version = status.map(|s| s.version.as_str()).filter(|v| !v.is_empty()).unwrap_or("?");
    let url = model.current_url();
    let mode = status.map(|s| s.network_mode.as_str()).unwrap_or("loopback");
    let risk = network_mode_risk(mode);

    let (state_label, state_tone, hero_title) = if stopped {
        ("服务已停止", StatusTone::Danger, "服务未运行")
    } else if paused {
        ("已暂停", StatusTone::Warning, "服务已暂停")
    } else {
        ("运行正常", StatusTone::Success, "服务已就绪")
    };
    let state_color = match state_tone {
        StatusTone::Success => theme.success,
        StatusTone::Warning => theme.warning,
        StatusTone::Danger => theme.danger,
        StatusTone::Neutral => theme.text_muted,
    };

    let mut content = div()
        .flex()
        .flex_col()
        .gap(px(15.0))
        .w_full();

    if let Some(err) = &model.overview.error {
        content = content.child(error_box(err, theme));
    }

    // ---- Hero status card (98px) ----
    view.record_icon_hint("ov-copy-url", "复制接入地址");
    view.record_icon_hint("ov-refresh", "刷新状态");
    view.record_icon_hint("ov-doctor", "运行 Doctor 诊断");

    let mut actions = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(4.0))
        .self_start();
    actions = actions
        .child(view.record_control_flex_none(
            "ov-refresh",
            super::icon_button("ov-refresh", "↻", "刷新状态", theme)
                .on_click(cx.listener(|view, _, _, cx| view.refresh_overview(cx))),
        ))
        .child(view.record_control_flex_none(
            "ov-doctor",
            super::icon_button("ov-doctor", "✚", "运行 Doctor 诊断", theme)
                .on_click(cx.listener(|view, _, _, cx| view.run_doctor(cx))),
        ));
    if stopped {
        view.record_icon_hint("ov-restart", "重新启动服务");
        actions = actions.child(view.record_control_flex_none(
            "ov-restart",
            super::icon_button("ov-restart", "⟳", "重新启动服务", theme)
                .on_click(cx.listener(|view, _, _, cx| view.restart_sidecar(cx))),
        ));
    } else if paused {
        view.record_icon_hint("ov-pause", "恢复服务");
        actions = actions.child(view.record_control_flex_none(
            "ov-pause",
            super::icon_button("ov-pause", "▶", "恢复服务", theme)
                .on_click(cx.listener(|view, _, _, cx| view.toggle_pause(cx))),
        ));
    } else {
        view.record_icon_hint("ov-pause", "暂停服务");
        actions = actions.child(view.record_control_flex_none(
            "ov-pause",
            super::icon_button("ov-pause", "‖", "暂停服务", theme)
                .on_click(cx.listener(|view, _, _, cx| view.toggle_pause(cx))),
        ));
    }

    let mut hero_main = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .flex_wrap()
        .items_center()
        .gap(px(16.0));
    hero_main = hero_main.child(
        div()
            .w(px(200.0))
            .flex_none()
            .min_w(px(160.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(div().w(px(8.0)).h(px(8.0)).rounded(px(999.0)).bg(rgb(state_color)))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(state_color))
                            .child(state_label),
                    ),
            )
            .child(
                div()
                    .text_size(px(19.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme.text))
                    .child(hero_title),
            )
            .child(faint(
                format!(
                    "版本 {} · pid {} · 活跃子进程 {}",
                    version,
                    status.map(|s| s.pid).unwrap_or(0),
                    status.map(|s| s.active_children).unwrap_or(0)
                ),
                theme,
            )),
    );
    hero_main = hero_main
        .child(div().w(px(1.0)).flex_none().h(px(56.0)).bg(rgb(theme.border)));
    hero_main = hero_main.child(
        div()
            .flex_1()
            .min_w(px(180.0))
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(faint("MCP 接入地址", theme))
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(6.0))
                    .child(view.record_control_in_wrapper(
                        "overview-url",
                        div().flex_1().min_w(px(0.0)).flex().flex_col(),
                        div()
                            .id("overview-url")
                            .w_full()
                            .min_w(px(0.0))
                            .truncate()
                            .text_size(px(15.0))
                            .font_weight(FontWeight::BOLD)
                            .font_family(crate::theme::mono_font_family())
                            .text_color(rgb(theme.text))
                            .child(if url.is_empty() {
                                "未设置可复制的外部接入 URL".to_string()
                            } else {
                                url.clone()
                            }),
                    ))
                    .child(view.record_control_flex_none(
                        "ov-copy-url",
                        super::icon_button("ov-copy-url", "❐", "复制接入地址", theme)
                            .on_click(cx.listener(|view, _, _, cx| view.copy_url(cx))),
                    )),
            )
            .child(faint(format!("{} · {}", risk.title, risk.body), theme).truncate()),
    );

    let hero = div()
        .min_h(px(98.0))
        .w_full()
        .px(px(18.0))
        .py(px(14.0))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(14.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .child(hero_main)
        .child(actions);
    content = content.child(hero);

    // ---- Metric cards ----
    let success_helper = metrics
        .success_rate
        .map(|r| format!("{r:.1}% 成功"))
        .unwrap_or_else(|| "—".to_string());
    let delta_helper = metrics
        .delta_pct
        .map(|d| {
            if d > 0 {
                format!("较昨日 +{d}%")
            } else {
                format!("较昨日 {d}%")
            }
        })
        .unwrap_or_else(|| "较昨日 —".to_string());
    let avg_value = metrics
        .avg_ms
        .map(|v| format!("{}", v.round() as i64))
        .unwrap_or_else(|| "—".to_string());
    let conn_helper = if model
        .overview
        .doctor
        .as_ref()
        .map(|d| d.compatible)
        .unwrap_or(false)
    {
        "浏览器已连接".to_string()
    } else if model.overview.doctor.is_some() {
        "需要检查".to_string()
    } else {
        "检查中".to_string()
    };
    let conn_tone = if model
        .overview
        .doctor
        .as_ref()
        .map(|d| d.compatible)
        .unwrap_or(false)
    {
        StatusTone::Success
    } else {
        StatusTone::Neutral
    };
    let card_sessions = in_card(
        view,
        "sessions",
        "活动会话",
        format!("{}", metrics.active_sessions),
        conn_helper,
        conn_tone,
        false,
        theme,
    );
    let card_approvals = in_card(
        view,
        "approvals",
        "待审批",
        format!("{}", metrics.pending_approvals),
        if metrics.pending_approvals > 0 {
            "需要你处理".into()
        } else {
            "暂无待审批".into()
        },
        if metrics.pending_approvals > 0 {
            StatusTone::Warning
        } else {
            StatusTone::Neutral
        },
        metrics.pending_approvals > 0,
        theme,
    );
    let card_calls = in_card(
        view,
        "calls",
        "今日调用",
        format!("{}", metrics.today_calls),
        success_helper,
        if metrics.today_calls > 0 {
            StatusTone::Success
        } else {
            StatusTone::Neutral
        },
        false,
        theme,
    );
    let card_avg = in_card(
        view,
        "avg",
        "平均耗时",
        avg_value,
        delta_helper,
        if metrics.delta_pct.is_some() {
            StatusTone::Success
        } else {
            StatusTone::Neutral
        },
        false,
        theme,
    );
    let metric_cards = if narrow {
        div()
            .flex()
            .flex_col()
            .gap(px(13.0))
            .w_full()
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(13.0))
                    .w_full()
                    .child(card_sessions)
                    .child(card_approvals),
            )
            .child(
                div()
                    .flex()
                    .flex_row()
                    .gap(px(13.0))
                    .w_full()
                    .child(card_calls)
                    .child(card_avg),
            )
    } else {
        div()
            .flex()
            .flex_row()
            .gap(px(13.0))
            .w_full()
            .child(card_sessions)
            .child(card_approvals)
            .child(card_calls)
            .child(card_avg)
    };
    content = content.child(metric_cards);

    // ---- Main two-column area ----
    let mut left = div().flex_grow(1.9).min_w(px(0.0)).flex().flex_col().gap(px(15.0));
    // Active sessions card.
    let mut sessions_card = card_bg(theme)
        .flex_1()
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(subheading("活动会话", theme))
                        .child(
                            div()
                                .px(px(7.0))
                                .py(px(1.0))
                                .rounded(px(999.0))
                                .bg(rgb(theme.surface_alt))
                                .text_size(px(10.0))
                                .text_color(rgb(theme.text_muted))
                                .child(format!("{}", metrics.active_sessions)),
                        ),
                )
                .child(
                    div()
                        .id("overview-view-history")
                        .cursor_pointer()
                        .text_size(px(11.0))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(rgb(theme.accent))
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.select_workspace(cx, Workspace::History)
                        }))
                        .child("查看全部 →"),
                ),
        );
    if rows.is_empty() {
        sessions_card = sessions_card.child(
            div()
                .py(px(18.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.0))
                .child(muted("暂无活动会话", theme))
                .child(faint("在客户端调用 session_create 后，会话会显示在这里。", theme)),
        );
    } else {
        for (idx, row) in rows.iter().enumerate() {
            let rid = row.id.clone();
            let mut r = div()
                .id(named_id("overview-session", &row.id))
                .cursor_pointer()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(11.0))
                .py(px(10.0))
                .px(px(4.0))
                .rounded(px(9.0))
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.open_session(cx, &rid);
                }))
                .child(avatar(theme, &row.key_name))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_col()
                        .gap(px(2.0))
                        .child(
                            div()
                                .text_size(px(12.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.text))
                                .truncate()
                                .child(row.title.clone()),
                        )
                        .child(faint(format!("{} · {}", row.key_name, row.profile), theme)),
                )
                .child(status_pill(row.state_label, row.tone, theme).flex_none())
                .child(
                    div()
                        .w(px(72.0))
                        .flex_none()
                        .flex()
                        .flex_col()
                        .items_end()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_family(crate::theme::mono_font_family())
                                .text_color(rgb(theme.text_muted))
                                .child(row.last_active.clone()),
                        )
                        .child(faint("最后活动", theme)),
                );
            if idx + 1 < rows.len() {
                r = r.border_b_1().border_color(rgb(theme.border));
            }
            sessions_card = sessions_card.child(r);
        }
    }
    left = left.child(sessions_card);

    // Recent activity card.
    let mut recent_card = card_bg(theme)
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(subheading("最近活动", theme))
                .child(
                    div()
                        .id("overview-recent-all")
                        .cursor_pointer()
                        .text_size(px(11.0))
                        .text_color(rgb(theme.accent))
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.select_workspace(cx, Workspace::History)
                        }))
                        .child("活动历史 →"),
                ),
        );
    if recent.is_empty() {
        recent_card = recent_card.child(muted("暂无活动记录。", theme));
    } else {
        for (idx, row) in recent.iter().enumerate() {
            let title = model
                .sessions
                .sessions
                .iter()
                .find(|s| s.id == row.browser_session_id)
                .map(|s| ov::session_display_title(s, None))
                .unwrap_or_else(|| {
                    if row.browser_session_id.is_empty() {
                        "—".to_string()
                    } else {
                        ov::short_token(&row.browser_session_id)
                    }
                });
            let key_label = if !row.key_name.is_empty() {
                row.key_name.clone()
            } else if !row.key_id.is_empty() {
                ov::short_token(&row.key_id)
            } else {
                "—".to_string()
            };
            let method_tool = if row.tool.is_empty() {
                row.mcp_method.clone()
            } else {
                row.tool.clone()
            };
            let (label, tone) = if row.tool == "resume_request" && row.result_status == "success" {
                ("待审批", StatusTone::Warning)
            } else if row.decision == "deny" || row.result_status == "denied" {
                ("拒绝", StatusTone::Danger)
            } else if row.result_status == "success" {
                ("成功", StatusTone::Success)
            } else if row.result_status == "error" || row.result_status == "interrupted_unknown" {
                ("失败", StatusTone::Danger)
            } else if row.result_status == "timeout" {
                ("超时", StatusTone::Danger)
            } else {
                ("进行中", StatusTone::Neutral)
            };
            let is_failure = !row.error_code.trim().is_empty()
                || matches!(
                    row.result_status.as_str(),
                    "error" | "denied" | "timeout" | "interrupted_unknown"
                );
            let error_summary = if !is_failure {
                String::new()
            } else if !row.error_code.trim().is_empty() {
                row.error_code.clone()
            } else if !row.result_summary.trim().is_empty() && row.result_summary.trim() != "{}" {
                truncate_chars(&row.result_summary, 80)
            } else {
                "（无错误详情）".to_string()
            };
            let recent_id = row.id.clone();
            let mut item = div()
                .id(named_id("overview-recent", &row.id))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.view_history_audit(cx, &recent_id)
                }))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .py(px(6.0))
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .w(px(54.0))
                                .flex_none()
                                .text_size(px(10.5))
                                .font_family(crate::theme::mono_font_family())
                                .text_color(rgb(theme.text_muted))
                                .child(ov::format_local_hms(
                                    &format_ts_rfc3339(row.ts),
                                    offset,
                                )),
                        )
                        .child(
                            div()
                                .w(px(112.0))
                                .flex_none()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .font_family(crate::theme::mono_font_family())
                                .text_color(rgb(theme.text))
                                .truncate()
                                .child(method_tool),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .text_size(px(11.5))
                                .text_color(rgb(theme.text))
                                .truncate()
                                .child(title),
                        )
                        .child(
                            div()
                                .w(px(88.0))
                                .flex_none()
                                .text_size(px(10.5))
                                .text_color(rgb(theme.text_muted))
                                .truncate()
                                .child(key_label),
                        )
                        .child(
                            div()
                                .w(px(48.0))
                                .flex_none()
                                .text_size(px(10.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(match tone {
                                    StatusTone::Success => theme.success,
                                    StatusTone::Warning => theme.warning,
                                    StatusTone::Danger => theme.danger,
                                    StatusTone::Neutral => theme.text_muted,
                                }))
                                .child(label),
                        )
                        .child(
                            div()
                                .w(px(58.0))
                                .flex_none()
                                .text_size(px(10.5))
                                .font_family(crate::theme::mono_font_family())
                                .text_color(rgb(theme.text_muted))
                                .child(format!("{} ms", row.duration_ms)),
                        ),
                );
            if !error_summary.is_empty() {
                item = item.child(
                    div()
                        .pl(px(64.0))
                        .text_size(px(10.5))
                        .text_color(rgb(theme.danger))
                        .truncate()
                        .child(format!("错误摘要：{error_summary}")),
                );
            }
            if idx + 1 < recent.len() {
                item = item.border_b_1().border_color(rgb(theme.border));
            }
            recent_card = recent_card.child(item);
        }
    }
    left = left.child(recent_card);

    // Right column: pending approvals + clients.
    let mut right = div().flex_grow(1.0).min_w(px(0.0)).flex().flex_col().gap(px(15.0));
    let mut approvals_card = card_bg(theme)
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(8.0))
                        .child(subheading("待审批操作", theme))
                        .child(
                            div()
                                .px(px(7.0))
                                .py(px(1.0))
                                .rounded(px(999.0))
                                .bg(rgb(theme.warning_soft))
                                .text_color(rgb(theme.warning))
                                .text_size(px(10.0))
                                .font_weight(FontWeight::BOLD)
                                .child(format!("{}", cards.len())),
                        ),
                )
                .child(
                    div()
                        .id("overview-view-approvals")
                        .cursor_pointer()
                        .text_size(px(11.0))
                        .text_color(rgb(theme.accent))
                        .on_click(cx.listener(|view, _, _, cx| {
                            view.select_workspace(cx, Workspace::History)
                        }))
                        .child("全部记录 →"),
                ),
        );
    if cards.is_empty() {
        approvals_card = approvals_card.child(
            div()
                .py(px(14.0))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(3.0))
                .child(muted("暂无待审批操作", theme))
                .child(faint("Agent 请求恢复浏览器会话时会在此提示。", theme)),
        );
    } else {
        for (idx, a) in cards.iter().enumerate() {
            let aid = a.approval_id.clone();
            let sid = a.session_id.clone();
            let remaining = if a.expired {
                "已过期".to_string()
            } else {
                format_remaining(a.remaining_seconds)
            };
            let mut card = div()
                .p(px(12.0))
                .bg(rgb(theme.approval_bg))
                .border_1()
                .border_color(rgb(theme.approval_border))
                .rounded(px(12.0))
                .flex()
                .flex_col()
                .gap(px(7.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(9.0))
                        .child(
                            div()
                                .w(px(26.0))
                                .h(px(26.0))
                                .rounded(px(8.0))
                                .bg(rgb(theme.approval_icon_bg))
                                .text_color(rgb(theme.approval_primary))
                                .text_size(px(12.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .child("!"),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .flex()
                                .flex_col()
                                .child(
                                    div()
                                        .text_size(px(12.5))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(rgb(theme.approval_title))
                                        .truncate()
                                        .child(a.title.clone()),
                                )
                                .child(faint(a.subtitle.clone(), theme)),
                        )
                        .child(
                            div()
                                .flex_none()
                                .text_size(px(14.0))
                                .font_weight(FontWeight::BOLD)
                                .font_features(gpui::FontFeatures(std::sync::Arc::new(vec![
                                    ("tnum".to_string(), 1),
                                ])))
                                .text_color(rgb(if a.expired {
                                    theme.danger
                                } else {
                                    theme.approval_title
                                }))
                                .child(remaining),
                        ),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme.approval_reason))
                        .child(if a.reason.is_empty() {
                            "（未提供原因）".to_string()
                        } else {
                            a.reason.clone()
                        }),
                );
            if a.expired {
                card = card.child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            secondary_button(
                                format!("approval-view-session-{idx}"),
                                "查看会话",
                                theme,
                            )
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.open_session(cx, &sid);
                            })),
                        )
                        .child(
                            super::small_button("approval-open-expired", "已过期", theme)
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.approval_open(cx, &aid);
                                })),
                        ),
                );
            } else {
                card = card.child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(8.0))
                        .child(
                            secondary_button("approval-view-session", "查看会话", theme)
                                .flex_none()
                                .on_click(cx.listener(move |view, _, _, cx| {
                                    view.open_session(cx, &sid);
                                })),
                        )
                        .child(
                            approval_primary_button(
                                named_id("approval-open", &a.approval_id),
                                "审核授权",
                                theme,
                            )
                            .flex_none()
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.approval_open(cx, &aid);
                            })),
                        ),
                );
            }
            approvals_card = approvals_card.child(card);
        }
    }
    right = right.child(approvals_card);

    let mut clients_card = card_bg(theme)
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(subheading("接入端", theme));
    if clients.is_empty() {
        clients_card = clients_card.child(muted("暂无接入端会话。", theme));
    } else {
        for c in &clients {
            clients_card = clients_card.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .py(px(3.0))
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(div().w(px(7.0)).h(px(7.0)).rounded(px(999.0)).bg(rgb(theme.success)))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(rgb(theme.text))
                                    .child(c.name.clone()),
                            ),
                    )
                    .child(faint(format!("{} 个会话", c.sessions), theme)),
            );
        }
    }
    right = right.child(clients_card);

    let main = if narrow {
        div()
            .flex()
            .flex_col()
            .gap(px(15.0))
            .w_full()
            .child(left)
            .child(right)
    } else {
        div()
            .flex()
            .flex_row()
            .gap(px(15.0))
            .items_start()
            .w_full()
            .child(left)
            .child(right)
    };
    content = content.child(main);
    content
}

fn truncate_chars(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}

fn format_ts_rfc3339(ts_ms: i64) -> String {
    let secs = ts_ms / 1000;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    // Howard Hinnant civil-from-days.
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = if m <= 2 { y + 1 } else { y };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        y,
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}
