use gpui::{App, Context, FontWeight, ObjectFit, SharedString, Window, div, img, prelude::*, px};

use super::{DEPTH, case, display, icon_key, key, led, overlay, slider};
use crate::{
    assets::icon,
    config::Store,
    services::{Services, media::Control, notifications::Notifications, session::Power},
    theme::Theme,
};

pub fn volume_icon(volume: f32, muted: bool) -> &'static str {
    if muted || volume <= 0. {
        "volume-off"
    } else if volume < 0.5 {
        "volume-low"
    } else {
        "volume-high"
    }
}

pub struct Quick {
    /// もう一度押すと実行される
    confirming: Option<Power>,
}

impl Quick {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let services = Services::get(cx);
        cx.observe(&services.audio, |_, _, cx| cx.notify()).detach();
        cx.observe(&services.battery, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&services.bluetooth, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&services.brightness, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&services.media, |_, _, cx| cx.notify()).detach();
        cx.observe(&services.network, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&services.notifications, |_, _, cx| cx.notify())
            .detach();
        services
            .brightness
            .update(cx, |brightness, cx| brightness.refresh(cx));
        Self { confirming: None }
    }

    fn power_button(
        &self,
        power: Power,
        name: &'static str,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let confirming = self.confirming == Some(power);
        let tone = if confirming { theme.danger } else { theme.key };
        icon_key(name, name, tone, false, theme).on_click(cx.listener(move |this, _, _, cx| {
            if power.is_destructive() && this.confirming != Some(power) {
                this.confirming = Some(power);
                cx.notify();
            } else {
                overlay::close(cx);
                power.run(cx);
            }
        }))
    }
}

fn tile(
    id: &'static str,
    name: &'static str,
    label: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    active: bool,
    theme: &Theme,
    toggle: impl Fn(&mut App) + 'static,
) -> impl IntoElement {
    let tone = if active { theme.accent } else { theme.key };
    key(id, tone, active, theme)
        .h(px(60.))
        .min_w_0()
        .px(px(12.))
        .gap(px(10.))
        .child(icon(name, 22.).text_color(tone.ink))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .truncate()
                        .font_weight(FontWeight::BOLD)
                        .child(label.into()),
                )
                .child(
                    div()
                        .truncate()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .child(detail.into()),
                ),
        )
        .child(led(active, theme))
        .on_click(move |_, _, cx| toggle(cx))
}

fn on_off(on: bool) -> &'static str {
    if on { "オン" } else { "オフ" }
}

impl Render for Quick {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let services = Services::get(cx);
        let mut tiles = Vec::new();

        let network = services.network.read(cx).status.clone();
        if network.has_wifi {
            let service = services.network.clone();
            let detail = match &network.connection {
                Some((false, name)) if network.wifi_enabled => name.clone(),
                _ => on_off(network.wifi_enabled).into(),
            };
            let name = if network.wifi_enabled {
                "wifi"
            } else {
                "wifi-off"
            };
            tiles.push(
                tile(
                    "wifi",
                    name,
                    "Wi-Fi",
                    detail,
                    network.wifi_enabled,
                    &theme,
                    move |cx| {
                        service.update(cx, |service, cx| service.toggle_wifi(cx));
                    },
                )
                .into_any_element(),
            );
        }
        let bluetooth = services.bluetooth.read(cx).status.clone();
        if bluetooth.adapter.is_some() {
            let service = services.bluetooth.clone();
            let detail = if bluetooth.powered && !bluetooth.connected.is_empty() {
                bluetooth.connected.join(", ")
            } else {
                on_off(bluetooth.powered).into()
            };
            tiles.push(
                tile(
                    "bluetooth",
                    "bluetooth",
                    "Bluetooth",
                    detail,
                    bluetooth.powered,
                    &theme,
                    move |cx| service.update(cx, |service, cx| service.toggle(cx)),
                )
                .into_any_element(),
            );
        }
        let silent = cx.global::<Store>().do_not_disturb;
        tiles.push(
            tile(
                "silence",
                if silent { "bell-off" } else { "bell" },
                "おやすみモード",
                on_off(silent),
                silent,
                &theme,
                Notifications::toggle_do_not_disturb,
            )
            .into_any_element(),
        );
        if let Some(input) = services.audio.read(cx).input {
            let service = services.audio.clone();
            tiles.push(
                tile(
                    "microphone",
                    if input.muted { "mic-off" } else { "mic" },
                    "マイク",
                    if input.muted {
                        "ミュート中"
                    } else {
                        "オン"
                    },
                    !input.muted,
                    &theme,
                    move |cx| service.update(cx, |service, cx| service.toggle_input(cx)),
                )
                .into_any_element(),
            );
        }

