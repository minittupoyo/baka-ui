use std::path::PathBuf;

use gpui::{App, Context, FontWeight, ObjectFit, Window, div, img, prelude::*, px};

use super::{case, key, led};
use crate::{
    config::{Choice, Store},
    services::{Services, wallpaper},
    theme::{Flavor, Theme, Tone, flavor},
};

/// 壁紙の選択
pub struct Wallpapers {
    directory: PathBuf,
    /// 元のパスと縮小版のパス
    items: Vec<(PathBuf, Option<PathBuf>)>,
}

impl Wallpapers {
    pub fn new(cx: &mut Context<Self>) -> Self {
        cx.observe(&Services::get(cx).wallpaper, |_, _, cx| cx.notify())
            .detach();
        let directory = wallpaper::directory(cx);
        let items: Vec<_> = wallpaper::list(&directory)
            .into_iter()
            .map(|path| (path, None))
            .collect();

        for (index, (path, _)) in items.iter().enumerate() {
            let path = path.clone();
            let thumbnail = cx
                .background_executor()
                .spawn(async move { wallpaper::thumbnail(&path) });
            cx.spawn(async move |this, cx| match thumbnail.await {
                Ok(thumbnail) => {
                    this.update(cx, |this: &mut Self, cx| {
                        this.items[index].1 = Some(thumbnail);
                        cx.notify();
                    })
                    .ok();
                }
                Err(error) => log::warn!("thumbnail: {error:#}"),
            })
            .detach();
        }
        Self { directory, items }
    }
}

fn flavor_key(
    label: &'static str,
    choice: Choice,
    tone: Tone,
    theme: &Theme,
    cx: &App,
) -> impl IntoElement {
    let selected = match choice {
        Choice::Auto => flavor(cx).is_none(),
        Choice::Fixed(fixed) => flavor(cx) == Some(fixed),
    };
    key(label, tone, selected, theme)
        .flex_1()
        .h(px(36.))
        .gap(px(8.))
        .font_weight(FontWeight::BOLD)
        .text_size(px(13.))
        .child(led(selected, theme))
        .child(label)
        .on_click(move |_, _, cx| {
            Store::update(cx, |store| store.flavor = Some(choice));
            Theme::refresh(cx);
        })
}

impl Render for Wallpapers {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::get(cx);
        let service = Services::get(cx).wallpaper;
        let current = service.read(cx).current.clone();

        let items = self
            .items
            .iter()
            .enumerate()
            .map(|(index, (path, thumbnail))| {
                let selected = Some(path) == current.as_ref();
                let (service, path) = (service.clone(), path.clone());
                let tone = if selected { theme.accent } else { theme.key };
                key(index, tone, selected, &theme)
                    .h(px(128.))
                    .p(px(6.))
                    .children(thumbnail.clone().map(|path| {
                        img(path)
                            .size_full()
                            .rounded(px(4.))
                            .object_fit(ObjectFit::Cover)
                    }))
                    .on_click(move |_, _, cx| {
                        service.update(cx, |service, cx| service.set(path.clone(), cx));
                    })
            });

        let flavors = Flavor::ALL.map(|flavor| {
            let sample = Theme::of(flavor, cx);
            let tone = Tone {
                face: sample.case,
                hover: sample.key.hover,
                edge: sample.case_edge,
                ink: sample.ink,
            };
            flavor_key(flavor.label(), Choice::Fixed(flavor), tone, &theme, cx)
        });

        case(&theme)
            .min_h_0()
            .max_h(px(560.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .child(
                div()
                    .flex_none()
                    .p(px(14.))
                    .pb(px(6.))
                    .flex()
                    .gap(px(6.))
                    .child(flavor_key("自動", Choice::Auto, theme.key, &theme, cx))
                    .children(flavors),
            )
            .child(
                div()
                    .id("wallpapers")
                    .px(px(14.))
                    .pt(px(4.))
                    .pb(px(10.))
                    .min_h_0()
                    .overflow_y_scroll()
                    .child(div().grid().grid_cols(3).gap(px(8.)).children(items))
                    .when(self.items.is_empty(), |list| {
                        list.child(
                            div()
                                .p(px(24.))
                                .text_color(theme.ink)
                                .child(format!("{}に画像がありません", self.directory.display())),
                        )
                    }),
            )
    }
}
