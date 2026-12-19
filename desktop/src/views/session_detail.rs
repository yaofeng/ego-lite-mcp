//! Session detail sub-page (scheme 1, design image 4 background): back button,
//! title + status, summary strip with approval countdown, four tabs and a
//! right-hand info/page preview column.

use gpui::{Context, FontWeight, IntoElement, div, prelude::*, px, rgb};

use super::{
    approval_primary_button, card_bg, danger_button, error_box, faint, format_remaining,
    info_box, muted, named_id, secondary_button, status_pill, subheading,
};
use crate::app::AppView;
use crate::model::overview as ov;
use crate::model::{AppModel, SessionDetailTab};
use crate::theme::Theme;

fn url_without_query(url: &str) -> String {
    url.split(['?', '#']).next().unwrap_or(url).to_string()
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

fn detail_row(
    label: &str,
    value: String,
    mono: bool,
    theme: &Theme,
) -> impl IntoElement {
    div()
        .flex()
        .flex_row()
        .items_start()
        .justify_between()
        .gap(px(8.0))
        .child(faint(label, theme).flex_none())
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .text_right()
                .text_size(px(11.0))
                .text_color(rgb(theme.text))
                .font_weight(FontWeight::MEDIUM)
                .when(mono, |d| d.font_family(crate::theme::mono_font_family()))
                .truncate()
                .child(value),
        )
}