        let volume = services.audio.read(cx).output.map(|output| {
            let (service, mute) = (services.audio.clone(), services.audio.clone());
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    icon_key(
                        "mute",
                        volume_icon(output.volume, output.muted),
                        theme.key,
                        output.muted,
                        &theme,
                    )
                    .on_click(move |_, _, cx| {
                        mute.update(cx, |service, cx| service.toggle_output(cx));
                    }),
                )
                .child(slider(
                    "volume",
                    if output.muted { 0. } else { output.volume },
                    theme,
                    window,
                    cx,
                    move |value, cx| {
                        service.update(cx, |service, cx| service.set_volume(value, cx))
                    },
                ))
                .child(
                    div()
                        .w(px(32.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::BOLD)
                        .text_right()
                        .child(format!("{:.0}", output.volume * 100.)),
                )
        });
        let brightness = services.brightness.read(cx).level.map(|level| {
            let service = services.brightness.clone();
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .size(px(36.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(icon("brightness", 20.).text_color(theme.ink)),
                )
                .child(slider(
                    "brightness",
                    level,
                    theme,
                    window,
                    cx,
                    move |value, cx| {
                        service.update(cx, |service, cx| service.set(value, cx));
                    },
                ))
                .child(
                    div()
                        .w(px(32.))
                        .text_size(px(12.))
                        .font_weight(FontWeight::BOLD)
                        .text_right()
                        .child(format!("{:.0}", level * 100.)),
                )
        });

        let media = services.media.read(cx).track.clone().map(|track| {
            let control = |id: &'static str, tone, control: Control| {
                let service = services.media.clone();
                icon_key(id, id, tone, false, &theme).on_click(move |_, _, cx| {
                    service.update(cx, |service, cx| service.control(control, cx));
                })
            };
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(
                    display(&theme)
                        .flex_1()
                        .min_w_0()
                        .p(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .child(match track.art {
                            Some(path) => img(path)
                                .size(px(44.))
                                .flex_none()
                                .rounded(px(4.))
                                .object_fit(ObjectFit::Cover)
                                .into_any_element(),
                            None => icon("note", 26.).text_color(theme.glow).into_any_element(),
                        })
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(
                                    div()
                                        .truncate()
                                        .font_weight(FontWeight::BOLD)
                                        .text_color(theme.glow)
                                        .child(track.title),
                                )
                                .child(
                                    div()
                                        .truncate()
                                        .text_size(px(12.))
                                        .text_color(theme.glow_dim)
                                        .child(track.artist),
                                ),
                        ),
                )
                .child(
                    div()
                        .flex()
                        .gap(px(5.))
                        .child(control("previous", theme.key, Control::Previous))
                        .child(control(
                            if track.playing { "pause" } else { "play" },
                            theme.accent,
                            Control::PlayPause,
                        ))
                        .child(control("next", theme.key, Control::Next)),
                )
        });

        let note = match self.confirming {
            Some(Power::Logout) => Some("ログアウトする?".into()),
            Some(Power::Reboot) => Some("再起動する?".into()),
            Some(Power::Shutdown) => Some("電源を切る?".into()),
            _ => services
                .battery
                .read(cx)
                .charge
                .map(|charge| format!("バッテリー {}%", charge.percent)),
        };
        let footer = div()
            .flex()
            .items_center()
            .gap(px(5.))
            .child(
                icon_key("wallpaper", "wallpaper", theme.key, false, &theme).on_click(
                    |_, _, cx| overlay::toggle(overlay::Kind::Wallpapers, None, None, cx),
                ),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .px(px(6.))
                    .truncate()
                    .text_size(px(12.))
                    .font_weight(FontWeight::BOLD)
                    .children(note),
            )
            .child(self.power_button(Power::Lock, "lock", &theme, cx))
            .child(self.power_button(Power::Suspend, "sleep", &theme, cx))
            .child(self.power_button(Power::Logout, "logout", &theme, cx))
            .child(self.power_button(Power::Reboot, "restart", &theme, cx))
            .child(self.power_button(Power::Shutdown, "power", &theme, cx));

        case(&theme)
            .p(px(14.))
            .pb(px(14. - DEPTH / 2.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child({
                let last = tiles.len() - 1;
                div()
                    .grid()
                    .grid_cols(2)
                    .gap(px(8.))
                    .children(tiles.into_iter().enumerate().map(|(index, tile)| {
                        div()
                            .min_w_0()
                            // 奇数個なら最後のタイルで行を埋める
                            .when(index == last && last % 2 == 0, |cell| cell.col_span_full())
                            .child(tile)
                    }))
            })
            .children(volume)
            .children(brightness)
            .children(media)
            .child(footer)
    }
}
