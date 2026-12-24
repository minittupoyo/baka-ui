use std::sync::Arc;

use gpui::{
    AnimationExt as _, App, ClickEvent, Context, Entity, Focusable as _, FontWeight, KeyBinding,
    Pixels, Point, ScrollHandle, Window, actions, anchored, deferred, div, point, prelude::*, px,
};
use nucleo_matcher::{
    Config, Matcher, Utf32Str,
    pattern::{AtomKind, CaseMatching, Normalization, Pattern},
};

use super::{
    DEPTH, LEAVE, app_icon, case, display,
    input::{Changed, TextInput},
    key, menu, overlay, presence,
};
use crate::{
    assets::icon,
    config::Store,
    services::{Services, apps::Entry},
    theme::Theme,
};

actions!(launcher, [Previous, Next, Up, Down, Confirm, OpenMenu]);

const COLUMNS: usize = 5;
const KEY: f32 = 88.;
const GAP: f32 = 7.;

pub fn init(cx: &mut App) {
    let context = Some("Launcher");
    cx.bind_keys([
        KeyBinding::new("up", Up, context),
        KeyBinding::new("down", Down, context),
        KeyBinding::new("shift-tab", Previous, context),
        KeyBinding::new("ctrl-p", Previous, context),
        KeyBinding::new("tab", Next, context),
        KeyBinding::new("ctrl-n", Next, context),
        KeyBinding::new("enter", Confirm, context),
        KeyBinding::new("menu", OpenMenu, context),
        KeyBinding::new("shift-f10", OpenMenu, context),
        // 入力欄のカーソル移動より優先する
        KeyBinding::new("left", Previous, Some("Launcher > TextInput")),
        KeyBinding::new("right", Next, Some("Launcher > TextInput")),
    ]);
}

/// アプリの右クリックメニュー
struct Popup {
    app: String,
    position: Point<Pixels>,
    /// キーボードで選んでいる項目
    selected: Option<usize>,
    leaving: bool,
}

pub struct Launcher {
    popup: Option<Popup>,
    input: Entity<TextInput>,
    results: Vec<Arc<Entry>>,
    selected: usize,
    scroll: ScrollHandle,
}

