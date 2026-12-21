//! 内网穿透 workspace: embedded frps status, services/clients tables and
//! draft/applied server configuration with multiple frpc external addresses.

use gpui::{
    AnyElement, Context, Div, ElementId, FontWeight, IntoElement, MouseButton, SharedString,
    div, prelude::*, px, rgb,
};

use super::{
    approval_primary_button, badge, button, card_bg, checkbox_row, danger_button, error_box, faint,
    muted, named_id, overlay, secondary_button, selectable_chip, status_pill, subheading,
    text_field, text_input_overlay,
};
use crate::app::{AppView, FieldRef};
use crate::model::{
    AppModel, FRP_MAX_LABEL_LEN, FrpAddressField, FrpConfirm, FrpTabs, StatusTone, TextFieldId,
    client_state_label, client_state_tone, format_unix_hms, proxy_protocol_label,
    proxy_state_label, proxy_state_tone,
};
use crate::theme::Theme;

fn warning_box(message: &str, theme: &Theme) -> Div {
    div()
        .p(px(10.0))
        .bg(rgb(theme.warning_soft))
        .text_color(rgb(theme.warning))
        .text_size(px(12.0))
        .border_1()
        .border_color(rgb(theme.warning_border))
        .rounded(px(9.0))
        .child(message.to_string())
}

fn metric_card(
    view: &AppView,
    id: &str,
    label: &str,
    value: String,
    theme: &Theme,
) -> impl IntoElement {
    view.record_control_in_wrapper(
        format!("frp-metric-{id}"),
        div().flex_1().min_w(px(130.0)).flex(),
        div()
            .flex_1()
            .min_w(px(0.0))
            .p(px(11.0))
            .bg(rgb(theme.surface_alt))
            .border_1()
            .border_color(rgb(theme.border))
            .rounded(px(10.0))
            .flex()
            .flex_col()
            .gap(px(3.0))
            .child(faint(label, theme))
            .child(
                div()
                    .text_size(px(18.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(rgb(theme.text))
                    .child(value),
            ),
    )
}

fn config_field(
    label: &str,
    field_key: &str,
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    id: TextFieldId,
    placeholder: &str,
    cx: &mut Context<AppView>,
) -> Div {
    let err = model.frp.error_for(field_key).map(str::to_string);
    let mut col = div()
        .flex_1()
        .min_w(px(190.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(faint(label, theme))
        .child(text_field(view, model, theme, id, placeholder, cx));
    if let Some(msg) = err {
        col = col.child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme.danger))
                .child(msg),
        );
    }
    col
}

fn address_input(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    index: usize,
    field: FrpAddressField,
    placeholder: &str,
    cx: &mut Context<AppView>,
) -> gpui::Stateful<Div> {
    let value = model.frp.address_text(index, field);
    let field_ref = FieldRef::FrpAddress { index, field };
    let focused = view.active_field_ref() == Some(field_ref);
    let empty = value.is_empty();
    let display: SharedString = if empty {
        placeholder.to_string().into()
    } else {
        value.clone().into()
    };
    let text_color = if empty {
        rgb(theme.text_muted)
    } else {
        rgb(theme.text)
    };
    let field_key = format!("external_addresses[{index}].{}", field.key());
    let has_error = model.frp.field_has_error(&field_key);
    let border = if focused {
        rgb(theme.focus_ring)
    } else if has_error {
        rgb(theme.danger)
    } else {
        rgb(theme.border_strong)
    };
    let focus = view.frp_address_focus(field);
    let display_opacity = if focused { 0.0 } else { 1.0 };
    div()
        .id(ElementId::Name(SharedString::from(format!(
            "frp-address-{}-{index}",
            field.key()
        ))))
        .track_focus(&focus)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(move |view, event: &gpui::MouseDownEvent, window, cx| {
                view.focus_frp_address_at(
                    index,
                    field,
                    event.position,
                    event.modifiers.shift,
                    window,
                    cx,
                );
            }),
        )
        .on_key_down(cx.listener(move |view, event: &gpui::KeyDownEvent, window, cx| {
            view.on_frp_address_key(event, window, cx);
        }))
        .min_w(px(120.0))
        .px(px(10.0))
        .py(px(7.0))
        .bg(rgb(theme.surface))
        .text_color(text_color)
        .text_size(px(12.0))
        .border_1()
        .border_color(border)
        .rounded(px(8.0))
        .cursor_text()
        .child(
            div()
                .relative()
                .w_full()
                .min_w(px(0.0))
                .truncate()
                .child(
                    div()
                        .w_full()
                        .min_w(px(0.0))
                        .truncate()
                        .opacity(display_opacity)
                        .child(display),
                )
                .child(text_input_overlay(
                    view,
                    cx,
                    field_ref,
                    theme,
                    placeholder,
                    &value,
                )),
        )
}

