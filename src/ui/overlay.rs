use std::{cell::RefCell, collections::HashMap, rc::Rc};

use gpui::{
    AnimationExt as _, AnyView, App, Context, DisplayId, FocusHandle, Global, KeyBinding,
    MouseButton, Pixels, Window, WindowHandle, actions, div, layer_shell::*, prelude::*, px, size,
};

use super::{
    LEAVE, LayerSpec, dock,
    launcher::Launcher,
    menu::{self, Menu},
    notifications::Center,
    open_layer, presence,
    quick::Quick,
    root,
    sound::Sound,
    wallpapers::Wallpapers,
};
use crate::{config::config, services::Services};

actions!(overlay, [Close]);

const MARGIN: f32 = 8.;

#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    Launcher,
    Quick,
    Sound,
    Notifications,
    Wallpapers,
    /// ドックのアイコンの右クリックメニュー
    Menu(String),
}

impl Kind {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "launcher" => Self::Launcher,
            "quick" => Self::Quick,
            "sound" => Self::Sound,
            "notifications" => Self::Notifications,
            "wallpapers" => Self::Wallpapers,
            _ => return None,
        })
    }

    fn width(&self) -> f32 {
        match self {
            Self::Launcher => 560.,
            Self::Quick | Self::Sound => 424.,
            Self::Notifications => 408.,
            Self::Wallpapers => 744.,
            Self::Menu(_) => menu::WIDTH,
        }
    }
}

/// パネルを出す横位置。ドックが毎フレーム記録する
#[derive(Clone, Copy, Default)]
pub struct Anchors {
    pub quick: Option<Pixels>,
    pub clock: Option<Pixels>,
}

#[derive(Default)]
pub struct Overlays {
    current: Option<Slot>,
    next_id: u64,
    pub anchors: Rc<RefCell<HashMap<DisplayId, Anchors>>>,
}

impl Global for Overlays {}

struct Slot {
    id: u64,
    kind: Kind,
    display: Option<DisplayId>,
    /// 開き終わるまではNone
    window: Option<WindowHandle<Overlay>>,
}

pub fn init(cx: &mut App) {
    cx.set_global(Overlays::default());
    cx.bind_keys([KeyBinding::new("escape", Close, None)]);
}

pub fn is_open(cx: &App) -> bool {
    cx.global::<Overlays>().current.is_some()
}

pub fn is_showing(kind: &Kind, cx: &App) -> bool {
    let current = &cx.global::<Overlays>().current;
    current.as_ref().is_some_and(|slot| slot.kind == *kind)
}

pub fn close(cx: &mut App) {
    close_then(cx, |_| {});
}

/// パネルが消えてからrunを呼ぶ。キーボードを独占している間は、
/// コンポジタが他のウィンドウにフォーカスを渡さない
pub fn close_then(cx: &mut App, run: impl FnOnce(&mut App) + 'static) {
    let Some(window) = cx
        .global_mut::<Overlays>()
        .current
        .take()
        .and_then(|slot| slot.window)
    else {
        run(cx);
        return;
    };
    // 自分自身の更新中に呼ばれても閉じられるようにする
    cx.defer(move |cx| {
        window
            .update(cx, |overlay, window, cx| {
                overlay.closing = true;
                // 消えかけのパネルに入力が届かないようにする
                window.blur(cx);
                window.set_input_region(Some(&[]));
                cx.notify();
            })
            .ok();
        cx.spawn(async move |cx| {
            cx.background_executor().timer(LEAVE).await;
            cx.update(|cx| remove(window, cx));
            cx.update(run);
        })
        .detach();
    });
}

fn remove(window: WindowHandle<Overlay>, cx: &mut App) {
    window
        .update(cx, |_, window, _| window.remove_window())
        .ok();
}

/// displayがNoneならフォーカス中の出力に出す
pub fn toggle(kind: Kind, display: Option<DisplayId>, x: Option<Pixels>, cx: &mut App) {
    let display = display.or_else(|| Services::get(cx).compositor.read(cx).focused_display(cx));
    let reopened = cx
        .global::<Overlays>()
        .current
        .as_ref()
        .is_some_and(|slot| slot.kind == kind && slot.display == display);
    close(cx);
    if !reopened {
        open(kind, display, x, cx);
    }
}

