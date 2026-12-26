//! GoodMorning Phase 0 theme tokens: all 6 day & 6 night color schemes from
//! `assets/web/briefing.css` + `assets/web/color-schemes.css`, Soft & Pixel styles,
//! bundled WOFF2 fonts, and SebChat-aligned zero-ghosting analytic spring motion.

use rune::tok::{Family, TextStyle};
use rune::{Color, Shadow, Spring};

/// Display language (`en` or `zh-CN`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Locale {
    #[default]
    En,
    Zh,
}

impl Locale {
    pub fn pick<'a>(self, en: &'a str, zh: &'a str) -> &'a str {
        match self {
            Self::En => en,
            Self::Zh => zh,
        }
    }
}

/// Visual chrome style matching GoodMorning's Soft / Pixel preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StyleKind {
    #[default]
    Soft,
    Pixel,
}

/// Day (GoodMorning) vs. Night (GoodNight) edition polarity.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Edition {
    #[default]
    Day,
    Night,
}

/// All 6 GoodMorning color scheme slots (each pairs a Day and Night theme from
/// `assets/web/color-schemes.css` + `assets/web/briefing.css`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ColorScheme {
    /// Day: Classic Sage (`#f4f2ec`) · Night: Classic Navy (`#111c2a`)
    Classic,
    /// Day: Warm Parchment (`#f6eee3`) · Night: Starry (`#080f20`)
    WarmOrStarry,
    /// Day: Morning Sky (`#f3f8f9`) · Night: City Lights (`#0b1020`)
    #[default]
    MorningSkyOrCityLights,
    /// Day: First Light (`#f3ede2`) · Night: Midnight Violet (`#1f2029`)
    FirstLightOrMidnightViolet,
    /// Day: Grass Block Day (`#cfe6f7`) · Night: Grass Block Night (`#141a38`)
    GrassBlock,
    /// Day: Picnic Day (`#fbe9d6`) · Night: Picnic Night (`#271d3a`)
    Picnic,
}

impl ColorScheme {
    pub const ALL: [Self; 6] = [
        Self::Classic,
        Self::WarmOrStarry,
        Self::MorningSkyOrCityLights,
        Self::FirstLightOrMidnightViolet,
        Self::GrassBlock,
        Self::Picnic,
    ];

    pub const fn next(self) -> Self {
        match self {
            Self::Classic => Self::WarmOrStarry,
            Self::WarmOrStarry => Self::MorningSkyOrCityLights,
            Self::MorningSkyOrCityLights => Self::FirstLightOrMidnightViolet,
            Self::FirstLightOrMidnightViolet => Self::GrassBlock,
            Self::GrassBlock => Self::Picnic,
            Self::Picnic => Self::Classic,
        }
    }

    pub const fn label(self, edition: Edition, locale: Locale) -> &'static str {
        match (edition, self, locale) {
            (Edition::Day, Self::Classic, Locale::En) => "Classic",
            (Edition::Day, Self::Classic, Locale::Zh) => "经典",
            (Edition::Day, Self::WarmOrStarry, Locale::En) => "Warm",
            (Edition::Day, Self::WarmOrStarry, Locale::Zh) => "暖纸",
            (Edition::Day, Self::MorningSkyOrCityLights, Locale::En) => "Morning Sky",
            (Edition::Day, Self::MorningSkyOrCityLights, Locale::Zh) => "晨空",
            (Edition::Day, Self::FirstLightOrMidnightViolet, Locale::En) => "First Light",
            (Edition::Day, Self::FirstLightOrMidnightViolet, Locale::Zh) => "初光",
            (Edition::Day, Self::GrassBlock, Locale::En) => "Grass Block",
            (Edition::Day, Self::GrassBlock, Locale::Zh) => "草方块",
            (Edition::Day, Self::Picnic, Locale::En) => "Picnic",
            (Edition::Day, Self::Picnic, Locale::Zh) => "野餐",
            (Edition::Night, Self::Classic, Locale::En) => "Classic Night",
            (Edition::Night, Self::Classic, Locale::Zh) => "经典夜",
            (Edition::Night, Self::WarmOrStarry, Locale::En) => "Starry",
            (Edition::Night, Self::WarmOrStarry, Locale::Zh) => "星空",
            (Edition::Night, Self::MorningSkyOrCityLights, Locale::En) => "City Lights",
            (Edition::Night, Self::MorningSkyOrCityLights, Locale::Zh) => "城灯",
            (Edition::Night, Self::FirstLightOrMidnightViolet, Locale::En) => "Midnight Violet",
            (Edition::Night, Self::FirstLightOrMidnightViolet, Locale::Zh) => "午夜紫",
            (Edition::Night, Self::GrassBlock, Locale::En) => "Grass Night",
            (Edition::Night, Self::GrassBlock, Locale::Zh) => "夜草块",
            (Edition::Night, Self::Picnic, Locale::En) => "Picnic Night",
            (Edition::Night, Self::Picnic, Locale::Zh) => "夜野餐",
        }
    }
}

