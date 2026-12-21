//! Session detail sub-page (redesigned): fixed viewport with a compact 56px
//! header, a separate 44px session action bar, four equal-width tabs with an
//! active underline, an independently scrolling left content area, and a
//! fixed right context column (session info + page preview). On narrow windows
//! (<760px) the right column collapses to a compact context summary and the
//! info/preview cards open as overlays over the detail page.

use gpui::{Context, Div, FontWeight, IntoElement, Stateful, div, prelude::*, px, rgb};

use super::{
    approval_primary_button, card_bg, error_box, faint, format_remaining, icon_button, muted,
    named_id, secondary_button, status_pill, subheading,
};
use crate::app::{AppView, SessionConfirmAction, SessionOverlay};
use crate::model::overview as ov;
use crate::model::{AppModel, AuditRecord, SessionDetailTab, StatusTone};
use crate::theme::Theme;

enum ActionStyle {
    WarningOutline,
    NeutralOutline,
    Primary,
}

fn action_button(
    id: impl Into<gpui::ElementId>,
    icon: &'static str,
    label: impl Into<gpui::SharedString>,
    style: ActionStyle,
    enabled: bool,
    tooltip: &'static str,
    theme: &Theme,
) -> Stateful<Div> {
    let label: gpui::SharedString = label.into();
    let tip_label: gpui::SharedString = tooltip.into();
    let tip_theme = theme.clone();
    let (bg, fg, border) = if !enabled {
        (theme.disabled_bg, theme.disabled_text, theme.border)
    } else {
        match style {
            ActionStyle::WarningOutline => (theme.surface, theme.warning, theme.warning),
            ActionStyle::NeutralOutline => (theme.surface, theme.text, theme.border_strong),
            ActionStyle::Primary => (theme.primary, theme.primary_text, theme.primary),
        }
    };
    let mut button = div()
        .id(id)
        .flex_none()
        .h(px(26.0))
        .px(px(9.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .bg(rgb(bg))
        .text_color(rgb(fg))
        .text_size(px(10.5))
        .font_weight(FontWeight::SEMIBOLD)
        .border_1()
        .border_color(rgb(border))
        .rounded(px(7.0))
        .tooltip(move |_window, cx| {
            let label = tip_label.clone();
            let theme = tip_theme.clone();
            cx.new(|_| super::TooltipView { label, theme }).into()
        })
        .aria_label(label.clone())
        .role(gpui::Role::Button)
        .child(icon)
        .child(label);
    if enabled {
        button = button.cursor_pointer();
    }
    button
}

fn format_duration(created_at: &str, closed_at: Option<&str>, now_unix: i64) -> String {
    let Some(start) = crate::model::parse_rfc3339_utc(created_at) else {
        return "—".to_string();
    };
    let end = closed_at
        .and_then(crate::model::parse_rfc3339_utc)
        .unwrap_or(now_unix);
    let secs = (end - start).max(0);
    if secs >= 3600 {
        format!("{} 小时 {} 分", secs / 3600, (secs % 3600) / 60)
    } else if secs >= 60 {
        format!("{} 分 {} 秒", secs / 60, secs % 60)
    } else {
        format!("{secs} 秒")
    }
}

fn detail_row(label: &str, value: String, mono: bool, theme: &Theme) -> impl IntoElement {
    div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_start()
        .gap(px(8.0))
        .child(faint(label, theme).flex_none().w(px(64.0)))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_size(px(10.5))
                .text_color(rgb(theme.text))
                .font_weight(FontWeight::MEDIUM)
                .when(mono, |d| d.font_family(crate::theme::mono_font_family()))
                .truncate()
                .child(value),
        )
}

fn session_status_label(sess: &crate::model::SessionRecord) -> &'static str {
    if sess.is_waiting_user() && !sess.is_terminal() {
        "等待授权"
    } else {
        ov::session_state_label(sess)
    }
}

fn session_in_flight_count(model: &AppModel, sid: &str) -> usize {
    let pending = model
        .sessions
        .pending_approvals()
        .into_iter()
        .filter(|a| a.session_id == sid)
        .count();
    let running_rows = model
        .sessions
        .audit_rows
        .iter()
        .filter(|r| {
            r.browser_session_id == sid
                && (r.result_status.is_empty()
                    || r.result_status == "in_progress"
                    || r.result_status == "pending")
        })
        .count();
    pending + running_rows
}

