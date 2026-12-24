use std::{cell::Cell, rc::Rc, time::Duration};

use anyhow::Result;
use gpui::{
    Animation, AnimationExt as _, App, Bounds, Context, Global, Pixels, Task, Window, WindowHandle,
    div, ease_out_quint, layer_shell::*, prelude::*, px, size,
};

use super::{LayerSpec, case, notifications::card, open_layer, root, track_bounds};
use crate::{services::Services, theme::Theme};

const WIDTH: f32 = 400.;
const MARGIN: f32 = 12.;
const VISIBLE: usize = 4;

#[derive(Clone, Copy, Default)]
enum Current {
    #[default]
    Closed,
    Opening,
    Open(WindowHandle<Popups>),
}

impl Global for Current {}

pub fn init(cx: &mut App) {
    cx.set_global(Current::default());
    let service = Services::get(cx).notifications;
    cx.observe(&service, |_, cx| sync(cx)).detach();
}

fn sync(cx: &mut App) {
    let wanted = !Services::get(cx).notifications.read(cx).popups.is_empty();
    match (wanted, *cx.global::<Current>()) {
        (true, Current::Closed) => {
            cx.set_global(Current::Opening);
            let window = open(cx);
            cx.spawn(async move |cx| {
                let window = window.await;
                cx.update(|cx| match window {
                    Ok(window) => {
                        cx.set_global(Current::Open(window));
                        // 開いている間に消えていれば閉じる
                        sync(cx);
                    }
                    Err(error) => {
                        cx.set_global(Current::Closed);
                        log::error!("failed to show notification: {error:#}");
                    }
                });
            })
            .detach();
        }
        (false, Current::Open(window)) => {
            cx.set_global(Current::Closed);
            cx.defer(move |cx| {
                window
                    .update(cx, |_, window, _| window.remove_window())
                    .ok();
            });
        }
        _ => {}
    }
}

fn open(cx: &mut App) -> Task<Result<WindowHandle<Popups>>> {
    let display = Services::get(cx).compositor.read(cx).focused_display(cx);
    open_layer(
        LayerSpec {
            namespace: "baka-notifications",
            display,
            layer: Layer::Overlay,
            anchor: Anchor::TOP | Anchor::BOTTOM | Anchor::RIGHT,
            size: size(px(WIDTH + MARGIN * 2.), px(0.)),
            exclusive_zone: px(0.),
            keyboard: KeyboardInteractivity::None,
        },
        cx,
        |window, cx| {
            cx.observe(&Services::get(cx).notifications, |_, _, cx| cx.notify())
                .detach();
            // 出力が外れて閉じられたら、次の通知で開き直す
            let id = window.window_handle().window_id();
            cx.on_release(move |_, cx| {
                if let Current::Open(window) = *cx.global::<Current>()
                    && window.window_id() == id
                {
                    cx.set_global(Current::Closed);
                }
            })
            .detach();
            window.set_input_region(Some(&[]));
            Popups {
                input_region: Rc::default(),
            }
        },
    )
}

struct Popups {
    input_region: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Render for Popups {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let service = Services::get(cx).notifications;
        let items: Vec<_> = {
            let service = service.read(cx);
            service
                .popups
                .iter()
                .take(VISIBLE)
                .filter_map(|id| service.get(*id).cloned())
                .collect()
        };
        let input_region = self.input_region.clone();

        root(cx).child(
            div()
                .absolute()
                .top(px(MARGIN))
                .left(px(MARGIN))
                .w(px(WIDTH))
                .flex()
                .flex_col()
                .gap(px(12.))
                .child(track_bounds(move |bounds, window| {
                    if input_region.replace(Some(bounds)) != Some(bounds) {
                        window.set_input_region(Some(&[bounds]));
                    }
                }))
                .children(items.into_iter().map(|item| {
                    let (id, service) = (item.id, service.clone());
                    case(&theme)
                        .relative()
                        .p(px(8.))
                        .child(card(&item, &theme, cx).on_hover(move |hovered, _, cx| {
                            service.update(cx, |service, _| {
                                if *hovered {
                                    service.hovered = Some(id);
                                } else if service.hovered == Some(id) {
                                    service.hovered = None;
                                }
                            });
                        }))
                        .with_animation(
                            ("enter", id as u64),
                            Animation::new(Duration::from_millis(260))
                                .with_easing(ease_out_quint()),
                            |card, progress| card.opacity(progress).left(px(32. * (1. - progress))),
                        )
                })),
        )
    }
}