/// Analytic spring presets (SebChat zero-ghosting solid-opacity motion language).
pub mod motion {
    use super::Spring;

    /// Crisp tactile button & chip press spring.
    pub const TACTILE: Spring = Spring::new(0.18, 0.08);
    /// Snappy toggle switch thumb slide spring.
    pub const SWITCH: Spring = Spring::new(0.20, 0.06);
    /// Calm card / surface settle spring without overshoot.
    pub const SETTLE: Spring = Spring::new(0.26, 0.0);
}

/// Converts a single sRGB channel byte (`0..=255`) to linear light (`0.0..=1.0`).
#[inline]
const fn srgb_u8_to_linear(v: u8) -> f32 {
    let c = v as f32 / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        let approx = c * (c * (c * 0.305_306_02 + 0.682_171_1) + 0.012_522_878);
        if approx > 1.0 { 1.0 } else { approx }
    }
}

#[inline]
pub const fn rgba_hex(rgb: u32, a: u8) -> Color {
    Color {
        r: srgb_u8_to_linear(((rgb >> 16) & 0xFF) as u8),
        g: srgb_u8_to_linear(((rgb >> 8) & 0xFF) as u8),
        b: srgb_u8_to_linear((rgb & 0xFF) as u8),
        a: a as f32 / 255.0,
    }
}

#[inline]
pub const fn rgb_hex(rgb: u32) -> Color {
    rgba_hex(rgb, 255)
}

/// Semantic color tokens derived from GoodMorning's active edition + color scheme.
#[derive(Clone, Copy, Debug)]
pub struct Palette {
    pub bg: Color,
    pub surface: Color,
    pub wash: Color,
    pub ink: Color,
    pub muted: Color,
    pub accent: Color,
    pub accent_ink: Color,
    pub line: Color,
    pub pixel_outline: Color,
    pub warm: Color,
    pub drop: Color,
    pub soft_shadow: Color,
    pub dark: bool,
}