fn address_field(
    label: &str,
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    index: usize,
    field: FrpAddressField,
    placeholder: &str,
    cx: &mut Context<AppView>,
) -> Div {
    let field_key = format!("external_addresses[{index}].{}", field.key());
    let err = model.frp.error_for(&field_key).map(str::to_string);
    let mut col = div()
        .flex_1()
        .min_w(px(140.0))
        .flex()
        .flex_col()
        .gap(px(4.0))
        .child(faint(label, theme))
        .child(address_input(view, model, theme, index, field, placeholder, cx));
    if let Some(msg) = err {
        col = col.child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme.danger))
                .child(msg),
        );
    }
    col
}

fn token_panel(theme: &Theme, token: &str, cx: &mut Context<AppView>) -> Div {
    div()
        .p(px(14.0))
        .bg(rgb(theme.approval_bg))
        .border_1()
        .border_color(rgb(theme.approval_border))
        .rounded(px(13.0))
        .flex()
        .flex_col()
        .gap(px(9.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(
                    div()
                        .w(px(24.0))
                        .h(px(24.0))
                        .rounded(px(7.0))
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
                        .text_size(px(13.0))
                        .font_weight(FontWeight::BOLD)
                        .text_color(rgb(theme.approval_title))
                        .child("frpc 接入令牌已生成（仅显示一次）"),
                ),
        )
        .child(
            div()
                .text_size(px(11.5))
                .text_color(rgb(theme.approval_reason))
                .child("该 Token 已写入配置草稿，与 MCP API Key 相互独立；复制或关闭后将清除界面显示，请立即妥善保存，日志与活动历史不会记录明文。"),
        )
        .child(
            div()
                .p(px(10.0))
                .bg(rgb(theme.surface))
                .border_1()
                .border_color(rgb(theme.border))
                .rounded(px(9.0))
                .text_size(px(12.0))
                .font_family(crate::theme::mono_font_family())
                .text_color(rgb(theme.text))
                .child(token.to_string()),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .gap(px(8.0))
                .child(
                    approval_primary_button("frp-copy-token", "复制并清除显示", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.frp_copy_token(cx))),
                )
                .child(
                    secondary_button("frp-clear-token", "关闭并清除", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.frp_clear_token(cx))),
                ),
        )
}

