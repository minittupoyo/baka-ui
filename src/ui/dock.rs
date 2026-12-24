use std::{cell::Cell, rc::Rc, time::Duration};

use anyhow::Result;
use gpui::{
    AnimationExt as _, AnyElement, AnyWindowHandle, App, Bounds, ClickEvent, Context, DisplayId,
    Div, FontWeight, Pixels, SharedString, SpringAnimation, SpringConfig, Task, Window, div,
    layer_shell::*, point, prelude::*, px, size,
};

use super::{
    DEPTH, LayerSpec, app_icon, case, digits, display, key, led, open_layer,
    overlay::{self, Kind, Overlays},
    root, track_bounds,
};
use crate::{
    assets::icon,
    compositor::{Action, Toplevel, Workspace},
    config::{Store, config, pinned},
    services::Services,
    theme::Theme,
};

const KEY: f32 = 42.;
/// キーとLEDを合わせた高さ
const SLOT: f32 = KEY + DEPTH + 10.;
const PADDING: f32 = 8.;
const HEIGHT: f32 = SLOT + PADDING * 2. - 3.;
const MARGIN: f32 = 8.;
/// 画面下端に確保する高さ
pub const RESERVED: f32 = HEIGHT + MARGIN;
const TOOLTIP: f32 = 48.;
const SPRING: SpringConfig = SpringConfig::new(520., 34., 1.);

struct Dock {
    display: DisplayId,
    uuid: Option<uuid::Uuid>,
    /// 固定していないアプリの並び順
    order: Vec<String>,
    hovered: Option<String>,
    revealed: bool,
    now: jiff::Zoned,
    input_region: Rc<Cell<Option<Bounds<Pixels>>>>,
}

struct Tile {
    key: String,
    name: SharedString,
    icon: Option<std::path::PathBuf>,
    windows: Vec<Toplevel>,
}

pub fn open(display: DisplayId, cx: &mut App) -> Task<Result<AnyWindowHandle>> {
    let autohide = config(cx).dock.autohide;
    let window = open_layer(
        LayerSpec {
            namespace: "baka-dock",
            display: Some(display),
            layer: Layer::Top,
            anchor: Anchor::BOTTOM | Anchor::LEFT | Anchor::RIGHT,
            size: size(px(0.), px(RESERVED + TOOLTIP)),
            exclusive_zone: px(if autohide { 0. } else { RESERVED }),
            keyboard: KeyboardInteractivity::None,
        },
        cx,
        move |_, cx| Dock::new(display, cx),
    );
    cx.spawn(async move |_| Ok(window.await?.into()))
}

/// ドック上の1アプリに属するウィンドウ
pub fn windows_of(app: &str, cx: &App) -> Vec<Toplevel> {
    let services = Services::get(cx);
    let apps = services.apps.read(cx);
    services
        .compositor
        .read(cx)
        .state
        .windows
        .iter()
        .filter(|window| {
            let entry = apps.for_window(&window.app_id);
            entry.map_or(window.app_id.as_str(), |entry| &entry.id) == app
        })
        .cloned()
        .collect()
}

impl Dock {
    fn new(display: DisplayId, cx: &mut Context<Self>) -> Self {
        let services = Services::get(cx);
        cx.observe(&services.compositor, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&services.apps, |_, _, cx| cx.notify()).detach();
        cx.observe(&services.audio, |_, _, cx| cx.notify()).detach();
        cx.observe(&services.battery, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&services.network, |_, _, cx| cx.notify())
            .detach();
        cx.observe(&services.notifications, |_, _, cx| cx.notify())
            .detach();

        cx.spawn(async move |this, cx| {
            loop {
                let now = jiff::Zoned::now();
                let rest = 60_000 - (now.second() as u64 * 1000 + now.millisecond() as u64);
                if this
                    .update(cx, |this, cx| {
                        this.now = now;
                        cx.notify();
                    })
                    .is_err()
                {
                    break;
                }
                // 復帰直後のずれを短く抑えるため、長く待たない
                cx.background_executor()
                    .timer(Duration::from_millis((rest + 20).min(15_000)))
                    .await;
            }
        })
        .detach();

        Self {
            display,
            uuid: cx
                .find_display(display)
                .and_then(|display| display.uuid().ok()),
            order: Vec::new(),
            hovered: None,
            revealed: false,
            now: jiff::Zoned::now(),
            input_region: Rc::default(),
        }
    }