impl Palette {
    pub const fn for_theme(edition: Edition, scheme: ColorScheme) -> Self {
        match (edition, scheme) {
            (Edition::Day, ColorScheme::Classic) => Self {
                bg: rgb_hex(0xF4F2EC),
                surface: rgb_hex(0xFFFEFA),
                wash: rgb_hex(0xE8EEE3),
                ink: rgb_hex(0x233C36),
                muted: rgb_hex(0x607169),
                accent: rgb_hex(0x35765B),
                accent_ink: rgb_hex(0xFFFEFA),
                line: rgb_hex(0xD8DFD4),
                pixel_outline: rgb_hex(0x233C36),
                warm: rgb_hex(0xD8B471),
                drop: rgba_hex(0x233C36, 0x36),
                soft_shadow: rgba_hex(0x233C36, 0x1A),
                dark: false,
            },
            (Edition::Day, ColorScheme::WarmOrStarry) => Self {
                bg: rgb_hex(0xF6EEE3),
                surface: rgb_hex(0xFFFBF5),
                wash: rgb_hex(0xF1E4D4),
                ink: rgb_hex(0x554032),
                muted: rgb_hex(0x7D6858),
                // Intentionally matches CSS `--accent-fill` (#8a6247) used for filled buttons
                // in `assets/web/color-schemes.css` (whereas `--accent` for hairlines is #987052).
                accent: rgb_hex(0x8A6247),
                accent_ink: rgb_hex(0xFFFBF5),
                line: rgb_hex(0xE0CBB8),
                pixel_outline: rgb_hex(0x554032),
                warm: rgb_hex(0xD8B471),
                drop: rgba_hex(0x554032, 0x36),
                soft_shadow: rgba_hex(0x554032, 0x1A),
                dark: false,
            },
            (Edition::Day, ColorScheme::MorningSkyOrCityLights) => Self {
                bg: rgb_hex(0xF3F8F9),
                surface: rgb_hex(0xFFFDF7),
                wash: rgb_hex(0xE5EEF3),
                ink: rgb_hex(0x293E50),
                muted: rgb_hex(0x304758),
                accent: rgb_hex(0x27465E),
                accent_ink: rgb_hex(0xFFFDF7),
                line: rgb_hex(0xCFDAE0),
                pixel_outline: rgb_hex(0x293E50),
                warm: rgb_hex(0xD3AF64),
                drop: rgba_hex(0x293E50, 0x36),
                soft_shadow: rgba_hex(0x293E50, 0x1A),
                dark: false,
            },
            (Edition::Day, ColorScheme::FirstLightOrMidnightViolet) => Self {
                bg: rgb_hex(0xF3EDE2),
                surface: rgb_hex(0xFFFAF5),
                wash: rgb_hex(0xF4EBDC),
                ink: rgb_hex(0x48443C),
                muted: rgb_hex(0x594F43),
                accent: rgb_hex(0x784A30),
                accent_ink: rgb_hex(0xFFFAF5),
                line: rgb_hex(0xE3D8C7),
                pixel_outline: rgb_hex(0x48443C),
                warm: rgb_hex(0xC69C55),
                drop: rgba_hex(0x48443C, 0x36),
                soft_shadow: rgba_hex(0x48443C, 0x1A),
                dark: false,
            },
            (Edition::Day, ColorScheme::GrassBlock) => Self {
                bg: rgb_hex(0xCFE6F7),
                surface: rgb_hex(0xFBF6E9),
                wash: rgb_hex(0xF1E8D0),
                ink: rgb_hex(0x2D2620),
                muted: rgb_hex(0x5E5246),
                accent: rgb_hex(0x3F7F26),
                accent_ink: rgb_hex(0xFBF6E9),
                line: rgb_hex(0xC9B997),
                pixel_outline: rgb_hex(0x2D2620),
                warm: rgb_hex(0xE0A93A),
                drop: rgba_hex(0x2D2620, 0x3A),
                soft_shadow: rgba_hex(0x2D2620, 0x1A),
                dark: false,
            },
            (Edition::Day, ColorScheme::Picnic) => Self {
                bg: rgb_hex(0xFBE9D6),
                surface: rgb_hex(0xFFF7E8),
                wash: rgb_hex(0xFDEEDB),
                ink: rgb_hex(0x4A2F22),
                muted: rgb_hex(0x73533F),
                accent: rgb_hex(0xB8445F),
                accent_ink: rgb_hex(0xFFF7E8),
                line: rgb_hex(0xECD0AE),
                pixel_outline: rgb_hex(0x4A2F22),
                warm: rgb_hex(0xF0B443),
                drop: rgba_hex(0x4A2F22, 0x3A),
                soft_shadow: rgba_hex(0x4A2F22, 0x1A),
                dark: false,
            },
            (Edition::Night, ColorScheme::Classic) => Self {
                bg: rgb_hex(0x111C2A),
                surface: rgb_hex(0x192638),
                wash: rgb_hex(0x223248),
                ink: rgb_hex(0xEDECE7),
                muted: rgb_hex(0xB1BAC8),
                accent: rgb_hex(0xD8BD8B),
                accent_ink: rgb_hex(0x111C2A),
                line: rgb_hex(0x334156),
                pixel_outline: rgb_hex(0x6D82A1),
                warm: rgb_hex(0xD8BD8B),
                drop: rgba_hex(0x040810, 0x7A),
                soft_shadow: rgba_hex(0x040810, 0x4C),
                dark: true,
            },
            (Edition::Night, ColorScheme::WarmOrStarry) => Self {
                bg: rgb_hex(0x080F20),
                surface: rgb_hex(0x111C32),
                wash: rgb_hex(0x1B2A44),
                ink: rgb_hex(0xEEF2FB),
                muted: rgb_hex(0xB0BED6),
                accent: rgb_hex(0xB8C9F4),
                accent_ink: rgb_hex(0x080F20),
                line: rgb_hex(0x2D3D59),
                pixel_outline: rgb_hex(0x6880AA),
                warm: rgb_hex(0xD8C493),
                drop: rgba_hex(0x02050D, 0x80),
                soft_shadow: rgba_hex(0x02050D, 0x52),
                dark: true,
            },
            (Edition::Night, ColorScheme::MorningSkyOrCityLights) => Self {
                bg: rgb_hex(0x0B1020),
                surface: rgb_hex(0x151B31),
                wash: rgb_hex(0x1D2442),
                ink: rgb_hex(0xF2EFE8),
                muted: rgb_hex(0xBDB9CB),
                accent: rgb_hex(0xF2C27B),
                accent_ink: rgb_hex(0x0B1020),
                line: rgb_hex(0x2E3452),
                pixel_outline: rgb_hex(0x7078A2),
                warm: rgb_hex(0xF2C27B),
                drop: rgba_hex(0x03050C, 0x80),
                soft_shadow: rgba_hex(0x03050C, 0x50),
                dark: true,
            },
            (Edition::Night, ColorScheme::FirstLightOrMidnightViolet) => Self {
                bg: rgb_hex(0x1F2029),
                surface: rgb_hex(0x2A2B37),
                wash: rgb_hex(0x33354A),
                ink: rgb_hex(0xF8F8F2),
                muted: rgb_hex(0xB6BBD6),
                accent: rgb_hex(0xFF79C6),
                accent_ink: rgb_hex(0x1F2029),
                line: rgb_hex(0x3D4052),
                pixel_outline: rgb_hex(0x7C81A6),
                warm: rgb_hex(0xFFB86C),
                drop: rgba_hex(0x0A0A10, 0x80),
                soft_shadow: rgba_hex(0x0A0A10, 0x50),
                dark: true,
            },
            (Edition::Night, ColorScheme::GrassBlock) => Self {
                bg: rgb_hex(0x141A38),
                surface: rgb_hex(0x262B45),
                wash: rgb_hex(0x30365A),
                ink: rgb_hex(0xEEF0F8),
                muted: rgb_hex(0xB9BFD9),
                accent: rgb_hex(0xFFD166),
                accent_ink: rgb_hex(0x141A38),
                line: rgb_hex(0x444B70),
                pixel_outline: rgb_hex(0x7E87BA),
                warm: rgb_hex(0xFFD166),
                drop: rgba_hex(0x060916, 0x80),
                soft_shadow: rgba_hex(0x060916, 0x50),
                dark: true,
            },
            (Edition::Night, ColorScheme::Picnic) => Self {
                bg: rgb_hex(0x271D3A),
                surface: rgb_hex(0x362A4C),
                wash: rgb_hex(0x403257),
                ink: rgb_hex(0xF8EEFF),
                muted: rgb_hex(0xD2C3E4),
                accent: rgb_hex(0xFFB3C7),
                accent_ink: rgb_hex(0x271D3A),
                line: rgb_hex(0x54446E),
                pixel_outline: rgb_hex(0x957EB8),
                warm: rgb_hex(0xFFD38A),
                drop: rgba_hex(0x0F091A, 0x80),
                soft_shadow: rgba_hex(0x0F091A, 0x50),
                dark: true,
            },
        }
    }