fn hero(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> Div {
    let frp = &model.frp;
    let mut hero = card_bg(theme)
        .p(px(16.0))
        .flex()
        .flex_col()
        .gap(px(12.0));
    let mut top = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(8.0))
        .child(status_pill(frp.status_label(), frp.status_tone(), theme))
        .child(subheading("内嵌 frps 服务端", theme));
    if !frp.version.is_empty() {
        top = top.child(faint(format!("frps v{}", frp.version), theme));
    }
    if frp.dirty {
        top = top.child(badge("草稿与已生效配置不一致", theme.warning, theme.warning_soft));
    }
    if frp.form_dirty {
        top = top.child(badge("有未保存的表单修改", theme.accent, theme.accent_soft));
    }
    top = top.child(div().flex_1());
    if frp.running {
        top = top
            .child(view.record_control_flex_none(
                "frp-restart",
                secondary_button("frp-restart", "重启服务", theme)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.frp_request_confirm(cx, FrpConfirm::Restart)
                    })),
            ))
            .child(view.record_control_flex_none(
                "frp-stop",
                danger_button("frp-stop", "停止服务", theme)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.frp_request_confirm(cx, FrpConfirm::Stop)
                    })),
            ));
    } else if frp.applied.is_some() && frp.status != "starting" {
        if frp.status == "failed" {
            top = top.child(view.record_control_flex_none(
                "frp-restore-start",
                secondary_button("frp-restore-start", "恢复上次可用配置并启动", theme)
                    .on_click(cx.listener(|view, _, _, cx| {
                        view.frp_request_confirm(cx, FrpConfirm::RestoreAndStart)
                    })),
            ));
        }
        top = top.child(view.record_control_flex_none(
            "frp-start",
            button("frp-start", "启动服务", theme)
                .on_click(cx.listener(|view, _, _, cx| view.frp_start(cx))),
        ));
    } else if frp.is_first_enable() {
        top = top.child(view.record_control_flex_none(
            "frp-start-config",
            button("frp-start-config", "开始配置", theme)
                .on_click(cx.listener(|view, _, _, cx| view.frp_open_config(cx))),
        ));
    }
    hero = hero.child(top);
    hero = hero.child(faint(frp.applied_summary(), theme));
    if !frp.started_at.is_empty() {
        let offset = model.utc_offset_seconds();
        hero = hero.child(faint(
            format!(
                "本次启动时间：{}（服务端重启后离线记录清空）",
                format_rfc3339_hms(&frp.started_at, offset)
            ),
            theme,
        ));
    }
    hero = hero.child(
        div()
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(10.0))
            .child(metric_card(
                view,
                "online-clients",
                "在线客户端",
                frp.metrics.online_clients.to_string(),
                theme,
            ))
            .child(metric_card(
                view,
                "registered-proxies",
                "已注册服务",
                frp.metrics.registered_proxies.to_string(),
                theme,
            ))
            .child(metric_card(
                view,
                "offline-proxies",
                "已下线代理（本次运行观察）",
                frp.metrics.offline_proxies.to_string(),
                theme,
            )),
    );
    if frp.is_first_enable() {
        hero = hero.child(
            div()
                .p(px(12.0))
                .bg(rgb(theme.info_soft))
                .border_1()
                .border_color(rgb(theme.info))
                .rounded(px(10.0))
                .flex()
                .flex_col()
                .gap(px(6.0))
                .child(
                    div()
                        .text_size(px(12.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(rgb(theme.info))
                        .child("首次启用内网穿透"),
                )
                .child(
                    div()
                        .text_size(px(11.5))
                        .text_color(rgb(theme.text_muted))
                        .child("内嵌 frps 默认关闭。请在“服务端配置”中：① 生成接入 Token；② 填写本机监听地址、端口与允许映射的端口范围；③ 按需添加多个 frpc 对外接入地址；④ 点击“校验并应用”。客户端可凭具有 frp_credentials 高级能力的 Key 调用 MCP 工具 frp_access_info 获取全部接入地址、端口、认证方式、Token 与 TLS 参数。"),
                ),
        );
    }
    hero
}

fn format_rfc3339_hms(rfc3339: &str, offset: i64) -> String {
    if let Some(ts) = crate::model::parse_rfc3339_utc(rfc3339) {
        format_unix_hms(ts, offset)
    } else if rfc3339.is_empty() {
        "—".to_string()
    } else {
        rfc3339.to_string()
    }
}

fn tab_bar(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> Div {
    let frp = &model.frp;
    let mut tabs = div().flex().flex_row().items_center().gap(px(8.0));
    for tab in FrpTabs::ALL {
        let count = match tab {
            FrpTabs::Services => Some(frp.proxies.len()),
            FrpTabs::Clients => Some(frp.clients.len()),
            FrpTabs::Config => None,
        };
        let label = match count {
            Some(n) => format!("{} ({n})", tab.label()),
            None => tab.label().to_string(),
        };
        let selected = frp.active_tab == tab;
        let chip = selectable_chip(
            named_id("frp-tab", tab.id()),
            label,
            selected,
            theme,
            cx.listener(move |view, _, _, cx| view.frp_set_tab(cx, tab)),
        );
        tabs = tabs.child(view.record_control_in_wrapper(
            format!("frp-tab-{}", tab.id()),
            div().flex_none(),
            chip,
        ));
    }
    tabs
}

fn services_tab(model: &AppModel, theme: &Theme) -> Div {
    let frp = &model.frp;
    let mut card = card_bg(theme)
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(subheading("接入服务", theme))
                .child(faint(format!("{} 个", frp.proxies.len()), theme)),
        );
    if frp.proxies.is_empty() {
        let hint = if !frp.running {
            "尚未启动 frps 或暂无服务。启动服务后，frpc 客户端注册的代理会显示在这里。"
        } else {
            "暂无已注册服务。请使用桌面端“服务端配置”或 MCP frp_access_info 生成 frpc 配置并启动客户端。"
        };
        return card.child(
            div()
                .py(px(18.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .items_center()
                .child(muted("暂无接入服务", theme))
                .child(faint(hint, theme)),
        );
    }
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(6.0))
        .bg(rgb(theme.surface_alt))
        .rounded(px(8.0));
    card = card.child(
        header
            .child(faint("服务名", theme).flex_1().min_w(px(120.0)))
            .child(faint("协议", theme).w(px(52.0)).flex_none())
            .child(faint("访问入口", theme).flex_1().min_w(px(170.0)))
            .child(faint("所属客户端", theme).flex_1().min_w(px(110.0)))
            .child(faint("客户端连接", theme).w(px(78.0)).flex_none())
            .child(faint("代理状态", theme).w(px(72.0)).flex_none()),
    );
    for proxy in &frp.proxies {
        let protocol = proxy_protocol_label(proxy);
        let entry = if proxy.entry.trim().is_empty() {
            "—".to_string()
        } else {
            proxy.entry.clone()
        };
        let entry_note = if proxy.entry.trim().is_empty() {
            "尚未建立访问入口".to_string()
        } else if proxy.private {
            "私有代理（访问端需配对）· 业务可达性：未检测".to_string()
        } else {
            "业务可达性：未检测".to_string()
        };
        let client_name = frp.proxy_client_name(proxy);
        let (conn_label, conn_tone) = if proxy.client_known {
            if proxy.client_online {
                ("已连接", StatusTone::Success)
            } else {
                ("已断开", StatusTone::Neutral)
            }
        } else {
            ("未知", StatusTone::Warning)
        };
        let proxy_state = proxy_state_label(proxy);
        let proxy_tone = proxy_state_tone(proxy);
        let mut row = div()
            .p(px(10.0))
            .bg(rgb(theme.surface))
            .border_1()
            .border_color(rgb(theme.border))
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
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(120.0))
                            .truncate()
                            .text_size(px(12.0))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(rgb(theme.text))
                            .child(proxy.name.clone()),
                    )
                    .child(
                        div()
                            .w(px(52.0))
                            .flex_none()
                            .text_size(px(12.0))
                            .text_color(rgb(theme.text))
                            .child(protocol),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(170.0))
                            .flex()
                            .flex_col()
                            .gap(px(1.0))
                            .child(
                                div()
                                    .text_size(px(12.0))
                                    .text_color(rgb(theme.text))
                                    .truncate()
                                    .child(entry),
                            )
                            .child(faint(entry_note, theme)),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w(px(110.0))
                            .truncate()
                            .text_size(px(12.0))
                            .text_color(rgb(theme.text))
                            .child(client_name),
                    )
                    .child(
                        status_pill(conn_label, conn_tone, theme)
                            .flex_none()
                            .w(px(78.0)),
                    )
                    .child(
                        status_pill(proxy_state, proxy_tone, theme)
                            .flex_none()
                            .w(px(72.0)),
                    ),
            )
            .child(faint(
                format!(
                    "当前连接 {} · 今日流量 入 {} B / 出 {} B · 最近启动 {} · 最近关闭 {}",
                    proxy.conns,
                    proxy.today_traffic_in,
                    proxy.today_traffic_out,
                    format_unix_hms(proxy.last_start_at, 0),
                    format_unix_hms(proxy.last_close_at, 0)
                ),
                theme,
            ));
        if proxy.domains.len() > 0 {
            row = row.child(faint(format!("域名：{}", proxy.domains.join(", ")), theme));
        }
        card = card.child(row);
    }
    card
}