pub(crate) fn render(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let sessions = &model.sessions;
    let now_unix = model.now_unix();
    let session = sessions.selected_session.clone().or_else(|| {
        sessions
            .selected_session_id
            .as_deref()
            .and_then(|id| sessions.sessions.iter().find(|s| s.id == id).cloned())
    });
    let title = model.session_detail_title();
    let mut content = div().flex().flex_col().gap(px(14.0)).w_full();

    // ---- 84px title bar with back button ----
    let title_bar = div()
        .h(px(84.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(12.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(12.0))
                .child(view.record_control_flex_none(
                    "session-back",
                    div()
                        .id("session-back")
                        .flex_none()
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(px(8.0))
                        .border_1()
                        .border_color(rgb(theme.border))
                        .bg(rgb(theme.surface))
                        .text_size(px(12.0))
                        .text_color(rgb(theme.text))
                        .cursor_pointer()
                        .on_click(cx.listener(|view, _, _, cx| view.close_session_detail(cx)))
                        .child("← 返回"),
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(9.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(17.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text))
                                .child(title.clone()),
                        )
                        .when_some(session.as_ref(), |el, s| {
                            el.child(
                                status_pill(
                                    if s.is_waiting_user() {
                                        "等待授权"
                                    } else {
                                        ov::session_state_label(s)
                                    },
                                    ov::session_tone(s),
                                    theme,
                                )
                                .flex_none(),
                            )
                        }),
                ),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    view.record_control_flex_none(
                        "session-refresh",
                        secondary_button("session-refresh", "刷新", theme)
                            .flex_none()
                            .on_click(cx.listener(|view, _, _, cx| view.refresh_session_detail(cx))),
                    ),
                ),
        );
    content = content.child(title_bar);

    if let Some(err) = &sessions.error {
        content = content.child(error_box(err, theme));
    }
    if let Some(ok) = &sessions.last_result {
        content = content.child(info_box(ok, theme));
    }

    let Some(sess) = session else {
        content = content.child(
            card_bg(theme)
                .p(px(18.0))
                .child(muted("未找到会话详情；请返回会话列表重新选择。", theme)),
        );
        return content;
    };

    // Pending approval for this session (if any).
    let pending = sessions
        .pending_approvals()
        .into_iter()
        .find(|a| a.session_id == sess.id)
        .cloned();

    // ---- Summary strip (100px) ----
    let calls = sessions.audit_total.unwrap_or(sessions.audit_rows.len());
    let duration = format_duration(&sess.created_at, sess.closed_at.as_deref(), now_unix);
    let key_name = model
        .keys
        .keys
        .iter()
        .find(|k| k.id == sess.key_id)
        .map(|k| k.name.clone())
        .unwrap_or_else(|| sess.key_id.clone());
    let mut summary = div()
        .w_full()
        .min_h(px(100.0))
        .p(px(16.0))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(14.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(18.0))
        .child(
            div()
                .flex_1()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(10.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w(px(0.0))
                                .truncate()
                                .text_size(px(16.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(theme.text))
                                .child(title.clone()),
                        )
                        .child(faint(format!("会话 {}", sess.id), theme).flex_none()),
                )
                .child(
                    div()
                        .flex()
                        .flex_row()
                        .flex_wrap()
                        .gap(px(16.0))
                        .child(faint(format!("已持续 {}", duration), theme))
                        .child(faint(format!("调用次数 {calls}"), theme))
                        .child(faint(format!("Profile {}", if sess.profile.is_empty() { "—" } else { &sess.profile }), theme))
                        .child(faint("参数与结果已脱敏展示", theme)),
                ),
        );
    if let Some(a) = &pending {
        let aid = a.id.clone();
        let remaining = crate::model::parse_rfc3339_utc(&a.expires_at)
            .map(|e| (e - now_unix).max(0))
            .unwrap_or(0);
        summary = summary.child(
            div()
                .w(px(250.0))
                .flex_none()
                .p(px(12.0))
                .bg(rgb(theme.approval_bg))
                .border_1()
                .border_color(rgb(theme.approval_border))
                .rounded(px(12.0))
                .flex()
                .flex_row()
                .items_center()
                .justify_between()
                .gap(px(10.0))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(rgb(theme.approval_title))
                                .child("待处理授权恢复"),
                        )
                        .child(
                            div()
                                .text_size(px(15.0))
                                .font_weight(FontWeight::BOLD)
                                .text_color(rgb(if remaining == 0 { theme.danger } else { theme.approval_title }))
                                .child(if remaining == 0 {
                                    "已过期".to_string()
                                } else {
                                    format!("{} 后失效", format_remaining(remaining))
                                }),
                        ),
                )
                .child(
                    approval_primary_button(named_id("approval-open", &a.id), "审核授权", theme)
                        .on_click(cx.listener(move |view, _, _, cx| {
                            view.approval_open(cx, &aid);
                        })),
                ),
        );
    } else {
        summary = summary.child(
            div()
                .w(px(220.0))
                .flex_none()
                .flex()
                .flex_col()
                .gap(px(3.0))
                .child(faint("当前状态", theme))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.text))
                        .child(format!(
                            "state={} · ownership={}",
                            sess.state_label(),
                            if sess.ownership.is_empty() { "—" } else { &sess.ownership }
                        )),
                )
                .child(faint(
                    format!("fresh_read_required={}", sess.fresh_read_required),
                    theme,
                )),
        );
    }
    content = content.child(summary);

    if let Some(notice) = sess.waiting_detail_notice() {
        content = content.child(info_box(notice, theme));
    }

    // ---- Tabs + rows (left) + info column (right) ----
    let mut tabs = div().flex().flex_row().items_center().gap(px(6.0));
    for tab in SessionDetailTab::ALL {
        let selected = sessions.detail_tab == tab;
        let (fg, bg, border) = if selected {
            (theme.accent, theme.accent_soft, theme.accent)
        } else {
            (theme.text_muted, theme.surface, theme.border)
        };
        tabs = tabs.child(view.record_control(
            format!("session-tab-{}", tab.id()),
            div()
                .id(format!("session-tab-{}", tab.id()))
                .px(px(12.0))
                .py(px(7.0))
                .bg(rgb(bg))
                .text_color(rgb(fg))
                .border_1()
                .border_color(rgb(border))
                .rounded(px(8.0))
                .text_size(px(11.5))
                .font_weight(if selected {
                    FontWeight::SEMIBOLD
                } else {
                    FontWeight::MEDIUM
                })
                .cursor_pointer()
                .on_click(cx.listener(move |view, _, _, cx| view.set_detail_tab(cx, tab)))
                .child(format!(
                    "{} {}",
                    tab.label(),
                    sessions.audit_rows.iter().filter(|r| tab.matches(r)).count()
                )),
        ));
    }

    let filtered: Vec<_> = sessions
        .audit_rows
        .iter()
        .filter(|r| sessions.detail_tab.matches(r))
        .cloned()
        .collect();
    let mut rows_panel = div()
        .flex_col()
        .gap(px(8.0))
        .child(tabs);
    if filtered.is_empty() {
        rows_panel = rows_panel.child(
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
        let shot_id = row.screenshot_id.clone();
        let tone = if row.decision == "deny" || row.result_status == "denied" {
            crate::model::StatusTone::Danger
        } else if row.result_status == "success" {
            crate::model::StatusTone::Success
        } else if row.result_status == "error" || row.result_status == "timeout" || row.result_status == "interrupted_unknown" {
            crate::model::StatusTone::Danger
        } else {
            crate::model::StatusTone::Warning
        };
        let mut r = card_bg(theme)
            .p(px(11.0))
            .flex()
            .flex_col()
            .gap(px(5.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(0.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .min_w(px(0.0))
                                    .truncate()
                                    .text_size(px(12.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .font_family(crate::theme::mono_font_family())
                                    .text_color(rgb(theme.text))
                                    .child(if row.tool.is_empty() {
                                        row.mcp_method.clone()
                                    } else {
                                        row.tool.clone()
                                    }),
                            )
                            .child(
                                status_pill(
                                    if row.result_status.is_empty() { "—" } else { &row.result_status },
                                    tone,
                                    theme,
                                )
                                .flex_none(),
                            )
                            .child(
                                faint(format!("decision={}", if row.decision.is_empty() { "—" } else { &row.decision }), theme)
                                    .flex_none(),
                            ),
                    )
                    .child(faint(format!("{} ms", row.duration_ms), theme).flex_none()),
            );
        if !row.error_code.is_empty() {
            r = r.child(
                div()
                    .text_size(px(11.0))
                    .text_color(rgb(theme.danger))
                    .child(format!("error_code={}", row.error_code)),
            );
        }
        r = r.child(
            div()
                .p(px(7.0))
                .bg(rgb(theme.mono_bg))
                .rounded(px(7.0))
                .text_size(px(10.5))
                .font_family(crate::theme::mono_font_family())
                .text_color(rgb(theme.text_muted))
                .child(format!(
                    "params: {}",
                    if row.params_redacted.is_empty() { "{}" } else { &row.params_redacted }
                )),
        );
        if !row.result_summary.is_empty() {
            r = r.child(faint(format!("result: {}", row.result_summary), theme));
        }
        if row.has_screenshot() {
            r = r.child(
                secondary_button("session-audit-shot", "加载截图预览", theme)
                    .on_click(cx.listener(move |view, _, _, cx| {
                        view.audit_screenshot(cx, &shot_id)
                    })),
            );
        }
        rows_panel = rows_panel.child(r);
    }

    // Right info column.
    let current_page = url_without_query(if sess.current_url.is_empty() {
        "—"
    } else {
        &sess.current_url
    });
    let info_card = card_bg(theme)
        .flex()
        .flex_col()
        .gap(px(9.0))
        .p(px(14.0))
        .child(subheading("会话信息", theme))
        .child(detail_row("浏览器会话", sess.id.clone(), true, theme))
        .child(detail_row(
            "Space",
            if sess.space_name.is_empty() {
                if sess.space_id.is_empty() { "—".into() } else { sess.space_id.clone() }
            } else {
                sess.space_name.clone()
            },
            true,
            theme,
        ))
        .child(detail_row("Profile", if sess.profile.is_empty() { "—".into() } else { sess.profile.clone() }, false, theme))
        .child(detail_row("接入 Key", if key_name.is_empty() { "—".into() } else { key_name }, false, theme))
        .child(detail_row("当前页面", current_page, false, theme))
        .child(detail_row(
            "快照",
            if sess.snapshot_id.is_empty() { "—".into() } else { ov::short_token(&sess.snapshot_id) },
            true,
            theme,
        ));
    let mut preview = card_bg(theme)
        .flex()
        .flex_col()
        .gap(px(8.0))
        .p(px(14.0))
        .child(subheading("页面预览", theme));
    if let Some(shot) = &model.audit.screenshot {
        preview = preview
            .child(info_box(
                &format!("截图 {} · {} 字节", shot.id, shot.size_bytes),
                theme,
            ))
            .child(
                div()
                    .border_1()
                    .border_color(rgb(theme.border))
                    .rounded(px(8.0))
                    .overflow_hidden()
                    .child(gpui::img(shot.path.clone()).max_w(px(248.0))),
            );
    } else {
        preview = preview
            .child(
                div()
                    .p(px(12.0))
                    .bg(rgb(theme.surface_alt))
                    .border_1()
                    .border_color(rgb(theme.border))
                    .rounded(px(9.0))
                    .flex()
                    .flex_col()
                    .items_center()
                    .gap(px(4.0))
                    .child(faint("仅临时预览 · 未持久化保存", theme))
                    .child(
                        div()
                            .text_size(px(10.5))
                            .font_family(crate::theme::mono_font_family())
                            .text_color(rgb(theme.text_muted))
                            .child(ov::url_host(&sess.current_url)),
                    ),
            );
    }
    let sid_cancel = sess.id.clone();
    let sid_close = sess.id.clone();
    let sid_recover = sess.id.clone();
    let actions_row = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(view.record_control_flex_none(
            "session-cancel",
            secondary_button("session-cancel", "取消在途调用", theme)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.session_cancel(cx, &sid_cancel)
                })),
        ))
        .child(view.record_control_flex_none(
            "session-close",
            danger_button("session-close", "关闭会话", theme)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.session_close(cx, &sid_close)
                })),
        ))
        .child(view.record_control_flex_none(
            "session-recover",
            secondary_button("session-recover", "恢复会话", theme)
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.session_recover(cx, &sid_recover)
                })),
        ));
    content = content.child(actions_row);
    let right = div().w(px(280.0)).flex_none().flex().flex_col().gap(px(12.0)).child(info_card).child(preview);
    content = content.child(
        div()
            .flex()
            .flex_row()
            .items_start()
            .gap(px(14.0))
            .child(div().flex_1().min_w(px(0.0)).child(rows_panel))
            .child(right),
    );
    content
}