    pub fn card_shadow(self, style: StyleKind) -> Shadow {
        match style {
            StyleKind::Soft => Shadow {
                x: 0.0,
                y: 6.0,
                blur: 18.0,
                spread: 0.0,
                color: self.soft_shadow,
                inset: false,
            },
            StyleKind::Pixel => Shadow {
                x: 4.0,
                y: 4.0,
                blur: 0.0,
                spread: 0.0,
                color: self.drop,
                inset: false,
            },
        }
    }

    pub fn button_shadow(self, style: StyleKind, pressed: bool) -> Shadow {
        match style {
            StyleKind::Soft => Shadow {
                x: 0.0,
                y: if pressed { 1.0 } else { 3.0 },
                blur: if pressed { 4.0 } else { 10.0 },
                spread: 0.0,
                color: self.soft_shadow,
                inset: false,
            },
            StyleKind::Pixel => Shadow {
                x: if pressed { 1.0 } else { 3.0 },
                y: if pressed { 1.0 } else { 3.0 },
                blur: 0.0,
                spread: 0.0,
                color: self.drop,
                inset: false,
            },
        }
    }
}

/// GoodMorning font families:
/// - Soft UI sans falls back to `Fusion Pixel 12px Prop zh-Hans` + OS CJK families so
///   Simplified Chinese renders crisply even on minimal Linux headless containers.
/// - Pixel headings/buttons use `Pixelify Sans` / `Jersey 10` for Latin and `Fusion Pixel` for CJK.
pub const FONT_FAMILIES: (&str, &str) = (
    "Inter, \"Noto Sans CJK SC\", \"Noto Sans SC\", \"Microsoft YaHei\", \"Fusion Pixel 12px Prop zh-Hans\"",
    "ui-monospace, \"Fusion Pixel 12px Prop zh-Hans\"",
);