fn row_tone(row: &AuditRecord) -> StatusTone {
    if row.decision == "deny" || row.result_status == "denied" {
        StatusTone::Danger
    } else if row.result_status == "success" {
        StatusTone::Success
    } else if row.result_status == "error"
        || row.result_status == "timeout"
        || row.result_status == "interrupted_unknown"
    {
        StatusTone::Danger
    } else {
        StatusTone::Warning
    }
}

fn row_status_label(row: &AuditRecord) -> &'static str {
    if row.decision == "deny" || row.result_status == "denied" {
        "拒绝"
    } else if row.result_status == "success" {
        "成功"
    } else if row.result_status == "error" {
        "失败"
    } else if row.result_status == "timeout" {
        "超时"
    } else if row.result_status.is_empty() {
        "进行中"
    } else {
        "等待"
    }
}

fn render_audit_item(
    view: &AppView,
    model: &AppModel,
    row: &AuditRecord,
    offset: i64,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let tone = row_tone(row);
    let (fg, _) = super::tone_colors(theme, tone);
    let shot_id = row.screenshot_id.clone();
    let time_label = ov::format_local_hms(
        &format_rfc3339_from_unix(row.ts / 1000),
        offset,
    );
    let tool = if row.tool.is_empty() {
        if row.mcp_method.is_empty() {
            "—".to_string()
        } else {
            row.mcp_method.clone()
        }
    } else {
        row.tool.clone()
    };
    let mut body = div()
        .flex_1()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(6.0))
                        .child(view.record_control_in_wrapper(
                            format!("session-audit-tool-{}", row.id),
                            div().flex_1().min_w(px(72.0)),
                            div()
                                .w_full()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(12.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .font_family(crate::theme::mono_font_family())
                                .text_color(rgb(theme.text))
                                .child(tool),
                        ))
                        .child(status_pill(row_status_label(row), tone, theme).flex_none())
                        .child(faint(format!("{} ms", row.duration_ms), theme).flex_none()),
                )
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.0))
                        .child(faint(time_label, theme).flex_none())
                        .when(!row.decision.is_empty(), |d| {
                            d.child(
                                faint(format!("decision={}", row.decision), theme)
                                    .flex_none(),
                            )
                        }),
                ),
        )
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .flex_wrap()
                .items_center()
                .gap(px(6.0))
                .child(faint(format!("id {}", row.id), theme))
                .child(faint(
                    format!(
                        "Key {}",
                        if row.key_name.is_empty() {
                            if row.key_id.is_empty() {
                                "—"
                            } else {
                                &row.key_id
                            }
                        } else {
                            &row.key_name
                        }
                    ),
                    theme,
                ))
                .child(faint(
                    format!(
                        "会话 {}",
                        if row.browser_session_id.is_empty() {
                            "—"
                        } else {
                            &row.browser_session_id
                        }
                    ),
                    theme,
                ))
                .when(!row.remote_addr.is_empty(), |d| {
                    d.child(faint(format!("远端 {}", row.remote_addr), theme))
                })
                .when(
                    !row.transport_mode.is_empty() || !row.protocol_version.is_empty(),
                    |d| {
                        d.child(faint(
                            format!(
                                "协议 {} / {}",
                                if row.transport_mode.is_empty() {
                                    "—"
                                } else {
                                    &row.transport_mode
                                },
                                if row.protocol_version.is_empty() {
                                    "—"
                                } else {
                                    &row.protocol_version
                                }
                            ),
                            theme,
                        ))
                    },
                ),
        )
        .when(!row.error_code.is_empty(), |d| {
            d.child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .text_size(px(10.5))
                    .font_family(crate::theme::mono_font_family())
                    .text_color(rgb(theme.danger))
                    .truncate()
                    .child(format!("error_code={}", row.error_code)),
            )
        })
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .p(px(6.0))
                .bg(rgb(theme.mono_bg))
                .rounded(px(6.0))
                .text_size(px(10.0))
                .font_family(crate::theme::mono_font_family())
                .text_color(rgb(theme.text_muted))
                .child(format!(
                    "params: {}",
                    if row.params_redacted.is_empty() {
                        "{}"
                    } else {
                        &row.params_redacted
                    }
                )),
        )
        .when(!row.result_summary.is_empty(), |d| {
            d.child(
                faint(format!("result: {}", row.result_summary), theme)
                    .w_full()
                    .min_w(px(0.0)),
            )
        });
    if row.has_screenshot() {
        body = body.child(view.record_control_flex_none(
            "session-audit-shot",
            secondary_button("session-audit-shot", "加载截图预览", theme)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.audit_screenshot(cx, &shot_id);
                })),
        ));
    }
    if let Some(message) = model.audit.screenshot_error_for(&row.screenshot_id) {
        body = body.child(view.record_control_in_wrapper(
            "session-audit-shot-error",
            div().w_full().min_w(px(0.0)).flex().flex_col(),
            error_box(message, theme).w_full().min_w(px(0.0)),
        ));
    }
    div()
        .w_full()
        .min_w(px(0.0))
        .p(px(10.0))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(9.0))
        .flex()
        .flex_row()
        .items_start()
        .gap(px(10.0))
        .child(
            div()
                .flex_none()
                .w(px(12.0))
                .self_stretch()
                .flex()
                .flex_col()
                .items_center()
                .gap(px(4.0))
                .child(
                    div()
                        .w(px(8.0))
                        .h(px(8.0))
                        .flex_none()
                        .rounded(px(999.0))
                        .bg(rgb(fg)),
                )
                .child(
                    div()
                        .w(px(2.0))
                        .flex_1()
                        .min_h(px(16.0))
                        .bg(rgb(theme.border)),
                ),
        )
        .child(body)
}