    fn tiles(&mut self, cx: &mut Context<Self>) -> Vec<Tile> {
        let services = Services::get(cx);
        let windows = services.compositor.read(cx).state.windows.clone();
        services.apps.update(cx, |apps, cx| {
            let mut tiles: Vec<Tile> = pinned(cx)
                .iter()
                .filter_map(|id| apps.get(id))
                .map(|entry| Tile {
                    key: entry.id.clone(),
                    name: entry.name.clone().into(),
                    icon: entry.icon.clone(),
                    windows: Vec::new(),
                })
                .collect();
            let fixed = tiles.len();

            for window in windows {
                let entry = apps.for_window(&window.app_id).cloned();
                let key = entry.as_ref().map_or(&window.app_id, |entry| &entry.id);
                if let Some(tile) = tiles.iter_mut().find(|tile| tile.key == *key) {
                    tile.windows.push(window);
                    continue;
                }
                if !self.order.contains(key) {
                    self.order.push(key.clone());
                }
                let icon = entry
                    .as_ref()
                    .and_then(|entry| entry.icon.clone())
                    .or_else(|| apps.icon_for(&window.app_id));
                let name = match entry
                    .as_ref()
                    .map(|entry| &entry.name)
                    .unwrap_or(&window.app_id)
                {
                    name if name.is_empty() => &window.title,
                    name => name,
                };
                tiles.push(Tile {
                    key: key.clone(),
                    name: name.clone().into(),
                    icon,
                    windows: vec![window],
                });
            }
            self.order
                .retain(|key| tiles[fixed..].iter().any(|tile| tile.key == *key));
            tiles[fixed..].sort_by_key(|tile| self.order.iter().position(|key| *key == tile.key));
            tiles
        })
    }

    fn tooltip(&self, key: &str, label: SharedString, theme: &Theme) -> Option<AnyElement> {
        (self.hovered.as_deref() == Some(key)).then(|| {
            div()
                .absolute()
                .bottom(px(SLOT + PADDING + 6.))
                .left(px(-120.))
                .right(px(-120.))
                .flex()
                .justify_center()
                .child(
                    display(theme)
                        .px(px(10.))
                        .py(px(4.))
                        .max_w_full()
                        .truncate()
                        .text_size(px(13.))
                        .child(label),
                )
                .into_any_element()
        })
    }

