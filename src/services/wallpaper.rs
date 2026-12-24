use std::{
    collections::hash_map::DefaultHasher,
    fs,
    hash::{Hash as _, Hasher as _},
    path::{Path, PathBuf},
    time::Duration,
};

use anyhow::{Context as _, Result};
use gpui::{App, Context};
use image::{ImageReader, imageops::FilterType};

use crate::{
    config::{Store, config, expand, xdg_dir},
    theme::{Theme, dominant_hue},
};

const THUMBNAIL: (u32, u32) = (448, 252);

#[derive(Default)]
pub struct Wallpaper {
    pub current: Option<PathBuf>,
}

impl Wallpaper {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let mut this = Self::default();
        let stored = cx.global::<Store>().wallpaper.clone();
        if let Some(path) = stored
            .filter(|path| path.is_file())
            .or_else(|| list(&directory(cx)).into_iter().next())
        {
            this.show(path, cx);
        }

        let minutes = config(cx).wallpaper.interval_minutes;
        if minutes > 0 {
            cx.spawn(async move |this, cx| {
                loop {
                    cx.background_executor()
                        .timer(Duration::from_secs(minutes * 60))
                        .await;
                    if this.update(cx, |this, cx| this.next(cx)).is_err() {
                        break;
                    }
                }
            })
            .detach();
        }
        this
    }

    pub fn set(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        if let Err(error) = image::image_dimensions(&path) {
            log::error!("{}: {error}", path.display());
            return;
        }
        Store::update(cx, |store| store.wallpaper = Some(path.clone()));
        self.show(path, cx);
    }

    pub fn next(&mut self, cx: &mut Context<Self>) {
        let paths = list(&directory(cx));
        let index = paths
            .iter()
            .position(|path| Some(path) == self.current.as_ref())
            .map_or(0, |index| (index + 1) % paths.len());
        if let Some(path) = paths.into_iter().nth(index) {
            self.set(path, cx);
        }
    }

    fn show(&mut self, path: PathBuf, cx: &mut Context<Self>) {
        self.current = Some(path.clone());
        cx.notify();
        let hue = cx.background_executor().spawn(async move {
            let thumbnail = image::open(thumbnail(&path)?)?;
            anyhow::Ok(dominant_hue(&thumbnail.to_rgba8()))
        });
        cx.spawn(async move |_, cx| match hue.await {
            Ok(hue) => cx.update(|cx| Theme::set_hue(hue, cx)),
            Err(error) => log::warn!("wallpaper colors: {error:#}"),
        })
        .detach();
    }
}

pub fn directory(cx: &App) -> PathBuf {
    expand(&config(cx).wallpaper.directory)
}

pub fn list(directory: &Path) -> Vec<PathBuf> {
    let mut paths: Vec<PathBuf> = fs::read_dir(directory)
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|path| {
            path.extension()
                .and_then(|kind| kind.to_str())
                .is_some_and(|kind| {
                    ["png", "jpg", "jpeg", "webp", "bmp", "gif"]
                        .contains(&kind.to_lowercase().as_str())
                })
        })
        .collect();
    paths.sort();
    paths
}

pub fn open(path: &Path) -> Result<image::DynamicImage> {
    ImageReader::open(path)?
        .with_guessed_format()?
        .decode()
        .with_context(|| path.display().to_string())
}

/// 縮小版のパス。なければ作る
pub fn thumbnail(path: &Path) -> Result<PathBuf> {
    let metadata = fs::metadata(path)?;
    let mut hasher = DefaultHasher::new();
    (path, metadata.len(), metadata.modified()?).hash(&mut hasher);
    let directory = xdg_dir("XDG_CACHE_HOME", ".cache").join("thumbnails");
    let target = directory.join(format!("{:016x}.png", hasher.finish()));
    if !target.exists() {
        fs::create_dir_all(&directory)?;
        let (width, height) = THUMBNAIL;
        // 並行して作られても壊れたファイルを見せない
        let temporary = directory.join(format!(
            "{:016x}.{:?}.tmp",
            hasher.finish(),
            std::thread::current().id()
        ));
        open(path)?
            .resize_to_fill(width, height, FilterType::Triangle)
            .to_rgb8()
            .save_with_format(&temporary, image::ImageFormat::Png)?;
        fs::rename(temporary, &target)?;
    }
    Ok(target)
}
