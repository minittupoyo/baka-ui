use std::time::Duration;

use anyhow::Result;
use gpui::{
    AnimationExt as _, App, Context, FontWeight, Global, Task, Window, WindowHandle, div,
    layer_shell::*, prelude::*, px, size,
};

use super::{
    LEAVE, LayerSpec, case, display, dock, open_layer,
    overlay::{self, Kind},
    presence,
    quick::volume_icon,
    root,
};
use crate::{assets::icon, config::config, services::Services, theme::Theme};

const WIDTH: f32 = 340.;
const HEIGHT: f32 = 68.;
/// 影と、出てくるときの移動に使う余白
const MARGIN: f32 = 28.;
const SEGMENTS: u32 = 20;
const DURATION: Duration = Duration::from_millis(1500);

#[derive(Clone, Copy, Debug, PartialEq)]
enum Content {
    Volume { percent: u32, muted: bool },
    Microphone { muted: bool },
    Brightness { percent: u32 },
}

#[derive(Clone, Copy, Default)]
enum Current {
    #[default]
    Closed,
    Opening,
    Open(WindowHandle<Osd>),
}

#[derive(Default)]
struct State {
    volume: Option<Content>,
    microphone: Option<Content>,
    brightness: Option<Content>,
    shown: Option<Content>,
    timer: Option<Task<()>>,
    window: Current,
}

impl Global for State {}

fn percent(value: f32) -> u32 {
    (value * 100.).round() as u32
}

/// 変化したときだけ新しい値を返す。最初に値が分かったときは変化とみなさない
fn changed(last: &mut Option<Content>, new: Option<Content>) -> Option<Content> {
    let old = std::mem::replace(last, new);
    new.filter(|new| old.is_some_and(|old| old != *new))
}

pub fn init(cx: &mut App) {
    cx.set_global(State::default());
    let services = Services::get(cx);
    cx.observe(&services.audio, |audio, cx| {
        let audio = audio.read(cx);
        let volume = audio.output.map(|output| Content::Volume {
            percent: percent(output.volume),
            muted: output.muted,
        });
        // 入力音量はアプリが自動で変え続けることがあるので、ミュートだけを見る
        let microphone = audio
            .input
            .map(|input| Content::Microphone { muted: input.muted });
        let state = cx.global_mut::<State>();
        let microphone = changed(&mut state.microphone, microphone);
        let volume = changed(&mut state.volume, volume);
        if let Some(content) = volume.or(microphone) {
            show(content, cx);
        }
    })
    .detach();
    cx.observe(&services.brightness, |brightness, cx| {
        let brightness = brightness.read(cx).level.map(|level| Content::Brightness {
            percent: percent(level),
        });
        let state = cx.global_mut::<State>();
        if let Some(content) = changed(&mut state.brightness, brightness) {
            show(content, cx);
        }
    })
    .detach();
}

fn show(content: Content, cx: &mut App) {
    // これらのパネルには同じ値が出ている
    if [Kind::Quick, Kind::Sound]
        .iter()
        .any(|kind| overlay::is_showing(kind, cx))
    {
        return;
    }
    let timer = cx.spawn(async move |cx| {
        cx.background_executor().timer(DURATION).await;
        cx.update(|cx| cx.global_mut::<State>().shown = None);
        cx.background_executor().timer(LEAVE).await;
        cx.update(sync);
    });
    let state = cx.global_mut::<State>();
    state.shown = Some(content);
    state.timer = Some(timer);
    sync(cx);
}

fn sync(cx: &mut App) {
    let state = cx.global::<State>();
    match (state.shown.is_some(), state.window) {
        (true, Current::Closed) => {
            cx.global_mut::<State>().window = Current::Opening;
            let window = open(cx);
            cx.spawn(async move |cx| {
                let window = window.await;
                cx.update(|cx| match window {
                    Ok(window) => {
                        cx.global_mut::<State>().window = Current::Open(window);
                        // 開いている間に時間切れになっていれば閉じる
                        sync(cx);
                    }
                    Err(error) => {
                        cx.global_mut::<State>().window = Current::Closed;
                        log::error!("failed to show OSD: {error:#}");
                    }
                });
            })
            .detach();
        }
        (false, Current::Open(window)) => {
            cx.global_mut::<State>().window = Current::Closed;
            cx.defer(move |cx| {
                window
                    .update(cx, |_, window, _| window.remove_window())
                    .ok();
            });
        }
        _ => {}
    }
}