    fn hover_listener(
        &self,
        key: String,
        cx: &mut Context<Self>,
    ) -> impl Fn(&bool, &mut Window, &mut App) + 'static {
        cx.listener(move |this, hovered: &bool, _, cx| {
            if *hovered {
                this.hovered = Some(key.clone());
            } else if this.hovered.as_ref() == Some(&key) {
                this.hovered = None;
            }
            cx.notify();
        })
    }

    fn launcher_button(&self, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let display = self.display;
        slot()
            .child(
                key("launcher", theme.accent, false, theme)
                    .w(px(KEY + 14.))
                    .h(px(KEY))
                    .child(icon("launcher", 24.).text_color(theme.accent.ink))
                    .on_hover(self.hover_listener("launcher".into(), cx))
                    .on_click(move |_, _, cx| {
                        overlay::toggle(Kind::Launcher, Some(display), None, cx)
                    }),
            )
            .children(self.tooltip("launcher", "アプリ".into(), theme))
    }

    fn tile(&self, tile: Tile, theme: &Theme, cx: &mut Context<Self>) -> impl IntoElement {
        let focused = tile.windows.iter().any(|window| window.focused);
        let display = self.display;
        let count = tile.windows.len().min(3);
        let center = Rc::new(Cell::new(px(0.)));
        let (app, windows) = (tile.key.clone(), tile.windows);

        slot()
            .child(track_bounds({
                let center = center.clone();
                move |bounds, _| center.set(bounds.center().x)
            }))
            .child(
                key(
                    SharedString::from(tile.key.clone()),
                    theme.key,
                    focused,
                    theme,
                )
                .size(px(KEY))
                .child(app_icon(tile.icon, 30., theme))
                .on_hover(self.hover_listener(tile.key.clone(), cx))
                .on_click({
                    let (app, windows) = (app.clone(), windows.clone());
                    move |_: &ClickEvent, _, cx| {
                        let (app, windows) = (app.clone(), windows.clone());
                        overlay::close_then(cx, move |cx| activate(&app, &windows, cx));
                    }
                })
                .on_aux_click(move |event: &ClickEvent, _, cx| {
                    if event.is_right_click() {
                        overlay::toggle(
                            Kind::Menu(app.clone()),
                            Some(display),
                            Some(center.get()),
                            cx,
                        );
                    } else if event.is_middle_click() {
                        let app = app.clone();
                        overlay::close_then(cx, move |cx| launch(&app, cx));
                    }
                }),
            )
            .child(
                div()
                    .flex()
                    .gap(px(2.))
                    .children((0..count).map(|_| led(true, theme))),
            )
            .children(self.tooltip(&tile.key, tile.name, theme))
    }

    fn workspaces(
        &self,
        workspaces: Vec<Workspace>,
        theme: &Theme,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let compositor = Services::get(cx).compositor;
        let next = |step: isize| {
            let index = workspaces.iter().position(|workspace| workspace.active)?;
            workspaces
                .get(index.checked_add_signed(step)?)
                .map(|workspace| workspace.id)
        };
        let (previous, following) = (next(-1), next(1));
        let theme = *theme;

        div()
            .id("workspaces")
            .flex()
            .items_center()
            .gap(px(5.))
            .children(workspaces.into_iter().map(|workspace| {
                let compositor = compositor.clone();
                let tone = if workspace.active {
                    theme.accent
                } else {
                    theme.key
                };
                slot()
                    .child(
                        key(
                            ("workspace", workspace.id as u64),
                            tone,
                            workspace.active,
                            &theme,
                        )
                        .h(px(KEY))
                        .min_w(px(32.))
                        .max_w(px(96.))
                        .px(px(8.))
                        .text_size(px(15.))
                        .font_weight(FontWeight::BOLD)
                        .child(div().truncate().child(workspace.label))
                        .on_click(move |_, _, cx| {
                            compositor
                                .read(cx)
                                .run(Action::FocusWorkspace(workspace.id), cx);
                        }),
                    )
                    .child(led(workspace.windows > 0, &theme))
            }))
            .on_scroll(move |event, _, cx| {
                let delta = event.delta.pixel_delta(px(20.)).y;
                let target = if delta > px(0.) { previous } else { following };
                if delta != px(0.)
                    && let Some(id) = target
                {
                    compositor.read(cx).run(Action::FocusWorkspace(id), cx);
                }
            })
    }

    fn status(&self, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let services = Services::get(cx);
        let network = &services.network.read(cx).status;
        let network = match &network.connection {
            Some((true, _)) => "wired",
            Some((false, _)) => "wifi",
            None => "wifi-off",
        };
        let volume = services
            .audio
            .read(cx)
            .output
            .map(|output| super::quick::volume_icon(output.volume, output.muted));
        let charge = services.battery.read(cx).charge;
        let (hover, display) = (theme.glass_hover, self.display);
        let anchors = cx.global::<Overlays>().anchors.clone();

        div()
            .id("status")
            .h_full()
            .px(px(12.))
            .relative()
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(track_bounds(move |bounds, _| {
                anchors.borrow_mut().entry(display).or_default().quick = Some(bounds.center().x);
            }))
            .child(icon(network, 20.).text_color(theme.glow))
            .children(volume.map(|name| icon(name, 20.).text_color(theme.glow)))
            .children(charge.map(|charge| {
                let name = if charge.charging {
                    "charging"
                } else {
                    "battery"
                };
                let color = if charge.percent <= 15 && !charge.charging {
                    theme.alert
                } else {
                    theme.glow
                };
                div()
                    .flex()
                    .items_center()
                    .gap(px(2.))
                    .text_color(color)
                    .child(icon(name, 20.).text_color(color))
                    .child(digits(
                        &format!("{}%", charge.percent),
                        14.,
                        FontWeight::NORMAL,
                        window,
                        cx,
                    ))
            }))
            .on_click(move |_, _, cx| overlay::toggle(Kind::Quick, Some(display), None, cx))
    }

    fn clock(&self, theme: &Theme, window: &Window, cx: &mut Context<Self>) -> impl IntoElement {
        let unread = Services::get(cx).notifications.read(cx).unread;
        let silent = cx.global::<Store>().do_not_disturb;
        let (hover, display) = (theme.glass_hover, self.display);
        let anchors = cx.global::<Overlays>().anchors.clone();

        div()
            .id("clock")
            .h_full()
            .px(px(12.))
            .relative()
            .flex()
            .items_center()
            .gap(px(10.))
            .rounded(px(8.))
            .cursor_pointer()
            .hover(move |style| style.bg(hover))
            .child(track_bounds(move |bounds, _| {
                anchors.borrow_mut().entry(display).or_default().clock = Some(bounds.center().x);
            }))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(10.))
                    .child(
                        digits(
                            &self.now.strftime("%H:%M").to_string(),
                            26.,
                            FontWeight::BOLD,
                            window,
                            cx,
                        )
                        .line_height(px(30.))
                        .text_color(theme.glow),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(15.))
                            .text_color(theme.glow_dim)
                            .child(super::notifications::short_date(&self.now)),
                    ),
            )
            .child(if unread > 0 {
                div()
                    .h(px(22.))
                    .min_w(px(22.))
                    .px(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(4.))
                    .bg(theme.glow)
                    .text_color(theme.glass)
                    .text_size(px(12.))
                    .font_weight(FontWeight::BOLD)
                    .child(unread.to_string())
                    .into_any_element()
            } else {
                let name = if silent { "bell-off" } else { "bell" };
                icon(name, 22.)
                    .text_color(theme.glow_dim)
                    .into_any_element()
            })
            .on_click(move |_, _, cx| overlay::toggle(Kind::Notifications, Some(display), None, cx))
    }
}

