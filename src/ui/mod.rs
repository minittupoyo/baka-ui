pub mod dock;
pub mod input;
pub mod launcher;
pub mod menu;
pub mod notifications;
pub mod osd;
pub mod overlay;
pub mod popups;
pub mod quick;
pub mod screens;
pub mod sound;
pub mod wallpaper;
pub mod wallpapers;

use std::{cell::Cell, path::PathBuf, rc::Rc, time::Duration};

use anyhow::Result;
use gpui::{
    AnyElement, App, Bounds, BoxShadow, Context, DisplayId, Div, ElementId, Font, FontFallbacks,
    FontWeight, Hsla, InputEvent as _, MouseButton, MouseDownEvent, MouseExitEvent, MouseMoveEvent,
    MouseUpEvent, ObjectFit, Pixels, Size, SpringAnimation, SpringConfig, Stateful, Task, Window,
    WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowKind, WindowOptions, canvas, div,
    fill, img, layer_shell::*, point, prelude::*, px,
};

use crate::{
    assets::icon,
    config::config,
    theme::{Theme, Tone},
};

pub struct LayerSpec {
    pub namespace: &'static str,
    pub display: Option<DisplayId>,
    pub layer: Layer,
    pub anchor: Anchor,
    /// 0の辺はコンポジタが決める
    pub size: Size<Pixels>,
    pub exclusive_zone: Pixels,
    pub keyboard: KeyboardInteractivity,
}

pub fn open_layer<V: Render>(
    spec: LayerSpec,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> Task<Result<WindowHandle<V>>> {
    cx.open_window(
        WindowOptions {
            titlebar: None,
            window_bounds: Some(WindowBounds::Windowed(Bounds {
                origin: point(px(0.), px(0.)),
                size: spec.size,
            })),
            display_id: spec.display,
            app_id: Some("baka-ui".into()),
            window_background: if spec.layer == Layer::Background {
                WindowBackgroundAppearance::Opaque
            } else {
                WindowBackgroundAppearance::Transparent
            },
            // レイヤーは非アクティブ扱いが普通なので、描画を間引かせない
            inactive_frame_interval: None,
            kind: WindowKind::LayerShell(LayerShellOptions {
                namespace: spec.namespace.into(),
                layer: spec.layer,
                anchor: spec.anchor,
                exclusive_zone: Some(spec.exclusive_zone),
                keyboard_interactivity: spec.keyboard,
                ..Default::default()
            }),
            ..Default::default()
        },
        |window, cx| cx.new(|cx| build(window, cx)),
    )
}

fn font(cx: &App) -> Font {
    Font {
        family: config(cx).font.clone().into(),
        features: Default::default(),
        fallbacks: Some(FontFallbacks::from_fonts(vec![
            "Noto Sans CJK JP".into(),
            "Noto Color Emoji".into(),
        ])),
        weight: Default::default(),
        style: Default::default(),
    }
}

/// 数字の幅を揃えた文字列。LINE Seed JPには等幅数字がない
pub fn digits(text: &str, size: f32, weight: FontWeight, window: &Window, cx: &App) -> Div {
    let system = window.text_system();
    let id = system.resolve_font(&Font { weight, ..font(cx) });
    let width = ('0'..='9')
        .filter_map(|digit| system.advance(id, px(size), digit).ok())
        .map(|advance| advance.width)
        .fold(px(0.), Pixels::max)
        .ceil();
    div()
        .flex()
        .flex_none()
        .text_size(px(size))
        .font_weight(weight)
        .children(text.chars().map(|character| {
            div()
                .flex_none()
                .whitespace_nowrap()
                .when(character.is_ascii_digit(), |cell| {
                    cell.w(width).text_center()
                })
                .child(character.to_string())
        }))
}

pub fn root(cx: &App) -> Div {
    div()
        .size_full()
        .font(font(cx))
        .text_size(px(14.))
        .line_height(px(20.))
        .text_color(Theme::get(cx).ink)
        .child(clear_hover_on_exit())
}

/// GPUI 0.3はポインタが離れてもカーソル位置を更新せず、ホバーが残り続ける
fn clear_hover_on_exit() -> impl IntoElement {
    canvas(
        |_, _, _| {},
        |_, _, window, _| {
            window.on_mouse_event(|event: &MouseExitEvent, phase, window, cx| {
                if !phase.bubble() || event.pressed_button.is_some() {
                    return;
                }
                let outside = MouseMoveEvent {
                    position: point(px(-1000.), px(-1000.)),
                    pressed_button: None,
                    modifiers: event.modifiers,
                };
                window.defer(cx, move |window, cx| {
                    window.dispatch_event(outside.to_platform_input(), cx);
                });
            });
        },
    )
    .absolute()
    .size_0()
}

/// 消える動きを見せてから窓を閉じるまでの時間
pub const LEAVE: Duration = Duration::from_millis(130);

/// 0と1の間を動く。途中で向きが変わっても滑らかにつながる
pub fn presence(visible: bool) -> SpringAnimation<f32> {
    let config = if visible {
        SpringConfig::new(900., 60., 1.)
    } else {
        SpringConfig::new(2500., 100., 1.)
    };
    SpringAnimation::new(config)
        .to(if visible { 1. } else { 0. })
        .from(0.)
}

/// キーの高さ。押すとこの分だけ沈む
pub const DEPTH: f32 = 4.;

fn shade(color: Hsla, y: f32, blur: f32, inset: bool) -> BoxShadow {
    BoxShadow {
        color,
        offset: point(px(0.), px(y)),
        blur_radius: px(blur),
        spread_radius: px(0.),
        inset,
    }
}

/// キーと表示窓を載せる筐体
pub fn case(theme: &Theme) -> Div {
    div()
        .bg(theme.case)
        .text_color(theme.ink)
        .rounded(px(14.))
        .shadow(vec![
            shade(theme.shadow, 8., 18., false),
            shade(theme.case_edge, DEPTH, 0., false),
            shade(theme.shine, 1.5, 0., true),
        ])
}

/// 押せるもの。downなら沈んだまま
pub fn key(id: impl Into<ElementId>, tone: Tone, down: bool, theme: &Theme) -> Stateful<Div> {
    let shine = theme.shine;
    let shadow = move |depth| {
        vec![
            shade(tone.edge, depth, 0., false),
            shade(shine, 1.5, 0., true),
        ]
    };
    let sunk = DEPTH - 1.;
    div()
        .id(id)
        .relative()
        .mb(px(DEPTH))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(8.))
        .bg(tone.face)
        .text_color(tone.ink)
        .cursor_pointer()
        .map(|key| {
            if down {
                key.top(px(sunk)).shadow(shadow(1.))
            } else {
                key.shadow(shadow(DEPTH))
            }
        })
        .hover(move |style| style.bg(tone.hover))
        .active(move |style| style.top(px(sunk)).shadow(shadow(1.)))
}