impl Launcher {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| TextInput::new("アプリを検索", cx));
        input.focus_handle(cx).focus(window, cx);
        cx.subscribe(&input, |this, _, _: &Changed, cx| {
            this.close_popup(cx);
            this.selected = 0;
            this.scroll.scroll_to_item(0);
            this.search(cx);
        })
        .detach();

        let apps = Services::get(cx).apps;
        cx.observe(&apps, |this, _, cx| this.search(cx)).detach();
        apps.update(cx, |apps, cx| apps.rescan(cx));

        let mut this = Self {
            popup: None,
            input,
            results: Vec::new(),
            selected: 0,
            scroll: ScrollHandle::new(),
        };
        this.search(cx);
        this
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let apps = Services::get(cx).apps;
        self.results = search(
            &apps.read(cx).entries,
            self.input.read(cx).text(),
            cx.global::<Store>(),
        );
        self.selected = self.selected.min(self.results.len().saturating_sub(1));
        cx.notify();
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        self.selected = index;
        self.scroll.scroll_to_item(index / COLUMNS);
        cx.notify();
    }

    fn open_popup(&mut self, index: usize, position: Point<Pixels>, cx: &mut Context<Self>) {
        if let Some(entry) = self.results.get(index) {
            self.selected = index;
            self.popup = Some(Popup {
                app: entry.id.clone(),
                position,
                selected: None,
                leaving: false,
            });
            cx.notify();
        }
    }

    fn close_popup(&mut self, cx: &mut Context<Self>) {
        let Some(popup) = self.popup.as_mut().filter(|popup| !popup.leaving) else {
            return;
        };
        popup.leaving = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(LEAVE).await;
            this.update(cx, |this, cx| {
                // 待つ間に開き直されていれば残す
                if this.popup.as_ref().is_some_and(|popup| popup.leaving) {
                    this.popup = None;
                    cx.notify();
                }
            })
            .ok();
        })
        .detach();
    }

    /// メニューが開いていれば、その中の選択を動かす
    fn move_in_popup(&mut self, forward: bool, cx: &mut Context<Self>) -> bool {
        let Some(popup) = self.popup.as_mut().filter(|popup| !popup.leaving) else {
            return false;
        };
        let count = menu::items(&popup.app, cx).len().max(1);
        popup.selected = Some(match (popup.selected, forward) {
            (None, true) => 0,
            (None, false) => count - 1,
            (Some(index), true) => (index + 1) % count,
            (Some(index), false) => (index + count - 1) % count,
        });
        cx.notify();
        true
    }

    fn run_item(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(popup) = self.popup.as_ref().filter(|popup| !popup.leaving) else {
            return;
        };
        let items = menu::items(&popup.app, cx);
        let Some(item) = items.get(index) else {
            return;
        };
        let run = item.run.clone();
        self.close_popup(cx);
        if item.stays {
            run(cx);
        } else {
            overlay::close_then(cx, move |cx| run(cx));
        }
    }

    fn open_menu(&mut self, _: &OpenMenu, _: &mut Window, cx: &mut Context<Self>) {
        let (row, column) = (self.selected / COLUMNS, self.selected % COLUMNS);
        let Some(bounds) = self.scroll.bounds_for_item(row) else {
            return;
        };
        let step = bounds.size.width / COLUMNS as f32;
        let position = point(
            bounds.left() + step * (column as f32 + 0.5),
            bounds.center().y + self.scroll.offset().y,
        );
        self.open_popup(self.selected, position, cx);
        self.move_in_popup(true, cx);
    }

    fn close(&mut self, _: &overlay::Close, _: &mut Window, cx: &mut Context<Self>) {
        if self.popup.as_ref().is_some_and(|popup| !popup.leaving) {
            self.close_popup(cx);
        } else {
            cx.propagate();
        }
    }

    fn render_popup(
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let popup = self.popup.as_ref()?;
        let theme = Theme::get(cx);
        let items = menu::items(&popup.app, cx);
        let viewport = window.viewport_size();
        let margin = px(8.);
        let fit = |start: Pixels, size: f32, limit: Pixels| {
            start.min(limit - px(size) - margin).max(margin)
        };
        let left = fit(popup.position.x, menu::WIDTH, viewport.width);
        let top = fit(popup.position.y, menu::height(items.len()), viewport.height);
        let children = items.iter().enumerate().map(|(index, item)| {
            item.render(index, popup.selected == Some(index), &theme)
                .on_click(cx.listener(move |this, _, _, cx| this.run_item(index, cx)))
        });
        let frame = menu::frame(&theme)
            .absolute()
            .left(left)
            .w(px(menu::WIDTH))
            .occlude()
            .on_any_mouse_down(|_, _, cx| cx.stop_propagation())
            .children(children)
            .with_spring("popup", presence(!popup.leaving), move |frame, progress| {
                frame.opacity(progress).top(top - px(10. * (1. - progress)))
            });
        // 外側を押したときは、下のアプリを起動せずメニューだけを閉じる
        let backdrop = div()
            .w(viewport.width)
            .h(viewport.height)
            .when(!popup.leaving, |backdrop| {
                backdrop
                    .occlude()
                    .on_any_mouse_down(cx.listener(|this, _, _, cx| {
                        cx.stop_propagation();
                        this.close_popup(cx);
                    }))
            })
            .child(frame);
        Some(deferred(
            anchored().position(point(px(0.), px(0.))).child(backdrop),
        ))
    }

    fn previous(&mut self, _: &Previous, _: &mut Window, cx: &mut Context<Self>) {
        if self.move_in_popup(false, cx) {
            return;
        }
        let last = self.results.len().saturating_sub(1);
        self.select(self.selected.checked_sub(1).unwrap_or(last), cx);
    }

    fn next(&mut self, _: &Next, _: &mut Window, cx: &mut Context<Self>) {
        if self.move_in_popup(true, cx) {
            return;
        }
        self.select((self.selected + 1) % self.results.len().max(1), cx);
    }

    fn up(&mut self, _: &Up, _: &mut Window, cx: &mut Context<Self>) {
        if self.move_in_popup(false, cx) {
            return;
        }
        if let Some(index) = self.selected.checked_sub(COLUMNS) {
            self.select(index, cx);
        }
    }

    fn down(&mut self, _: &Down, _: &mut Window, cx: &mut Context<Self>) {
        if self.move_in_popup(true, cx) {
            return;
        }
        let last = self.results.len().saturating_sub(1);
        if self.selected / COLUMNS < last / COLUMNS {
            self.select((self.selected + COLUMNS).min(last), cx);
        }
    }

    fn confirm(&mut self, _: &Confirm, _: &mut Window, cx: &mut Context<Self>) {
        let popup = self.popup.as_ref().filter(|popup| !popup.leaving);
        match popup.map(|popup| popup.selected) {
            Some(Some(index)) => self.run_item(index, cx),
            Some(None) => {}
            None => self.launch(self.selected, cx),
        }
    }

    fn launch(&self, index: usize, cx: &mut Context<Self>) {
        if let Some(entry) = self.results.get(index).cloned() {
            overlay::close_then(cx, move |cx| entry.launch(cx));
        }
    }
}

fn search(entries: &[Arc<Entry>], query: &str, store: &Store) -> Vec<Arc<Entry>> {
    let launches = |entry: &Entry| store.launches.get(&entry.id).copied().unwrap_or(0);
    let pattern = |kind| Pattern::new(query, CaseMatching::Ignore, Normalization::Smart, kind);
    let fuzzy = pattern(AtomKind::Fuzzy);
    // 長い文であいまい検索をすると無関係なものまで一致する
    let exact = pattern(AtomKind::Substring);
    let mut matcher = Matcher::new(Config::DEFAULT);
    let mut buffer = Vec::new();
    let mut score = |pattern: &Pattern, text: &str| {
        pattern
            .score(Utf32Str::new(text, &mut buffer), &mut matcher)
            .unwrap_or(0)
    };

    let mut results: Vec<(u32, &Arc<Entry>)> = entries
        .iter()
        .filter(|entry| !entry.hidden)
        .filter_map(|entry| {
            if query.trim().is_empty() {
                return Some((0, entry));
            }
            // 名前の一致を優先する
            let best = (score(&fuzzy, &entry.name) * 2)
                .max(score(&exact, &entry.id))
                .max(score(&exact, &entry.keywords))
                .max(score(&exact, &entry.description));
            (best > 0).then(|| (best + launches(entry).min(10), entry))
        })
        .collect();
    // 安定ソートなので、同点なら名前順のまま
    results.sort_by_key(|(score, entry)| std::cmp::Reverse((*score, launches(entry))));
    results
        .into_iter()
        .map(|(_, entry)| entry.clone())
        .collect()
}