fn events_card(model: &AppModel, theme: &Theme) -> Div {
    let frp = &model.frp;
    let mut card = card_bg(theme)
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(subheading("运行记录（已脱敏）", theme));
    if frp.events.is_empty() {
        return card.child(faint("暂无运行记录。", theme));
    }
    for ev in frp.events.iter().rev().take(8) {
        let at = format_rfc3339_hms(&ev.at, model.utc_offset_seconds());
        card = card.child(
            div()
                .flex()
                .flex_row()
                .items_start()
                .gap(px(8.0))
                .child(faint(at, theme).flex_none())
                .child(
                    div()
                        .flex_1()
                        .min_w(px(0.0))
                        .text_size(px(11.5))
                        .text_color(rgb(theme.text_muted))
                        .child(format!("{} · {}", ev.kind, ev.message)),
                ),
        );
    }
    card
}

fn clients_tab(model: &AppModel, theme: &Theme) -> Div {
    let frp = &model.frp;
    let offset = model.utc_offset_seconds();
    let mut card = card_bg(theme)
        .p(px(14.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(subheading("frpc 客户端", theme))
                .child(faint(format!("{} 个", frp.clients.len()), theme)),
        );
    if frp.clients.is_empty() {
        return card.child(
            div()
                .py(px(18.0))
                .flex()
                .flex_col()
                .gap(px(4.0))
                .items_center()
                .child(muted("暂无客户端记录", theme))
                .child(faint(
                    "frps 停止时客户端列表不保留；运行期间连接过的客户端（含已断开）会显示在这里，直到下次重启 frps。",
                    theme,
                )),
        );
    }
    let header = div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .px(px(10.0))
        .py(px(6.0))
        .bg(rgb(theme.surface_alt))
        .rounded(px(8.0));
    card = card.child(
        header
            .child(faint("客户端", theme).flex_1().min_w(px(150.0)))
            .child(faint("连接状态", theme).w(px(76.0)).flex_none())
            .child(faint("来源地址", theme).flex_1().min_w(px(110.0)))
            .child(faint("上线 / 断开", theme).flex_1().min_w(px(150.0)))
            .child(faint("已注册 / 全部", theme).w(px(92.0)).flex_none())
            .child(faint("关联服务", theme).flex_1().min_w(px(130.0))),
    );
    for client in &frp.clients {
        let state_label = client_state_label(client);
        let tone = client_state_tone(client);
        let mut name_block = div()
            .flex_1()
            .min_w(px(150.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .truncate()
                    .text_size(px(12.0))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(theme.text))
                    .child(if client.name.trim().is_empty() {
                        "未命名客户端".to_string()
                    } else {
                        client.name.clone()
                    }),
            );
        let mut meta = Vec::new();
        if !client.client_id.is_empty() {
            meta.push(format!("id {}", client.client_id));
        }
        if !client.hostname.is_empty() && client.hostname != client.name {
            meta.push(client.hostname.clone());
        }
        if !client.version.is_empty() {
            meta.push(format!("v{}", client.version));
        }
        if !meta.is_empty() {
            name_block = name_block.child(faint(meta.join(" · "), theme));
        }
        let source = if client.client_ip.trim().is_empty() {
            "—".to_string()
        } else {
            client.client_ip.clone()
        };
        let times = format!(
            "上线 {} · 断开 {}",
            format_unix_hms(client.last_connected_at, offset),
            format_unix_hms(client.disconnected_at, offset)
        );
        let services = frp.client_proxy_names(client);
        let services_text = if services.is_empty() {
            "—".to_string()
        } else {
            services.join("、")
        };
        card = card.child(
            div()
                .p(px(10.0))
                .bg(rgb(theme.surface))
                .border_1()
                .border_color(rgb(theme.border))
                .rounded(px(10.0))
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(name_block)
                .child(status_pill(state_label, tone, theme).flex_none().w(px(76.0)))
                .child(
                    div()
                        .flex_1()
                        .min_w(px(110.0))
                        .text_size(px(12.0))
                        .text_color(rgb(theme.text))
                        .truncate()
                        .child(source),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(150.0))
                        .text_size(px(11.0))
                        .text_color(rgb(theme.text_muted))
                        .child(times),
                )
                .child(
                    div()
                        .w(px(92.0))
                        .flex_none()
                        .text_size(px(12.0))
                        .text_color(rgb(theme.text))
                        .child(format!("{}/{}", client.registered, client.total)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w(px(130.0))
                        .text_size(px(12.0))
                        .text_color(rgb(theme.text_muted))
                        .truncate()
                        .child(services_text),
                ),
        );
    }
    card
}

fn token_section(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> Div {
    let frp = &model.frp;
    let configured = frp.token_configured;
    let mut box_ = div()
        .p(px(12.0))
        .bg(rgb(theme.surface_alt))
        .border_1()
        .border_color(rgb(theme.border))
        .rounded(px(10.0))
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap(px(8.0))
                .child(subheading("接入令牌 Token", theme))
                .child(
                    status_pill(
                        if configured { "已配置" } else { "未生成" },
                        if configured {
                            StatusTone::Success
                        } else {
                            StatusTone::Warning
                        },
                        theme,
                    ),
                )
                .child(div().flex_1())
                .child(view.record_control_flex_none(
                    "frp-generate-token",
                    secondary_button(
                        "frp-generate-token",
                        if configured { "重新生成 Token" } else { "生成 Token" },
                        theme,
                    )
                    .on_click(cx.listener(|view, _, _, cx| view.frp_generate_token(cx))),
                )),
        )
        .child(
            div()
                .text_size(px(12.0))
                .text_color(rgb(theme.text))
                .child(if configured {
                    format!("配置草稿中的 Token：{}（脱敏显示）", frp.token_masked)
                } else {
                    "尚未生成接入令牌；生成后仅显示一次，请立即保存。".to_string()
                }),
        )
        .child(faint(
            "Token 与 MCP API Key 相互独立，用于 frpc 连接 frps 的 token 认证；桌面状态接口、日志与活动历史只显示脱敏状态，MCP 仅向具备 frp_credentials 高级能力的 Key 返回明文。",
            theme,
        ));
    if let Some(msg) = frp.error_for("token") {
        box_ = box_.child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme.danger))
                .child(msg.to_string()),
        );
    }
    box_
}

