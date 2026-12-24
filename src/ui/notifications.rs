use gpui::{
    AnyElement, App, Context, FontWeight, MouseButton, ObjectFit, SharedString, Window, div, img,
    prelude::*, px,
};
use jiff::{Zoned, civil::Weekday};

use super::{app_icon, case, display, glass_button, icon_key, key};
use crate::{
    assets::icon,
    config::Store,
    services::{
        Services,
        notifications::{Notification, Notifications, Picture},
    },
    theme::Theme,
};

pub fn short_date(date: &Zoned) -> String {
    let weekday = match date.weekday() {
        Weekday::Monday => "月",
        Weekday::Tuesday => "火",
        Weekday::Wednesday => "水",
        Weekday::Thursday => "木",
        Weekday::Friday => "金",
        Weekday::Saturday => "土",
        Weekday::Sunday => "日",
    };
    format!("{}月{}日({weekday})", date.month(), date.day())
}

fn picture(notification: &Notification, theme: &Theme, cx: &mut App) -> AnyElement {
    let rounded = |image: gpui::Img| {
        image
            .size(px(40.))
            .flex_none()
            .rounded(px(4.))
            .object_fit(ObjectFit::Cover)
            .into_any_element()
    };
    let apps = Services::get(cx).apps;
    let from_app = |cx: &mut App| {
        apps.update(cx, |apps, _| {
            apps.for_window(&notification.app_name)
                .and_then(|entry| entry.icon.clone())
        })
    };
    match &notification.picture {
        Some(Picture::Data(image)) => rounded(img(image.clone())),
        Some(Picture::Path(path)) if path.is_file() => rounded(img(path.clone())),
        Some(Picture::Named(name)) => {
            let path = apps
                .update(cx, |apps, _| apps.icon_for(name))
                .or_else(|| from_app(cx));
            app_icon(path, 40., theme)
        }
        _ => match from_app(cx) {
            Some(path) => app_icon(Some(path), 40., theme),
            None => icon("bell", 24.).text_color(theme.glow).into_any_element(),
        },
    }
}

/// ポップアップとセンターで共通のカード
pub fn card(notification: &Notification, theme: &Theme, cx: &mut App) -> gpui::Stateful<gpui::Div> {
    let id = notification.id;
    let service = Services::get(cx).notifications;
    let time = if notification.received.date() == Zoned::now().date() {
        notification.received.strftime("%H:%M").to_string()
    } else {
        short_date(&notification.received)
    };
    let source: SharedString = if notification.app_name.is_empty() {
        time.into()
    } else {
        format!("{} · {time}", notification.app_name).into()
    };
    let has_default = notification.has_default;

    let actions = notification
        .actions
        .iter()
        .enumerate()
        .map(|(index, (name, label))| {
            let (service, action) = (service.clone(), name.clone());
            key(("action", index), theme.key, false, theme)
                .h(px(32.))
                .px(px(14.))
                .font_weight(FontWeight::BOLD)
                .text_size(px(13.))
                .child(label.clone())
                .on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    service.update(cx, |service, cx| service.activate(id, &action, cx));
                })
        });

    let screen = display(theme)
        .p(px(12.))
        .flex()
        .gap(px(12.))
        .child(picture(notification, theme, cx))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(theme.glow_dim)
                        .child(source),
                )
                .child(
                    div()
                        .font_weight(FontWeight::BOLD)
                        .text_color(if notification.critical {
                            theme.alert
                        } else {
                            theme.glow
                        })
                        .line_clamp(2)
                        .child(notification.summary.clone()),
                )
                .when(!notification.body.is_empty(), |text| {
                    text.child(
                        div()
                            .text_size(px(13.))
                            .line_height(px(19.))
                            .line_clamp(4)
                            .child(notification.body.clone()),
                    )
                }),
        )
        .child(glass_button(("dismiss", id), "close", theme).on_click({
            let service = service.clone();
            move |_, _, cx| {
                cx.stop_propagation();
                service.update(cx, |service, cx| service.dismiss(id, cx));
            }
        }));

    div()
        .id(("notification", id as u64))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(screen)
        .when(!notification.actions.is_empty(), |card| {
            card.child(div().flex().flex_wrap().gap(px(6.)).children(actions))
        })
        .when(has_default, |card| card.cursor_pointer())
        .on_click({
            let service = service.clone();
            move |_, _, cx| {
                if has_default {
                    let service = service.clone();
                    super::overlay::close_then(cx, move |cx| {
                        service.update(cx, |service, cx| service.activate(id, "default", cx));
                    });
                }
            }
        })
        .on_mouse_down(MouseButton::Middle, move |_, _, cx| {
            service.update(cx, |service, cx| service.dismiss(id, cx));
        })
}

pub struct Center;

impl Center {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let service = Services::get(cx).notifications;
        service.update(cx, |service, cx| service.mark_read(cx));
        cx.observe(&service, |_, service, cx| {
            // 開いている間に届いたものは読んだとみなす
            if service.read(cx).unread > 0 {
                service.update(cx, |service, _| service.unread = 0);
            }
            cx.notify();
        })
        .detach();
        Self
    }
}

impl Render for Center {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let service = Services::get(cx).notifications;
        let items = service.read(cx).items.clone();
        let silent = cx.global::<Store>().do_not_disturb;
        let is_empty = items.is_empty();
        let cards: Vec<_> = items
            .iter()
            .map(|item| card(item, &theme, cx).flex_none())
            .collect();

        case(&theme)
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .flex_none()
                    .px(px(14.))
                    .pt(px(12.))
                    .pb(px(6.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex_1()
                            .text_size(px(18.))
                            .font_weight(FontWeight::BOLD)
                            .child("通知"),
                    )
                    .child(
                        icon_key(
                            "silence",
                            if silent { "bell-off" } else { "bell" },
                            if silent { theme.accent } else { theme.key },
                            silent,
                            &theme,
                        )
                        .on_click(|_, _, cx| Notifications::toggle_do_not_disturb(cx)),
                    )
                    .when(!is_empty, |header| {
                        header.child(
                            icon_key("clear", "clear", theme.key, false, &theme).on_click(
                                move |_, _, cx| service.update(cx, |service, cx| service.clear(cx)),
                            ),
                        )
                    }),
            )
            .child(
                div()
                    .id("list")
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .px(px(14.))
                    .pt(px(4.))
                    .pb(px(14.))
                    .gap(px(8.))
                    .children(cards)
                    .when(is_empty, |list| {
                        list.child(
                            display(&theme)
                                .h(px(96.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .text_color(theme.glow_dim)
                                .child("通知はありません"),
                        )
                    }),
            )
    }
}