fn open(kind: Kind, display: Option<DisplayId>, x: Option<Pixels>, cx: &mut App) {
    let anchors = display
        .and_then(|id| cx.global::<Overlays>().anchors.borrow().get(&id).copied())
        .unwrap_or_default();
    let x = x.or(match kind {
        Kind::Quick | Kind::Sound => anchors.quick,
        Kind::Notifications => anchors.clock,
        _ => None,
    });
    let overlays = cx.global_mut::<Overlays>();
    let id = overlays.next_id;
    overlays.next_id += 1;
    overlays.current = Some(Slot {
        id,
        kind: kind.clone(),
        display,
        window: None,
    });

    let window = open_layer(
        LayerSpec {
            namespace: "baka-panel",
            display,
            layer: Layer::Overlay,
            anchor: Anchor::all(),
            size: size(px(0.), px(0.)),
            // ドックの確保領域を避け、開いている間もドックを押せるようにする
            exclusive_zone: px(0.),
            keyboard: KeyboardInteractivity::Exclusive,
        },
        cx,
        move |window, cx| Overlay::new(kind, x, window, cx),
    );
    cx.spawn(async move |cx| {
        let window = window.await;
        cx.update(|cx| {
            let current = &mut cx.global_mut::<Overlays>().current;
            let slot = current.as_mut().filter(|slot| slot.id == id);
            match (window, slot) {
                (Ok(window), Some(slot)) => slot.window = Some(window),
                // 開いている間に閉じられた
                (Ok(window), None) => remove(window, cx),
                (Err(error), slot) => {
                    if slot.is_some() {
                        *current = None;
                    }
                    log::error!("failed to open panel: {error:#}");
                }
            }
            cx.refresh_windows();
        });
    })
    .detach();
}

pub struct Overlay {
    content: AnyView,
    focus: FocusHandle,
    width: Pixels,
    x: Option<Pixels>,
    closing: bool,
}

impl Overlay {
    fn new(kind: Kind, x: Option<Pixels>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let width = px(kind.width());
        let focus = cx.focus_handle();
        focus.focus(window, cx);
        let content = match kind {
            Kind::Launcher => cx.new(|cx| Launcher::new(window, cx)).into(),
            Kind::Quick => cx.new(Quick::new).into(),
            Kind::Sound => cx.new(Sound::new).into(),
            Kind::Notifications => cx.new(Center::new).into(),
            Kind::Wallpapers => cx.new(Wallpapers::new).into(),
            Kind::Menu(app) => cx.new(|cx| Menu::new(app, cx)).into(),
        };
        // コンポジタ側から閉じられた場合も状態を戻す
        let handle = window.window_handle().window_id();
        cx.on_release(move |_, cx| {
            let overlays = cx.global_mut::<Overlays>();
            if overlays
                .current
                .as_ref()
                .and_then(|slot| slot.window)
                .is_some_and(|window| window.window_id() == handle)
            {
                overlays.current = None;
            }
            cx.refresh_windows();
        })
        .detach();
        Self {
            content,
            focus,
            width,
            x,
            closing: false,
        }
    }
}

impl Render for Overlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let margin = px(MARGIN);
        let limit = (viewport.width - self.width - margin).max(margin);
        let left = (self.x.unwrap_or(viewport.width / 2.) - self.width / 2.).clamp(margin, limit);
        let bottom = if config(cx).dock.autohide {
            dock::RESERVED + MARGIN
        } else {
            MARGIN
        };

        root(cx)
            .track_focus(&self.focus)
            .on_action(|_: &Close, _, cx| close(cx))
            .on_any_mouse_down(|_, _, cx| close(cx))
            .child(
                div()
                    .absolute()
                    .left(left)
                    .w(self.width)
                    .max_h(viewport.height - px(bottom + MARGIN))
                    .flex()
                    .flex_col()
                    .occlude()
                    .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
                    .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .child(self.content.clone())
                    .with_spring(
                        "presence",
                        presence(!self.closing),
                        move |panel, progress| {
                            panel
                                .opacity(progress)
                                .bottom(px(bottom - 24. * (1. - progress)))
                        },
                    ),
            )
    }
}