fn addresses_section(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> Div {
    let frp = &model.frp;
    let mut section = div()
        .flex()
        .flex_col()
        .gap(px(8.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap(px(8.0))
                .child(subheading("frpc 对外接入地址（可多个）", theme))
                .child(div().flex_1())
                .child(view.record_control_flex_none(
                    "frp-add-address",
                    secondary_button("frp-add-address", "+ 添加接入地址", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.frp_add_address(cx))),
                )),
        )
        .child(faint(
            "人工配置的 frpc 客户端对外访问地址与端口，与上方 frps 本机监听地址分开管理；已启用的地址会用于生成 frpc 配置，并通过 MCP frp_access_info 返回。",
            theme,
        ));
    if frp.form.external_addresses.is_empty() {
        return section.child(
            div()
                .p(px(12.0))
                .bg(rgb(theme.surface_alt))
                .rounded(px(10.0))
                .child(muted(
                    "尚未添加对外接入地址。点击“添加接入地址”填写公网域名/IP 与端口。",
                    theme,
                )),
        );
    }
    for (index, addr) in frp.form.external_addresses.iter().enumerate() {
        let enabled = addr.enabled;
        let mut row = div()
            .p(px(12.0))
            .bg(rgb(theme.surface_alt))
            .border_1()
            .border_color(rgb(theme.border))
            .rounded(px(10.0))
            .flex()
            .flex_col()
            .gap(px(8.0));
        let toggle = checkbox_row(
            named_id("frp-address-enabled", &index.to_string()),
            "启用此接入地址",
            enabled,
            theme,
            cx,
            move |view, cx| view.frp_toggle_address_enabled(cx, index),
        );
        let remove = secondary_button(format!("frp-address-remove-{index}"), "移除", theme)
            .on_click(cx.listener(move |view, _, _, cx| {
                view.frp_remove_address(cx, index)
            }));
        row = row.child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .gap(px(8.0))
                .child(toggle)
                .child(div().flex_1())
                .child(view.record_control_flex_none(
                    format!("frp-address-remove-{index}"),
                    remove,
                )),
        );
        row = row.child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(10.0))
                .child(address_field(
                    "名称（可选）",
                    view,
                    model,
                    theme,
                    index,
                    FrpAddressField::Label,
                    &format!("例如：公网入口（最多 {FRP_MAX_LABEL_LEN} 字）"),
                    cx,
                ))
                .child(address_field(
                    "主机名或 IP",
                    view,
                    model,
                    theme,
                    index,
                    FrpAddressField::Host,
                    "例如 frp.example.com",
                    cx,
                ))
                .child(address_field(
                    "端口",
                    view,
                    model,
                    theme,
                    index,
                    FrpAddressField::Port,
                    "例如 7000",
                    cx,
                )),
        );
        let base = format!("external_addresses[{index}]");
        if frp.error_field.as_deref() == Some(base.as_str()) {
            if let Some(msg) = &frp.error {
                row = row.child(
                    div()
                        .text_size(px(11.0))
                        .text_color(rgb(theme.danger))
                        .child(msg.clone()),
                );
            }
        }
        section = section.child(row);
    }
    section
}

