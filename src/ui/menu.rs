use std::rc::Rc;

use gpui::{ClickEvent, Context, SharedString, Window, div, prelude::*, px};

use super::{case, dock::windows_of, key, overlay};
use crate::{
    assets::icon,
    compositor::Action,
    config::{Store, pinned},
    services::Services,
    theme::Theme,
};

pub struct Menu {
    app: String,
}

impl Menu {
    pub fn new(app: String, cx: &mut Context<Self>) -> Self {
        cx.observe(&Services::get(cx).compositor, |_, _, cx| cx.notify())
            .detach();
        Self { app }
    }
}

fn item(
    index: usize,
    icon_name: &'static str,
    label: impl Into<SharedString>,
    theme: &Theme,
    run: impl Fn(&mut gpui::App) + 'static,
) -> impl IntoElement {
    let run = Rc::new(run);
    key(index, theme.key, false, theme)
        .h(px(36.))
        .px(px(10.))
        .gap(px(10.))
        .child(icon(icon_name, 16.).text_color(theme.key.ink))
        .child(div().flex_1().min_w_0().truncate().child(label.into()))
        .on_click(move |_: &ClickEvent, _, cx| {
            let run = run.clone();
            overlay::close_then(cx, move |cx| run(cx));
        })
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let services = Services::get(cx);
        let windows = windows_of(&self.app, cx);
        let entry = services.apps.read(cx).get(&self.app).cloned();
        let mut items = Vec::new();

        for window in &windows {
            let title = if window.title.is_empty() {
                window.app_id.clone()
            } else {
                window.title.clone()
            };
            let (compositor, id) = (services.compositor.clone(), window.id.clone());
            items.push(
                item(items.len(), "window", title, &theme, move |cx| {
                    compositor.read(cx).run(Action::FocusWindow(id.clone()), cx);
                })
                .into_any_element(),
            );
        }
        if let Some(entry) = entry {
            let label = if windows.is_empty() {
                "開く"
            } else {
                "新しく開く"
            };
            items.push(
                item(items.len(), "add", label, &theme, move |cx| {
                    entry.launch(cx)
                })
                .into_any_element(),
            );
            let is_pinned = pinned(cx).contains(&self.app);
            let (name, label) = if is_pinned {
                ("unpin", "ドックから外す")
            } else {
                ("pin", "ドックに固定")
            };
            let app = self.app.clone();
            items.push(
                item(items.len(), name, label, &theme, move |cx| {
                    let mut apps = pinned(cx);
                    if is_pinned {
                        apps.retain(|id| *id != app);
                    } else {
                        apps.push(app.clone());
                    }
                    Store::update(cx, |store| store.pinned = Some(apps));
                    cx.refresh_windows();
                })
                .into_any_element(),
            );
        }
        if !windows.is_empty() {
            let label = if windows.len() > 1 {
                "すべて閉じる"
            } else {
                "閉じる"
            };
            let compositor = services.compositor.clone();
            items.push(
                item(items.len(), "close", label, &theme, move |cx| {
                    for window in &windows {
                        compositor
                            .read(cx)
                            .run(Action::CloseWindow(window.id.clone()), cx);
                    }
                })
                .into_any_element(),
            );
        }

        case(&theme)
            .p(px(10.))
            .pb(px(8.))
            .flex()
            .flex_col()
            .gap(px(4.))
            .children(items)
    }
}
