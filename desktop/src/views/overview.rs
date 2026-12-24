//! 概览 workspace (PPY-54): two side-by-side service cards (Ego-Lite MCP and
//! 内网穿透/frps) with aligned metric footers, followed by active sessions +
//! recent activity, pending approvals + client counts.

use gpui::{
    Context, FontWeight, IntoElement, ScrollHandle, div, linear_color_stop, linear_gradient,
    prelude::*, px, relative, rgb,
};

use super::{
    approval_primary_button, avatar, card_bg, error_box, faint, format_remaining, muted,
    named_id, secondary_button, status_pill, subheading,
};
use crate::app::AppView;
use crate::model::overview as ov;
use crate::model::{AppModel, FrpCardAction, RiskLevel, StatusTone, Workspace, network_mode_risk};
use crate::theme::Theme;

const SERVICE_STACK_BREAKPOINT: f32 = 1000.0;
/// In short windows (PPY-63) stacking the two service cards leaves too little
/// height for the four overview panels. Keep the cards side by side at or
/// above the narrow layout breakpoint (925px); narrower windows already use
/// the single-column scrolling layout and keep stacking the cards as before.
const SERVICE_STACK_MIN_WIDTH: f32 = 925.0;
const SERVICE_STACK_MIN_HEIGHT: f32 = 800.0;
/// Below this window width the four-column recent activity row no longer has
/// room for a readable title, so it falls back to a two-line compact layout.
/// From this width up the tightened fixed columns + 140px title minimum must
/// always fit on a single line (no flex-wrap).
const RECENT_COMPACT_BREAKPOINT: f32 = 1160.0;
/// Height of the soft scroll-edge fade inside a clipped panel body.
const SCROLL_FADE_HEIGHT: f32 = 24.0;
/// Fixed footer height (including the 1px top divider) so both service cards
/// pin their status/metrics divider to the same y coordinate when side by side.
const SERVICE_FOOTER_HEIGHT: f32 = 72.0;

fn tone_color(theme: &Theme, tone: StatusTone) -> u32 {
    match tone {
        StatusTone::Success => theme.success,
        StatusTone::Warning => theme.warning,
        StatusTone::Danger => theme.danger,
        StatusTone::Neutral => theme.text_muted,
    }
}

fn service_metric(
    view: &AppView,
    id: String,
    label: &str,
    value: String,
    unit: &'static str,
    helper: Option<(String, StatusTone)>,
    theme: &Theme,
) -> impl IntoElement {
    let value_id = format!("{id}-value");
    let mut value_row = div()
        .flex()
        .flex_row()
        .items_baseline()
        .gap(px(3.0))
        .child(
            div()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(18.0))
                .font_weight(FontWeight::BOLD)
                .text_color(rgb(theme.text))
                .child(value),
        );
    if !unit.is_empty() {
        value_row = value_row.child(
            div()
                .flex_none()
                .text_size(px(10.0))
                .text_color(rgb(theme.text_muted))
                .child(unit),
        );
    }
    let value_el = view.record_control_in_wrapper(
        value_id,
        div().min_w(px(0.0)).flex().flex_row().items_baseline(),
        value_row,
    );
    let mut cell = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(1.0))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(10.5))
                .text_color(rgb(theme.text_muted))
                .child(label.to_string()),
        )
        .child(value_el);
    if let Some((helper_text, helper_tone)) = helper {
        let helper_id = format!("{id}-helper");
        let helper_color = tone_color(theme, helper_tone);
        cell = cell.child(view.record_control_in_wrapper(
            helper_id,
            div().w_full().min_w(px(0.0)).flex().flex_col().overflow_hidden(),
            div()
                .min_w(px(0.0))
                .truncate()
                .text_size(px(10.0))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(helper_color))
                .child(helper_text),
        ));
    }
    view.record_control_in_wrapper(
        id,
        div().flex_1().min_w(px(0.0)).flex().flex_col(),
        cell,
    )
}

fn card_divider(view: &AppView, id: &str, theme: &Theme) -> impl IntoElement {
    view.record_control_in_wrapper(
        id,
        div().w_full().flex_none().flex().flex_col(),
        div().w_full().h(px(1.0)).bg(rgb(theme.border)),
    )
}