/// キーとその下のLEDの置き場
fn slot() -> Div {
    div()
        .relative()
        .h(px(SLOT))
        .flex()
        .flex_col()
        .items_center()
        .gap(px(4.))
}

fn launch(key: &str, cx: &mut App) {
    if let Some(entry) = Services::get(cx).apps.read(cx).get(key).cloned() {
        entry.launch(cx);
    }
}

/// 起動するか、最後に使ったウィンドウへ移る。すでに前面なら次へ送る
fn activate(key: &str, windows: &[Toplevel], cx: &mut App) {
    let target = match windows.iter().position(|window| window.focused) {
        Some(index) => windows.get((index + 1) % windows.len()),
        None => windows.iter().min_by_key(|window| window.recency),
    };
    match target {
        Some(window) => Services::get(cx)
            .compositor
            .read(cx)
            .run(Action::FocusWindow(window.id.clone()), cx),
        None => launch(key, cx),
    }
}

impl Render for Dock {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let tiles = self.tiles(cx);
        let workspaces = Services::get(cx)
            .compositor
            .read(cx)
            .workspaces_on(self.uuid);

        let covered = workspaces
            .iter()
            .any(|workspace| workspace.active && workspace.windows > 0);
        let hidden = config(cx).dock.autohide && covered && !self.revealed && !overlay::is_open(cx);
        let width = window.viewport_size().width;
        let input_region = self.input_region.clone();

        let mut icons = Vec::with_capacity(tiles.len());
        for tile in tiles {
            icons.push(self.tile(tile, &theme, cx).into_any_element());
        }
        let has_workspaces = !workspaces.is_empty();

        let dock = case(&theme)
            .id("dock")
            .relative()
            .h(px(HEIGHT))
            .px(px(PADDING))
            .flex()
            .items_center()
            .gap(px(16.))
            .child(track_bounds(move |bounds, window| {
                // 隠れている間は下端の帯だけが反応する
                let region = if hidden {
                    Bounds {
                        origin: point(bounds.left(), px(RESERVED + TOOLTIP - 3.)),
                        size: size(bounds.size.width, px(3.)),
                    }
                } else {
                    Bounds {
                        origin: bounds.origin,
                        size: size(bounds.size.width, bounds.size.height + px(MARGIN)),
                    }
                };
                if input_region.replace(Some(region)) != Some(region) {
                    window.set_input_region(Some(&[region]));
                }
            }))
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(self.launcher_button(&theme, cx))
                    .children(icons),
            )
            .when(has_workspaces, |dock| {
                dock.child(self.workspaces(workspaces, &theme, cx))
            })
            .child(
                display(&theme)
                    .h(px(SLOT - 5.))
                    .flex()
                    .child(self.status(&theme, window, cx))
                    .child(self.clock(&theme, window, cx)),
            );

        root(cx)
            .relative()
            // on_hoverはカーソルの初期位置(0, 0)でも反応するため、実際のイベントだけを見る
            .on_mouse_move(cx.listener(|this, _, _, cx| {
                if !this.revealed {
                    this.revealed = true;
                    cx.notify();
                }
            }))
            .on_mouse_exit(cx.listener(|this, _, _, cx| {
                this.revealed = false;
                this.hovered = None;
                cx.notify();
            }))
            .child(
                div()
                    .absolute()
                    .left_0()
                    .w(width)
                    .h(px(RESERVED))
                    .flex()
                    .justify_center()
                    .child(dock)
                    .with_spring(
                        "reveal",
                        SpringAnimation::new(SPRING).to(px(if hidden {
                            -RESERVED - 30.
                        } else {
                            0.
                        })),
                        |zone, bottom| zone.bottom(bottom),
                    ),
            )
    }
}
