use gpui::{App, Global, Hsla, Rgba, WindowAppearance};
use image::RgbaImage;
use serde::{Deserialize, Serialize};

use crate::config::{Choice, Mode, Store, config};

/// ソーダの味にちなんだ配色
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Flavor {
    Ramune,
    Melon,
    Mikan,
    Ichigo,
    Budou,
}

impl Flavor {
    pub const ALL: [Self; 5] = [
        Self::Ramune,
        Self::Melon,
        Self::Mikan,
        Self::Ichigo,
        Self::Budou,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Ramune => "ラムネ",
            Self::Melon => "メロン",
            Self::Mikan => "みかん",
            Self::Ichigo => "いちご",
            Self::Budou => "ぶどう",
        }
    }

    /// ケース、色付きキー、表示窓の文字の色相
    fn hues(self) -> (f32, f32, f32) {
        match self {
            Self::Ramune => (225., 258., 200.),
            Self::Melon => (150., 18., 140.),
            Self::Mikan => (65., 150., 80.),
            Self::Ichigo => (5., 15., 350.),
            Self::Budou => (300., 295., 315.),
        }
    }

    fn nearest(hue: f32) -> Self {
        let distance = |flavor: &Self| {
            let gap = (flavor.hues().0 - hue).rem_euclid(360.);
            gap.min(360. - gap)
        };
        Self::ALL
            .into_iter()
            .min_by(|a, b| distance(a).total_cmp(&distance(b)))
            .unwrap_or(Self::Ramune)
    }
}

/// キー1つ分の色
#[derive(Clone, Copy, Debug)]
pub struct Tone {
    pub face: Hsla,
    pub hover: Hsla,
    pub edge: Hsla,
    pub ink: Hsla,
}

#[derive(Clone, Copy, Debug)]
pub struct Theme {
    pub case: Hsla,
    pub case_edge: Hsla,
    pub ink: Hsla,
    pub ink_muted: Hsla,
    pub key: Tone,
    pub accent: Tone,
    pub danger: Tone,
    pub glass: Hsla,
    pub glass_hover: Hsla,
    pub glow: Hsla,
    pub glow_text: Hsla,
    pub glow_dim: Hsla,
    pub alert: Hsla,
    pub shine: Hsla,
    pub shadow: Hsla,
}

impl Global for Theme {}

#[derive(Default)]
struct WallpaperHue(Option<f32>);

impl Global for WallpaperHue {}

impl Theme {
    pub fn get(cx: &App) -> Self {
        *cx.global::<Self>()
    }

    pub fn init(cx: &mut App) {
        cx.set_global(WallpaperHue::default());
        Self::refresh(cx);
    }

    pub fn set_hue(hue: Option<f32>, cx: &mut App) {
        cx.set_global(WallpaperHue(hue));
        Self::refresh(cx);
    }

    pub fn refresh(cx: &mut App) {
        let flavor = flavor(cx).unwrap_or_else(|| {
            let hue = cx.global::<WallpaperHue>().0;
            hue.map_or(Flavor::Ramune, Flavor::nearest)
        });
        let theme = Self::new(flavor, is_dark(cx));
        cx.set_global(theme);
        cx.refresh_windows();
    }

    pub fn of(flavor: Flavor, cx: &App) -> Self {
        Self::new(flavor, is_dark(cx))
    }

    fn new(flavor: Flavor, dark: bool) -> Self {
        let (case, accent, glow) = flavor.hues();
        let screen = |l, c| oklch(l, c, glow);
        let danger = Tone {
            face: oklch(0.86, 0.17, 95.),
            hover: oklch(0.9, 0.16, 97.),
            edge: oklch(0.64, 0.13, 85.),
            ink: oklch(0.25, 0.05, 80.),
        };
        let shared = Self {
            case: oklch(0.83, 0.085, case),
            case_edge: oklch(0.64, 0.095, case),
            ink: oklch(0.27, 0.05, case),
            ink_muted: oklch(0.42, 0.055, case),
            key: Tone {
                face: oklch(0.97, 0.014, case),
                hover: oklch(0.995, 0.004, case),
                edge: oklch(0.74, 0.06, case),
                ink: oklch(0.27, 0.05, case),
            },
            accent: Tone {
                face: oklch(0.55, 0.17, accent),
                hover: oklch(0.59, 0.17, accent),
                edge: oklch(0.38, 0.125, accent),
                ink: oklch(0.99, 0.008, accent),
            },
            danger,
            glass: screen(0.21, 0.035),
            glass_hover: screen(0.29, 0.045),
            glow: screen(0.88, 0.13),
            glow_text: screen(0.95, 0.03),
            glow_dim: screen(0.72, 0.07),
            alert: oklch(0.76, 0.15, 28.),
            shine: oklch(1., 0., 0.).opacity(0.55),
            shadow: oklch(0.2, 0.05, case).opacity(0.35),
        };
        if !dark {
            return shared;
        }
        Self {
            case: oklch(0.36, 0.06, case),
            case_edge: oklch(0.23, 0.045, case),
            ink: oklch(0.96, 0.014, case),
            ink_muted: oklch(0.79, 0.04, case),
            key: Tone {
                face: oklch(0.47, 0.06, case),
                hover: oklch(0.53, 0.065, case),
                edge: oklch(0.28, 0.05, case),
                ink: oklch(0.97, 0.012, case),
            },
            accent: Tone {
                face: oklch(0.76, 0.13, accent),
                hover: oklch(0.81, 0.12, accent),
                edge: oklch(0.52, 0.12, accent),
                ink: oklch(0.2, 0.05, accent),
            },
            glass: screen(0.17, 0.025),
            glass_hover: screen(0.25, 0.035),
            shine: oklch(1., 0., 0.).opacity(0.16),
            shadow: oklch(0., 0., 0.).opacity(0.5),
            ..shared
        }
    }
}