/// Returns `(fade_top, fade_bottom)` for a panel scroll handle. Fades only
/// appear when the content actually overflows and more content lies beyond
/// that edge, so fitted panels keep their full padding.
fn scroll_fades(handle: &ScrollHandle, enabled: bool) -> (bool, bool) {
    if !enabled {
        return (false, false);
    }
    let offset = handle.offset().y.as_f32();
    let max = handle.max_offset().y.as_f32();
    (
        offset < -0.5,
        max > 0.5 && offset > -max + 0.5,
    )
}

fn scroll_fade(
    view: &AppView,
    id: String,
    theme: &Theme,
    top: bool,
) -> impl IntoElement {
    let surface = rgb(theme.surface);
    let (start_alpha, end_alpha) = if top { (1.0, 0.0) } else { (0.0, 1.0) };
    // GPUI follows CSS angles: 180deg runs top -> bottom.
    let gradient = div().w_full().h_full().bg(linear_gradient(
        180.0,
        linear_color_stop(surface.alpha(start_alpha), 0.0),
        linear_color_stop(surface.alpha(end_alpha), 1.0),
    ));
    let wrapper = if top {
        div()
            .absolute()
            .top(px(0.0))
            .left(px(0.0))
            .right(px(0.0))
            .h(px(SCROLL_FADE_HEIGHT))
    } else {
        div()
            .absolute()
            .bottom(px(0.0))
            .left(px(0.0))
            .right(px(0.0))
            .h(px(SCROLL_FADE_HEIGHT))
    };
    view.record_control_in_wrapper(id, wrapper, gradient)
}

/// Wraps a scrollable panel body with soft top/bottom fades. Painted over the
/// clipped edge so partially scrolled rows and cards fade into the card
/// surface instead of being cut off by a hard line.
fn scroll_layer(
    view: &AppView,
    theme: &Theme,
    prefix: &str,
    body: gpui::AnyElement,
    top_fade: bool,
    bottom_fade: bool,
    grow: bool,
) -> gpui::AnyElement {
    let mut layer = div()
        .relative()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .overflow_hidden();
    layer = if grow {
        layer.flex_1()
    } else {
        layer.flex_shrink(1.0)
    };
    layer = layer.child(body);
    if top_fade {
        layer = layer.child(scroll_fade(
            view,
            format!("overview-{prefix}-fade-top"),
            theme,
            true,
        ));
    }
    if bottom_fade {
        layer = layer.child(scroll_fade(
            view,
            format!("overview-{prefix}-fade-bottom"),
            theme,
            false,
        ));
    }
    layer.into_any_element()
}

