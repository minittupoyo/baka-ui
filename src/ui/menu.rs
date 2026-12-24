use std::rc::Rc;

use gpui::{App, Context, Div, SharedString, Stateful, Window, div, prelude::*, px};

use super::{DEPTH, case, dock::windows_of, key, overlay};
use crate::{
    assets::icon,
    compositor::Action,
    config::{Store, pinned},
    services::Services,
    theme::Theme,
};

pub const WIDTH: f32 = 256.;
const ITEM: f32 = 36.;
const GAP: f32 = 4.;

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

pub struct Item {
    icon: &'static str,
    label: SharedString,
    /// 実行してもパネルを閉じなくてよい
    pub stays: bool,
    pub run: Rc<dyn Fn(&mut App)>,
}

impl Item {
    fn new(
        icon: &'static str,
        label: impl Into<SharedString>,
        run: impl Fn(&mut App) + 'static,
    ) -> Self {
        Self {
            icon,
            label: label.into(),
            stays: false,
            run: Rc::new(run),
        }
    }

    pub fn render(&self, index: usize, selected: bool, theme: &Theme) -> Stateful<Div> {
        let tone = if selected { theme.accent } else { theme.key };
        key(("item", index), tone, false, theme)
            .h(px(ITEM))
            .flex_none()
            .px(px(10.))
            .gap(px(10.))
            .child(icon(self.icon, 16.).text_color(tone.ink))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .child(self.label.clone()),
            )
    }
}

pub fn frame(theme: &Theme) -> Div {
    case(theme)
        .p(px(10.))
        .pb(px(8.))
        .flex()
        .flex_col()
        .gap(px(GAP))
}

/// frameに入れたときの高さ
pub fn height(count: usize) -> f32 {
    18. + count as f32 * (ITEM + DEPTH + GAP) - GAP
}

/// アプリに対してできること。ドックとランチャーで共通
pub fn items(app: &str, cx: &App) -> Vec<Item> {
    let services = Services::get(cx);
    let windows = windows_of(app, cx);
    let entry = services.apps.read(cx).get(app).cloned();
    let mut items = Vec::new();

    for window in &windows {
        let title = if window.title.is_empty() {
            window.app_id.clone()
        } else {
            window.title.clone()
        };
        let (compositor, id) = (services.compositor.clone(), window.id.clone());
        items.push(Item::new("window", title, move |cx| {
            compositor.read(cx).run(Action::FocusWindow(id.clone()), cx);
        }));
    }
    if let Some(entry) = entry {
        let label = if windows.is_empty() {
            "開く"
        } else {
            "新しく開く"
        };
        for action in &entry.actions {
            let (entry, action) = (entry.clone(), action.clone());
            items.push(Item::new("play", action.name.clone(), move |cx| {
                entry.launch_action(&action, cx);
            }));
        }
        items.insert(
            windows.len(),
            Item::new("add", label, move |cx| entry.launch(cx)),
        );

        let is_pinned = pinned(cx).iter().any(|id| id == app);
        let (name, label) = if is_pinned {
            ("unpin", "ドックから外す")
        } else {
            ("pin", "ドックに固定")
        };
        let app = app.to_string();
        let mut pin = Item::new(name, label, move |cx| {
            let mut apps = pinned(cx);
            apps.retain(|id| *id != app);
            if !is_pinned {
                apps.push(app.clone());
            }
            Store::update(cx, |store| store.pinned = Some(apps));
            cx.refresh_windows();
        });
        pin.stays = true;
        items.push(pin);
    }
    if !windows.is_empty() {
        let label = if windows.len() > 1 {
            "すべて閉じる"
        } else {
            "閉じる"
        };
        let compositor = services.compositor.clone();
        items.push(Item::new("close", label, move |cx| {
            for window in &windows {
                compositor
                    .read(cx)
                    .run(Action::CloseWindow(window.id.clone()), cx);
            }
        }));
    }
    items
}

impl Render for Menu {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let items = items(&self.app, cx);
        frame(&theme).children(items.iter().enumerate().map(|(index, item)| {
            let run = item.run.clone();
            item.render(index, false, &theme).on_click(move |_, _, cx| {
                let run = run.clone();
                overlay::close_then(cx, move |cx| run(cx));
            })
        }))
    }
}