fn format_rfc3339_from_unix(secs: i64) -> String {
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    format!(
        "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}Z",
        if m <= 2 { y + 1 } else { y },
        m,
        d,
        rem / 3600,
        (rem % 3600) / 60,
        rem % 60
    )
}

fn render_info_card(
    sess: &crate::model::SessionRecord,
    key_name: &str,
    offset: i64,
    now_unix: i64,
    theme: &Theme,
) -> impl IntoElement {
    let source = if !sess.space_name.is_empty() {
        sess.space_name.clone()
    } else if !sess.profile.is_empty() {
        sess.profile.clone()
    } else {
        "—".to_string()
    };
    let created = ov::format_local_hms(&sess.created_at, offset);
    let updated = ov::format_local_hms(&sess.updated_at, offset);
    let duration = format_duration(&sess.created_at, None, now_unix);
    card_bg(theme)
        .w_full()
        .min_w(px(0.0))
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(3.0))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(subheading("会话信息", theme))
                .child(faint("固定可见", theme)),
        )
        .child(div().w_full().h(px(1.0)).bg(rgb(theme.border)).my(px(2.0)))
        .child(detail_row("会话 ID", sess.id.clone(), true, theme))
        .child(detail_row(
            "状态",
            format!(
                "{} · {}",
                session_status_label(sess),
                if sess.ownership.is_empty() {
                    "—"
                } else {
                    &sess.ownership
                }
            ),
            false,
            theme,
        ))
        .child(detail_row(
            "接入 Key",
            if key_name.is_empty() {
                "—".into()
            } else {
                key_name.to_string()
            },
            false,
            theme,
        ))
        .child(detail_row("来源", source, true, theme))
        .child(detail_row(
            "快照",
            if sess.snapshot_id.is_empty() {
                "—".into()
            } else {
                ov::short_token(&sess.snapshot_id)
            },
            true,
            theme,
        ))
        .child(detail_row(
            "创建时间",
            format!("{created} · 已持续 {duration}"),
            true,
            theme,
        ))
        .child(detail_row(
            "最近活动",
            format!("{updated} · Profile {}", if sess.profile.is_empty() { "—" } else { &sess.profile }),
            true,
            theme,
        ))
}