impl Render for Launcher {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let popup = self.render_popup(window, cx);
        let rows = self
            .results
            .chunks(COLUMNS)
            .enumerate()
            .map(|(row, entries)| {
                let keys = entries.iter().enumerate().map(|(column, entry)| {
                    let index = row * COLUMNS + column;
                    let tone = if index == self.selected {
                        theme.accent
                    } else {
                        theme.key
                    };
                    key(index, tone, false, &theme)
                        .flex_1()
                        .min_w_0()
                        .h(px(KEY))
                        .px(px(6.))
                        .flex_col()
                        .gap(px(6.))
                        .child(app_icon(entry.icon.clone(), 40., &theme))
                        .child(
                            div()
                                .w_full()
                                .truncate()
                                .text_center()
                                .text_size(px(12.))
                                .line_height(px(16.))
                                .child(entry.name.clone()),
                        )
                        // スクロールで勝手に選択が動かないよう、実際の移動だけを見る
                        .on_mouse_move(cx.listener(move |this, _, _, cx| {
                            if this.selected != index {
                                this.selected = index;
                                cx.notify();
                            }
                        }))
                        .on_click(cx.listener(move |this, _, _, cx| this.launch(index, cx)))
                        .on_aux_click(cx.listener(move |this, event: &ClickEvent, _, cx| {
                            if event.is_right_click() {
                                this.open_popup(index, event.position(), cx);
                            }
                        }))
                });
                div()
                    .flex_none()
                    .flex()
                    .gap(px(GAP))
                    .children(keys)
                    .children((entries.len()..COLUMNS).map(|_| div().flex_1()))
            });

        let detail = match self.results.get(self.selected) {
            Some(entry) if entry.description.is_empty() => entry.name.clone(),
            Some(entry) => format!("{}: {}", entry.name, entry.description),
            None => "一致するアプリがありません".into(),
        };

        case(&theme)
            .key_context("Launcher")
            .on_action(cx.listener(Self::previous))
            .on_action(cx.listener(Self::next))
            .on_action(cx.listener(Self::up))
            .on_action(cx.listener(Self::down))
            .on_action(cx.listener(Self::confirm))
            .on_action(cx.listener(Self::open_menu))
            .on_action(cx.listener(Self::close))
            .p(px(14.))
            .pb(px(10.))
            .flex()
            .flex_col()
            .gap(px(12.))
            .child(
                display(&theme)
                    .flex_none()
                    .px(px(16.))
                    .py(px(12.))
                    .flex()
                    .flex_col()
                    .gap(px(6.))
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .text_size(px(22.))
                            .line_height(px(30.))
                            .font_weight(FontWeight::BOLD)
                            .text_color(theme.glow)
                            .child(icon("search", 22.).text_color(theme.glow))
                            .child(self.input.clone()),
                    )
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .text_size(px(13.))
                            .text_color(theme.glow_dim)
                            .child(div().flex_1().min_w_0().truncate().child(detail))
                            .when(!self.results.is_empty(), |line| {
                                line.child(icon("enter", 16.).text_color(theme.glow_dim))
                            }),
                    ),
            )
            .child(
                div()
                    .id("results")
                    .h(px((KEY + DEPTH + GAP) * 4.))
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .gap(px(GAP))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .children(rows),
            )
            .children(popup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranks_names_and_launch_counts() {
        let entry = |id: &str, name: &str, keywords: &str, hidden| {
            let mut entry = Entry::default();
            entry.id = id.into();
            entry.name = name.into();
            entry.keywords = keywords.into();
            entry.hidden = hidden;
            Arc::new(entry)
        };
        let entries = [
            entry("a", "Editor", "firefox", false),
            entry("b", "Firefox", "", false),
            entry("c", "ファイル", "", false),
            entry("d", "Firefox Hidden", "", true),
            entry("e", "Zoo", "video;firmware;capture", false),
        ];
        let mut store = Store::default();
        store.launches.insert("c".into(), 3);
        let ids = |query| -> Vec<String> {
            search(&entries, query, &store)
                .iter()
                .map(|entry| entry.id.clone())
                .collect()
        };
        assert_eq!(ids("fire"), ["b", "a"]);
        assert_eq!(ids("ファ"), ["c"]);
        assert_eq!(ids(""), ["c", "a", "b", "e"]);
        assert!(ids("zzz").is_empty());
    }
}