pub const FAMILY_SANS: Family = Family::Sans;
pub const FAMILY_PIXELIFY: Family = Family::Named("Pixelify Sans");
pub const FAMILY_JERSEY10: Family = Family::Named("Jersey 10");
pub const FAMILY_PIXEL_ZH: Family = Family::Named("Fusion Pixel 12px Prop zh-Hans");
pub const FAMILY_LORA: Family = Family::Named("Lora");

#[cfg(feature = "embedded-assets")]
pub mod bundled {
    pub const FONT_FUSION_PIXEL_ZH: &[u8] =
        include_bytes!("../../../../assets/web/fonts/fusion-pixel-zh.woff2");
    pub const FONT_PIXELIFY_SANS: &[u8] =
        include_bytes!("../../../../assets/web/fonts/pixelify-sans.woff2");
    pub const FONT_JERSEY_10: &[u8] =
        include_bytes!("../../../../assets/web/fonts/jersey-10.woff2");
    pub const FONT_LORA_ITALIC: &[u8] =
        include_bytes!("../../../../assets/web/fonts/lora-italic.woff2");

    pub const FONTS: &[&[u8]] = &[
        FONT_FUSION_PIXEL_ZH,
        FONT_PIXELIFY_SANS,
        FONT_JERSEY_10,
        FONT_LORA_ITALIC,
    ];

    pub const DESK_APNG_DAY: &[u8] =
        include_bytes!("../../../../assets/web/desk-secretary-day-animated.png");
    pub const PIXEL_PERSON_ICON: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-person-woman.png");
    pub const SVG_DESK_MORNING: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-morning.svg");
    pub const SVG_STARRY_SKY: &[u8] = include_bytes!("../../../../assets/web/starry-sky.svg");
}

pub mod typo {
    use super::*;

    pub const fn wordmark(style: StyleKind, locale: Locale) -> TextStyle {
        match (style, locale) {
            (StyleKind::Pixel, Locale::En) => TextStyle::new(30.0, 400.0).family(FAMILY_JERSEY10),
            (StyleKind::Pixel, Locale::Zh) => TextStyle::new(24.0, 400.0).family(FAMILY_PIXEL_ZH),
            (StyleKind::Soft, _) => TextStyle::new(24.0, 700.0).family(FAMILY_SANS),
        }
    }

    pub const fn heading(style: StyleKind, locale: Locale, size: f32) -> TextStyle {
        match (style, locale) {
            (StyleKind::Pixel, Locale::En) => TextStyle::new(size, 600.0).family(FAMILY_PIXELIFY),
            (StyleKind::Pixel, Locale::Zh) => {
                TextStyle::new(size - 1.0, 400.0).family(FAMILY_PIXEL_ZH)
            }
            (StyleKind::Soft, _) => TextStyle::new(size, 600.0).family(FAMILY_SANS),
        }
    }

    pub const fn subtitle(style: StyleKind, locale: Locale) -> TextStyle {
        match (style, locale) {
            (StyleKind::Soft, Locale::En) => {
                TextStyle::new(15.0, 400.0).italic().family(FAMILY_LORA)
            }
            (StyleKind::Pixel, Locale::Zh) => TextStyle::new(14.0, 400.0).family(FAMILY_PIXEL_ZH),
            _ => TextStyle::new(14.0, 400.0).family(FAMILY_SANS),
        }
    }

    pub const fn button(style: StyleKind, locale: Locale) -> TextStyle {
        match (style, locale) {
            (StyleKind::Pixel, Locale::En) => TextStyle::new(15.0, 600.0).family(FAMILY_PIXELIFY),
            (StyleKind::Pixel, Locale::Zh) => TextStyle::new(14.0, 400.0).family(FAMILY_PIXEL_ZH),
            (StyleKind::Soft, _) => TextStyle::new(14.0, 600.0).family(FAMILY_SANS),
        }
    }

    pub const fn body() -> TextStyle {
        TextStyle::new(14.0, 400.0).family(FAMILY_SANS)
    }

    pub const fn caption() -> TextStyle {
        TextStyle::new(12.0, 500.0).family(FAMILY_SANS)
    }

    pub const fn mono() -> TextStyle {
        TextStyle::new(12.0, 500.0).family(Family::Mono)
    }
}