fn open(cx: &mut App) -> Task<Result<WindowHandle<Osd>>> {
    let display = Services::get(cx).compositor.read(cx).focused_display(cx);
    let bottom = if config(cx).dock.autohide {
        dock::RESERVED
    } else {
        0.
    };
    open_layer(
        LayerSpec {
            namespace: "baka-osd",
            display,
            layer: Layer::Overlay,
            anchor: Anchor::BOTTOM,
            size: size(px(WIDTH + MARGIN * 2.), px(HEIGHT + MARGIN * 2. + bottom)),
            exclusive_zone: px(0.),
            keyboard: KeyboardInteractivity::None,
        },
        cx,
        move |window, cx| {
            cx.observe_global::<State>(|_, cx| cx.notify()).detach();
            // 出力が外れて閉じられたら、次の変化で開き直す
            let id = window.window_handle().window_id();
            cx.on_release(move |_, cx| {
                let state = cx.global_mut::<State>();
                if let Current::Open(window) = state.window
                    && window.window_id() == id
                {
                    state.window = Current::Closed;
                }
            })
            .detach();
            window.set_input_region(Some(&[]));
            Osd {
                bottom: bottom + MARGIN,
                content: cx.global::<State>().shown,
            }
        },
    )
}

struct Osd {
    bottom: f32,
    content: Option<Content>,
}

fn meter(percent: u32, dim: bool, theme: &Theme) -> impl IntoElement {
    let lit = (percent * SEGMENTS).div_ceil(100);
    let on = if dim { theme.glow_dim } else { theme.glow };
    let off = theme.glass_hover;
    div()
        .flex_1()
        .h(px(20.))
        .flex()
        .gap(px(3.))
        .children((0..SEGMENTS).map(move |index| {
            div()
                .flex_1()
                .rounded(px(1.5))
                .bg(if index < lit { on } else { off })
        }))
}

impl Render for Osd {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        // 消えていく間は最後の値を見せる
        self.content = cx.global::<State>().shown.or(self.content);
        let bottom = self.bottom;

        let (name, dim, level) = match self.content {
            Some(Content::Volume { percent, muted }) => (
                volume_icon(percent as f32 / 100., muted),
                muted,
                Some(percent),
            ),
            Some(Content::Brightness { percent }) => ("brightness", false, Some(percent)),
            Some(Content::Microphone { muted }) => {
                (if muted { "mic-off" } else { "mic" }, muted, None)
            }
            None => return root(cx),
        };
        let color = if dim { theme.glow_dim } else { theme.glow };

        let screen = display(&theme)
            .size_full()
            .px(px(16.))
            .flex()
            .items_center()
            .gap(px(14.))
            .text_color(color)
            .font_weight(FontWeight::BOLD)
            .child(icon(name, 24.).text_color(color))
            .map(|screen| match level {
                Some(level) => screen.child(meter(level, dim, &theme)).child(
                    div()
                        .w(px(52.))
                        .flex_none()
                        .whitespace_nowrap()
                        .text_right()
                        .text_size(px(22.))
                        .line_height(px(28.))
                        .child(level.to_string()),
                ),
                None => screen.child(if dim {
                    "マイクをミュート中"
                } else {
                    "マイクはオン"
                }),
            });

        root(cx).child(
            case(&theme)
                .absolute()
                .left(px(MARGIN))
                .w(px(WIDTH))
                .h(px(HEIGHT))
                .p(px(8.))
                .child(screen)
                .with_spring(
                    "presence",
                    presence(cx.global::<State>().shown.is_some()),
                    move |case, progress| {
                        case.opacity(progress)
                            .bottom(px(bottom - 12. * (1. - progress)))
                    },
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_value_is_not_a_change() {
        let volume = |percent| {
            Some(Content::Volume {
                percent,
                muted: false,
            })
        };
        let mut last = None;
        assert_eq!(changed(&mut last, volume(40)), None);
        assert_eq!(changed(&mut last, volume(40)), None);
        assert_eq!(changed(&mut last, volume(45)), volume(45));
        assert_eq!(changed(&mut last, None), None);
        assert_eq!(changed(&mut last, volume(50)), None);
    }
}