pub(crate) fn render(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
    window_width: f32,
    window_height: f32,
) -> impl IntoElement {
    let narrow = window_width < 925.0;
    let stacked = window_width < SERVICE_STACK_BREAKPOINT
        && (window_width < SERVICE_STACK_MIN_WIDTH
            || window_height >= SERVICE_STACK_MIN_HEIGHT);
    let compact_recent = window_width < RECENT_COMPACT_BREAKPOINT;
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

    let mut content = div()
        .flex()
        .flex_col()
        .gap(px(15.0))
        .w_full()
        .min_w(px(0.0))
        .flex_1()
        .min_h(px(0.0))
        .overflow_hidden();

    if let Some(err) = &model.overview.error {
        content = content.child(
            error_box(err, theme)
                .id("overview-error-banner")
                .flex_none()
                .max_h(px(72.0))
                .min_h(px(0.0))
                .overflow_y_scroll(),
        );
    }

    // ---- Ego-Lite MCP service card ----
    let (mcp_label, mcp_tone) = ov::mcp_status_view(model);
    let mcp_stale = model.overview.mcp_stale && model.overview.status.is_some();
    let browser = ov::browser_check_view(model, offset);

    view.record_icon_hint("ov-copy-url", "复制接入地址");
    view.record_icon_hint("ov-doctor", "运行 Doctor 诊断");
    let mut mcp_actions = div()
        .flex()
        .flex_row()
        .flex_none()
        .items_center()
        .gap(px(4.0));
    mcp_actions = mcp_actions.child(view.record_control_flex_none(
        "ov-doctor",
        super::icon_button("ov-doctor", "✚", "运行 Doctor 诊断", theme)
            .on_click(cx.listener(|view, _, _, cx| view.run_doctor(cx))),
    ));
    if stopped {
        view.record_icon_hint("ov-restart", "重新启动服务");
        mcp_actions = mcp_actions.child(view.record_control_flex_none(
            "ov-restart",
            super::icon_button("ov-restart", "⟳", "重新启动服务", theme)
                .on_click(cx.listener(|view, _, _, cx| view.restart_sidecar(cx))),
        ));
    } else if paused {
        view.record_icon_hint("ov-pause", "恢复服务");
        mcp_actions = mcp_actions.child(view.record_control_flex_none(
            "ov-pause",
            super::icon_button("ov-pause", "▶", "恢复服务", theme)
                .on_click(cx.listener(|view, _, _, cx| view.toggle_pause(cx))),
        ));
    } else {
        view.record_icon_hint("ov-pause", "暂停服务");
        mcp_actions = mcp_actions.child(view.record_control_flex_none(
            "ov-pause",
            super::icon_button("ov-pause", "‖", "暂停服务", theme)
                .on_click(cx.listener(|view, _, _, cx| view.toggle_pause(cx))),
        ));
    }

    let mcp_title_row = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .flex_none()
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.text))
                .child("Ego-Lite MCP"),
        )
        .child(status_pill(mcp_label, mcp_tone, theme).flex_none())
        .child(div().flex_1().min_w(px(0.0)))
        .child(mcp_actions);

    let mcp_meta = div()
        .w_full()
        .min_w(px(0.0))
        .truncate()
        .text_size(px(11.0))
        .text_color(rgb(theme.text_faint))
        .child(format!(
            "egomcp · v{} · PID {} · 活跃子进程 {}",
            version,
            status.map(|s| s.pid).unwrap_or(0),
            status.map(|s| s.active_children).unwrap_or(0)
        ));

    let mcp_url_row = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .child(view.record_control_in_wrapper(
            "overview-url",
            div().min_w(px(0.0)).flex().flex_col().overflow_hidden(),
            div()
                .id("overview-url")
                .min_w(px(0.0))
                .truncate()
                .text_size(px(14.0))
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
        ));

    let risk_color = match risk.level {
        RiskLevel::Info => theme.success,
        RiskLevel::Warning => theme.warning,
        RiskLevel::Danger => theme.danger,
    };
    let risk_el = view.record_control_in_wrapper(
        "overview-service-mcp-risk",
        div().flex_none().flex().flex_row().items_center(),
        div()
            .flex_none()
            .whitespace_nowrap()
            .text_size(px(11.0))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(rgb(risk_color))
            .child(risk.short_label()),
    );

    let browser_color = tone_color(theme, browser.tone);
    let browser_el = view.record_control_in_wrapper(
        "overview-browser-check",
        div().flex_1().min_w(px(0.0)).flex().flex_col(),
        div()
            .w_full()
            .min_w(px(0.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(
                div()
                    .w(px(6.0))
                    .h(px(6.0))
                    .flex_none()
                    .rounded(px(999.0))
                    .bg(rgb(browser_color)),
            )
            .child(
                div()
                    .min_w(px(0.0))
                    .whitespace_normal()
                    .text_size(px(11.0))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(rgb(browser_color))
                    .child(browser.label.clone()),
            ),
    );
    let browser_row = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .justify_between()
        .gap(px(8.0))
        .child(browser_el)
        .child(risk_el);

    let mut mcp_body = div()
        .w_full()
        .min_w(px(0.0))
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(8.0));
    if !stacked {
        mcp_body = mcp_body.flex_1().min_h(px(0.0));
    }
    mcp_body = mcp_body
        .child(mcp_title_row)
        .child(mcp_meta)
        .child(mcp_url_row)
        .child(browser_row);
    if mcp_stale {
        mcp_body = mcp_body.child(
            div()
                .w_full()
                .min_w(px(0.0))
                .whitespace_normal()
                .px(px(9.0))
                .py(px(7.0))
                .rounded(px(8.0))
                .bg(rgb(theme.warning_soft))
                .border_1()
                .border_color(rgb(theme.warning_border))
                .text_size(px(11.0))
                .text_color(rgb(theme.warning))
                .child(format!(
                    "上次成功 {} · 正在重试；以下为上次记录，当前状态未知",
                    ov::mcp_stale_time(model, offset)
                )),
        );
    }

    let success_helper = metrics
        .success_rate
        .map(|r| format!("成功 {r:.1}%"))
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

    let mcp_footer = div()
        .w_full()
        .h(px(SERVICE_FOOTER_HEIGHT))
        .flex_none()
        .flex()
        .flex_col()
        .child(card_divider(view, "overview-service-mcp-divider", theme))
        .child(
            div()
                .w_full()
                .flex_1()
                .min_h(px(0.0))
                .px(px(16.0))
                .pt(px(8.0))
                .pb(px(8.0))
                .flex()
                .flex_row()
                .items_start()
                .gap(px(8.0))
                .opacity(if mcp_stale { 0.55 } else { 1.0 })
                .child(service_metric(
                    view,
                    "overview-metric-sessions".to_string(),
                    "活动会话",
                    format!("{}", metrics.active_sessions),
                    "",
                    None,
                    theme,
                ))
                .child(service_metric(
                    view,
                    "overview-metric-approvals".to_string(),
                    "待审批",
                    format!("{}", metrics.pending_approvals),
                    "",
                    None,
                    theme,
                ))
                .child(service_metric(
                    view,
                    "overview-metric-calls".to_string(),
                    "今日调用",
                    format!("{}", metrics.today_calls),
                    "",
                    Some((
                        success_helper,
                        if metrics.today_calls > 0 {
                            StatusTone::Success
                        } else {
                            StatusTone::Neutral
                        },
                    )),
                    theme,
                ))
                .child(service_metric(
                    view,
                    "overview-metric-avg".to_string(),
                    "平均耗时",
                    avg_value,
                    "ms",
                    Some((
                        delta_helper,
                        if metrics.delta_pct.is_some() {
                            StatusTone::Success
                        } else {
                            StatusTone::Neutral
                        },
                    )),
                    theme,
                )),
        );

    let mut mcp_card_inner = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(14.0))
        .overflow_hidden();
    if !stacked {
        mcp_card_inner = mcp_card_inner.flex_1();
    }
    let mcp_card_inner = mcp_card_inner.child(mcp_body).child(mcp_footer);
    let mcp_card = view.record_control_in_wrapper(
        "overview-service-card-mcp",
        if stacked {
            div().w_full().min_w(px(0.0)).flex().flex_col()
        } else {
            div().flex_1().min_w(px(0.0)).flex().flex_col()
        },
        mcp_card_inner,
    );

    // ---- 内网穿透（frps）service card ----
    let frp = ov::frp_card_view(model, offset);
    let frp_title_row = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .child(
            div()
                .flex_none()
                .text_size(px(15.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(theme.text))
                .child("内网穿透（frps）"),
        )
        .child(status_pill(frp.status_label, frp.tone, theme).flex_none());

    let frp_headline_color = match frp.tone {
        StatusTone::Warning => theme.warning,
        StatusTone::Danger => theme.danger,
        _ => theme.text,
    };
    let mut frp_body_inner = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(
            div()
                .w_full()
                .min_w(px(0.0))
                .whitespace_normal()
                .text_size(px(13.0))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(frp_headline_color))
                .child(frp.headline.clone()),
        );
    if !frp.detail.is_empty() {
        frp_body_inner = frp_body_inner.child(
            div()
                .w_full()
                .min_w(px(0.0))
                .whitespace_normal()
                .text_size(px(11.5))
                .text_color(rgb(theme.text_muted))
                .child(frp.detail.clone()),
        );
    }
    if frp.action != FrpCardAction::None {
        let action = frp.action;
        frp_body_inner = frp_body_inner.child(view.record_control(
            "overview-frp-action",
            div()
                .id("overview-frp-action")
                .flex_none()
                .cursor_pointer()
                .text_size(px(11.5))
                .font_weight(FontWeight::MEDIUM)
                .text_color(rgb(theme.accent))
                .on_click(cx.listener(move |view, _, window, cx| match action {
                    FrpCardAction::OpenSettings => view.open_tunnel_settings(window, cx),
                    _ => view.select_workspace(cx, Workspace::Tunnel),
                }))
                .child(frp.action_label),
        ));
    }
    let frp_body = view.record_control_in_wrapper(
        "overview-service-frp-body",
        div().w_full().min_w(px(0.0)).flex().flex_col(),
        frp_body_inner,
    );
    let mut frp_body_wrap = div()
        .w_full()
        .min_w(px(0.0))
        .p(px(16.0))
        .flex()
        .flex_col();
    if !stacked {
        frp_body_wrap = frp_body_wrap.flex_1().min_h(px(0.0));
    }
    let frp_body_wrap = frp_body_wrap
        .child(frp_title_row)
        .child(div().h(px(4.0)).flex_none())
        .child(frp_body);

    let frp_value = |n: Option<i64>| -> String {
        match n {
            Some(v) => v.to_string(),
            None => "—".to_string(),
        }
    };
    let frp_footer = div()
        .w_full()
        .h(px(SERVICE_FOOTER_HEIGHT))
        .flex_none()
        .flex()
        .flex_col()
        .child(card_divider(view, "overview-service-frp-divider", theme))
        .child(
            div()
                .w_full()
                .flex_1()
                .min_h(px(0.0))
                .px(px(16.0))
                .pt(px(8.0))
                .pb(px(8.0))
                .flex()
                .flex_row()
                .items_start()
                .gap(px(8.0))
                .opacity(if frp.dimmed { 0.55 } else { 1.0 })
                .child(service_metric(
                    view,
                    "overview-frp-metric-online".to_string(),
                    "在线 frpc",
                    frp_value(frp.online_clients.map(i64::from)),
                    "",
                    None,
                    theme,
                ))
                .child(service_metric(
                    view,
                    "overview-frp-metric-registered".to_string(),
                    "已注册代理",
                    frp_value(frp.registered_proxies.map(i64::from)),
                    "",
                    None,
                    theme,
                ))
                .child(service_metric(
                    view,
                    "overview-frp-metric-connections".to_string(),
                    "当前连接",
                    frp_value(frp.current_connections),
                    "",
                    None,
                    theme,
                )),
        );

    let mut frp_card_inner = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(14.0))
        .overflow_hidden();
    if !stacked {
        frp_card_inner = frp_card_inner.flex_1();
    }
    let frp_card_inner = frp_card_inner.child(frp_body_wrap).child(frp_footer);
    let frp_card = view.record_control_in_wrapper(
        "overview-service-card-frp",
        if stacked {
            div().w_full().min_w(px(0.0)).flex().flex_col()
        } else {
            div().flex_1().min_w(px(0.0)).flex().flex_col()
        },
        frp_card_inner,
    );

    let mut service_cards = if stacked {
        div()
            .w_full()
            .flex()
            .flex_col()
            .gap(px(15.0))
            .child(mcp_card)
            .child(frp_card)
    } else {
        div()
            .w_full()
            .flex()
            .flex_row()
            .items_stretch()
            .gap(px(15.0))
            .child(mcp_card)
            .child(frp_card)
    };
    service_cards = service_cards.flex_none();
    content = content.child(service_cards);

    // ---- Main two-column area ----
    // PPY-63: the panel area fills the remaining viewport height. Panels (1)
    // 活动会话 and (2) 待审批操作 size to their content up to half of this
    // area; panels (3) 最近活动 and (4) 接入端 fill the leftover height.
    // Every panel scrolls inside its own body so the page never grows.
    let mut left = div()
        .flex_grow(1.5)
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(15.0));
    if !narrow {
        // PPY-63: split the row by a fixed basis so long approval copy or
        // extra rows never squeeze the other column's panels.
        left = left
            .flex_basis(px(0.0))
            .h_full()
            .min_h(px(0.0));
    }

    // Active sessions card (1).
    let mut sessions_body = div()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .gap(px(4.0));
    if rows.is_empty() {
        sessions_body = sessions_body.child(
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
                .py(px(6.0))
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
            sessions_body = sessions_body.child(view.record_control_in_wrapper(
                format!("overview-session-row-{}", row.id),
                div().w_full().min_w(px(0.0)),
                r,
            ));
        }
    }
    let (sessions_fade_top, sessions_fade_bottom) =
        scroll_fades(&view.overview_sessions_scroll, !narrow);
    let sessions_scroll_body = if !narrow {
        sessions_body
            .id("overview-sessions-scroll")
            .track_scroll(&view.overview_sessions_scroll)
            .flex_shrink(1.0)
            .min_h(px(0.0))
            .overflow_y_scroll()
            .into_any_element()
    } else {
        sessions_body.into_any_element()
    };
    let sessions_body_layer = if narrow {
        sessions_scroll_body
    } else {
        scroll_layer(
            view,
            theme,
            "sessions",
            sessions_scroll_body,
            sessions_fade_top,
            sessions_fade_bottom,
            false,
        )
    };
    let sessions_header = div()
        .w_full()
        .min_w(px(0.0))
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
        );
    let sessions_card = card_bg(theme)
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .overflow_hidden()
        .child(view.record_control_in_wrapper(
            "overview-sessions-header",
            div().w_full().min_w(px(0.0)).flex_none(),
            sessions_header,
        ))
        .child(sessions_body_layer);
    let mut sessions_wrap = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .flex_none();
    if !narrow {
        sessions_wrap = sessions_wrap.max_h(relative(0.5)).min_h(px(0.0));
    }
    let sessions_panel: gpui::AnyElement = if narrow {
        sessions_wrap.child(sessions_card).into_any_element()
    } else {
        view.record_control_in_wrapper(
            "overview-panel-sessions",
            sessions_wrap,
            sessions_card,
        )
        .into_any_element()
    };
    left = left.child(sessions_panel);

    // Recent activity card (3).
    let mut recent_body = div()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .gap(px(2.0));
    if recent.is_empty() {
        recent_body = recent_body.child(muted("暂无活动记录。", theme));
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
            let status_color = match tone {
                StatusTone::Success => theme.success,
                StatusTone::Warning => theme.warning,
                StatusTone::Danger => theme.danger,
                StatusTone::Neutral => theme.text_muted,
            };
            let time_el = view.record_control_in_wrapper(
                format!("overview-recent-time-{}", row.id),
                div().flex_none(),
                div()
                    .w(px(54.0))
                    .flex_none()
                    .text_size(px(10.5))
                    .font_family(crate::theme::mono_font_family())
                    .text_color(rgb(theme.text_muted))
                    .child(ov::format_local_hms(&format_ts_rfc3339(row.ts), offset)),
            );
            let status_el = view.record_control_in_wrapper(
                format!("overview-recent-status-{}", row.id),
                div().flex_none(),
                div()
                    .w(px(42.0))
                    .flex_none()
                    .text_size(px(10.5))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(status_color))
                    .child(label),
            );
            let duration_el = view.record_control_in_wrapper(
                format!("overview-recent-duration-{}", row.id),
                div().flex_none(),
                div()
                    .w(px(52.0))
                    .flex_none()
                    .text_size(px(10.5))
                    .font_family(crate::theme::mono_font_family())
                    .text_color(rgb(theme.text_muted))
                    .child(format!("{} ms", row.duration_ms)),
            );
            let key_el = div()
                .w(px(72.0))
                .flex_none()
                .text_size(px(10.5))
                .text_color(rgb(theme.text_muted))
                .truncate()
                .child(key_label);
            // Record the title column so acceptance can assert it stays wide
            // enough to read instead of collapsing to a single glyph.
            let title_el = view.record_control_in_wrapper(
                format!("overview-recent-title-{}", row.id),
                div().flex_1().min_w(px(140.0)),
                div()
                    .w_full()
                    .min_w(px(0.0))
                    .text_size(px(11.5))
                    .text_color(rgb(theme.text))
                    .truncate()
                    .child(title),
            );
            let mut item = div()
                .id(named_id("overview-recent", &row.id))
                .cursor_pointer()
                .on_click(cx.listener(move |view, _, _, cx| {
                    view.view_history_audit(cx, &recent_id)
                }))
                .w_full()
                .min_w(px(0.0))
                .flex()
                .flex_col()
                .gap(px(2.0))
                .py(px(4.0));
            if compact_recent {
                item = item
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(time_el)
                            .child(
                                div()
                                    .flex_1()
                                    .min_w(px(0.0))
                                    .text_size(px(11.0))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .font_family(crate::theme::mono_font_family())
                                    .text_color(rgb(theme.text))
                                    .truncate()
                                    .child(method_tool),
                            )
                            .child(status_el)
                            .child(duration_el),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w(px(0.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(title_el)
                            .child(key_el),
                    );
            } else {
                item = item.child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .flex()
                        .flex_row()
                        .items_center()
                        .gap(px(7.0))
                        .child(time_el)
                        .child(
                            div()
                                .w(px(100.0))
                                .flex_none()
                                .text_size(px(11.0))
                                .font_weight(FontWeight::SEMIBOLD)
                                .font_family(crate::theme::mono_font_family())
                                .text_color(rgb(theme.text))
                                .truncate()
                                .child(method_tool),
                        )
                        .child(title_el)
                        .child(key_el)
                        .child(status_el)
                        .child(duration_el),
                );
            }
            if !error_summary.is_empty() {
                item = item.child(
                    div()
                        .pl(if compact_recent { px(0.0) } else { px(61.0) })
                        .w_full()
                        .min_w(px(0.0))
                        .text_size(px(10.5))
                        .text_color(rgb(theme.danger))
                        .truncate()
                        .child(format!("错误摘要：{error_summary}")),
                );
            }
            if idx + 1 < recent.len() {
                item = item.border_b_1().border_color(rgb(theme.border));
            }
            recent_body = recent_body.child(view.record_control_in_wrapper(
                format!("overview-recent-row-{}", row.id),
                div().w_full().min_w(px(0.0)),
                item,
            ));
        }
    }
    let (recent_fade_top, recent_fade_bottom) =
        scroll_fades(&view.overview_recent_scroll, !narrow);
    let recent_scroll_body = if !narrow {
        recent_body
            .id("overview-recent-scroll")
            .track_scroll(&view.overview_recent_scroll)
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .into_any_element()
    } else {
        recent_body.into_any_element()
    };
    let recent_body_layer = if narrow {
        recent_scroll_body
    } else {
        scroll_layer(
            view,
            theme,
            "recent",
            recent_scroll_body,
            recent_fade_top,
            recent_fade_bottom,
            true,
        )
    };
    let mut recent_card = card_bg(theme)
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .overflow_hidden()
        .child(
            div()
                .flex_none()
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
        )
        .child(recent_body_layer);
    let mut recent_wrap = div().w_full().min_w(px(0.0)).flex().flex_col();
    if !narrow {
        recent_wrap = recent_wrap.flex_1().min_h(px(0.0));
        recent_card = recent_card.flex_1();
    } else {
        recent_wrap = recent_wrap.flex_none();
    }
    let recent_panel: gpui::AnyElement = if narrow {
        recent_wrap.child(recent_card).into_any_element()
    } else {
        view.record_control_in_wrapper(
            "overview-panel-recent",
            recent_wrap,
            recent_card,
        )
        .into_any_element()
    };
    left = left.child(recent_panel);

    // Right column: pending approvals + clients.
    let mut right = div()
        .flex_grow(1.0)
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .gap(px(15.0));
    if !narrow {
        right = right
            .flex_basis(px(0.0))
            .h_full()
            .min_h(px(0.0));
    }

    // Pending approvals card (2).
    let mut approvals_body = div()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .gap(px(10.0));
    if cards.is_empty() {
        approvals_body = approvals_body.child(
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
                .w_full()
                .min_w(px(0.0))
                .p(px(10.0))
                .bg(rgb(theme.approval_bg))
                .border_1()
                .border_color(rgb(theme.approval_border))
                .rounded(px(12.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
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
            approvals_body = approvals_body.child(view.record_control_in_wrapper(
                format!("overview-approval-card-{idx}"),
                div().w_full().min_w(px(0.0)),
                card,
            ));
        }
    }
    let (approvals_fade_top, approvals_fade_bottom) =
        scroll_fades(&view.overview_approvals_scroll, !narrow);
    let approvals_scroll_body = if !narrow {
        approvals_body
            .id("overview-approvals-scroll")
            .track_scroll(&view.overview_approvals_scroll)
            .flex_shrink(1.0)
            .min_h(px(0.0))
            .overflow_y_scroll()
            .into_any_element()
    } else {
        approvals_body.into_any_element()
    };
    let approvals_body_layer = if narrow {
        approvals_scroll_body
    } else {
        scroll_layer(
            view,
            theme,
            "approvals",
            approvals_scroll_body,
            approvals_fade_top,
            approvals_fade_bottom,
            false,
        )
    };
    let approvals_card = card_bg(theme)
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(10.0))
        .overflow_hidden()
        .child(
            div()
                .flex_none()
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
        )
        .child(approvals_body_layer);
    let mut approvals_wrap = div()
        .w_full()
        .min_w(px(0.0))
        .flex()
        .flex_col()
        .flex_none();
    if !narrow {
        approvals_wrap = approvals_wrap.max_h(relative(0.5)).min_h(px(0.0));
    }
    let approvals_panel: gpui::AnyElement = if narrow {
        approvals_wrap.child(approvals_card).into_any_element()
    } else {
        view.record_control_in_wrapper(
            "overview-panel-approvals",
            approvals_wrap,
            approvals_card,
        )
        .into_any_element()
    };
    right = right.child(approvals_panel);

    // Connected clients card (4).
    let mut clients_body = div()
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .flex()
        .flex_col()
        .gap(px(8.0));
    if clients.is_empty() {
        clients_body = clients_body.child(muted("暂无接入端会话。", theme));
    } else {
        for (c_idx, c) in clients.iter().enumerate() {
            let row = div()
                .w_full()
                .min_w(px(0.0))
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
                    .child(faint(format!("{} 个会话", c.sessions), theme));
            clients_body = clients_body.child(view.record_control_in_wrapper(
                format!("overview-client-row-{c_idx}"),
                div().w_full().min_w(px(0.0)),
                row,
            ));
        }
    }
    let (clients_fade_top, clients_fade_bottom) =
        scroll_fades(&view.overview_clients_scroll, !narrow);
    let clients_scroll_body = if !narrow {
        clients_body
            .id("overview-clients-scroll")
            .track_scroll(&view.overview_clients_scroll)
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .into_any_element()
    } else {
        clients_body.into_any_element()
    };
    let clients_body_layer = if narrow {
        clients_scroll_body
    } else {
        scroll_layer(
            view,
            theme,
            "clients",
            clients_scroll_body,
            clients_fade_top,
            clients_fade_bottom,
            true,
        )
    };
    let mut clients_card = card_bg(theme)
        .w_full()
        .min_w(px(0.0))
        .min_h(px(0.0))
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .overflow_hidden()
        .child(div().flex_none().child(subheading("接入端", theme)))
        .child(clients_body_layer);
    let mut clients_wrap = div().w_full().min_w(px(0.0)).flex().flex_col();
    if !narrow {
        clients_wrap = clients_wrap.flex_1().min_h(px(0.0));
        clients_card = clients_card.flex_1();
    } else {
        clients_wrap = clients_wrap.flex_none();
    }
    let clients_panel: gpui::AnyElement = if narrow {
        clients_wrap.child(clients_card).into_any_element()
    } else {
        view.record_control_in_wrapper(
            "overview-panel-clients",
            clients_wrap,
            clients_card,
        )
        .into_any_element()
    };
    right = right.child(clients_panel);

    let main = if narrow {
        div()
            .id("overview-narrow-scroll")
            .flex()
            .flex_col()
            .gap(px(15.0))
            .w_full()
            .min_w(px(0.0))
            .flex_1()
            .min_h(px(0.0))
            .overflow_y_scroll()
            .child(left)
            .child(right)
            .into_any_element()
    } else {
        div()
            .flex()
            .flex_row()
            .gap(px(15.0))
            .items_stretch()
            .w_full()
            .min_w(px(0.0))
            .flex_1()
            .min_h(px(0.0))
            .child(left)
            .child(right)
            .into_any_element()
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
