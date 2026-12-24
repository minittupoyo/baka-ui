use std::borrow::Cow;

use anyhow::Result;
use gpui::{AssetSource, SharedString, Styled, Svg, px, svg};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        const ICONS: &[(&str, &[u8])] = &[
            $(($name, include_bytes!(concat!("../assets/icons/", $name, ".svg")))),*
        ];
    };
}

icons![
    "add",
    "battery",
    "bell",
    "bell-off",
    "bluetooth",
    "brightness",
    "charging",
    "clear",
    "close",
    "enter",
    "headphones",
    "launcher",
    "lock",
    "logout",
    "mic",
    "mic-off",
    "monitor",
    "next",
    "note",
    "pause",
    "pin",
    "play",
    "power",
    "previous",
    "restart",
    "search",
    "sleep",
    "speaker",
    "tune",
    "unpin",
    "volume-high",
    "volume-low",
    "volume-off",
    "wallpaper",
    "wifi",
    "wifi-off",
    "window",
    "wired",
];

pub fn fonts() -> Vec<Cow<'static, [u8]>> {
    vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/LINESeedJP-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/LINESeedJP-Bold.ttf")),
    ]
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS
            .iter()
            .find(|(name, _)| *name == path)
            .map(|(_, data)| Cow::Borrowed(*data)))
    }

    fn list(&self, _: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS.iter().map(|(name, _)| (*name).into()).collect())
    }
}

pub fn icon(name: &'static str, size: f32) -> Svg {
    svg().path(name).size(px(size)).flex_none()
}
