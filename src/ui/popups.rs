use std::{cell::Cell, rc::Rc};

use anyhow::Result;
use gpui::{
    AnimationExt as _, App, Bounds, Context, Global, Pixels, Task, Window, WindowHandle, div,
    layer_shell::*, prelude::*, px, size,
};

use super::{
    LEAVE, LayerSpec, case, notifications::card, open_layer, presence, root, track_bounds,
};
use crate::{
    services::{Services, notifications::Notification},
    theme::Theme,
};

const WIDTH: f32 = 400.;
const MARGIN: f32 = 12.;
const GAP: f32 = 12.;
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
            cx.defer(move |cx| {
                window
                    .update(cx, |popups, window, cx| {
                        // 残っていれば、消え終わったときにもう一度呼ばれる
                        if popups.shown.is_empty() {
                            cx.set_global(Current::Closed);
                            window.remove_window();
                        }
                    })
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
            cx.observe(
                &Services::get(cx).notifications,
                |this: &mut Popups, _, cx| {
                    this.refresh(cx);
                },
            )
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
            let mut popups = Popups {
                shown: Vec::new(),
                input_region: Rc::default(),
            };
            popups.refresh(cx);
            popups
        },
    )
}

#[derive(Clone)]
struct Popup {
    item: Notification,
    leaving: bool,
    height: Rc<Cell<Pixels>>,
}

/// 新しい一覧に、消えていくものを元の位置で残す
fn merge<T>(old: Vec<T>, new: Vec<T>, id: impl Fn(&T) -> u32) -> Vec<T> {
    let mut merged = new;
    let mut previous = None;
    for item in old {
        let current = id(&item);
        if !merged.iter().any(|other| id(other) == current) {
            let index = previous
                .and_then(|previous| merged.iter().position(|other| id(other) == previous))
                .map_or(0, |index| index + 1);
            merged.insert(index, item);
        }
        previous = Some(current);
    }
    merged
}

struct Popups {
    shown: Vec<Popup>,
    input_region: Rc<Cell<Option<Bounds<Pixels>>>>,
}

impl Popups {
    fn refresh(&mut self, cx: &mut Context<Self>) {
        let service = Services::get(cx).notifications.read(cx);
        let items: Vec<Notification> = service
            .popups
            .iter()
            .take(VISIBLE)
            .filter_map(|id| service.get(*id).cloned())
            .collect();
        let mut left = false;
        for popup in &mut self.shown {
            let leaving = !items.iter().any(|item| item.id == popup.item.id);
            left |= leaving && !popup.leaving;
            popup.leaving = leaving;
        }
        let new = items
            .into_iter()
            .map(|item| {
                let old = self.shown.iter().find(|popup| popup.item.id == item.id);
                Popup {
                    height: old.map(|popup| popup.height.clone()).unwrap_or_default(),
                    item,
                    leaving: false,
                }
            })
            .collect();
        self.shown = merge(std::mem::take(&mut self.shown), new, |popup| popup.item.id);
        cx.notify();

        if left {
            cx.spawn(async move |this, cx| {
                cx.background_executor().timer(LEAVE).await;
                this.update(cx, |this, cx| {
                    this.shown.retain(|popup| !popup.leaving);
                    cx.notify();
                })
                .ok();
                cx.update(sync);
            })
            .detach();
        }
    }
}

impl Render for Popups {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let service = Services::get(cx).notifications;
        let input_region = self.input_region.clone();

        root(cx).child(
            div()
                .absolute()
                .top(px(MARGIN))
                .left(px(MARGIN))
                .w(px(WIDTH))
                .flex()
                .flex_col()
                .child(track_bounds(move |mut bounds, window| {
                    bounds.size.height -= px(GAP);
                    if input_region.replace(Some(bounds)) != Some(bounds) {
                        window.set_input_region(Some(&[bounds]));
                    }
                }))
                .children(self.shown.clone().into_iter().map(|popup| {
                    let (id, service) = (popup.item.id, service.clone());
                    let (leaving, height) = (popup.leaving, popup.height.clone());
                    let card = case(&theme)
                        .p(px(8.))
                        .child(
                            card(&popup.item, &theme, cx).on_hover(move |hovered, _, cx| {
                                service.update(cx, |service, _| {
                                    if *hovered {
                                        service.hovered = Some(id);
                                    } else if service.hovered == Some(id) {
                                        service.hovered = None;
                                    }
                                });
                            }),
                        )
                        .child(track_bounds({
                            let height = height.clone();
                            move |bounds, _| height.set(bounds.size.height)
                        }));
                    div()
                        .relative()
                        .flex_none()
                        .child(card.relative().mb(px(GAP)))
                        .with_spring(
                            ("presence", id as u64),
                            presence(!leaving),
                            move |slot, progress| {
                                slot.opacity(progress)
                                    .left(px(32. * (1. - progress)))
                                    // 下の通知が滑らかに詰まるようにする
                                    .when(leaving, |slot| {
                                        slot.h((height.get() + px(GAP)) * progress.max(0.))
                                    })
                            },
                        )
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn leaving_items_keep_their_place() {
        let merge = |old: &[u32], new: &[u32]| merge(old.to_vec(), new.to_vec(), |id| *id);
        assert_eq!(merge(&[3, 2, 1], &[3, 1]), [3, 2, 1]);
        assert_eq!(merge(&[3, 2, 1], &[4, 1]), [3, 2, 4, 1]);
        assert_eq!(merge(&[2, 1], &[3, 2]), [3, 2, 1]);
        assert_eq!(merge(&[2, 1], &[]), [2, 1]);
    }
}