fn render_preview_card(
    view: &AppView,
    model: &AppModel,
    sess: &crate::model::SessionRecord,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let url = sess.current_url.clone();
    let display_url = if url.is_empty() {
        "未记录当前页面 URL".to_string()
    } else {
        url.clone()
    };
    let shot_id = model
        .sessions
        .audit_rows
        .iter()
        .find(|r| r.has_screenshot())
        .map(|r| r.screenshot_id.clone());
    let copy_url = url.clone();
    let open_url = url.clone();
    let mut preview = card_bg(theme)
        .w_full()
        .min_w(px(0.0))
        .p(px(10.0))
        .flex()
        .flex_col()
        .gap(px(5.0))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(6.0))
                .child(subheading("页面预览", theme))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(5.0))
                        .child(view.record_control_flex_none(
                            "session-copy-url",
                            action_button(
                                "session-copy-url",
                                "⧉",
                                "复制",
                                ActionStyle::NeutralOutline,
                                !url.is_empty(),
                                "复制页面 URL",
                                theme,
                            )
                            .on_click(cx.listener(move |view, _, _, cx| {
                                view.copy_session_url(cx, &copy_url);
                            })),
                        ))
                        .child(view.record_control_flex_none(
                            "session-open-url",
                            action_button(
                                "session-open-url",
                                "↗",
                                "打开",
                                ActionStyle::NeutralOutline,
                                !url.is_empty(),
                                "在默认浏览器打开页面",
                                theme,
                            )
                            .on_click(cx.listener(move |view, _, _, cx| {
                                if !open_url.is_empty() {
                                    cx.open_url(&open_url);
                                    view.model.borrow_mut().note_clipboard(format!(
                                        "已在浏览器打开页面：{open_url}"
                                    ));
                                    cx.notify();
                                }
                            })),
                        )),
                ),
        );
    if let Some(shot) = &model.audit.screenshot {
        preview = preview
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .border_1()
                    .border_color(rgb(theme.border))
                    .rounded(px(8.0))
                    .overflow_hidden()
                    .child(gpui::img(shot.path.clone()).max_w(px(276.0))),
            );
    } else {
        preview = preview
            .child(
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .h(px(84.0))
                    .p(px(8.0))
                    .bg(rgb(theme.surface_alt))
                    .border_1()
                    .border_color(rgb(theme.border))
                    .rounded(px(8.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .justify_center()
                    .gap(px(4.0))
                    .child(faint("仅临时预览 · 未持久化保存", theme))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_family(crate::theme::mono_font_family())
                            .text_color(rgb(theme.text_muted))
                            .truncate()
                            .child(ov::url_host(&sess.current_url)),
                    ),
            );
        if let Some(shot_id) = shot_id {
            preview = preview.child(view.record_control_flex_none(
                "session-load-shot",
                action_button(
                    "session-load-shot",
                    "▣",
                    "加载快照",
                    ActionStyle::NeutralOutline,
                    true,
                    "加载快照预览",
                    theme,
                )
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.audit_screenshot(cx, &shot_id);
                })),
            ));
        }
    }
    preview.child(
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .child(
                div()
                    .flex_1()
                    .min_w(px(0.0))
                    .truncate()
                    .text_size(px(10.0))
                    .font_family(crate::theme::mono_font_family())
                    .text_color(rgb(theme.text_muted))
                    .child(display_url),
            ),
    )
}

