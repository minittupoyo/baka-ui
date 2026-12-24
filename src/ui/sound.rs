use std::{cell::Cell, rc::Rc};

use gpui::{
    AnimationExt as _, AnyElement, App, Context, Div, FontWeight, Pixels, ScrollHandle,
    SharedString, SpringAnimation, SpringConfig, Window, div, prelude::*, px,
};

use super::{
    DEPTH, app_icon, case, display, icon_key, key, led, quick::volume_icon, slider, track_bounds,
};
use crate::{
    assets::icon,
    services::{
        Services,
        audio::{Card, Device, Direction, Level, Port, Stream, Target},
    },
    theme::Theme,
};

/// ミュートのキー、フェーダー、数値の1行
pub fn level_row(
    target: Target,
    name: &'static str,
    level: Level,
    theme: Theme,
    window: &mut Window,
    cx: &mut App,
) -> Div {
    let (service, mute) = {
        let audio = Services::get(cx).audio;
        (audio.clone(), audio)
    };
    let id = |part: &str| SharedString::from(format!("{part} {target:?}"));
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(
            icon_key(id("mute"), name, theme.key, level.muted, &theme).on_click(move |_, _, cx| {
                mute.update(cx, |service, cx| service.toggle_mute(target, cx));
            }),
        )
        .child(slider(
            id("volume"),
            if level.muted { 0. } else { level.volume },
            theme,
            window,
            cx,
            move |value, cx| {
                service.update(cx, |service, cx| service.set_volume(target, value, cx));
            },
        ))
        .child(
            div()
                .w(px(32.))
                .flex_none()
                .whitespace_nowrap()
                .text_size(px(12.))
                .font_weight(FontWeight::BOLD)
                .text_right()
                .child(format!("{:.0}", level.volume * 100.)),
        )
}

const PROFILE: f32 = 34.;
const GAP: f32 = 5.;
/// 行き過ぎると余白が見えるので、跳ねない強さにする
const EXPAND: SpringConfig = SpringConfig::new(520., 46., 1.);

#[derive(Clone, Copy, PartialEq)]
enum Tab {
    Output,
    Input,
    Apps,
    Modes,
}

impl Tab {
    const ALL: [(Self, &'static str, &'static str); 4] = [
        (Self::Output, "出力", "speaker"),
        (Self::Input, "入力", "mic"),
        (Self::Apps, "アプリ", "window"),
        (Self::Modes, "モード", "tune"),
    ];
}

pub struct Sound {
    tab: Tab,
    scroll: ScrollHandle,
    /// タブを切り替えた回数と、そのときの表示の高さ
    switched: (usize, Option<Pixels>),
    content_height: Rc<Cell<Pixels>>,
    /// モードの一覧を開いているカード
    expanded: Option<String>,
}

impl Sound {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let audio = Services::get(cx).audio;
        cx.observe(&audio, |_, _, cx| cx.notify()).detach();
        audio.update(cx, |audio, _| audio.set_mixing(true));
        cx.on_release(|_, cx| {
            // 開き直した場合は新しいパネルが先に有効にしている
            let reopened = super::overlay::is_showing(&super::overlay::Kind::Sound, cx);
            Services::get(cx)
                .audio
                .update(cx, |audio, _| audio.set_mixing(reopened));
        })
        .detach();
        Self {
            tab: Tab::Output,
            scroll: ScrollHandle::new(),
            switched: (0, None),
            content_height: Rc::default(),
            expanded: None,
        }
    }
}

fn empty(label: &'static str, theme: &Theme) -> Div {
    display(theme)
        .h(px(72.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .text_color(theme.glow_dim)
        .child(label)
}

fn two_lines(title: String, detail: String) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .child(div().truncate().font_weight(FontWeight::BOLD).child(title))
        .when(!detail.is_empty(), |text| {
            text.child(
                div()
                    .truncate()
                    .text_size(px(12.))
                    .line_height(px(16.))
                    .child(detail),
            )
        })
}

fn device_key(
    device: Device,
    name: &'static str,
    theme: &Theme,
    direction: Direction,
    cx: &App,
) -> impl IntoElement {
    let tone = if device.default {
        theme.accent
    } else {
        theme.key
    };
    let service = Services::get(cx).audio;
    let id = device.id;
    key(SharedString::from(id.clone()), tone, device.default, theme)
        .h(px(50.))
        .flex_none()
        .px(px(12.))
        .gap(px(12.))
        .child(icon(name, 20.).text_color(tone.ink))
        .child(two_lines(device.title, device.detail))
        .child(led(device.default, theme))
        .on_click(move |_, _, cx| {
            service.update(cx, |service, cx| service.select(direction, &id, cx));
        })
}

impl Sound {
    fn card(&self, card: Card, theme: &Theme, cx: &mut Context<Self>) -> Div {
        let expanded = self.expanded.as_ref() == Some(&card.name);
        let label = |name: &str| {
            let profile = card.profiles.iter().find(|profile| profile.name == name);
            profile.map_or_else(|| name.to_string(), |profile| profile.label.clone())
        };
        let header = key(
            SharedString::from(format!("card {}", card.name)),
            theme.key,
            expanded,
            theme,
        )
        .h(px(50.))
        .px(px(12.))
        .gap(px(12.))
        .child(icon("tune", 20.).text_color(theme.key.ink))
        .child(two_lines(card.title.clone(), label(&card.active)))
        .on_click(cx.listener({
            let name = card.name.clone();
            move |this, _, _, cx| {
                this.expanded = (!expanded).then(|| name.clone());
                cx.notify();
            }
        }));

        let height = card.profiles.len() as f32 * (PROFILE + DEPTH + GAP);
        let profiles = card.profiles.iter().map(|profile| {
            let active = profile.name == card.active;
            let tone = if active { theme.accent } else { theme.key };
            let service = Services::get(cx).audio;
            let (card, name) = (card.name.clone(), profile.name.clone());
            key(
                SharedString::from(format!("{card} {name}")),
                tone,
                active,
                theme,
            )
            .h(px(PROFILE))
            .flex_none()
            .ml(px(12.))
            .px(px(12.))
            .gap(px(12.))
            .text_size(px(12.))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(profile.label.clone()),
            )
            .child(led(active, theme))
            .on_click(move |_, _, cx| {
                service.update(cx, |service, cx| service.set_profile(&card, &name, cx));
            })
        });
        div().flex_none().flex().flex_col().child(header).child(
            div()
                .overflow_hidden()
                .child(
                    div()
                        .pt(px(GAP))
                        .flex()
                        .flex_col()
                        .gap(px(GAP))
                        .children(profiles),
                )
                .with_spring(
                    SharedString::from(format!("expand {}", card.name)),
                    SpringAnimation::new(EXPAND).to(px(if expanded { height } else { 0. })),
                    |list, height| list.h(height.max(px(0.))),
                ),
        )
    }
}