fn config_tab(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> Div {
    let frp = &model.frp;
    let mut card = card_bg(theme)
        .p(px(15.0))
        .flex()
        .flex_col()
        .gap(px(12.0))
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap(px(8.0))
                .child(subheading("frps 服务端配置", theme))
                .child(faint(frp.applied_summary(), theme)),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .gap(px(4.0))
                .child(subheading("本地监听与端口范围", theme))
                .child(faint(
                    "接入监听地址是 frpc 连接 frps 的本机监听地址，不是对外接入地址；应填写本机网卡上的明确 IP（不能使用 0.0.0.0 等通配地址）。",
                    theme,
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(12.0))
                .child(config_field(
                    "接入监听地址（frps 本地监听）",
                    "listen_host",
                    view,
                    model,
                    theme,
                    TextFieldId::FrpListenHost,
                    "127.0.0.1",
                    cx,
                ))
                .child(config_field(
                    "接入监听端口（frpc 连接端口）",
                    "listen_port",
                    view,
                    model,
                    theme,
                    TextFieldId::FrpListenPort,
                    "7000",
                    cx,
                ))
                .child(config_field(
                    "代理监听地址（proxy_bind_addr）",
                    "proxy_bind_host",
                    view,
                    model,
                    theme,
                    TextFieldId::FrpProxyBindHost,
                    "默认同接入监听地址",
                    cx,
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .flex_wrap()
                .gap(px(12.0))
                .child(config_field(
                    "允许映射的端口范围（应用必填）",
                    "allowed_ports",
                    view,
                    model,
                    theme,
                    TextFieldId::FrpAllowedPorts,
                    "例如 6000-6100",
                    cx,
                ))
                .child(config_field(
                    "HTTP 入口端口（可选）",
                    "http_port",
                    view,
                    model,
                    theme,
                    TextFieldId::FrpHttpPort,
                    "留空或 0 表示关闭",
                    cx,
                ))
                .child(config_field(
                    "HTTPS 入口端口（可选）",
                    "https_port",
                    view,
                    model,
                    theme,
                    TextFieldId::FrpHttpsPort,
                    "留空或 0 表示关闭",
                    cx,
                )),
        )
        .child(
            div()
                .flex()
                .flex_row()
                .items_center()
                .flex_wrap()
                .gap(px(8.0))
                .child(checkbox_row(
                    "frp-tls-force",
                    "仅允许 TLS 客户端连接（transport.tls.force=true）",
                    frp.form.tls_force,
                    theme,
                    cx,
                    |view, cx| view.frp_toggle_tls_force(cx),
                ))
                .child(faint(
                    "开启后 frpc 必须配置 transport.tls.enable=true；关闭需自行确保网络安全。",
                    theme,
                )),
        );
    if let Some(msg) = frp.error_for("tls_force") {
        card = card.child(
            div()
                .text_size(px(11.0))
                .text_color(rgb(theme.danger))
                .child(msg.to_string()),
        );
    }
    card = card.child(token_section(view, model, theme, cx));
    card = card.child(addresses_section(view, model, theme, cx));

    // Draft / apply / recovery actions.
    let mut actions = div()
        .flex()
        .flex_row()
        .items_center()
        .flex_wrap()
        .gap(px(8.0))
        .child(view.record_control_flex_none(
            "frp-save-draft",
            secondary_button("frp-save-draft", "保存草稿", theme)
                .on_click(cx.listener(|view, _, window, cx| view.frp_save_draft(window, cx))),
        ))
        .child(view.record_control_flex_none(
            "frp-discard-draft",
            secondary_button("frp-discard-draft", "还原草稿", theme)
                .on_click(cx.listener(|view, _, _, cx| view.frp_discard_draft(cx))),
        ))
        .child(view.record_control_flex_none(
            "frp-apply",
            button("frp-apply", "校验并应用", theme)
                .on_click(cx.listener(|view, _, window, cx| view.frp_begin_apply(window, cx))),
        ));
    if !frp.running {
        actions = actions.child(checkbox_row(
            "frp-apply-start",
            "应用后立即启动 frps",
            frp.apply_start,
            theme,
            cx,
            |view, cx| view.frp_toggle_apply_start(cx),
        ));
    } else {
        actions = actions.child(faint("应用新配置会重启正在运行的 frps", theme));
    }
    card = card.child(actions);
    card = card.child(faint(
        "保存草稿只更新草稿，不重启正在运行的 frps；校验并应用会先做端口冲突与本机网卡检查，失败时保留草稿与上次可用配置。",
        theme,
    ));

    if frp.status == "failed" && frp.applied.is_some() {
        let mut recover = warning_box(
            "应用或启动失败，已保留当前草稿与上次可用配置。可修正配置后重试，或恢复上次可用配置并启动。",
            theme,
        )
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0));
        recover = recover.child(view.record_control_flex_none(
            "frp-config-restore-start",
            secondary_button("frp-config-restore-start", "恢复上次可用配置并启动", theme)
                .on_click(cx.listener(|view, _, _, cx| {
                    view.frp_request_confirm(cx, FrpConfirm::RestoreAndStart)
                })),
        ));
        card = card.child(recover);
    }
    card
}

pub(crate) fn render(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> impl IntoElement {
    let frp = &model.frp;
    let mut content = div().flex().flex_col().gap(px(14.0)).w_full();

    if let Some(token) = &frp.one_time_token {
        content = content.child(view.record_control_in_wrapper(
            "frp-token-panel",
            div().w_full().min_w(px(0.0)).flex().flex_col(),
            token_panel(theme, token, cx),
        ));
    }
    if let Some(err) = frp.display_error() {
        content = content.child(view.record_control_in_wrapper(
            "frp-error-banner",
            div().w_full().min_w(px(0.0)).flex().flex_col(),
            error_box(&err, theme),
        ));
    }
    if let Some(hint) = model.tunnel_refresh_hint() {
        content = content.child(view.record_control_in_wrapper(
            "frp-auto-refresh-hint",
            div().w_full().min_w(px(0.0)).flex().flex_col(),
            warning_box(&hint, theme).w_full().min_w(px(0.0)),
        ));
    }
    if frp.stale {
        let detail = if frp.snapshot_error.trim().is_empty() {
            "无法获取最新状态".to_string()
        } else {
            frp.snapshot_error.clone()
        };
        content = content.child(warning_box(
            &format!("frps 状态快照可能已过期（保留上次快照）：{detail}"),
            theme,
        ));
    }
    content = content.child(hero(view, model, theme, cx));
    content = content.child(tab_bar(view, model, theme, cx));
    let body = match frp.active_tab {
        FrpTabs::Services => div().flex().flex_col().gap(px(14.0))
            .child(services_tab(model, theme))
            .child(events_card(model, theme)),
        FrpTabs::Clients => div().flex().flex_col().gap(px(14.0)).child(clients_tab(model, theme)),
        FrpTabs::Config => div()
            .flex()
            .flex_col()
            .gap(px(14.0))
            .child(config_tab(view, model, theme, cx)),
    };
    content = content.child(body);
    content
}

pub(crate) fn render_confirm_dialog(
    view: &AppView,
    model: &AppModel,
    theme: &Theme,
    cx: &mut Context<AppView>,
) -> AnyElement {
    let Some(confirm) = model.frp.pending_confirm else {
        return div().into_any_element();
    };
    let (title, body, confirm_label) = match confirm {
        FrpConfirm::Apply { start } => {
            if model.frp.running {
                (
                    "确认应用配置并重启 frps？",
                    "应用新配置会重启正在运行的 frps，当前已连接的 frpc 客户端与代理会短暂中断。",
                    "确认应用并重启",
                )
            } else if start {
                (
                    "确认应用配置并启动 frps？",
                    "将保存并应用当前草稿配置，然后启动内嵌 frps 服务。",
                    "确认应用并启动",
                )
            } else {
                (
                    "确认应用配置？",
                    "将保存并应用当前草稿配置；frps 保持停止，可稍后点击“启动服务”。",
                    "确认应用",
                )
            }
        }
        FrpConfirm::Restart => (
            "确认重启 frps？",
            "重启会短暂中断所有已连接的 frpc 客户端与代理，配置保持不变。",
            "确认重启",
        ),
        FrpConfirm::Stop => (
            "确认停止 frps？",
            "停止后所有 frpc 客户端将断开，已注册代理不可用；本次运行的客户端/代理记录会被清空。",
            "确认停止",
        ),
        FrpConfirm::RestoreAndStart => (
            "恢复上次可用配置并启动？",
            "当前草稿修改会被丢弃并恢复为上次可用配置，然后启动 frps。",
            "确认恢复并启动",
        ),
    };
    let confirm_id = format!("frp-confirm-{}", confirm.id());
    let confirm_button = if matches!(confirm, FrpConfirm::Stop) {
        danger_button(confirm_id.clone(), confirm_label, theme)
    } else {
        approval_primary_button(confirm_id.clone(), confirm_label, theme)
    };
    let dialog = div()
        .id("frp-confirm-dialog")
        .w(px(440.0))
        .max_w(px(520.0))
        .p(px(18.0))
        .bg(rgb(theme.surface))
        .border_1()
        .border_color(rgb(theme.border_strong))
        .rounded(px(13.0))
        .flex()
        .flex_col()
        .gap(px(11.0))
        .child(subheading(title, theme))
        .child(muted(body, theme))
        .child(
            div()
                .w_full()
                .flex()
                .flex_row()
                .justify_end()
                .gap(px(8.0))
                .child(view.record_control_flex_none(
                    "frp-confirm-cancel",
                    secondary_button("frp-confirm-cancel", "取消", theme)
                        .on_click(cx.listener(|view, _, _, cx| view.frp_cancel_confirm(cx))),
                ))
                .child(view.record_control_flex_none(
                    confirm_id.clone(),
                    confirm_button
                        .on_click(cx.listener(|view, _, window, cx| view.frp_confirm_primary(window, cx))),
                )),
        );
    div()
        .id("frp-confirm-backdrop")
        .absolute()
        .inset_0()
        .occlude()
        .bg(overlay(theme))
        .flex()
        .items_center()
        .justify_center()
        .child(view.record_control_in_wrapper(
            "frp-confirm-dialog",
            div().flex().items_center().justify_center(),
            dialog,
        ))
        .into_any_element()
}