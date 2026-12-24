use std::{path::PathBuf, sync::Arc, time::Duration};

use anyhow::Result;
use gpui::{
    Animation, AnimationExt as _, AnyWindowHandle, App, Context, DisplayId, Pixels, RenderImage,
    Size, Task, Window, div, ease_in_out, img, layer_shell::*, prelude::*, px, size,
};
use image::{Frame, imageops::FilterType};

use super::{LayerSpec, open_layer};
use crate::{services::Services, services::wallpaper, theme::Theme};

const FADE: Duration = Duration::from_millis(600);

struct WallpaperView {
    current: Option<Arc<RenderImage>>,
    previous: Option<Arc<RenderImage>>,
    /// 読み込み済みか読み込み中のもの
    requested: Option<(PathBuf, Size<Pixels>)>,
    loading: Task<()>,
}

pub fn open(display: DisplayId, cx: &mut App) -> Task<Result<AnyWindowHandle>> {
    let window = open_layer(
        LayerSpec {
            namespace: "baka-wallpaper",
            display: Some(display),
            layer: Layer::Background,
            anchor: Anchor::all(),
            size: size(px(0.), px(0.)),
            exclusive_zone: px(-1.),
            keyboard: KeyboardInteractivity::None,
        },
        cx,
        |window, cx| {
            cx.observe(&Services::get(cx).wallpaper, |_, _, cx| cx.notify())
                .detach();
            cx.observe_window_appearance(window, |_, _, cx| cx.defer(Theme::refresh))
                .detach();
            WallpaperView {
                current: None,
                previous: None,
                requested: None,
                loading: Task::ready(()),
            }
        },
    );
    cx.spawn(async move |_| Ok(window.await?.into()))
}

impl WallpaperView {
    fn load(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = Services::get(cx).wallpaper.read(cx).current.clone() else {
            return;
        };
        let request = (path, window.viewport_size());
        if self.requested.as_ref() == Some(&request) || request.1.width <= px(1.) {
            return;
        }
        self.requested = Some(request.clone());

        let scale = window.scale_factor();
        let [width, height] = [request.1.width, request.1.height]
            .map(|length| (f32::from(length) * scale).round() as u32);
        let image = cx.background_executor().spawn(async move {
            let mut image = wallpaper::open(&request.0)?
                .resize_to_fill(width, height, FilterType::CatmullRom)
                .to_rgba8();
            for pixel in image.as_chunks_mut::<4>().0 {
                pixel.swap(0, 2);
            }
            anyhow::Ok(Arc::new(RenderImage::new(vec![Frame::new(image)])))
        });
        self.loading = cx.spawn(async move |this, cx| {
            match image.await {
                Ok(image) => {
                    this.update(cx, |this, cx| {
                        if let Some(stale) = this.previous.take() {
                            cx.drop_image(stale, None);
                        }
                        this.previous = this.current.replace(image);
                        cx.notify();
                    })
                    .ok();
                }
                Err(error) => {
                    log::error!("wallpaper: {error:#}");
                    return;
                }
            }
            cx.background_executor()
                .timer(FADE + Duration::from_millis(100))
                .await;
            this.update(cx, |this, cx| {
                if let Some(previous) = this.previous.take() {
                    cx.notify();
                    cx.defer(move |cx| cx.drop_image(previous, None));
                }
            })
            .ok();
        });
    }
}

impl Render for WallpaperView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.load(window, cx);
        let layer = |image| img(image).absolute().top_0().left_0().size_full();
        div()
            .size_full()
            .relative()
            .bg(Theme::get(cx).case)
            .children(self.previous.clone().map(layer))
            .children(self.current.clone().map(|image| {
                let id = ("wallpaper", Arc::as_ptr(&image) as usize);
                layer(image).with_animation(
                    id,
                    Animation::new(FADE).with_easing(ease_in_out),
                    |image, progress| image.opacity(progress),
                )
            }))
    }
}