pub fn icon_key(
    id: impl Into<ElementId>,
    name: &'static str,
    tone: Tone,
    down: bool,
    theme: &Theme,
) -> Stateful<Div> {
    key(id, tone, down, theme)
        .size(px(36.))
        .flex_none()
        .child(icon(name, 18.).text_color(tone.ink))
}

/// 情報を映す表示窓
pub fn display(theme: &Theme) -> Div {
    div()
        .bg(theme.glass)
        .text_color(theme.glow_text)
        .rounded(px(8.))
        .shadow(vec![
            shade(theme.shine, 1., 0., false),
            shade(gpui::black().opacity(0.5), 2., 5., true),
        ])
}

/// 表示窓の中に置くボタン
pub fn glass_button(id: impl Into<ElementId>, name: &'static str, theme: &Theme) -> Stateful<Div> {
    let hover = theme.glass_hover;
    div()
        .id(id)
        .size(px(26.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(5.))
        .cursor_pointer()
        .hover(move |style| style.bg(hover))
        .child(icon(name, 14.).text_color(theme.glow_dim))
}

pub fn led(on: bool, theme: &Theme) -> Div {
    div()
        .w(px(12.))
        .h(px(6.))
        .p(px(1.))
        .flex_none()
        .rounded(px(3.))
        .bg(theme.glass)
        .when(on, |led| {
            led.child(div().size_full().rounded(px(2.)).bg(theme.glow))
        })
}

pub fn app_icon(path: Option<PathBuf>, size: f32, theme: &Theme) -> AnyElement {
    let muted = theme.ink_muted;
    let fallback = move || {
        icon("window", size * 0.8)
            .text_color(muted)
            .into_any_element()
    };
    let frame = div()
        .size(px(size))
        .flex_none()
        .flex()
        .items_center()
        .justify_center();
    match path {
        Some(path) => frame
            .child(
                img(path)
                    .size_full()
                    .object_fit(ObjectFit::Contain)
                    .with_fallback(fallback),
            )
            .into_any_element(),
        None => frame.child(fallback()).into_any_element(),
    }
}

/// 要素の位置を毎フレーム通知する。親にrelativeが必要
pub fn track_bounds(report: impl Fn(Bounds<Pixels>, &mut Window) + 'static) -> impl IntoElement {
    canvas(
        move |bounds, window, _| report(bounds, window),
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

/// フェーダーのつまみの状態
#[derive(Clone, Copy, Default, PartialEq)]
enum Grip {
    #[default]
    Idle,
    Hovered,
    Held,
}

/// 0から1のフェーダー
pub fn slider(
    id: impl Into<ElementId>,
    value: f32,
    theme: Theme,
    window: &mut Window,
    cx: &mut App,
    change: impl Fn(f32, &mut App) + 'static,
) -> impl IntoElement {
    let grip = window
        .use_keyed_state(id, cx, |_, _| Rc::new(Cell::new(Grip::default())))
        .read(cx)
        .clone();
    let change = Rc::new(change);
    let value = value.clamp(0., 1.);

    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let knob = px(16.);
            let groove = Bounds {
                origin: point(bounds.left(), bounds.center().y - px(7.)),
                size: gpui::size(bounds.size.width, px(14.)),
            };
            window.paint_quad(fill(groove, theme.glass).corner_radii(px(5.)));

            let x = bounds.left() + (bounds.size.width - knob) * value;
            let inner = groove.size.width - px(8.);
            let count = (inner / px(7.)) as usize;
            for index in 0..count {
                let left = groove.left() + px(4.) + inner * (index as f32 / count as f32);
                let color = if left < x + knob / 2. {
                    theme.glow
                } else {
                    theme.glass_hover
                };
                window.paint_quad(
                    fill(
                        Bounds {
                            origin: point(left, groove.top() + px(4.)),
                            size: gpui::size(px(4.), px(6.)),
                        },
                        color,
                    )
                    .corner_radii(px(1.)),
                );
            }

            let held = grip.get() == Grip::Held;
            let tone = if held { theme.accent } else { theme.key };
            let base = Bounds {
                origin: point(x, bounds.center().y - px(10.)),
                size: gpui::size(knob, px(24.)),
            };
            let mut cap = base;
            cap.origin.y -= px(if held { 1. } else { DEPTH });
            let (face, line) = match grip.get() {
                Grip::Idle => (tone.face, theme.accent.face),
                Grip::Hovered => (tone.hover, theme.accent.face),
                Grip::Held => (tone.face, tone.ink),
            };
            window.paint_quad(fill(base, tone.edge).corner_radii(px(5.)));
            window.paint_quad(fill(cap, face).corner_radii(px(5.)));
            window.paint_quad(fill(
                Bounds {
                    origin: point(cap.center().x - px(1.), cap.top() + px(5.)),
                    size: gpui::size(px(2.), px(14.)),
                },
                line,
            ));

            let at = move |x: Pixels| {
                ((x - bounds.left() - knob / 2.) / (bounds.size.width - knob)).clamp(0., 1.)
            };
            let current = grip.clone();
            let grab = move |state: Grip, window: &mut Window| {
                if grip.replace(state) != state {
                    window.refresh();
                }
            };
            let under = move |position| {
                if cap.union(&base).contains(&position) {
                    Grip::Hovered
                } else {
                    Grip::Idle
                }
            };
            window.on_mouse_event({
                let (grab, change) = (grab.clone(), change.clone());
                move |event: &MouseDownEvent, phase, window, cx| {
                    if phase.bubble()
                        && event.button == MouseButton::Left
                        && bounds.contains(&event.position)
                    {
                        grab(Grip::Held, window);
                        change(at(event.position.x), cx);
                    }
                }
            });
            window.on_mouse_event({
                let grab = grab.clone();
                move |event: &MouseMoveEvent, phase, window, cx| {
                    if !phase.bubble() {
                        return;
                    }
                    if current.get() == Grip::Held {
                        change(at(event.position.x), cx);
                    } else {
                        grab(under(event.position), window);
                    }
                }
            });
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, _| {
                // 他の要素の上で離しても受け取れるよう、captureで見る
                if phase.capture() && event.button == MouseButton::Left {
                    grab(under(event.position), window);
                }
            });
        },
    )
    .h(px(28.))
    .flex_1()
    .cursor_pointer()
}