/// Noneなら壁紙から選ぶ
pub fn flavor(cx: &App) -> Option<Flavor> {
    match cx.global::<Store>().flavor.unwrap_or(config(cx).flavor) {
        Choice::Auto => None,
        Choice::Fixed(flavor) => Some(flavor),
    }
}

fn is_dark(cx: &App) -> bool {
    match config(cx).mode {
        Mode::Dark => true,
        Mode::Light => false,
        Mode::Auto => matches!(
            cx.window_appearance(),
            WindowAppearance::Dark | WindowAppearance::VibrantDark
        ),
    }
}

fn oklch(l: f32, c: f32, hue: f32) -> Hsla {
    let (sin, cos) = hue.to_radians().sin_cos();
    let (a, b) = (c * cos, c * sin);
    let l_ = (l + 0.396_337_78 * a + 0.215_803_76 * b).powi(3);
    let m_ = (l - 0.105_561_346 * a - 0.063_854_17 * b).powi(3);
    let s_ = (l - 0.089_484_18 * a - 1.291_485_5 * b).powi(3);
    let encode = |x: f32| {
        let x = x.clamp(0., 1.);
        if x <= 0.003_130_8 {
            12.92 * x
        } else {
            1.055 * x.powf(1. / 2.4) - 0.055
        }
    };
    Rgba {
        r: encode(4.076_741_7 * l_ - 3.307_711_6 * m_ + 0.230_969_94 * s_),
        g: encode(-1.268_438 * l_ + 2.609_757_4 * m_ - 0.341_319_4 * s_),
        b: encode(-0.004_196_086 * l_ - 0.703_418_6 * m_ + 1.707_614_7 * s_),
        a: 1.,
    }
    .into()
}

/// 画像で最も目立つ色相(OKLCHの角度)。無彩色ならNone
pub fn dominant_hue(image: &RgbaImage) -> Option<f32> {
    const BINS: usize = 36;
    let mut bins = [(0f32, 0f32, 0f32); BINS];
    let mut total = 0f32;
    for pixel in image.pixels() {
        let [r, g, b] = [pixel[0], pixel[1], pixel[2]].map(|v| {
            let v = v as f32 / 255.;
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
        let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
        let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
        let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
        let b = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
        let chroma = a.hypot(b);
        total += 1.;
        if chroma < 0.03 {
            continue;
        }
        let hue = b.atan2(a).to_degrees().rem_euclid(360.);
        let bin = &mut bins[(hue / 360. * BINS as f32) as usize % BINS];
        bin.0 += chroma;
        bin.1 += a;
        bin.2 += b;
    }
    let (weight, a, b) = bins.into_iter().max_by(|x, y| x.0.total_cmp(&y.0))?;
    (weight > total * 0.002).then(|| b.atan2(a).to_degrees().rem_euclid(360.))
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::Rgba as Pixel;

    #[test]
    fn hue_of_solid_colors() {
        let red = RgbaImage::from_pixel(4, 4, Pixel([255, 0, 0, 255]));
        assert!((dominant_hue(&red).unwrap() - 29.2).abs() < 1.);
        let gray = RgbaImage::from_pixel(4, 4, Pixel([128, 128, 128, 255]));
        assert_eq!(dominant_hue(&gray), None);
    }

    #[test]
    fn nearest_flavor_wraps_around() {
        assert_eq!(Flavor::nearest(355.), Flavor::Ichigo);
        assert_eq!(Flavor::nearest(240.), Flavor::Ramune);
        assert_eq!(Flavor::nearest(100.), Flavor::Mikan);
    }

    #[test]
    fn oklch_white() {
        assert!(Rgba::from(oklch(1., 0., 0.)).g > 0.99);
    }
}