pub(crate) fn render(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
    window_width: f32,
) -> impl IntoElement {
    let sessions = &model.sessions;
    let offset = model.utc_offset_seconds();
    let now_unix = model.now_unix();
    let narrow = window_width < 760.0;
    let right_width = if window_width >= 1000.0 { 300.0 } else { 240.0 };
    let session = sessions.selected_session.clone().or_else(|| {
        sessions
            .selected_session_id
            .as_deref()
            .and_then(|id| sessions.sessions.iter().find(|s| s.id == id).cloned())
    });
    let title = model.session_detail_title();
    let mut root = div()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .w_full()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .overflow_hidden()
        .relative();

    // ---- Compact 56px header: light back nav, title + status, updated time + refresh ----
    let offset_for_hms = offset;
    let updated_hms = session
        .as_ref()
        .map(|s| ov::format_local_hms(&s.updated_at, offset_for_hms))
        .unwrap_or_else(|| "--:--:--".to_string());
    let session_short = session
        .as_ref()
        .map(|s| ov::short_token(&s.id))
        .unwrap_or_else(|| "—".to_string());
    let status_pill_el = session.as_ref().map(|s| {
        status_pill(
            session_status_label(s),
            ov::session_tone(s),
            theme,
        )
    });
    let header = div()
        .id("session-detail-header")
        .h(px(56.0))
        .flex_none()
        .w_full()
        .min_w(px(0.0))
        .px(px(2.0))
        .border_b_1()
        .border_color(rgb(theme.border))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(10.0))
        .child(view.record_control_flex_none(
            "session-back",
            div()
                .id("session-back")
                .flex_none()
                .px(px(4.0))
                .py(px(4.0))
                .rounded(px(6.0))
                .text_size(px(12.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.accent))
                .cursor_pointer()
                .on_click(cx.listener(|view, _, _, cx| view.close_session_detail(cx)))
                .child("‹ 活动历史"),
        ))
        .child(
            div()
                .flex_none()
                .w(px(1.0))
                .h(px(18.0))
                .bg(rgb(theme.border)),
        )
        .child(
            div()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(16.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme.text))
                .child(title.clone()),
        )
        .when_some(status_pill_el, |el, pill| el.child(pill.flex_none()))
        .child(faint(format!("会话 {session_short}"), theme).flex_none())
        .child(view.record_control_flex_none(
            "session-refresh",
            icon_button("session-refresh", "↻", "刷新会话详情", theme)
                .on_click(cx.listener(|view, _, _, cx| view.refresh_session_detail(cx))),
        ))
        .child(div().flex_1().min_w(px(0.0)))
        .child(
            faint(format!("更新于 {updated_hms}"), theme)
                .flex_none()
                .whitespace_nowrap(),
        );
    root = root.child(view.record_control_in_wrapper(
        "session-detail-header",
        div().w_full().min_w(px(0.0)).flex_none().flex().flex_col(),
        header,
    ));

    if let Some(err) = &sessions.error {
        root = root.child(error_box(err, theme).w_full().min_w(px(0.0)).flex_none());
    }

    let Some(sess) = session else {
        root = root.child(
            card_bg(theme)
                .p(px(18.0))
                .child(muted("未找到会话详情；请返回会话列表重新选择。", theme)),
        );
        return root;
    };

    let sid = sess.id.clone();
    let key_name = model
        .keys
        .keys
        .iter()
        .find(|k| k.id == sess.key_id)
        .map(|k| k.name.clone())
        .unwrap_or_else(|| {
            if sess.key_id.is_empty() {
                "—".to_string()
            } else {
                ov::short_token(&sess.key_id)
            }
        });
    let terminal = sess.is_terminal();
    let in_flight = session_in_flight_count(model, &sess.id);
    let pending = sessions
        .pending_approvals()
        .into_iter()
        .find(|a| a.session_id == sess.id)
        .cloned();

    // ---- 44px session action bar ----
    let mut action_bar = div()
        .id("session-action-bar")
        .h(px(44.0))
        .flex_none()
        .w_full()
        .min_w(px(0.0))
        .px(px(10.0))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(9.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0));
    if !narrow {
        action_bar = action_bar.child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(11.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.text))
                .child(format!("浏览器任务 · {key_name}")),
        );
    }
    if let Some(a) = &pending {
        let aid = a.id.clone();
        let remaining = crate::model::parse_rfc3339_utc(&a.expires_at)
            .map(|e| (e - now_unix).max(0))
            .unwrap_or(0);
        let countdown = if remaining == 0 {
            "已过期".to_string()
        } else {
            format_remaining(remaining)
        };
        action_bar = action_bar.child(view.record_control_flex_none(
            format!("approval-open-{}", a.id),
            div()
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(5.0))
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(3.0))
                        .rounded(px(6.0))
                        .bg(rgb(theme.approval_bg))
                        .border_1()
                        .border_color(rgb(theme.approval_border))
                        .text_size(px(10.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.approval_title))
                        .child(format!("待授权 · {countdown}")),
                )
                .child(
                    approval_primary_button(named_id("approval-open-btn", &a.id), "审核授权", theme)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.approval_open(cx, &aid);
                        })),
                ),
        ));
    }
    if narrow {
        action_bar = action_bar.child(div().flex_1().min_w(px(0.0)));
    }
    action_bar = action_bar.child(view.record_control_flex_none(
        "session-in-flight-count",
        faint(format!("{in_flight} 个在途调用"), theme)
            .flex_none()
            .whitespace_nowrap(),
    ));
    let cancel_enabled = !terminal && in_flight > 0;
    let cancel_label = if terminal {
        "取消在途调用"
    } else if in_flight == 0 {
        "无在途调用"
    } else {
        "取消在途调用"
    };
    let cancel_tip = if terminal {
        "会话已结束，无法取消"
    } else if in_flight == 0 {
        "无在途调用"
    } else {
        "取消在途调用"
    };
    let sid_cancel = sid.clone();
    action_bar = action_bar.child(view.record_control_flex_none(
        "session-cancel",
        action_button(
            "session-cancel",
            "⊘",
            cancel_label,
            ActionStyle::WarningOutline,
            cancel_enabled,
            cancel_tip,
            theme,
        )
        .when(cancel_enabled, |b| {
            b.on_click(cx.listener(move |view, _, _, cx| {
                view.session_cancel(cx, &sid_cancel);
            }))
        }),
    ));
    if !terminal {
        let sid_close = sid.clone();
        action_bar = action_bar.child(view.record_control_flex_none(
            "session-close",
            action_button(
                "session-close",
                "⏻",
                "关闭会话",
                ActionStyle::NeutralOutline,
                true,
                "关闭会话（需二次确认）",
                theme,
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.session_close(cx, &sid_close);
            })),
        ));
    } else {
        let sid_recover = sid.clone();
        action_bar = action_bar.child(view.record_control_flex_none(
            "session-recover",
            action_button(
                "session-recover",
                "▶",
                "恢复会话",
                ActionStyle::Primary,
                true,
                "恢复会话（需二次确认）",
                theme,
            )
            .on_click(cx.listener(move |view, _, _, cx| {
                view.session_recover(cx, &sid_recover);
            })),
        ));
    }
    root = root.child(view.record_control_in_wrapper(
        "session-action-bar",
        div().w_full().min_w(px(0.0)).flex_none().flex().flex_col(),
        action_bar,
    ));

    // ---- Narrow-window compact context summary ----
    if narrow {
        let summary_text = format!(
            "{} · {} · {}",
            ov::short_token(&sess.id),
            session_status_label(&sess),
            if key_name.is_empty() { "—" } else { &key_name }
        );
        let summary_bar = div()
                .id("session-context-summary")
                .h(px(34.0))
                .flex_none()
                .w_full()
                .min_w(px(0.0))
                .px(px(10.0))
                .bg(rgb(theme.surface))
                .border_1()
                .border_color(rgb(theme.border))
                .rounded(px(8.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(6.0))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .truncate()
                        .text_size(px(10.5))
                        .text_color(rgb(theme.text_muted))
                        .child(summary_text),
                )
                .child(view.record_control_flex_none(
                    "session-info-open",
                    action_button(
                        "session-info-open",
                        "ⓘ",
                        "会话信息",
                        ActionStyle::NeutralOutline,
                        true,
                        "查看会话信息",
                        theme,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.session_open_overlay(cx, SessionOverlay::Info)
                    })),
                ))
                .child(view.record_control_flex_none(
                    "session-preview-open",
                    action_button(
                        "session-preview-open",
                        "▣",
                        "页面预览",
                        ActionStyle::NeutralOutline,
                        true,
                        "查看页面预览",
                        theme,
                    )
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.session_open_overlay(cx, SessionOverlay::Preview)
                    })),
                ));
        root = root.child(view.record_control_in_wrapper(
            "session-context-summary",
            div().w_full().min_w(px(0.0)).flex_none().flex().flex_col(),
            summary_bar,
        ));
    }

    // ---- Four equal-width tabs with active underline + count badges ----
    let tool_count = sessions
        .audit_rows
        .iter()
        .filter(|r| SessionDetailTab::Tools.matches(r))
        .count();
    let page_count = sessions
        .audit_rows
        .iter()
        .filter(|r| SessionDetailTab::Pages.matches(r))
        .count();
    let mut tabs = div()
        .id("session-tabs")
        .h(px(44.0))
        .flex_none()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_stretch()
        .border_b_1()
        .border_color(rgb(theme.border));
    for tab in SessionDetailTab::ALL {
        let selected = sessions.detail_tab == tab;
        let badge = match tab {
            SessionDetailTab::Tools => Some(tool_count),
            SessionDetailTab::Pages => Some(page_count),
            SessionDetailTab::Timeline | SessionDetailTab::Audit => None,
        };
        let mut inner = div()
            .id(format!("session-tab-{}", tab.id()))
            .w_full()
            .h(px(44.0))
            .flex()
            .flex_col()
            .cursor_pointer()
            .on_click(cx.listener(move |view, _, _, cx| view.set_detail_tab(cx, tab)))
            .child(
                div()
                    .flex_1()
                    .min_h(px(0.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_center()
                    .gap(px(5.0))
                    .child(
                        div()
                            .text_size(px(11.5))
                            .font_weight(if selected {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(rgb(if selected {
                                theme.accent
                            } else {
                                theme.text_muted
                            }))
                            .child(tab.label()),
                    )
                    .when_some(badge, |el, count| {
                        el.child(view.record_control_in_wrapper(
                            format!("session-tab-badge-{}", tab.id()),
                            div().flex_none(),
                            div()
                                .px(px(5.0))
                                .py(px(1.0))
                                .rounded(px(999.0))
                                .bg(rgb(if selected {
                                    theme.accent_soft
                                } else {
                                    theme.surface_alt
                                }))
                                .text_size(px(9.5))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(if selected {
                                    theme.accent
                                } else {
                                    theme.text_muted
                                }))
                                .child(count.to_string()),
                        ))
                    }),
            )
            .child(view.record_control_flex_none(
                format!("session-tab-underline-{}", tab.id()),
                div()
                    .h(px(2.0))
                    .w_full()
                    .bg(rgb(if selected { theme.accent } else { theme.bg })),
            ));
        if tab == SessionDetailTab::Timeline && selected {
            inner = inner.child(div().h(px(0.0)));
        }
        tabs = tabs.child(view.record_control_in_wrapper(
            format!("session-tab-{}", tab.id()),
            div().flex_1().min_w(px(0.0)).flex().flex_col(),
            inner,
        ));
    }
    root = root.child(view.record_control_in_wrapper(
        "session-tabs",
        div().w_full().min_w(px(0.0)).flex_none().flex().flex_col(),
        tabs,
    ));

    // ---- Fixed-viewport body: left scrollable content + fixed right column ----
    let filtered: Vec<_> = sessions
        .audit_rows
        .iter()
        .filter(|r| sessions.detail_tab.matches(r))
        .cloned()
        .collect();
    let mut left_content = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(1.0))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .child(subheading(sessions.detail_tab.label(), theme))
                .child(faint(
                    format!("{} 条记录 · 左侧内容区滚动", filtered.len()),
                    theme,
                )),
        );
    if filtered.is_empty() {
        left_content = left_content.child(
            card_bg(theme)
                .p(px(16.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(muted(
                    match sessions.detail_tab {
                        SessionDetailTab::Tools => "暂无工具调用记录。",
                        SessionDetailTab::Pages => "暂无页面与快照操作记录。",
                        SessionDetailTab::Audit => "暂无审计记录。",
                        SessionDetailTab::Timeline => "暂无活动记录。",
                    },
                    theme,
                ))
                .child(faint("调用 session_* 或工具后，事件与审计刷新会显示在这里。", theme)),
        );
    }
    for row in &filtered {
        left_content =
            left_content.child(render_audit_item(view, model, row, offset, theme, cx));
    }
    let left_scroll = div()
        .id("session-detail-scroll")
        .w_full()
        .min_w(px(0.0))
        .flex_1()
        .min_h(px(0.0))
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .pr(px(4.0))
        .track_scroll(&view.session_detail_scroll)
        .child(left_content);
    let left_panel = view.record_control_in_wrapper(
        "session-detail-content",
        div()
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(0.0))
            .flex()
            .flex_col()
            .overflow_hidden(),
        left_scroll,
    );
    let mut main = div()
        .flex_1()
        .min_h(px(0.0))
        .min_w(px(0.0))
        .w_full()
        .flex()
        .flex_row()
        .gap(px(12.0))
        .overflow_hidden()
        .child(left_panel);
    if !narrow {
        let info = render_info_card(&sess, &key_name, offset, now_unix, theme);
        let preview = render_preview_card(view, model, &sess, theme, cx);
        let right_panel = div()
                .id("session-right-panel")
                .w(px(right_width))
                .flex_none()
                .min_h(px(0.0))
                .flex()
                .flex_col()
                .gap(px(10.0))
                .child(view.record_control_in_wrapper(
                    "session-info-card",
                    div().w_full().min_w(px(0.0)).flex().flex_col(),
                    info,
                ))
                .child(view.record_control_in_wrapper(
                    "session-preview-card",
                    div().w_full().min_w(px(0.0)).flex().flex_col(),
                    preview,
                ));
        main = main.child(view.record_control_in_wrapper(
            "session-right-panel",
            div().w(px(right_width)).flex_none().min_h(px(0.0)).flex().flex_col(),
            right_panel,
        ));
    }
    root = root.child(main);

    // ---- Confirmation modal for close/recover (secondary confirmation) ----
    if let Some(action) = view.session_confirm {
        let (title_text, body_text, confirm_id, confirm_label) = match action {
            SessionConfirmAction::Close => (
                "确认关闭会话？",
                "关闭后将终止该会话并拒绝后续 Agent 调用。",
                "session-close-confirm",
                "确认关闭",
            ),
            SessionConfirmAction::Recover => (
                "确认恢复会话？",
                "恢复后将重新允许 Agent 继续调用该会话。",
                "session-recover-confirm",
                "确认恢复",
            ),
        };
        let confirm_sid = sid.clone();
        let dialog = div()
            .w(px(360.0))
            .max_w(px(420.0))
            .p(px(16.0))
            .bg(rgb(theme.surface))
            .border_1()
            .border_color(rgb(theme.border_strong))
            .rounded(px(12.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(subheading(title_text, theme))
            .child(muted(body_text, theme))
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row()
                    .justify_end()
                    .gap(px(8.0))
                    .child(view.record_control_flex_none(
                        "session-confirm-cancel",
                        secondary_button("session-confirm-cancel", "取消", theme)
                            .on_click(cx.listener(|view, _, _, cx| {
                                view.session_confirm_cancel(cx)
                            })),
                    ))
                    .child(view.record_control_flex_none(
                        confirm_id,
                        match action {
                            SessionConfirmAction::Close => secondary_button(
                                confirm_id,
                                confirm_label,
                                theme,
                            )
                            .bg(rgb(theme.danger))
                            .text_color(rgb(0xffffff))
                            .border_color(rgb(theme.danger)),
                            SessionConfirmAction::Recover => {
                                approval_primary_button(confirm_id, confirm_label, theme)
                            }
                        }
                        .on_click(cx.listener(move |view, _, _, cx| match action {
                            SessionConfirmAction::Close => {
                                view.session_close_confirm(cx, &confirm_sid)
                            }
                            SessionConfirmAction::Recover => {
                                view.session_recover_confirm(cx, &confirm_sid)
                            }
                        })),
                    )),
            );
        root = root.child(
            div()
                .id("session-confirm-backdrop")
                .absolute()
                .inset_0()
                .occlude()
                .bg(super::overlay(theme))
                .flex()
                .items_center()
                .justify_center()
                .child(view.record_control_in_wrapper(
                    "session-confirm-dialog",
                    div().flex().items_center().justify_center(),
                    dialog,
                )),
        );
    }

    // ---- Narrow-window info/preview overlay (preserves left scroll) ----
    if narrow {
        if let Some(overlay) = view.session_overlay {
            let (title_text, overlay_id, card) = match overlay {
                SessionOverlay::Info => (
                    "会话信息",
                    "session-info-overlay",
                    render_info_card(&sess, &key_name, offset, now_unix, theme)
                        .into_any_element(),
                ),
                SessionOverlay::Preview => (
                    "页面预览",
                    "session-preview-overlay",
                    render_preview_card(view, model, &sess, theme, cx).into_any_element(),
                ),
            };
            let overlay_panel = div()
                .w(px(380.0))
                .max_w(px(460.0))
                .p(px(12.0))
                .bg(rgb(theme.surface))
                .border_1()
                .border_color(rgb(theme.border_strong))
                .rounded(px(12.0))
                .flex()
                .flex_col()
                .gap(px(8.0))
                .child(
                    div()
                        .w_full()
                        .flex()
                        .flex_row()
                        .items_center()
                        .justify_between()
                        .child(subheading(title_text, theme))
                        .child(view.record_control_flex_none(
                            "session-overlay-close",
                            icon_button("session-overlay-close", "×", "关闭", theme)
                                .on_click(cx.listener(|view, _, _, cx| {
                                    view.session_close_overlay(cx)
                                })),
                        )),
                )
                .child(card);
            root = root.child(
                div()
                    .id("session-context-overlay-backdrop")
                    .absolute()
                    .inset_0()
                    .occlude()
                    .bg(super::overlay(theme))
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(view.record_control_in_wrapper(
                        overlay_id,
                        div().flex().items_center().justify_center(),
                        overlay_panel,
                    )),
            );
        }
    }

    root
}