fn stream_row(stream: Stream, theme: Theme, window: &mut Window, cx: &mut App) -> Div {
    let apps = Services::get(cx).apps;
    let path = apps.update(cx, |apps, _| {
        apps.for_window(&stream.binary)
            .or_else(|| apps.for_window(&stream.app))
            .and_then(|entry| entry.icon.clone())
    });
    let title = if stream.title == stream.app {
        String::new()
    } else {
        stream.title
    };
    div()
        .flex_none()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(10.))
                .child(app_icon(path, 28., &theme))
                .child(two_lines(stream.app, title)),
        )
        .child(level_row(
            Target::Stream(stream.id),
            volume_icon(stream.level.volume, stream.level.muted),
            stream.level,
            theme,
            window,
            cx,
        ))
}

impl Render for Sound {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let service = Services::get(cx).audio;
        let (mixer, output, input) = {
            let audio = service.read(cx);
            (audio.mixer.clone(), audio.output, audio.input)
        };

        let mut rows: Vec<AnyElement> = Vec::new();
        match self.tab {
            Tab::Output => {
                for device in mixer.outputs {
                    let name = match device.port {
                        Port::Speaker => "speaker",
                        Port::Headphones => "headphones",
                        Port::Monitor => "monitor",
                    };
                    rows.push(
                        device_key(device, name, &theme, Direction::Output, cx).into_any_element(),
                    );
                }
                if let Some(level) = output {
                    let name = volume_icon(level.volume, level.muted);
                    rows.push(
                        level_row(Target::Output, name, level, theme, window, cx)
                            .into_any_element(),
                    );
                }
            }
            Tab::Input => {
                for device in mixer.inputs {
                    rows.push(
                        device_key(device, "mic", &theme, Direction::Input, cx).into_any_element(),
                    );
                }
                if let Some(level) = input {
                    let name = if level.muted { "mic-off" } else { "mic" };
                    rows.push(
                        level_row(Target::Input, name, level, theme, window, cx).into_any_element(),
                    );
                }
            }
            Tab::Apps => {
                for stream in mixer.streams {
                    rows.push(stream_row(stream, theme, window, cx).into_any_element());
                }
            }
            Tab::Modes => {
                for card in mixer.cards {
                    rows.push(self.card(card, &theme, cx).into_any_element());
                }
            }
        }
        if rows.is_empty() {
            let label = match self.tab {
                Tab::Output => "出力先がありません",
                Tab::Input => "入力元がありません",
                Tab::Apps => "音を出しているアプリはありません",
                Tab::Modes => "切り替えられるデバイスがありません",
            };
            rows.push(empty(label, &theme).into_any_element());
        }

        let tabs = Tab::ALL.map(|(tab, label, name)| {
            let selected = self.tab == tab;
            let tone = if selected { theme.accent } else { theme.key };
            key(label, tone, selected, &theme)
                .flex_1()
                .h(px(38.))
                .gap(px(6.))
                .text_size(px(13.))
                .font_weight(FontWeight::BOLD)
                .child(icon(name, 16.).text_color(tone.ink))
                .child(label)
                .on_click(cx.listener(move |this, _, _, cx| {
                    if this.tab == tab {
                        return;
                    }
                    this.tab = tab;
                    this.switched = (this.switched.0 + 1, Some(this.scroll.bounds().size.height));
                    this.scroll.set_offset(Default::default());
                    cx.notify();
                }))
        });

        let (switches, previous) = self.switched;
        let height = self.content_height.clone();

        case(&theme)
            .min_h_0()
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .id("sound")
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(
                        div()
                            .relative()
                            .flex_none()
                            .p(px(14.))
                            .pb(px(8.))
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(track_bounds({
                                let height = height.clone();
                                move |bounds, _| height.set(bounds.size.height)
                            }))
                            .children(rows),
                    )
                    .with_spring(
                        ("tab", switches),
                        SpringAnimation::new(EXPAND).to(0.).from(1.),
                        move |list, rest| match previous {
                            // 落ち着いたら中身の高さに任せる
                            Some(previous) if rest > 0.001 => {
                                list.h(height.get() + (previous - height.get()) * rest)
                            }
                            _ => list,
                        },
                    ),
            )
            // パネルは下端が固定なので、下に置けば切り替えても動かない
            .child(
                div()
                    .flex_none()
                    .px(px(14.))
                    .pt(px(4.))
                    .pb(px(12.))
                    .flex()
                    .gap(px(6.))
                    .children(tabs),
            )
    }
}
