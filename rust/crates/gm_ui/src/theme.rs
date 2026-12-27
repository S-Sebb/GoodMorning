//! GoodMorning Rune theme & appearance system: all 12 Day & Night color schemes matching
//! `src/goodmorning/web/color_schemes.py`, `assets/web/color-schemes.css`,
//! `assets/web/briefing.css`, and `assets/web/pixel.css`, across both Soft and Pixel chrome styles.
//!
//! Where a raw CSS hairline or muted token falls short of WCAG AA contrast (`4.5:1` for text,
//! `3.0:1` for UI controls) on a filled control, badge, or input field, intentional adjustments are
//! documented inline and enforced by [`tests::all_12_palettes_have_wcag_aa_contrast_and_distinct_tokens`].
//!
//! # Surface ladder
//!
//! `canvas` (page) → `surface` (section card) → `field` (recessed list/input) or
//! `surface_elevated` (raised nested card, popover) → `wash` (tinted summary panel). Raw CSS put
//! several of these within ~1% of each other, so nested cards vanished; the palettes below widen
//! the steps and [`tests::surface_ladder_keeps_nested_cards_visible`] keeps them apart.

use rune::tok::{Family, TextStyle};
use rune::{Color, Shadow};
use rune_kit::MarkdownStyle;

/// Exact IEC 61966-2-1 sRGB byte (`0..=255`) to linear light (`0.0..=1.0`) lookup table,
/// matching `rune::Color::srgb_u8` to full `f32` precision at compile time.
#[allow(clippy::excessive_precision)]
const SRGB_TO_LINEAR: [f32; 256] = [
    0.00000000, 0.00030353, 0.00060705, 0.00091058, 0.00121411, 0.00151763, 0.00182116, 0.00212469,
    0.00242822, 0.00273174, 0.00303527, 0.00334654, 0.00367651, 0.00402472, 0.00439144, 0.00477695,
    0.00518152, 0.00560539, 0.00604883, 0.00651209, 0.00699541, 0.00749903, 0.00802319, 0.00856813,
    0.00913406, 0.00972122, 0.01032982, 0.01096009, 0.01161225, 0.01228649, 0.01298303, 0.01370208,
    0.01444384, 0.01520851, 0.01599629, 0.01680738, 0.01764195, 0.01850022, 0.01938236, 0.02028856,
    0.02121901, 0.02217388, 0.02315337, 0.02415763, 0.02518686, 0.02624122, 0.02732089, 0.02842604,
    0.02955683, 0.03071344, 0.03189603, 0.03310477, 0.03433981, 0.03560131, 0.03688945, 0.03820437,
    0.03954624, 0.04091520, 0.04231141, 0.04373503, 0.04518620, 0.04666509, 0.04817182, 0.04970657,
    0.05126946, 0.05286065, 0.05448028, 0.05612849, 0.05780543, 0.05951124, 0.06124605, 0.06301002,
    0.06480327, 0.06662594, 0.06847817, 0.07036010, 0.07227185, 0.07421357, 0.07618538, 0.07818742,
    0.08021982, 0.08228271, 0.08437621, 0.08650046, 0.08865559, 0.09084171, 0.09305896, 0.09530747,
    0.09758735, 0.09989873, 0.10224173, 0.10461648, 0.10702310, 0.10946171, 0.11193243, 0.11443537,
    0.11697067, 0.11953843, 0.12213877, 0.12477182, 0.12743768, 0.13013648, 0.13286832, 0.13563333,
    0.13843162, 0.14126329, 0.14412847, 0.14702727, 0.14995979, 0.15292615, 0.15592646, 0.15896084,
    0.16202938, 0.16513219, 0.16826940, 0.17144110, 0.17464740, 0.17788842, 0.18116424, 0.18447499,
    0.18782077, 0.19120168, 0.19461783, 0.19806932, 0.20155625, 0.20507874, 0.20863687, 0.21223076,
    0.21586050, 0.21952620, 0.22322796, 0.22696587, 0.23074005, 0.23455058, 0.23839757, 0.24228112,
    0.24620133, 0.25015828, 0.25415209, 0.25818285, 0.26225066, 0.26635560, 0.27049779, 0.27467731,
    0.27889426, 0.28314874, 0.28744084, 0.29177065, 0.29613827, 0.30054379, 0.30498731, 0.30946892,
    0.31398871, 0.31854678, 0.32314321, 0.32777810, 0.33245154, 0.33716362, 0.34191442, 0.34670406,
    0.35153260, 0.35640014, 0.36130678, 0.36625260, 0.37123768, 0.37626212, 0.38132601, 0.38642943,
    0.39157248, 0.39675523, 0.40197778, 0.40724021, 0.41254261, 0.41788507, 0.42326767, 0.42869050,
    0.43415364, 0.43965717, 0.44520119, 0.45078578, 0.45641102, 0.46207700, 0.46778380, 0.47353150,
    0.47932018, 0.48514994, 0.49102085, 0.49693300, 0.50288646, 0.50888132, 0.51491767, 0.52099557,
    0.52711513, 0.53327640, 0.53947949, 0.54572446, 0.55201140, 0.55834039, 0.56471151, 0.57112483,
    0.57758044, 0.58407842, 0.59061884, 0.59720179, 0.60382734, 0.61049557, 0.61720656, 0.62396039,
    0.63075714, 0.63759687, 0.64447968, 0.65140564, 0.65837482, 0.66538730, 0.67244316, 0.67954247,
    0.68668531, 0.69387176, 0.70110189, 0.70837578, 0.71569350, 0.72305513, 0.73046074, 0.73791041,
    0.74540421, 0.75294222, 0.76052450, 0.76815115, 0.77582222, 0.78353779, 0.79129794, 0.79910274,
    0.80695226, 0.81484657, 0.82278575, 0.83076988, 0.83879901, 0.84687323, 0.85499261, 0.86315721,
    0.87136712, 0.87962240, 0.88792312, 0.89626935, 0.90466117, 0.91309865, 0.92158186, 0.93011086,
    0.93868573, 0.94730654, 0.95597335, 0.96468625, 0.97344529, 0.98225055, 0.99110210, 1.00000000,
];

#[inline]
const fn srgb_u8_to_linear(v: u8) -> f32 {
    SRGB_TO_LINEAR[v as usize]
}

/// Converts a 24-bit sRGB hex color (`0xRRGGBB`) with straight alpha `a` (`0..=255`) to
/// `rune::Color` (linear sRGB) using the exact IEC 61966-2-1 LUT.
#[inline]
pub const fn rgba_hex(rgb: u32, a: u8) -> Color {
    let r = srgb_u8_to_linear(((rgb >> 16) & 0xFF) as u8);
    let g = srgb_u8_to_linear(((rgb >> 8) & 0xFF) as u8);
    let b = srgb_u8_to_linear((rgb & 0xFF) as u8);
    let alpha = a as f32 / 255.0;
    Color { r, g, b, a: alpha }
}

/// Converts an opaque 24-bit sRGB hex color (`0xRRGGBB`) to `rune::Color`.
#[inline]
pub const fn rgb_hex(rgb: u32) -> Color {
    rgba_hex(rgb, 255)
}

/// Computes WCAG 2.1 relative luminance (`0.0..=1.0`) directly from linear sRGB channels.
#[inline]
pub fn relative_luminance(c: Color) -> f32 {
    0.2126 * c.r + 0.7152 * c.g + 0.0722 * c.b
}

/// Computes WCAG 2.1 contrast ratio (`1.0..=21.0`) between two opaque linear sRGB colors.
#[inline]
pub fn contrast_ratio(a: Color, b: Color) -> f32 {
    let la = relative_luminance(a);
    let lb = relative_luminance(b);
    let (hi, lo) = if la >= lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Default sans/mono family mapping for `AppSpec::families`.
/// On native targets, includes `Fusion Pixel 12px Prop zh-Hans` fallback for minimal headless
/// Linux containers; on `wasm32`, keeps Soft sans/mono on browser system CJK fonts so English
/// Soft sessions transfer 0 bytes of `fusion-pixel-zh.woff2` (Pixel stacks still request it).
#[cfg(not(target_arch = "wasm32"))]
pub const FONT_FAMILIES: (&str, &str) = (
    "Inter, \"Roboto\", \"Noto Sans\", \"Liberation Sans\", \"DejaVu Sans\", \"PingFang SC\", \"Microsoft YaHei\", \"Noto Sans CJK SC\", \"Noto Sans SC\", sans-serif, \"Fusion Pixel 12px Prop zh-Hans\"",
    "ui-monospace, \"Roboto Mono\", \"DejaVu Sans Mono\", monospace, \"Fusion Pixel 12px Prop zh-Hans\"",
);
#[cfg(target_arch = "wasm32")]
pub const FONT_FAMILIES: (&str, &str) = (
    "Inter, \"PingFang SC\", \"Microsoft YaHei\", \"Noto Sans CJK SC\", \"Noto Sans SC\", system-ui, sans-serif",
    "ui-monospace, SFMono-Regular, Menlo, monospace",
);

pub const FAMILY_SANS: Family = Family::Sans;
pub const FAMILY_MONO: Family = Family::Mono;
pub const FAMILY_LORA: Family = Family::Named("Lora");
/// Editorial serif stack putting bundled HarfRust `"EB Garamond"` first so Soft EN wordmarks,
/// section headings, hero greetings, and display numerals (`18°`, `October 2026`, `Good morning.`)
/// render crisply and identically on web and desktop without falling back to squeezed system fonts.
pub const FAMILY_SERIF: Family =
    Family::Named("\"EB Garamond\", Georgia, \"Liberation Serif\", \"DejaVu Serif\", serif");
/// Simplified Chinese editorial display stack pairing `"EB Garamond"` for Latin/numerals with crisp
/// CJK serif/sans fallbacks.
#[cfg(not(target_arch = "wasm32"))]
pub const FAMILY_SERIF_ZH: Family = Family::Named(
    "\"EB Garamond\", Georgia, \"PingFang SC\", \"Hiragino Sans GB\", \"Microsoft YaHei\", \"Noto Sans CJK SC\", \"Noto Sans SC\", \"Fusion Pixel 12px Prop zh-Hans\", serif",
);
#[cfg(target_arch = "wasm32")]
pub const FAMILY_SERIF_ZH: Family = Family::Named(
    "\"EB Garamond\", Georgia, \"PingFang SC\", \"Hiragino Sans GB\", \"Microsoft YaHei\", \"Noto Sans CJK SC\", \"Noto Sans SC\", serif",
);
/// Returns the warm editorial serif font family stack for Soft display titles & numerals.
pub const fn serif_font_stack(locale: Locale) -> Family {
    match locale {
        Locale::En => FAMILY_SERIF,
        Locale::Zh => FAMILY_SERIF_ZH,
    }
}
pub const FAMILY_PIXELIFY: Family = Family::Named("Pixelify Sans");
pub const FAMILY_SILKSCREEN: Family = Family::Named("Silkscreen");
pub const FAMILY_JERSEY10: Family = Family::Named("Jersey 10");
pub const FAMILY_PIXEL_ZH: Family = Family::Named("Fusion Pixel 12px Prop zh-Hans");
/// Pixel `zh-CN` heading/control stack: puts crisp pixel `Silkscreen` ahead of `Fusion Pixel 12px
/// Prop zh-Hans` so mixed Latin/numerals (`72%`, `30%`, `GoodMorning`, `rune-kit`) render in pixel
/// glyphs alongside CJK rather than dropping into smooth sans fallback.
pub const FAMILY_PIXEL_ZH_MIXED: Family =
    Family::Named("Silkscreen, \"Fusion Pixel 12px Prop zh-Hans\"");
/// Pixel `zh-CN` wordmark stack: bold `Jersey 10` for Latin wordmarks paired with CJK pixel glyphs.
pub const FAMILY_PIXEL_ZH_TITLE: Family =
    Family::Named("\"Jersey 10\", \"Fusion Pixel 12px Prop zh-Hans\"");

/// Display language (`en` or `zh-CN`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Locale {
    #[default]
    En,
    Zh,
}

impl Locale {
    pub const fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Zh => "zh-CN",
        }
    }

    pub fn from_code(code: &str) -> Self {
        if code.eq_ignore_ascii_case("zh-cn") || code.eq_ignore_ascii_case("zh") {
            Self::Zh
        } else {
            Self::En
        }
    }

    pub const fn pick<'a>(self, en: &'a str, zh: &'a str) -> &'a str {
        match self {
            Self::En => en,
            Self::Zh => zh,
        }
    }
}

/// Component chrome style matching GoodMorning's Soft / Pixel appearance preference.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum StyleKind {
    #[default]
    Soft,
    Pixel,
}

impl StyleKind {
    pub const ALL: [Self; 2] = [Self::Soft, Self::Pixel];

    pub const fn code(self) -> &'static str {
        match self {
            Self::Soft => "soft",
            Self::Pixel => "pixel",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "soft" => Some(Self::Soft),
            "pixel" => Some(Self::Pixel),
            _ => None,
        }
    }

    pub const fn label(self, locale: Locale) -> &'static str {
        match (self, locale) {
            (Self::Soft, Locale::En) => "Soft",
            (Self::Soft, Locale::Zh) => "柔和",
            (Self::Pixel, Locale::En) => "Pixel",
            (Self::Pixel, Locale::Zh) => "像素",
        }
    }
}

/// All 6 GoodMorning Day color schemes (matching `color_schemes.py::OPTIONS["day"]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DayScheme {
    /// Classic Sage (`#f4f2ec`)
    Classic,
    /// Warm Parchment (`#f6eee3`)
    Warm,
    /// Morning Sky (`#f3f8f9`) — GoodMorning default Day scheme
    #[default]
    MorningSky,
    /// First Light (`#f3ede2`)
    FirstLight,
    /// Grass Block Day (`#cfe6f7`)
    GrassBlock,
    /// Picnic Day (`#fbe9d6`)
    Picnic,
}

impl DayScheme {
    pub const ALL: [Self; 6] = [
        Self::Classic,
        Self::Warm,
        Self::MorningSky,
        Self::FirstLight,
        Self::GrassBlock,
        Self::Picnic,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Warm => "warm",
            Self::MorningSky => "morning-sky",
            Self::FirstLight => "first-light",
            Self::GrassBlock => "grass-block",
            Self::Picnic => "picnic",
        }
    }

    /// Parses a wire code from `color_schemes.py`, including fallback for retired `sunlit-garden`.
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "classic" => Some(Self::Classic),
            "warm" => Some(Self::Warm),
            "morning-sky" | "sunlit-garden" => Some(Self::MorningSky),
            "first-light" => Some(Self::FirstLight),
            "grass-block" => Some(Self::GrassBlock),
            "picnic" => Some(Self::Picnic),
            _ => None,
        }
    }

    pub const fn label(self, locale: Locale) -> &'static str {
        match (self, locale) {
            (Self::Classic, Locale::En) => "Classic",
            (Self::Classic, Locale::Zh) => "经典",
            (Self::Warm, Locale::En) => "Warm",
            (Self::Warm, Locale::Zh) => "暖纸",
            (Self::MorningSky, Locale::En) => "Morning Sky",
            (Self::MorningSky, Locale::Zh) => "晨空",
            (Self::FirstLight, Locale::En) => "First Light",
            (Self::FirstLight, Locale::Zh) => "初光",
            (Self::GrassBlock, Locale::En) => "Grass Block",
            (Self::GrassBlock, Locale::Zh) => "草方块",
            (Self::Picnic, Locale::En) => "Picnic",
            (Self::Picnic, Locale::Zh) => "野餐",
        }
    }
}

/// All 6 GoodMorning Night color schemes (matching `color_schemes.py::OPTIONS["night"]`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum NightScheme {
    /// Classic Night Navy (`#111c2a`)
    Classic,
    /// Starry (`#080f20`) — GoodMorning default Night scheme
    #[default]
    Starry,
    /// City Lights (`#0b1020`)
    CityLights,
    /// Midnight Violet (`#1f2029`)
    MidnightViolet,
    /// Grass Block Night (`#141a38`)
    GrassBlock,
    /// Picnic Night (`#271d3a`)
    Picnic,
}

impl NightScheme {
    pub const ALL: [Self; 6] = [
        Self::Classic,
        Self::Starry,
        Self::CityLights,
        Self::MidnightViolet,
        Self::GrassBlock,
        Self::Picnic,
    ];

    pub const fn code(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Starry => "starry",
            Self::CityLights => "city-lights",
            Self::MidnightViolet => "midnight-violet",
            Self::GrassBlock => "grass-block",
            Self::Picnic => "picnic",
        }
    }

    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "classic" => Some(Self::Classic),
            "starry" => Some(Self::Starry),
            "city-lights" => Some(Self::CityLights),
            "midnight-violet" => Some(Self::MidnightViolet),
            "grass-block" => Some(Self::GrassBlock),
            "picnic" => Some(Self::Picnic),
            _ => None,
        }
    }

    pub const fn label(self, locale: Locale) -> &'static str {
        match (self, locale) {
            (Self::Classic, Locale::En) => "Classic",
            (Self::Classic, Locale::Zh) => "经典",
            (Self::Starry, Locale::En) => "Starry",
            (Self::Starry, Locale::Zh) => "星空",
            (Self::CityLights, Locale::En) => "City Lights",
            (Self::CityLights, Locale::Zh) => "城灯",
            (Self::MidnightViolet, Locale::En) => "Midnight Violet",
            (Self::MidnightViolet, Locale::Zh) => "午夜紫",
            (Self::GrassBlock, Locale::En) => "Grass Block",
            (Self::GrassBlock, Locale::Zh) => "草方块",
            (Self::Picnic, Locale::En) => "Picnic",
            (Self::Picnic, Locale::Zh) => "野餐",
        }
    }
}

/// Complete saved appearance tuple matching `color_schemes.py::DEFAULT`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Appearance {
    pub style: StyleKind,
    pub day: DayScheme,
    pub night: NightScheme,
}

impl Default for Appearance {
    fn default() -> Self {
        Self {
            style: StyleKind::Soft,
            day: DayScheme::MorningSky,
            night: NightScheme::Starry,
        }
    }
}

impl Appearance {
    pub const fn resolve(self, is_night: bool) -> Theme {
        Theme::resolve(self.style, self.day, self.night, is_night)
    }
}

/// Background artwork scene associated with the active Day or Night color scheme.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SceneKind {
    ClassicDay,
    WarmDay,
    MorningSky,
    FirstLight,
    GrassBlockDay,
    PicnicDay,
    ClassicNight,
    Starry,
    CityLights,
    MidnightViolet,
    GrassBlockNight,
    PicnicNight,
}

/// Pixel-mode typography flavor derived from `assets/web/pixel.css`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PixelFontFlavor {
    /// Standard crisp Pixel UI (`Jersey 10` wordmarks + `Silkscreen` headings/controls/numerals).
    Standard,
    /// Grass Block: `Silkscreen` labels/headings + `Jersey 10` wordmarks.
    GrassBlock,
    /// Picnic: `Jersey 10` wordmarks + `Silkscreen` crisp headings/numerals.
    Picnic,
}

/// Pastel weather tile flavor matching `assets/web/briefing.css` (`.weather-tile.*`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum WeatherTileKind {
    Cool,
    Warm,
    Precipitation,
    Air,
}

/// Weather tile tokens: one calm neutral card surface shared by every tile, with a quiet accent per
/// metric for its icon, eyebrow label and mini-chart, plus the 6 US AQI band colors.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct WeatherTileTokens {
    pub cool_bg: Color,
    pub cool_accent: Color,
    pub warm_bg: Color,
    pub warm_accent: Color,
    pub precip_bg: Color,
    pub precip_accent: Color,
    pub air_bg: Color,
    pub air_accent: Color,
    pub aqi_bands: [Color; 6],
}

impl WeatherTileTokens {
    /// Returns `(background, accent)` for the given [`WeatherTileKind`].
    pub const fn pair(&self, kind: WeatherTileKind) -> (Color, Color) {
        match kind {
            WeatherTileKind::Cool => (self.cool_bg, self.cool_accent),
            WeatherTileKind::Warm => (self.warm_bg, self.warm_accent),
            WeatherTileKind::Precipitation => (self.precip_bg, self.precip_accent),
            WeatherTileKind::Air => (self.air_bg, self.air_accent),
        }
    }

    /// `bg` is the scheme's `surface_elevated`, so tiles sit on the Weather card as ordinary nested
    /// cards instead of competing pastel blocks.
    pub const fn resolve(is_night: bool, night: NightScheme, bg: Color) -> Self {
        let aqi_bands = [
            rgb_hex(0x3F9B5A),
            rgb_hex(0xD9B02A),
            rgb_hex(0xE8862E),
            rgb_hex(0xD64545),
            rgb_hex(0x8F4FA0),
            rgb_hex(0x7E2738),
        ];
        if !is_night {
            // Deepened from raw briefing.css `#9A6421` to keep >= 4.5:1 on every Day surface.
            Self {
                cool_bg: bg,
                cool_accent: rgb_hex(0x316D97),
                warm_bg: bg,
                warm_accent: rgb_hex(0x96601E),
                precip_bg: bg,
                precip_accent: rgb_hex(0x706392),
                air_bg: bg,
                air_accent: rgb_hex(0x387559),
                aqi_bands,
            }
        } else if matches!(night, NightScheme::MidnightViolet) {
            Self {
                cool_bg: bg,
                cool_accent: rgb_hex(0x8BE9FD),
                warm_bg: bg,
                warm_accent: rgb_hex(0xFFB86C),
                precip_bg: bg,
                precip_accent: rgb_hex(0xBD93F9),
                air_bg: bg,
                air_accent: rgb_hex(0x50FA7B),
                aqi_bands,
            }
        } else {
            Self {
                cool_bg: bg,
                cool_accent: rgb_hex(0xA2CDE9),
                warm_bg: bg,
                warm_accent: rgb_hex(0xECC891),
                precip_bg: bg,
                precip_accent: rgb_hex(0xC8B9EA),
                air_bg: bg,
                air_accent: rgb_hex(0xAED4B7),
                aqi_bands,
            }
        }
    }
}

/// Warm paper & bubble palette tokens for Secretary Chat & Quick Chat matching
/// `assets/web/color-schemes.css` and `assets/web/chat.css` verbatim across all 12 schemes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChatPaletteTokens {
    pub chat_paper: Color,
    pub chat_border: Color,
    pub bubble: Color,
    pub your_bubble: Color,
    pub bubble_line: Color,
    pub your_line: Color,
    pub warm: Color,
    pub special_question: Color,
    pub special_answer: Color,
    pub special_added: Color,
    pub special_updated: Color,
    pub special_cancelled: Color,
    pub special_outreach: Color,
}

impl ChatPaletteTokens {
    pub const fn resolve(day: DayScheme, night: NightScheme, is_night: bool) -> Self {
        if !is_night {
            let (chat_paper, chat_border, bubble, your_bubble, bubble_line, your_line, warm) =
                match day {
                    DayScheme::Classic => (
                        rgb_hex(0xF4F2EC),
                        rgb_hex(0xB9C7B4),
                        rgb_hex(0xFFFEFA),
                        rgb_hex(0xE8EEE3),
                        rgb_hex(0xD8DFD4),
                        rgb_hex(0xB9C7B4),
                        rgb_hex(0xD8B471),
                    ),
                    DayScheme::Warm => (
                        rgb_hex(0xFBF4E9),
                        rgb_hex(0xCEB29A),
                        rgb_hex(0xFFFDF9),
                        rgb_hex(0xF3D7C1),
                        rgb_hex(0xEAD8C5),
                        rgb_hex(0xE1BC9F),
                        rgb_hex(0xD8B471),
                    ),
                    DayScheme::MorningSky => (
                        rgb_hex(0xF3F8F9),
                        rgb_hex(0x9EB8C8),
                        rgb_hex(0xFFFDF7),
                        rgb_hex(0xE2EDF4),
                        rgb_hex(0xCFDAE0),
                        rgb_hex(0x9EB8C8),
                        rgb_hex(0xD3AF64),
                    ),
                    DayScheme::FirstLight => (
                        rgb_hex(0xF3EDE2),
                        rgb_hex(0xC6B798),
                        rgb_hex(0xFFFAF5),
                        rgb_hex(0xF5E5CE),
                        rgb_hex(0xE3D8C7),
                        rgb_hex(0xC6B798),
                        rgb_hex(0xC69C55),
                    ),
                    DayScheme::GrassBlock => (
                        rgb_hex(0xFBF6E9),
                        rgb_hex(0xB9A77F),
                        rgb_hex(0xFFFDF6),
                        rgb_hex(0xE3F1D3),
                        rgb_hex(0xDDD0AD),
                        rgb_hex(0xB9D69F),
                        rgb_hex(0xE0A93A),
                    ),
                    DayScheme::Picnic => (
                        rgb_hex(0xFFF7E8),
                        rgb_hex(0xD4AD86),
                        rgb_hex(0xFFFBF2),
                        rgb_hex(0xFDE0E6),
                        rgb_hex(0xECD0AE),
                        rgb_hex(0xF0B8C4),
                        rgb_hex(0xF0B443),
                    ),
                };
            Self {
                chat_paper,
                chat_border,
                bubble,
                your_bubble,
                bubble_line,
                your_line,
                warm,
                special_question: rgb_hex(0x876333),
                special_answer: rgb_hex(0x355A62),
                special_added: rgb_hex(0x44705A),
                special_updated: rgb_hex(0x6D6091),
                special_cancelled: rgb_hex(0x9A5556),
                special_outreach: rgb_hex(0xA8506F),
            }
        } else {
            let (chat_paper, chat_border, bubble, your_bubble, bubble_line, your_line, warm) =
                match night {
                    NightScheme::Classic => (
                        rgb_hex(0x111C2A),
                        rgb_hex(0x637286),
                        rgb_hex(0x192638),
                        rgb_hex(0x223248),
                        rgb_hex(0x334156),
                        rgb_hex(0x637286),
                        rgb_hex(0xD8BD8B),
                    ),
                    NightScheme::Starry => (
                        rgb_hex(0x080F20),
                        rgb_hex(0x526789),
                        rgb_hex(0x111C32),
                        rgb_hex(0x1B2A44),
                        rgb_hex(0x2D3D59),
                        rgb_hex(0x526789),
                        rgb_hex(0xD8C493),
                    ),
                    NightScheme::CityLights => (
                        rgb_hex(0x0B1020),
                        rgb_hex(0x5A5F82),
                        rgb_hex(0x151B31),
                        rgb_hex(0x1D2442),
                        rgb_hex(0x2E3452),
                        rgb_hex(0x5A5F82),
                        rgb_hex(0xF2C27B),
                    ),
                    NightScheme::MidnightViolet => (
                        rgb_hex(0x1F2029),
                        rgb_hex(0x6D6A9C),
                        rgb_hex(0x2A2B37),
                        rgb_hex(0x45304A),
                        rgb_hex(0x3D4052),
                        rgb_hex(0x6D6A9C),
                        rgb_hex(0xFFB86C),
                    ),
                    NightScheme::GrassBlock => (
                        rgb_hex(0x262B45),
                        rgb_hex(0x4A5280),
                        rgb_hex(0x2C3150),
                        rgb_hex(0x3B3266),
                        rgb_hex(0x3D4468),
                        rgb_hex(0x54467E),
                        rgb_hex(0xFFD166),
                    ),
                    NightScheme::Picnic => (
                        rgb_hex(0x362A4C),
                        rgb_hex(0x5F4B7D),
                        rgb_hex(0x3D3055),
                        rgb_hex(0x5A3A62),
                        rgb_hex(0x54446E),
                        rgb_hex(0x74507C),
                        rgb_hex(0xFFD38A),
                    ),
                };
            let (q, a, add, upd, can, out) = match night {
                NightScheme::MidnightViolet => (
                    rgb_hex(0xF1FA8C),
                    rgb_hex(0x8BE9FD),
                    rgb_hex(0x50FA7B),
                    rgb_hex(0xBD93F9),
                    rgb_hex(0xFF5555),
                    rgb_hex(0xFF79C6),
                ),
                NightScheme::GrassBlock | NightScheme::Picnic => (
                    rgb_hex(0xFFD38A),
                    rgb_hex(0xA2CDE9),
                    rgb_hex(0x9BE59B),
                    rgb_hex(0xC9B6FF),
                    rgb_hex(0xFF8A8A),
                    rgb_hex(0xFFB3C7),
                ),
                _ => (
                    rgb_hex(0xDFBD85),
                    rgb_hex(0x95C6D0),
                    rgb_hex(0x9ACBB0),
                    rgb_hex(0xC0AFE4),
                    rgb_hex(0xE0A5A5),
                    rgb_hex(0xEFA9C4),
                ),
            };
            Self {
                chat_paper,
                chat_border,
                bubble,
                your_bubble,
                bubble_line,
                your_line,
                warm,
                special_question: q,
                special_answer: a,
                special_added: add,
                special_updated: upd,
                special_cancelled: can,
                special_outreach: out,
            }
        }
    }
}

/// Section identity hues: one per briefing section, spaced around the wheel so a section is
/// recognizable from its color alone. Night values are lighter so stripes and icons stay vivid.
///
/// Use them through [`Theme::tint_fill`], [`Theme::tint_line`] and [`Theme::tint_ink`]; the raw
/// values are for decorative bars and dots, not for text.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SectionTintTokens {
    /// Sunlit gold.
    pub weather: Color,
    /// Rose coral.
    pub schedule: Color,
    /// Fresh emerald.
    pub tasks: Color,
    /// Terracotta copper (reminders, decisions).
    pub attention: Color,
    /// Cobalt sky blue.
    pub news: Color,
    /// Fallback lavender for letters and custom sections.
    pub other: Color,
    pub coral: Color,
    /// Honey amber (the day's recap).
    pub today: Color,
    /// Royal violet: neutral toward gains and losses, which read as green/red or red/green by locale.
    pub stocks: Color,
    /// Orchid berry.
    pub episodes: Color,
    /// Deep crimson, darker and redder than `schedule`.
    pub deals: Color,
}

impl SectionTintTokens {
    pub const fn resolve(is_night: bool) -> Self {
        if is_night {
            Self {
                weather: rgb_hex(0xF0C94A),
                schedule: rgb_hex(0xEE6C86),
                tasks: rgb_hex(0x4CC47B),
                attention: rgb_hex(0xF08448),
                news: rgb_hex(0x5BA0F5),
                other: rgb_hex(0x8E96D6),
                coral: rgb_hex(0xF0A08E),
                today: rgb_hex(0xE89A32),
                stocks: rgb_hex(0xA37BF2),
                episodes: rgb_hex(0xE374C0),
                deals: rgb_hex(0xDC4650),
            }
        } else {
            Self {
                weather: rgb_hex(0xE0B41C),
                schedule: rgb_hex(0xD6546E),
                tasks: rgb_hex(0x34915C),
                attention: rgb_hex(0xD4662A),
                news: rgb_hex(0x2E74D2),
                other: rgb_hex(0x7D86C9),
                coral: rgb_hex(0xD0654F),
                today: rgb_hex(0xD98A1E),
                stocks: rgb_hex(0x7A52C8),
                episodes: rgb_hex(0xC4489B),
                deals: rgb_hex(0xA82A38),
            }
        }
    }
}

/// Chart & weather visualization color tokens matching `assets/web/briefing.css`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartTokens {
    /// Warm temperature stroke/marker (`#d47926` day / warm amber night).
    pub temp_warm: Color,
    /// Cool temperature stroke/marker (`#2d7ab8` day / sky blue night).
    pub temp_cool: Color,
    /// Primary temperature trend line (defaults to `temp_warm`).
    pub temp_line: Color,
    /// Translucent area fill under the temperature curve.
    pub temp_fill: Color,
    /// Precipitation bar fill (darkened on Day to `>= 3.0:1` vs track).
    pub rain_bar: Color,
    /// Emphasized heavy-precipitation bar fill.
    pub rain_wet: Color,
    pub aqi_good: Color,
    pub aqi_moderate: Color,
    pub aqi_poor: Color,
    pub gridline: Color,
    pub axis_label: Color,
}

/// Returns `true` strictly on `wasm32` when running on Rune's software `CpuPainter` (no hardware
/// GPU adapter), leaving hardware WebGPU, native desktop, headless tests, and Android untouched.
#[inline]
pub fn is_wasm_cpu_painter<S>(cx: &rune::Cx<S>) -> bool {
    cfg!(target_arch = "wasm32") && cx.gpu_adapter_info().is_none()
}

/// Complete resolved GoodMorning theme tokens for the active style, color scheme, and polarity.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Theme {
    pub style: StyleKind,
    pub day: DayScheme,
    pub night: NightScheme,
    pub is_night: bool,
    pub scene: SceneKind,
    pub pixel_font_flavor: PixelFontFlavor,
    /// `true` strictly on `wasm32` when running on Rune's software `CpuPainter` (no hardware GPU
    /// adapter), allowing expensive Gaussian blur shadows and initial entrance animations to adapt
    /// while leaving hardware GPU, native desktop, headless tests, and Android untouched.
    pub cpu_painter: bool,

    // Surfaces
    pub canvas: Color,
    pub canvas_alt: Color,
    pub surface: Color,
    pub surface_elevated: Color,
    pub field: Color,
    pub wash: Color,
    pub skeleton: Color,
    pub scrim: Color,

    // Text
    pub ink: Color,
    pub muted: Color,
    pub placeholder: Color,
    pub accent_ink: Color,
    pub accent_badge_ink: Color,
    pub inline_code_ink: Color,

    // Borders & Pixel 3D bevels
    pub line: Color,
    pub outline: Color,
    pub bevel_high: Color,
    pub bevel_low: Color,
    pub drop_shadow: Color,
    pub soft_shadow: Color,
    pub focus_ring: Color,
    pub switch_off_border: Color,
    pub switch_off_thumb: Color,

    // Filled primary control / keycap chrome (kept separate from general `accent` so Pixel
    // schemes like Grass Block Night keep `#ffd166` gold accents alongside `#7650c4` purple keys)
    pub key: Color,
    pub key_high: Color,
    pub key_low: Color,
    pub key_ink: Color,

    // Secondary tactile keycap chrome (light stone on Grass Block, warm cream on Picnic, etc.)
    pub button_fill: Color,
    pub button_high: Color,
    pub button_low: Color,
    pub button_ink: Color,

    // General interactive & semantic accents (badges, focus rings, inline code, links, quote bars)
    pub accent: Color,
    pub accent_high: Color,
    pub accent_low: Color,
    pub accent_wash: Color,
    pub danger: Color,
    pub danger_high: Color,
    pub danger_low: Color,
    pub danger_ink: Color,
    pub success: Color,
    pub warning: Color,
    pub warm: Color,
    pub rain: Color,
    pub aqi_good: Color,
    pub aqi_moderate: Color,
    pub aqi_poor: Color,

    // Chat bubble & briefing accents
    pub your_bubble: Color,
    pub your_line: Color,
    pub weather_tiles: WeatherTileTokens,
    pub chat: ChatPaletteTokens,
    pub section_tints: SectionTintTokens,

    // Chart tokens
    pub chart: ChartTokens,

    // Geometry tokens
    pub pixel_unit: f32,
    pub card_radius: f32,
    pub control_radius: f32,
    pub pill_radius: f32,
}

/// Shared raw palette definition before style geometry and Pixel keycap overrides are resolved.
#[derive(Clone, Copy)]
struct RawPalette {
    scene: SceneKind,
    pixel_font_flavor: PixelFontFlavor,
    canvas: Color,
    canvas_alt: Color,
    surface: Color,
    surface_elevated: Color,
    field: Color,
    wash: Color,
    skeleton: Color,
    scrim: Color,
    ink: Color,
    muted: Color,
    placeholder: Color,
    accent: Color,
    accent_high: Color,
    accent_low: Color,
    accent_wash: Color,
    accent_ink: Color,
    accent_badge_ink: Color,
    inline_code_ink: Color,
    line: Color,
    outline: Color,
    bevel_high: Color,
    bevel_low: Color,
    drop_shadow: Color,
    soft_shadow: Color,
    switch_off_border: Color,
    switch_off_thumb: Color,
    button_fill: Color,
    button_high: Color,
    button_low: Color,
    button_ink: Color,
    danger: Color,
    danger_high: Color,
    danger_low: Color,
    danger_ink: Color,
    success: Color,
    warning: Color,
    warm: Color,
    temp_warm: Color,
    temp_cool: Color,
    rain: Color,
    rain_wet: Color,
    aqi_good: Color,
    aqi_moderate: Color,
    aqi_poor: Color,
    your_bubble: Color,
    your_line: Color,
}

impl RawPalette {
    const fn day(scheme: DayScheme) -> Self {
        match scheme {
            // briefing.css :root (Classic Day)
            // Intentional WCAG AA adjustments vs raw CSS:
            // - `muted` darkened from #607169 to #4E6058 for >= 4.5:1 on both `surface` and `field`
            // - `rain` uses `--wx-wet` (#3F6DB3) so precipitation progress bars exceed 3.0:1 on `field`
            DayScheme::Classic => Self {
                scene: SceneKind::ClassicDay,
                pixel_font_flavor: PixelFontFlavor::Standard,
                canvas: rgb_hex(0xF0EDE4),
                canvas_alt: rgb_hex(0xE7E4D9),
                surface: rgb_hex(0xFFFEFA),
                surface_elevated: rgb_hex(0xFFFFFF),
                field: rgb_hex(0xF6F5EE),
                wash: rgb_hex(0xE6EDE0),
                skeleton: rgb_hex(0xD9E1D3),
                scrim: rgba_hex(0x101820, 0x80),
                ink: rgb_hex(0x233C36),
                muted: rgb_hex(0x4E6058),
                placeholder: rgb_hex(0x4E6058),
                accent: rgb_hex(0x35765B),
                accent_high: rgb_hex(0x50987A),
                accent_low: rgb_hex(0x23523E),
                accent_wash: rgb_hex(0xE3EFE8),
                accent_ink: rgb_hex(0xFFFEFA),
                accent_badge_ink: rgb_hex(0x1E4B39),
                inline_code_ink: rgb_hex(0x225640),
                line: rgb_hex(0xCFD8CA),
                outline: rgb_hex(0x233C36),
                bevel_high: rgb_hex(0xFFFFFF),
                bevel_low: rgb_hex(0xCED8C9),
                drop_shadow: rgba_hex(0x233C36, 0x2E),
                soft_shadow: rgba_hex(0x233C36, 0x16),
                switch_off_border: rgb_hex(0x5C6F66),
                switch_off_thumb: rgb_hex(0x5C6F66),
                button_fill: rgb_hex(0xFFFEFA),
                button_high: rgb_hex(0xFFFFFF),
                button_low: rgb_hex(0xD3DDD0),
                button_ink: rgb_hex(0x233C36),
                danger: rgb_hex(0xB43C32),
                danger_high: rgb_hex(0xDF6358),
                danger_low: rgb_hex(0x82261F),
                danger_ink: rgb_hex(0xFFFFFF),
                success: rgb_hex(0x347D4E),
                warning: rgb_hex(0x984722),
                warm: rgb_hex(0xD8B471),
                temp_warm: rgb_hex(0xD47926),
                temp_cool: rgb_hex(0x2D7AB8),
                rain: rgb_hex(0x3F6DB3),
                rain_wet: rgb_hex(0x2B5596),
                aqi_good: rgb_hex(0x3F9B5A),
                aqi_moderate: rgb_hex(0xD9B02A),
                aqi_poor: rgb_hex(0xD64545),
                your_bubble: rgb_hex(0xE8EEE3),
                your_line: rgb_hex(0xB9C7B4),
            },
            // color-schemes.css [data-day-scheme="warm"]
            // Intentional WCAG AA adjustments vs raw CSS:
            // - `accent` uses CSS `--accent-fill` (#8A6247) rather than hairline #987052 for >= 4.5:1
            // - `muted` darkened slightly from #7D6858 to #6B5646 for >= 4.5:1 on `surface`/`field`
            DayScheme::Warm => Self {
                scene: SceneKind::WarmDay,
                pixel_font_flavor: PixelFontFlavor::Standard,
                canvas: rgb_hex(0xF4EADC),
                canvas_alt: rgb_hex(0xFAF1E4),
                surface: rgb_hex(0xFFFBF5),
                surface_elevated: rgb_hex(0xFFFFFF),
                field: rgb_hex(0xFBF4EA),
                wash: rgb_hex(0xF2E4D3),
                skeleton: rgb_hex(0xE4D3BE),
                scrim: rgba_hex(0x261B14, 0x80),
                ink: rgb_hex(0x554032),
                muted: rgb_hex(0x6B5646),
                placeholder: rgb_hex(0x6B5646),
                accent: rgb_hex(0x8A6247),
                accent_high: rgb_hex(0xAE8366),
                accent_low: rgb_hex(0x664631),
                accent_wash: rgb_hex(0xF3E2D1),
                accent_ink: rgb_hex(0xFFFBF5),
                accent_badge_ink: rgb_hex(0x553A28),
                inline_code_ink: rgb_hex(0x6A4730),
                line: rgb_hex(0xDFC9B4),
                outline: rgb_hex(0x554032),
                bevel_high: rgb_hex(0xFFFFFF),
                bevel_low: rgb_hex(0xDEC5AE),
                drop_shadow: rgba_hex(0x554032, 0x2E),
                soft_shadow: rgba_hex(0x554032, 0x16),
                switch_off_border: rgb_hex(0x735C4A),
                switch_off_thumb: rgb_hex(0x735C4A),
                button_fill: rgb_hex(0xFFFBF5),
                button_high: rgb_hex(0xFFFFFF),
                button_low: rgb_hex(0xDFC7B0),
                button_ink: rgb_hex(0x554032),
                danger: rgb_hex(0xA8382F),
                danger_high: rgb_hex(0xD85E53),
                danger_low: rgb_hex(0x78231D),
                danger_ink: rgb_hex(0xFFFBF5),
                success: rgb_hex(0x3F7D4C),
                warning: rgb_hex(0x964520),
                warm: rgb_hex(0xD8B471),
                temp_warm: rgb_hex(0xD47926),
                temp_cool: rgb_hex(0x2D7AB8),
                rain: rgb_hex(0x3F6DB3),
                rain_wet: rgb_hex(0x2B5596),
                aqi_good: rgb_hex(0x3F9B5A),
                aqi_moderate: rgb_hex(0xD9B02A),
                aqi_poor: rgb_hex(0xD64545),
                your_bubble: rgb_hex(0xF3D7C1),
                your_line: rgb_hex(0xE1BC9F),
            },
            // color-schemes.css [data-day-scheme="morning-sky"] (Default Day)
            DayScheme::MorningSky => Self {
                scene: SceneKind::MorningSky,
                pixel_font_flavor: PixelFontFlavor::Standard,
                canvas: rgb_hex(0xE8F1F6),
                canvas_alt: rgb_hex(0xDDEAF1),
                surface: rgb_hex(0xFFFDF7),
                surface_elevated: rgb_hex(0xFFFFFF),
                field: rgb_hex(0xF5F8F8),
                wash: rgb_hex(0xE2EDF3),
                skeleton: rgb_hex(0xD0E0E9),
                scrim: rgba_hex(0x142230, 0x80),
                ink: rgb_hex(0x293E50),
                muted: rgb_hex(0x304758),
                placeholder: rgb_hex(0x415A6C),
                accent: rgb_hex(0x27465E),
                accent_high: rgb_hex(0x466D8A),
                accent_low: rgb_hex(0x1B3143),
                accent_wash: rgb_hex(0xDCE9F2),
                accent_ink: rgb_hex(0xFFFDF7),
                accent_badge_ink: rgb_hex(0x1D374B),
                inline_code_ink: rgb_hex(0x1E3A50),
                line: rgb_hex(0xC4D3DC),
                outline: rgb_hex(0x293E50),
                bevel_high: rgb_hex(0xFFFFFF),
                bevel_low: rgb_hex(0xC5D4DD),
                drop_shadow: rgba_hex(0x293E50, 0x2E),
                soft_shadow: rgba_hex(0x1D2B3A, 0x16),
                switch_off_border: rgb_hex(0x526A7B),
                switch_off_thumb: rgb_hex(0x526A7B),
                button_fill: rgb_hex(0xFFFDF7),
                button_high: rgb_hex(0xFFFFFF),
                button_low: rgb_hex(0xC8D6DF),
                button_ink: rgb_hex(0x293E50),
                danger: rgb_hex(0xB43C34),
                danger_high: rgb_hex(0xDE645B),
                danger_low: rgb_hex(0x822620),
                danger_ink: rgb_hex(0xFFFFFF),
                success: rgb_hex(0x2F7B55),
                warning: rgb_hex(0x984722),
                warm: rgb_hex(0xD3AF64),
                temp_warm: rgb_hex(0xD47926),
                temp_cool: rgb_hex(0x2D7AB8),
                rain: rgb_hex(0x3F6DB3),
                rain_wet: rgb_hex(0x2B5596),
                aqi_good: rgb_hex(0x3F9B5A),
                aqi_moderate: rgb_hex(0xD9B02A),
                aqi_poor: rgb_hex(0xD64545),
                your_bubble: rgb_hex(0xE2EDF4),
                your_line: rgb_hex(0x9EB8C8),
            },
            // color-schemes.css [data-day-scheme="first-light"]
            DayScheme::FirstLight => Self {
                scene: SceneKind::FirstLight,
                pixel_font_flavor: PixelFontFlavor::Standard,
                canvas: rgb_hex(0xF3EDE2),
                canvas_alt: rgb_hex(0xECE2D3),
                surface: rgb_hex(0xFFFAF5),
                surface_elevated: rgb_hex(0xFFFFFF),
                field: rgb_hex(0xFAF3E9),
                wash: rgb_hex(0xF3E8D7),
                skeleton: rgb_hex(0xE2D5BF),
                scrim: rgba_hex(0x241E18, 0x80),
                ink: rgb_hex(0x48443C),
                muted: rgb_hex(0x594F43),
                placeholder: rgb_hex(0x594F43),
                accent: rgb_hex(0x784A30),
                accent_high: rgb_hex(0xA16B4C),
                accent_low: rgb_hex(0x553320),
                accent_wash: rgb_hex(0xF2E2D0),
                accent_ink: rgb_hex(0xFFFAF5),
                accent_badge_ink: rgb_hex(0x54321E),
                inline_code_ink: rgb_hex(0x633B24),
                line: rgb_hex(0xDCCFBB),
                outline: rgb_hex(0x48443C),
                bevel_high: rgb_hex(0xFFFFFF),
                bevel_low: rgb_hex(0xDBCDB8),
                drop_shadow: rgba_hex(0x48443C, 0x2E),
                soft_shadow: rgba_hex(0x48443C, 0x16),
                switch_off_border: rgb_hex(0x6E6152),
                switch_off_thumb: rgb_hex(0x6E6152),
                button_fill: rgb_hex(0xFFFAF5),
                button_high: rgb_hex(0xFFFFFF),
                button_low: rgb_hex(0xDECDB7),
                button_ink: rgb_hex(0x48443C),
                danger: rgb_hex(0xAE3830),
                danger_high: rgb_hex(0xDC6259),
                danger_low: rgb_hex(0x7C231D),
                danger_ink: rgb_hex(0xFFFAF5),
                success: rgb_hex(0x3B7D4E),
                warning: rgb_hex(0x984722),
                warm: rgb_hex(0xC69C55),
                temp_warm: rgb_hex(0xD47926),
                temp_cool: rgb_hex(0x2D7AB8),
                rain: rgb_hex(0x3F6DB3),
                rain_wet: rgb_hex(0x2B5596),
                aqi_good: rgb_hex(0x3F9B5A),
                aqi_moderate: rgb_hex(0xD9B02A),
                aqi_poor: rgb_hex(0xD64545),
                your_bubble: rgb_hex(0xF5E5CE),
                your_line: rgb_hex(0xC6B798),
            },
            // color-schemes.css & pixel.css [data-day-scheme="grass-block"]
            // Intentional visual & WCAG AA adjustments vs raw CSS:
            // - Stone `button_fill` lightened from #C6C6C6 to #DADADA so active buttons read
            //   clearly distinct from disabled controls while preserving Minecraft stone bevels.
            // - `muted`/`placeholder` darkened slightly from #5E5246 to #52473C for >= 4.5:1 on
            //   warm stone buttons and ivory fields.
            DayScheme::GrassBlock => Self {
                scene: SceneKind::GrassBlockDay,
                pixel_font_flavor: PixelFontFlavor::GrassBlock,
                canvas: rgb_hex(0xCFE6F7),
                canvas_alt: rgb_hex(0xBDD9EE),
                surface: rgb_hex(0xFBF6E9),
                surface_elevated: rgb_hex(0xFFFDF6),
                field: rgb_hex(0xF6F0DD),
                wash: rgb_hex(0xF0E6CC),
                skeleton: rgb_hex(0xDFD3B5),
                scrim: rgba_hex(0x181410, 0x80),
                ink: rgb_hex(0x2D2620),
                muted: rgb_hex(0x4E4338),
                placeholder: rgb_hex(0x52473C),
                accent: rgb_hex(0x35721E),
                accent_high: rgb_hex(0x5FA83B),
                accent_low: rgb_hex(0x245114),
                accent_wash: rgb_hex(0xE3F1D3),
                accent_ink: rgb_hex(0xFFFFFF),
                accent_badge_ink: rgb_hex(0x224D12),
                inline_code_ink: rgb_hex(0x275716),
                line: rgb_hex(0xC9B997),
                outline: rgb_hex(0x2D2620),
                bevel_high: rgb_hex(0xFFFFFF),
                bevel_low: rgb_hex(0xDDCFA8),
                drop_shadow: rgba_hex(0x000000, 0x2A),
                soft_shadow: rgba_hex(0x2D2620, 0x18),
                switch_off_border: rgb_hex(0x635643),
                switch_off_thumb: rgb_hex(0x635643),
                button_fill: rgb_hex(0xDADADA),
                button_high: rgb_hex(0xF8F8F8),
                button_low: rgb_hex(0x909090),
                button_ink: rgb_hex(0x242424),
                danger: rgb_hex(0xB83932),
                danger_high: rgb_hex(0xE8645B),
                danger_low: rgb_hex(0x82231E),
                danger_ink: rgb_hex(0xFFFFFF),
                success: rgb_hex(0x35721E),
                warning: rgb_hex(0x934D0C),
                warm: rgb_hex(0xE0A93A),
                temp_warm: rgb_hex(0xD47926),
                temp_cool: rgb_hex(0x2D7AB8),
                rain: rgb_hex(0x3F6DB3),
                rain_wet: rgb_hex(0x2B5596),
                aqi_good: rgb_hex(0x3F9B5A),
                aqi_moderate: rgb_hex(0xD9B02A),
                aqi_poor: rgb_hex(0xD64545),
                your_bubble: rgb_hex(0xE3F1D3),
                your_line: rgb_hex(0xB9D69F),
            },
            // color-schemes.css & pixel.css [data-day-scheme="picnic"] (SebChat Picnic warmth!)
            // Intentional WCAG AA adjustment: `muted`/`placeholder` deepened from #73533F to
            // #684936 so placeholders and unselected pill counts exceed 4.5:1 on warm cream.
            DayScheme::Picnic => Self {
                scene: SceneKind::PicnicDay,
                pixel_font_flavor: PixelFontFlavor::Picnic,
                canvas: rgb_hex(0xFAE4CD),
                canvas_alt: rgb_hex(0xF6DBC1),
                surface: rgb_hex(0xFFF7E8),
                surface_elevated: rgb_hex(0xFFFBF2),
                field: rgb_hex(0xFDF1DE),
                wash: rgb_hex(0xFBE7D1),
                skeleton: rgb_hex(0xEDD4B7),
                scrim: rgba_hex(0x2E1A0E, 0x73),
                ink: rgb_hex(0x4A2F22),
                muted: rgb_hex(0x684936),
                placeholder: rgb_hex(0x684936),
                accent: rgb_hex(0xAE3B56),
                accent_high: rgb_hex(0xE8778F),
                accent_low: rgb_hex(0x842A40),
                accent_wash: rgb_hex(0xFDE0E6),
                accent_ink: rgb_hex(0xFFFFFF),
                accent_badge_ink: rgb_hex(0x7D263C),
                inline_code_ink: rgb_hex(0x96324A),
                line: rgb_hex(0xE6C8A3),
                outline: rgb_hex(0x5B331C),
                bevel_high: rgb_hex(0xFFFFFF),
                bevel_low: rgb_hex(0xE7C9A4),
                drop_shadow: rgba_hex(0x5B331C, 0x30),
                soft_shadow: rgba_hex(0x5B331C, 0x18),
                switch_off_border: rgb_hex(0x7A563E),
                switch_off_thumb: rgb_hex(0x7A563E),
                button_fill: rgb_hex(0xFFF7E8),
                button_high: rgb_hex(0xFFFFFF),
                button_low: rgb_hex(0xE7C9A4),
                button_ink: rgb_hex(0x4A2F22),
                danger: rgb_hex(0xA8322D),
                danger_high: rgb_hex(0xFF5B55),
                danger_low: rgb_hex(0x7A211D),
                danger_ink: rgb_hex(0xFFFFFF),
                success: rgb_hex(0x4F8F5A),
                warning: rgb_hex(0x944A10),
                warm: rgb_hex(0xF0B443),
                temp_warm: rgb_hex(0xD47926),
                temp_cool: rgb_hex(0x2D7AB8),
                rain: rgb_hex(0x3F6DB3),
                rain_wet: rgb_hex(0x2B5596),
                aqi_good: rgb_hex(0x4F8F5A),
                aqi_moderate: rgb_hex(0xD9B02A),
                aqi_poor: rgb_hex(0xD64545),
                your_bubble: rgb_hex(0xFDE0E6),
                your_line: rgb_hex(0xF0B8C4),
            },
        }
    }

    const fn night(scheme: NightScheme) -> Self {
        match scheme {
            // briefing.css html[data-edition="gn"] (Classic Night)
            NightScheme::Classic => Self {
                scene: SceneKind::ClassicNight,
                pixel_font_flavor: PixelFontFlavor::Standard,
                canvas: rgb_hex(0x111C2A),
                canvas_alt: rgb_hex(0x152233),
                surface: rgb_hex(0x1B2A3F),
                surface_elevated: rgb_hex(0x253853),
                field: rgb_hex(0x152234),
                wash: rgb_hex(0x283B57),
                skeleton: rgb_hex(0x324868),
                scrim: rgba_hex(0x040810, 0x99),
                ink: rgb_hex(0xEDECE7),
                muted: rgb_hex(0xB5C0CF),
                placeholder: rgb_hex(0xA7B4C6),
                accent: rgb_hex(0xD8BD8B),
                accent_high: rgb_hex(0xEBDAAD),
                accent_low: rgb_hex(0x9C8357),
                accent_wash: rgb_hex(0x323C4B),
                accent_ink: rgb_hex(0x111C2A),
                accent_badge_ink: rgb_hex(0xF2E2BE),
                inline_code_ink: rgb_hex(0xEBDAAD),
                line: rgb_hex(0x3C4D67),
                outline: rgb_hex(0x6D82A1),
                bevel_high: rgb_hex(0x2F4461),
                bevel_low: rgb_hex(0x0E1622),
                drop_shadow: rgba_hex(0x040810, 0x7A),
                soft_shadow: rgba_hex(0x040810, 0x52),
                switch_off_border: rgb_hex(0x7B90AC),
                switch_off_thumb: rgb_hex(0xD4DFED),
                button_fill: rgb_hex(0x283B57),
                button_high: rgb_hex(0x344B6A),
                button_low: rgb_hex(0x111C2A),
                button_ink: rgb_hex(0xEDECE7),
                danger: rgb_hex(0xFF8A85),
                danger_high: rgb_hex(0xFFB5B2),
                danger_low: rgb_hex(0xC9524D),
                danger_ink: rgb_hex(0x140D12),
                success: rgb_hex(0x7CC47F),
                warning: rgb_hex(0xF2B08A),
                warm: rgb_hex(0xD8BD8B),
                temp_warm: rgb_hex(0xF2B066),
                temp_cool: rgb_hex(0x7EC4F2),
                rain: rgb_hex(0x7CA3DC),
                rain_wet: rgb_hex(0xA9C4F2),
                aqi_good: rgb_hex(0x7CC47F),
                aqi_moderate: rgb_hex(0xE8C75A),
                aqi_poor: rgb_hex(0xF07570),
                your_bubble: rgb_hex(0x223248),
                your_line: rgb_hex(0x637286),
            },
            // color-schemes.css [data-night-scheme="starry"] (Default Night)
            NightScheme::Starry => Self {
                scene: SceneKind::Starry,
                pixel_font_flavor: PixelFontFlavor::Standard,
                canvas: rgb_hex(0x080F20),
                canvas_alt: rgb_hex(0x0C152B),
                surface: rgb_hex(0x131F38),
                surface_elevated: rgb_hex(0x1C2C4D),
                field: rgb_hex(0x0E182D),
                wash: rgb_hex(0x203253),
                skeleton: rgb_hex(0x2A3F65),
                scrim: rgba_hex(0x02050D, 0x9E),
                ink: rgb_hex(0xEEF2FB),
                muted: rgb_hex(0xB4C2DB),
                placeholder: rgb_hex(0xA4B5D2),
                accent: rgb_hex(0xB8C9F4),
                accent_high: rgb_hex(0xD6E1FC),
                accent_low: rgb_hex(0x7A90C4),
                accent_wash: rgb_hex(0x243861),
                accent_ink: rgb_hex(0x080F20),
                accent_badge_ink: rgb_hex(0xDCE6FF),
                inline_code_ink: rgb_hex(0xD2DFFD),
                line: rgb_hex(0x36496B),
                outline: rgb_hex(0x6880AA),
                bevel_high: rgb_hex(0x26385C),
                bevel_low: rgb_hex(0x080F1E),
                drop_shadow: rgba_hex(0x02050D, 0x80),
                soft_shadow: rgba_hex(0x02050D, 0x58),
                switch_off_border: rgb_hex(0x798FB5),
                switch_off_thumb: rgb_hex(0xD5E0F5),
                button_fill: rgb_hex(0x203253),
                button_high: rgb_hex(0x2C4269),
                button_low: rgb_hex(0x0B1324),
                button_ink: rgb_hex(0xEEF2FB),
                danger: rgb_hex(0xFF8A85),
                danger_high: rgb_hex(0xFFB5B2),
                danger_low: rgb_hex(0xC9524D),
                danger_ink: rgb_hex(0x140D12),
                success: rgb_hex(0x7CC47F),
                warning: rgb_hex(0xF2B08A),
                warm: rgb_hex(0xD8C493),
                temp_warm: rgb_hex(0xF2B066),
                temp_cool: rgb_hex(0x7EC4F2),
                rain: rgb_hex(0x7CA3DC),
                rain_wet: rgb_hex(0xA9C4F2),
                aqi_good: rgb_hex(0x7CC47F),
                aqi_moderate: rgb_hex(0xE8C75A),
                aqi_poor: rgb_hex(0xF07570),
                your_bubble: rgb_hex(0x1B2A44),
                your_line: rgb_hex(0x526789),
            },
            // color-schemes.css [data-night-scheme="city-lights"]
            NightScheme::CityLights => Self {
                scene: SceneKind::CityLights,
                pixel_font_flavor: PixelFontFlavor::Standard,
                canvas: rgb_hex(0x0B1020),
                canvas_alt: rgb_hex(0x10162B),
                surface: rgb_hex(0x181F3A),
                surface_elevated: rgb_hex(0x222B50),
                field: rgb_hex(0x111730),
                wash: rgb_hex(0x262F58),
                skeleton: rgb_hex(0x313B68),
                scrim: rgba_hex(0x03050C, 0x9E),
                ink: rgb_hex(0xF2EFE8),
                muted: rgb_hex(0xBDB9CB),
                placeholder: rgb_hex(0xABA7BD),
                accent: rgb_hex(0xF2C27B),
                accent_high: rgb_hex(0xFAD8A5),
                accent_low: rgb_hex(0xB48746),
                accent_wash: rgb_hex(0x363149),
                accent_ink: rgb_hex(0x0B1020),
                accent_badge_ink: rgb_hex(0xFCE0B3),
                inline_code_ink: rgb_hex(0xF7D29A),
                line: rgb_hex(0x3C446C),
                outline: rgb_hex(0x7078A2),
                bevel_high: rgb_hex(0x2B3357),
                bevel_low: rgb_hex(0x0B0F1F),
                drop_shadow: rgba_hex(0x03050C, 0x80),
                soft_shadow: rgba_hex(0x03050C, 0x58),
                switch_off_border: rgb_hex(0x7B83AD),
                switch_off_thumb: rgb_hex(0xDBD8E6),
                button_fill: rgb_hex(0x262F58),
                button_high: rgb_hex(0x313C66),
                button_low: rgb_hex(0x0D1224),
                button_ink: rgb_hex(0xF2EFE8),
                danger: rgb_hex(0xFF8A85),
                danger_high: rgb_hex(0xFFB5B2),
                danger_low: rgb_hex(0xC9524D),
                danger_ink: rgb_hex(0x140D12),
                success: rgb_hex(0x7CC47F),
                warning: rgb_hex(0xF2B08A),
                warm: rgb_hex(0xF2C27B),
                temp_warm: rgb_hex(0xF2B066),
                temp_cool: rgb_hex(0x7EC4F2),
                rain: rgb_hex(0x7CA3DC),
                rain_wet: rgb_hex(0xA9C4F2),
                aqi_good: rgb_hex(0x7CC47F),
                aqi_moderate: rgb_hex(0xE8C75A),
                aqi_poor: rgb_hex(0xF07570),
                your_bubble: rgb_hex(0x1D2442),
                your_line: rgb_hex(0x5A5F82),
            },
            // color-schemes.css [data-night-scheme="midnight-violet"]
            NightScheme::MidnightViolet => Self {
                scene: SceneKind::MidnightViolet,
                pixel_font_flavor: PixelFontFlavor::Standard,
                canvas: rgb_hex(0x1F2029),
                canvas_alt: rgb_hex(0x242530),
                surface: rgb_hex(0x2B2D3A),
                surface_elevated: rgb_hex(0x383A4D),
                field: rgb_hex(0x232531),
                wash: rgb_hex(0x3B3E57),
                skeleton: rgb_hex(0x484B66),
                scrim: rgba_hex(0x0A0A10, 0x9E),
                ink: rgb_hex(0xF8F8F2),
                muted: rgb_hex(0xBDC2DB),
                placeholder: rgb_hex(0xB2B7D2),
                accent: rgb_hex(0xFF79C6),
                accent_high: rgb_hex(0xFFA6DA),
                accent_low: rgb_hex(0xB54788),
                accent_wash: rgb_hex(0x4E3654),
                accent_ink: rgb_hex(0x1F2029),
                accent_badge_ink: rgb_hex(0xFFD6EE),
                inline_code_ink: rgb_hex(0xFF9ED5),
                line: rgb_hex(0x4C5069),
                outline: rgb_hex(0x7C81A6),
                bevel_high: rgb_hex(0x41445B),
                bevel_low: rgb_hex(0x191A24),
                drop_shadow: rgba_hex(0x0A0A10, 0x80),
                soft_shadow: rgba_hex(0x0A0A10, 0x58),
                switch_off_border: rgb_hex(0x8D92B6),
                switch_off_thumb: rgb_hex(0xE2E4F0),
                button_fill: rgb_hex(0x3B3E57),
                button_high: rgb_hex(0x494C69),
                button_low: rgb_hex(0x1E1F2B),
                button_ink: rgb_hex(0xF8F8F2),
                danger: rgb_hex(0xFF8A8A),
                danger_high: rgb_hex(0xFFB8B8),
                danger_low: rgb_hex(0xC95252),
                danger_ink: rgb_hex(0x1A121C),
                success: rgb_hex(0x50FA7B),
                warning: rgb_hex(0xFFB86C),
                warm: rgb_hex(0xFFB86C),
                temp_warm: rgb_hex(0xFFB86C),
                temp_cool: rgb_hex(0x8BE9FD),
                rain: rgb_hex(0xBD93F9),
                rain_wet: rgb_hex(0x8BE9FD),
                aqi_good: rgb_hex(0x50FA7B),
                aqi_moderate: rgb_hex(0xF1FA8C),
                aqi_poor: rgb_hex(0xFF5555),
                your_bubble: rgb_hex(0x45304A),
                your_line: rgb_hex(0x6D6A9C),
            },
            // color-schemes.css & pixel.css [data-night-scheme="grass-block"]
            // Preserves `#FFD166` gold as general `accent` (badges, focus ring, inline code,
            // quote rule) even in Pixel mode, while `key` uses amethyst `#7650C4` on filled keys.
            NightScheme::GrassBlock => Self {
                scene: SceneKind::GrassBlockNight,
                pixel_font_flavor: PixelFontFlavor::GrassBlock,
                canvas: rgb_hex(0x141A38),
                canvas_alt: rgb_hex(0x1C2242),
                surface: rgb_hex(0x262B45),
                surface_elevated: rgb_hex(0x31375C),
                field: rgb_hex(0x1E233C),
                wash: rgb_hex(0x363D66),
                skeleton: rgb_hex(0x434B7A),
                scrim: rgba_hex(0x060916, 0x9E),
                ink: rgb_hex(0xEEF0F8),
                muted: rgb_hex(0xC2C8E0),
                placeholder: rgb_hex(0xB4BBD8),
                accent: rgb_hex(0xFFD166),
                accent_high: rgb_hex(0xFFE39E),
                accent_low: rgb_hex(0xB88C28),
                accent_wash: rgb_hex(0x3B3266),
                accent_ink: rgb_hex(0x141A38),
                accent_badge_ink: rgb_hex(0xFFE59E),
                inline_code_ink: rgb_hex(0xFFD97D),
                line: rgb_hex(0x4B527B),
                outline: rgb_hex(0x07091A),
                bevel_high: rgb_hex(0x474F7A),
                bevel_low: rgb_hex(0x171B2E),
                drop_shadow: rgba_hex(0x060916, 0x80),
                soft_shadow: rgba_hex(0x060916, 0x58),
                switch_off_border: rgb_hex(0x8D95BF),
                switch_off_thumb: rgb_hex(0xE1E5F5),
                button_fill: rgb_hex(0x3A3F5C),
                button_high: rgb_hex(0x565C82),
                button_low: rgb_hex(0x22263A),
                button_ink: rgb_hex(0xEEF0F8),
                danger: rgb_hex(0xFF948F),
                danger_high: rgb_hex(0xFFC0BD),
                danger_low: rgb_hex(0xC95A55),
                danger_ink: rgb_hex(0x141022),
                success: rgb_hex(0x9BE59B),
                warning: rgb_hex(0xFFD166),
                warm: rgb_hex(0xFFD166),
                temp_warm: rgb_hex(0xFFD166),
                temp_cool: rgb_hex(0xA2CDE9),
                rain: rgb_hex(0x84A9E0),
                rain_wet: rgb_hex(0xA2CDE9),
                aqi_good: rgb_hex(0x9BE59B),
                aqi_moderate: rgb_hex(0xFFD166),
                aqi_poor: rgb_hex(0xFF8A8A),
                your_bubble: rgb_hex(0x3B3266),
                your_line: rgb_hex(0x54467E),
            },
            // color-schemes.css & pixel.css [data-night-scheme="picnic"]
            NightScheme::Picnic => Self {
                scene: SceneKind::PicnicNight,
                pixel_font_flavor: PixelFontFlavor::Picnic,
                canvas: rgb_hex(0x271D3A),
                canvas_alt: rgb_hex(0x2F2344),
                surface: rgb_hex(0x362A4C),
                surface_elevated: rgb_hex(0x443661),
                field: rgb_hex(0x2D2141),
                wash: rgb_hex(0x4A3B65),
                skeleton: rgb_hex(0x564573),
                scrim: rgba_hex(0x0F091A, 0x9E),
                ink: rgb_hex(0xF8EEFF),
                muted: rgb_hex(0xD6C8E8),
                placeholder: rgb_hex(0xC8B7DF),
                accent: rgb_hex(0xFFB3C7),
                accent_high: rgb_hex(0xFFD3E0),
                accent_low: rgb_hex(0xB86A80),
                accent_wash: rgb_hex(0x52345A),
                accent_ink: rgb_hex(0x271D3A),
                accent_badge_ink: rgb_hex(0xFFE0EA),
                inline_code_ink: rgb_hex(0xFFC7D6),
                line: rgb_hex(0x614F7E),
                outline: rgb_hex(0x140B1F),
                bevel_high: rgb_hex(0x5A4878),
                bevel_low: rgb_hex(0x231934),
                drop_shadow: rgba_hex(0x000000, 0x55),
                soft_shadow: rgba_hex(0x0F091A, 0x58),
                switch_off_border: rgb_hex(0xA492C2),
                switch_off_thumb: rgb_hex(0xEFE3FA),
                button_fill: rgb_hex(0x4A3B65),
                button_high: rgb_hex(0x5B4A78),
                button_low: rgb_hex(0x2A1F3C),
                button_ink: rgb_hex(0xF8EEFF),
                danger: rgb_hex(0xFF9E99),
                danger_high: rgb_hex(0xFFC7C4),
                danger_low: rgb_hex(0xCC625C),
                danger_ink: rgb_hex(0x21132A),
                success: rgb_hex(0x9BE59B),
                warning: rgb_hex(0xFFD38A),
                warm: rgb_hex(0xFFD38A),
                temp_warm: rgb_hex(0xFFD38A),
                temp_cool: rgb_hex(0xA2CDE9),
                rain: rgb_hex(0x90B5E8),
                rain_wet: rgb_hex(0xB2D6F5),
                aqi_good: rgb_hex(0x9BE59B),
                aqi_moderate: rgb_hex(0xFFD38A),
                aqi_poor: rgb_hex(0xFF8A8A),
                your_bubble: rgb_hex(0x5A3A62),
                your_line: rgb_hex(0x74507C),
            },
        }
    }
}

impl Theme {
    /// Resolves complete semantic, chart, border/bevel, keycap, and geometry tokens for the given
    /// style, Day/Night schemes, and edition polarity (`is_night`).
    pub const fn resolve(
        style: StyleKind,
        day: DayScheme,
        night: NightScheme,
        is_night: bool,
    ) -> Self {
        let raw = if is_night {
            RawPalette::night(night)
        } else {
            RawPalette::day(day)
        };

        // Dedicated filled-keycap tokens (`key`, `key_high`, `key_low`, `key_ink`) default to the
        // scheme's accent, and honor `assets/web/pixel.css`'s `--px-key` overrides in Pixel mode
        // without mutating general `accent` (badges, focus rings, inline code, quote rules).
        let (key, key_high, key_low, key_ink) = if matches!(style, StyleKind::Pixel) {
            if is_night {
                match night {
                    NightScheme::GrassBlock => (
                        rgb_hex(0x7650C4),
                        rgb_hex(0x9D7EE0),
                        rgb_hex(0x4E3290),
                        rgb_hex(0xFFFFFF),
                    ),
                    NightScheme::Picnic => (
                        rgb_hex(0xB796EC),
                        rgb_hex(0xD6C2F7),
                        rgb_hex(0x7D5CB8),
                        rgb_hex(0x23183A),
                    ),
                    _ => (raw.accent, raw.accent_high, raw.accent_low, raw.accent_ink),
                }
            } else {
                match day {
                    DayScheme::GrassBlock => (
                        rgb_hex(0x3A7D22),
                        rgb_hex(0x5FA83B),
                        rgb_hex(0x275716),
                        rgb_hex(0xFFFFFF),
                    ),
                    DayScheme::Picnic => (
                        rgb_hex(0xAE3B56),
                        rgb_hex(0xE8778F),
                        rgb_hex(0x842A40),
                        rgb_hex(0xFFFFFF),
                    ),
                    _ => (raw.accent, raw.accent_high, raw.accent_low, raw.accent_ink),
                }
            }
        } else {
            (raw.accent, raw.accent_high, raw.accent_low, raw.accent_ink)
        };

        let (pixel_unit, card_radius, control_radius, pill_radius) = match style {
            StyleKind::Soft => (0.0, 16.0, 10.0, 999.0),
            StyleKind::Pixel => (2.0, 0.0, 0.0, 0.0),
        };

        let chart = ChartTokens {
            temp_warm: raw.temp_warm,
            temp_cool: raw.temp_cool,
            temp_line: raw.temp_warm,
            temp_fill: Color {
                r: raw.temp_warm.r,
                g: raw.temp_warm.g,
                b: raw.temp_warm.b,
                a: if is_night { 0.22 } else { 0.16 },
            },
            rain_bar: raw.rain,
            rain_wet: raw.rain_wet,
            aqi_good: raw.aqi_good,
            aqi_moderate: raw.aqi_moderate,
            aqi_poor: raw.aqi_poor,
            gridline: raw.line,
            axis_label: raw.muted,
        };

        Self {
            style,
            day,
            night,
            is_night,
            scene: raw.scene,
            pixel_font_flavor: raw.pixel_font_flavor,
            cpu_painter: false,
            canvas: raw.canvas,
            canvas_alt: raw.canvas_alt,
            surface: raw.surface,
            surface_elevated: raw.surface_elevated,
            field: raw.field,
            wash: raw.wash,
            skeleton: raw.skeleton,
            scrim: raw.scrim,
            ink: raw.ink,
            muted: raw.muted,
            placeholder: raw.placeholder,
            accent_ink: raw.accent_ink,
            accent_badge_ink: raw.accent_badge_ink,
            inline_code_ink: raw.inline_code_ink,
            line: raw.line,
            outline: raw.outline,
            bevel_high: raw.bevel_high,
            bevel_low: raw.bevel_low,
            drop_shadow: raw.drop_shadow,
            soft_shadow: raw.soft_shadow,
            focus_ring: raw.accent,
            switch_off_border: raw.switch_off_border,
            switch_off_thumb: raw.switch_off_thumb,
            key,
            key_high,
            key_low,
            key_ink,
            button_fill: raw.button_fill,
            button_high: raw.button_high,
            button_low: raw.button_low,
            button_ink: raw.button_ink,
            accent: raw.accent,
            accent_high: raw.accent_high,
            accent_low: raw.accent_low,
            accent_wash: raw.accent_wash,
            danger: raw.danger,
            danger_high: raw.danger_high,
            danger_low: raw.danger_low,
            danger_ink: raw.danger_ink,
            success: raw.success,
            warning: raw.warning,
            warm: raw.warm,
            rain: raw.rain,
            aqi_good: raw.aqi_good,
            aqi_moderate: raw.aqi_moderate,
            aqi_poor: raw.aqi_poor,
            your_bubble: raw.your_bubble,
            your_line: raw.your_line,
            weather_tiles: WeatherTileTokens::resolve(is_night, night, raw.surface_elevated),
            chat: ChatPaletteTokens::resolve(day, night, is_night),
            section_tints: SectionTintTokens::resolve(is_night),
            chart,
            pixel_unit,
            card_radius,
            control_radius,
            pill_radius,
        }
    }

    pub const fn is_pixel(&self) -> bool {
        matches!(self.style, StyleKind::Pixel)
    }

    /// Marks whether this frame is being painted by `wasm32` software `CpuPainter`.
    pub const fn with_cpu_painter(mut self, cpu_painter: bool) -> Self {
        self.cpu_painter = cpu_painter;
        self
    }

    /// Returns `true` when open-air headers and hero copy sit over high-contrast scenic artwork
    /// (such as Grass Block Day's brown dirt & green hills) and therefore need a warm cream
    /// backing panel to guarantee >= 7:1 WCAG AAA text legibility.
    pub const fn needs_scenic_text_backing(&self) -> bool {
        matches!(self.scene, SceneKind::GrassBlockDay)
    }

    /// Card elevation shadow adapting cleanly to Soft vs. Pixel chrome (and flat 2px elevation
    /// without per-pixel Gaussian `erf()` blur on `wasm32` `CpuPainter`).
    pub const fn card_shadow(&self) -> Shadow {
        match self.style {
            StyleKind::Soft if self.cpu_painter => Shadow {
                x: 0.0,
                y: 2.0,
                blur: 0.0,
                spread: 0.0,
                color: self.soft_shadow,
                inset: false,
            },
            StyleKind::Soft => Shadow {
                x: 0.0,
                y: 4.0,
                blur: 16.0,
                spread: 0.0,
                color: self.soft_shadow,
                inset: false,
            },
            StyleKind::Pixel => Shadow {
                x: 3.0,
                y: 3.0,
                blur: 0.0,
                spread: 0.0,
                color: self.drop_shadow,
                inset: false,
            },
        }
    }

    /// Border for floating chrome and hovered cards: one clear step stronger than `line`.
    pub fn line_strong(&self) -> Color {
        self.line
            .mix(self.muted, if self.is_night { 0.22 } else { 0.30 })
    }

    /// Resting fill of a bare control drawn straight on the page (section-rail bars): `muted`
    /// softened toward the page as far as 3.2:1 allows on both `canvas` and `canvas_alt` (WCAG
    /// asks 3:1 of non-text controls), leaving the accent room to stand out.
    pub fn control_idle(&self) -> Color {
        const RATIO: f32 = 3.2;
        let (a, b) = (
            relative_luminance(self.canvas),
            relative_luminance(self.canvas_alt),
        );
        let target = if self.is_night {
            (a.max(b) + 0.05) * RATIO - 0.05
        } else {
            (a.min(b) + 0.05) / RATIO - 0.05
        };
        // `mix` is linear in light, so luminance is too.
        let t = (target - a) / (relative_luminance(self.muted) - a);
        self.canvas.mix(self.muted, t.clamp(0.0, 1.0))
    }

    /// Opaque pastel tile fill for a section tint (`section_tints.*`) sitting on `surface`.
    /// `ink` and `muted` text stay readable on it.
    pub fn tint_fill(&self, tint: Color) -> Color {
        // Pale tints (callers also pass `muted` itself) lift Night fills most, so they get less.
        [0.15, 0.12, 0.09]
            .into_iter()
            .map(|night| self.tint_mix(self.surface, tint, night, 0.17))
            .find(|fill| contrast_ratio(self.muted, *fill) >= 4.5)
            .unwrap_or_else(|| self.tint_mix(self.surface, tint, 0.06, 0.12))
    }

    /// Hairline that pairs with [`Self::tint_fill`].
    pub fn tint_line(&self, tint: Color) -> Color {
        self.tint_mix(self.surface, tint, 0.40, 0.42)
    }

    /// Quiet breath of a section tint over a large nested area (`base` is usually `surface` or
    /// `surface_elevated`): day banners, finished task cards.
    pub fn tint_wash(&self, base: Color, tint: Color) -> Color {
        // Like `tint_fill`, pale tints get less so `muted` text stays readable at Night.
        [0.075, 0.055]
            .into_iter()
            .map(|night| self.tint_mix(base, tint, night, 0.09))
            .find(|wash| contrast_ratio(self.muted, *wash) >= 4.5)
            .unwrap_or_else(|| self.tint_mix(base, tint, 0.035, 0.07))
    }

    /// Night mixes in linear light, which keeps a small share of tint vivid on navy. The same mix
    /// turns gray on near-white paper, so Day mixes in (approximate) sRGB instead.
    fn tint_mix(&self, base: Color, tint: Color, night: f32, day: f32) -> Color {
        if self.is_night {
            return base.mix(tint, night);
        }
        let ch = |a: f32, b: f32| (a.sqrt() * (1.0 - day) + b.sqrt() * day).powi(2);
        Color {
            r: ch(base.r, tint.r),
            g: ch(base.g, tint.g),
            b: ch(base.b, tint.b),
            a: base.a,
        }
    }

    /// Text and glyph color in a section's hue: `tint` brightened (Night) or deepened (Day) only
    /// as far as `4.5:1` on both `surface` and [`Self::tint_fill`] requires.
    pub fn tint_ink(&self, tint: Color) -> Color {
        let backgrounds = [self.surface, self.tint_fill(tint)];
        // Scaling linear channels keeps the hue; mixing with bluish `ink` would turn amber salmon.
        let step = if self.is_night { 1.12 } else { 0.9_f32 };
        (0..16)
            .map(|i| {
                let k = step.powi(i);
                Color {
                    r: (tint.r * k).min(1.0),
                    g: (tint.g * k).min(1.0),
                    b: (tint.b * k).min(1.0),
                    a: tint.a,
                }
            })
            .find(|c| backgrounds.iter().all(|bg| contrast_ratio(*c, *bg) >= 4.5))
            .unwrap_or(self.ink)
    }

    /// Opaque stroke color for an open task ring (`TaskMarkerStatus::Open`), softened toward the
    /// card surface only as far as WCAG's `3.0:1` non-text UI threshold (targeting `3.2:1`)
    /// allows on `surface`, `surface_elevated`, and `field`.
    pub fn open_marker_stroke(&self, tint: Option<Color>) -> Color {
        const RATIO: f32 = 3.2;
        let backgrounds = [self.surface, self.surface_elevated, self.field];
        let raw = tint.unwrap_or(self.accent);
        let full = if tint.is_none()
            && backgrounds
                .iter()
                .all(|bg| contrast_ratio(raw, *bg) >= RATIO)
        {
            raw
        } else {
            self.tint_ink(raw)
        };
        for step in 0..=8 {
            let mix_t = (0.60 + (step as f32) * 0.05).min(1.0);
            let candidate = self.surface.mix(full, mix_t);
            if backgrounds
                .iter()
                .all(|bg| contrast_ratio(candidate, *bg) >= RATIO)
            {
                return candidate;
            }
        }
        if backgrounds
            .iter()
            .all(|bg| contrast_ratio(full, *bg) >= 3.0)
        {
            full
        } else {
            self.ink
        }
    }

    /// Opaque color for non-wet precipitation chart bars, softened toward `weather_tiles.precip_bg`
    /// only as far as WCAG's `3.0:1` non-text UI threshold allows against both the neutral tile
    /// surface and the chart's translucent night-hours overlay.
    pub fn precip_bar_muted(&self, accent: Color, strong: bool) -> Color {
        let target = if strong { 3.6 } else { 3.2 };
        let base_bg = self.weather_tiles.precip_bg;
        let night_alpha = if self.is_night { 0.11 } else { 0.09 };
        let night_bg = base_bg.mix(accent, night_alpha);
        let backgrounds = [base_bg, night_bg];
        let full = if backgrounds
            .iter()
            .all(|bg| contrast_ratio(accent, *bg) >= target)
        {
            accent
        } else {
            self.tint_ink(accent)
        };
        let start = if strong { 0.72 } else { 0.52 };
        for step in 0..=12 {
            let mix_t = (start + (step as f32) * 0.04).min(1.0);
            let candidate = base_bg.mix(full, mix_t);
            if backgrounds
                .iter()
                .all(|bg| contrast_ratio(candidate, *bg) >= target)
            {
                return candidate;
            }
        }
        if backgrounds
            .iter()
            .all(|bg| contrast_ratio(full, *bg) >= 3.0)
        {
            full
        } else {
            self.ink
        }
    }

    /// Text color for a gain (`positive == true`) or a loss, `>= 4.5:1` on `surface`, `field`,
    /// `surface_elevated` and `wash`. English shows gains green; `zh-CN` shows gains red, as
    /// Chinese brokers do.
    pub const fn gain_loss(&self, positive: bool, locale: Locale) -> Color {
        let green = positive == matches!(locale, Locale::En);
        match (green, self.is_night) {
            (true, false) => rgb_hex(0x226B42),
            (false, false) => rgb_hex(0xB3342D),
            (true, true) => rgb_hex(0x7FD3A0),
            (false, true) => rgb_hex(0xF7A39C),
        }
    }

    /// Elevation for floating cards (rail previews, popovers): a deeper single-pass shadow than
    /// [`Self::card_shadow`]. Use it on at most one or two visible elements at a time.
    pub const fn popover_shadow(&self) -> Shadow {
        match self.style {
            StyleKind::Soft if !self.cpu_painter => Shadow {
                x: 0.0,
                y: 10.0,
                blur: 28.0,
                spread: 0.0,
                color: Color {
                    a: if self.is_night { 0.50 } else { 0.18 },
                    ..self.soft_shadow
                },
                inset: false,
            },
            _ => self.card_shadow(),
        }
    }

    /// Tactile button elevation shadow for Soft vs. Pixel (flat crisp lift on `wasm32` `CpuPainter`).
    pub const fn button_shadow(&self, pressed: bool) -> Shadow {
        match self.style {
            StyleKind::Soft if self.cpu_painter => Shadow {
                x: 0.0,
                y: if pressed { 0.0 } else { 1.0 },
                blur: 0.0,
                spread: 0.0,
                color: self.soft_shadow,
                inset: false,
            },
            StyleKind::Soft => Shadow {
                x: 0.0,
                y: if pressed { 1.0 } else { 2.0 },
                blur: if pressed { 4.0 } else { 8.0 },
                spread: 0.0,
                color: self.soft_shadow,
                inset: false,
            },
            StyleKind::Pixel => Shadow {
                x: if pressed { 1.0 } else { 2.0 },
                y: if pressed { 1.0 } else { 2.0 },
                blur: 0.0,
                spread: 0.0,
                color: self.drop_shadow,
                inset: false,
            },
        }
    }

    /// Returns a `rune_kit::MarkdownStyle` tuned to this resolved theme and chrome style, with
    /// high-contrast inline code (`>= 4.5:1`) and crisp accent quote rules.
    pub fn markdown_style(&self) -> MarkdownStyle {
        let radius = match self.style {
            StyleKind::Soft => 10.0,
            StyleKind::Pixel => 0.0,
        };
        MarkdownStyle::neutral(self.is_night)
            .text(self.ink)
            .muted(self.muted)
            .link_underline(self.accent)
            .quote_rule(self.accent)
            .rule(self.line)
            .inline_code_bg(self.wash)
            .inline_code_text(self.inline_code_ink)
            .code_block(self.wash, self.line)
            .code_block_radius(radius)
    }

    /// App wordmark typography: warm editorial serif (`Georgia` / `EB Garamond` / `serif`) on
    /// Soft matching GoodMorning's `.wordmark`, and bold `Jersey 10` on Pixel EN (paired with
    /// `Fusion Pixel 12px` for Pixel `zh-CN` so `"早安 · GoodMorning"` stays cohesive).
    pub const fn font_wordmark(&self, locale: Locale) -> TextStyle {
        match (self.style, locale, self.pixel_font_flavor) {
            (StyleKind::Pixel, Locale::En, PixelFontFlavor::Picnic) => {
                TextStyle::new(36.0, 400.0).family(FAMILY_JERSEY10)
            }
            (StyleKind::Pixel, Locale::En, _) => {
                TextStyle::new(34.0, 400.0).family(FAMILY_JERSEY10)
            }
            (StyleKind::Pixel, Locale::Zh, _) => {
                TextStyle::new(24.0, 400.0).family(FAMILY_PIXEL_ZH_TITLE)
            }
            (StyleKind::Soft, Locale::En, _) => {
                TextStyle::new(30.0, 400.0).family(serif_font_stack(Locale::En))
            }
            (StyleKind::Soft, Locale::Zh, _) => {
                TextStyle::new(26.0, 600.0).family(serif_font_stack(Locale::Zh))
            }
        }
    }

    /// Editorial display typography for hero greetings (`"Good morning. A little room for today."`),
    /// month banners (`"October 2026"`), editorial section titles (`"Weather"`, `"Tasks"`), and
    /// big weather numerals (`"18°"`).
    pub const fn font_display(&self, locale: Locale, size: f32) -> TextStyle {
        match (self.style, locale) {
            (StyleKind::Soft, Locale::En) => TextStyle::new(size, 400.0)
                .family(serif_font_stack(Locale::En))
                .features("'lnum' 1"),
            (StyleKind::Soft, Locale::Zh) => TextStyle::new(size, 600.0).family(FAMILY_SANS),
            (StyleKind::Pixel, Locale::En) => {
                // Use Silkscreen across Pixel headlines & metrics so numerals (`09:30`, `15:00`,
                // `18°`) always render unmistakably (Pixelify's `5` reads like `S`).
                let px = (size * 0.68).clamp(12.5, 28.0);
                TextStyle::new(px, 400.0).family(FAMILY_SILKSCREEN)
            }
            (StyleKind::Pixel, Locale::Zh) => {
                let snapped = if size >= 30.0 {
                    36.0
                } else if size >= 18.0 {
                    24.0
                } else {
                    12.0
                };
                TextStyle::new(snapped, 400.0).family(FAMILY_PIXEL_ZH_MIXED)
            }
        }
    }

    /// Section / card heading typography: warm editorial serif (`Georgia` / serif) on Soft EN so
    /// cards inherit GoodMorning's cozy magazine warmth, clean CJK sans on Soft `zh-CN`, and crisp
    /// `Silkscreen` / `Fusion Pixel 12px` in Pixel mode.
    pub const fn font_heading(&self, locale: Locale, size: f32) -> TextStyle {
        match (self.style, locale) {
            (StyleKind::Pixel, Locale::En) => {
                let px = if size >= 17.0 {
                    15.0
                } else if size >= 15.0 {
                    13.5
                } else {
                    12.0
                };
                TextStyle::new(px, 400.0).family(FAMILY_SILKSCREEN)
            }
            (StyleKind::Pixel, Locale::Zh) => {
                let snapped = if size >= 16.5 { 24.0 } else { 12.0 };
                TextStyle::new(snapped, 400.0).family(FAMILY_PIXEL_ZH_MIXED)
            }
            (StyleKind::Soft, Locale::En) => {
                if size >= 17.0 {
                    let px = size + 2.5;
                    TextStyle::new(px, 400.0)
                        .family(serif_font_stack(Locale::En))
                        .lh(px * 1.25)
                } else {
                    TextStyle::new(size, 600.0)
                        .family(FAMILY_SANS)
                        .lh(size * 1.35)
                }
            }
            (StyleKind::Soft, Locale::Zh) => TextStyle::new(size, 600.0)
                .family(FAMILY_SANS)
                .lh(size * 1.35),
        }
    }

    /// Warm italicized `Lora` commentary note typography matching the closing commentary strips at
    /// the bottom of GoodMorning's Weather, Tasks, News, and Stocks sections.
    pub const fn font_commentary(&self, locale: Locale) -> TextStyle {
        match (self.style, locale) {
            (StyleKind::Soft, Locale::En) => TextStyle::new(19.5, 400.0)
                .italic()
                .family(FAMILY_LORA)
                .lh(31.2),
            (StyleKind::Soft, Locale::Zh) => {
                TextStyle::new(16.5, 400.0).family(FAMILY_SANS).lh(26.4)
            }
            (StyleKind::Pixel, Locale::En) => TextStyle::new(12.0, 400.0)
                .family(FAMILY_PIXELIFY)
                .features("'liga' 0, 'clig' 0, 'dlig' 0"),
            (StyleKind::Pixel, Locale::Zh) => TextStyle::new(14.0, 400.0).family(FAMILY_SANS),
        }
    }

    /// Small uppercase eyebrow / weather tile label typography.
    pub const fn font_eyebrow(&self, locale: Locale) -> TextStyle {
        match (self.style, locale) {
            (StyleKind::Pixel, Locale::En) => TextStyle::new(10.5, 400.0).family(FAMILY_SILKSCREEN),
            (StyleKind::Pixel, Locale::Zh) => {
                TextStyle::new(12.0, 400.0).family(FAMILY_PIXEL_ZH_MIXED)
            }
            (StyleKind::Soft, _) => TextStyle::new(12.5, 600.0).family(FAMILY_SANS),
        }
    }

    /// Editorial subtitle typography (`Lora` italic on Soft EN, crisp Pixel/Sans otherwise).
    pub const fn font_subtitle(&self, locale: Locale) -> TextStyle {
        match (self.style, locale) {
            (StyleKind::Soft, Locale::En) => TextStyle::new(17.5, 400.0)
                .italic()
                .family(FAMILY_LORA)
                .lh(26.25),
            (StyleKind::Pixel, Locale::En) => TextStyle::new(11.5, 400.0).family(FAMILY_SILKSCREEN),
            (StyleKind::Pixel, Locale::Zh) => {
                TextStyle::new(12.0, 400.0).family(FAMILY_PIXEL_ZH_MIXED)
            }
            (StyleKind::Soft, Locale::Zh) => {
                TextStyle::new(15.5, 400.0).family(FAMILY_SANS).lh(23.25)
            }
        }
    }

    /// Interactive button / segmented tab label typography (`Silkscreen` in Pixel EN and mixed
    /// `Silkscreen + Fusion Pixel` in Pixel `zh-CN`).
    pub const fn font_button(&self, locale: Locale, compact: bool) -> TextStyle {
        match (self.style, locale) {
            (StyleKind::Pixel, Locale::En) => {
                TextStyle::new(if compact { 10.5 } else { 11.5 }, 400.0).family(FAMILY_SILKSCREEN)
            }
            (StyleKind::Pixel, Locale::Zh) => {
                TextStyle::new(12.0, 400.0).family(FAMILY_PIXEL_ZH_MIXED)
            }
            (StyleKind::Soft, _) => {
                TextStyle::new(if compact { 14.0 } else { 15.0 }, 600.0).family(FAMILY_SANS)
            }
        }
    }

    /// Consistent upright UI label typography for nav pills, section chips, and control labels.
    pub const fn font_label(&self, locale: Locale) -> TextStyle {
        match (self.style, locale) {
            (StyleKind::Pixel, Locale::En) => TextStyle::new(10.5, 400.0).family(FAMILY_SILKSCREEN),
            (StyleKind::Pixel, Locale::Zh) => {
                TextStyle::new(12.0, 400.0).family(FAMILY_PIXEL_ZH_MIXED)
            }
            (StyleKind::Soft, _) => TextStyle::new(14.5, 600.0).family(FAMILY_SANS),
        }
    }

    /// Headline typography for News & Schedule event cards (`18px` / `~1.42` in Soft matching
    /// `v0.22`'s `.news-copy h4` and `.event-copy h4`, crisp `Silkscreen` in Pixel mode).
    pub const fn font_card_title(&self) -> TextStyle {
        match self.style {
            StyleKind::Soft => TextStyle::new(18.0, 600.0).family(FAMILY_SANS).lh(25.5),
            StyleKind::Pixel => TextStyle::new(14.0, 400.0)
                .family(FAMILY_SILKSCREEN)
                .lh(20.0),
        }
    }

    /// Readable body copy (always smooth sans for sustained reading comfort).
    pub const fn font_body(&self) -> TextStyle {
        TextStyle::new(16.0, 400.0).family(FAMILY_SANS).lh(25.5)
    }

    /// Emphasized body copy / card item title.
    pub const fn font_body_strong(&self) -> TextStyle {
        TextStyle::new(16.5, 600.0).family(FAMILY_SANS).lh(24.0)
    }

    /// Secondary metadata caption.
    pub const fn font_caption(&self) -> TextStyle {
        TextStyle::new(14.0, 500.0).family(FAMILY_SANS).lh(21.0)
    }

    /// Compact pill / badge / numeric count text (`Silkscreen` in Pixel EN & mixed `Silkscreen +
    /// Fusion Pixel` in Pixel `zh-CN` for crystal-clear `0123456789` numerals).
    pub const fn font_badge(&self, locale: Locale) -> TextStyle {
        match (self.style, locale) {
            (StyleKind::Pixel, Locale::En) => TextStyle::new(10.5, 400.0).family(FAMILY_SILKSCREEN),
            (StyleKind::Pixel, Locale::Zh) => {
                TextStyle::new(12.0, 400.0).family(FAMILY_PIXEL_ZH_MIXED)
            }
            (StyleKind::Soft, _) => TextStyle::new(12.5, 600.0).family(FAMILY_SANS),
        }
    }

    /// Monospace diagnostics / code text.
    pub const fn font_mono(&self, size: f32) -> TextStyle {
        TextStyle::new(size, 500.0).family(FAMILY_MONO)
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    fn assert_theme_wcag(label: &str, t: Theme) {
        let checks_45 = [
            ("ink on surface", t.ink, t.surface),
            ("ink on field", t.ink, t.field),
            ("muted on surface", t.muted, t.surface),
            ("muted on wash", t.muted, t.wash),
            ("key_ink on key", t.key_ink, t.key),
            ("danger_ink on danger", t.danger_ink, t.danger),
            ("gain on wash", t.gain_loss(true, Locale::En), t.wash),
            ("loss on wash", t.gain_loss(false, Locale::En), t.wash),
            ("danger on surface", t.danger, t.surface),
            ("danger on surface_elevated", t.danger, t.surface_elevated),
            ("danger on wash", t.danger, t.wash),
            ("warning on surface", t.warning, t.surface),
            ("warning on surface_elevated", t.warning, t.surface_elevated),
            ("warning on wash", t.warning, t.wash),
            ("button_ink on button_fill", t.button_ink, t.button_fill),
            (
                "accent_badge_ink on accent_wash",
                t.accent_badge_ink,
                t.accent_wash,
            ),
            ("inline_code_ink on wash", t.inline_code_ink, t.wash),
            ("selected pill count (key_ink on key)", t.key_ink, t.key),
            (
                "unselected pill count (muted on button/surface)",
                t.muted,
                if t.is_pixel() {
                    t.button_fill
                } else {
                    t.surface
                },
            ),
            ("placeholder on field", t.placeholder, t.field),
            // WeatherTileTokens card readability (>= 4.5:1 for both body ink and tile accent)
            ("ink on weather cool_bg", t.ink, t.weather_tiles.cool_bg),
            (
                "cool_accent on weather cool_bg",
                t.weather_tiles.cool_accent,
                t.weather_tiles.cool_bg,
            ),
            ("ink on weather warm_bg", t.ink, t.weather_tiles.warm_bg),
            (
                "warm_accent on weather warm_bg",
                t.weather_tiles.warm_accent,
                t.weather_tiles.warm_bg,
            ),
            ("ink on weather precip_bg", t.ink, t.weather_tiles.precip_bg),
            (
                "precip_accent on weather precip_bg",
                t.weather_tiles.precip_accent,
                t.weather_tiles.precip_bg,
            ),
            ("ink on weather air_bg", t.ink, t.weather_tiles.air_bg),
            (
                "air_accent on weather air_bg",
                t.weather_tiles.air_accent,
                t.weather_tiles.air_bg,
            ),
            // ChatPaletteTokens paper & bubble readability (>= 4.5:1)
            ("ink on chat_paper", t.ink, t.chat.chat_paper),
            ("ink on chat bubble", t.ink, t.chat.bubble),
            ("ink on chat your_bubble", t.ink, t.chat.your_bubble),
        ];
        for (pair, fg, bg) in checks_45 {
            let ratio = contrast_ratio(fg, bg);
            assert!(ratio >= 4.5, "{label}: {pair} contrast {ratio:.2} < 4.5:1");
        }

        let checks_30 = [
            (
                "off-switch border on track (wash)",
                t.switch_off_border,
                t.wash,
            ),
            (
                "off-switch thumb on track (wash)",
                t.switch_off_thumb,
                t.wash,
            ),
            (
                "precipitation bar on track (field)",
                t.chart.rain_bar,
                t.field,
            ),
            ("focus_ring on surface", t.focus_ring, t.surface),
            ("accent on surface", t.accent, t.surface),
        ];
        for (pair, fg, bg) in checks_30 {
            let ratio = contrast_ratio(fg, bg);
            assert!(ratio >= 3.0, "{label}: {pair} contrast {ratio:.2} < 3.0:1");
        }
    }

    #[test]
    fn all_12_palettes_have_wcag_aa_contrast_and_distinct_tokens() {
        let mut day_surfaces = HashSet::new();
        let mut night_surfaces = HashSet::new();

        for style in StyleKind::ALL {
            for day in DayScheme::ALL {
                let t = Theme::resolve(style, day, NightScheme::Starry, false);
                assert!(!t.is_night);
                assert_theme_wcag(&format!("day {day:?} ({style:?})"), t);
                if style == StyleKind::Soft {
                    day_surfaces.insert((
                        t.canvas.r.to_bits(),
                        t.canvas.g.to_bits(),
                        t.canvas.b.to_bits(),
                    ));
                }
            }

            for night in NightScheme::ALL {
                let t = Theme::resolve(style, DayScheme::MorningSky, night, true);
                assert!(t.is_night);
                assert_theme_wcag(&format!("night {night:?} ({style:?})"), t);
                if style == StyleKind::Soft {
                    night_surfaces.insert((
                        t.canvas.r.to_bits(),
                        t.canvas.g.to_bits(),
                        t.canvas.b.to_bits(),
                    ));
                }
            }
        }

        assert_eq!(day_surfaces.len(), 6, "all 6 Day schemes must be distinct");
        assert_eq!(
            night_surfaces.len(),
            6,
            "all 6 Night schemes must be distinct"
        );

        // Verify Pixel Grass Block Night separates amethyst keycap (`#7650C4`) from gold accent
        // (`#FFD166`) so badges, focus rings, and inline code never drop to purple-on-navy!
        let gbn = Theme::resolve(
            StyleKind::Pixel,
            DayScheme::GrassBlock,
            NightScheme::GrassBlock,
            true,
        );
        assert_eq!(gbn.key, rgb_hex(0x7650C4));
        assert_eq!(gbn.accent, rgb_hex(0xFFD166));
        assert_eq!(gbn.focus_ring, rgb_hex(0xFFD166));

        // Weather tiles share one neutral surface; accents stay per metric
        let day_t = Theme::resolve(StyleKind::Soft, DayScheme::Warm, NightScheme::Starry, false);
        assert_eq!(day_t.weather_tiles.cool_bg, day_t.surface_elevated);
        assert_eq!(day_t.weather_tiles.cool_accent, rgb_hex(0x316D97));
        assert_eq!(day_t.weather_tiles.warm_accent, rgb_hex(0x96601E));
        assert_eq!(day_t.weather_tiles.precip_accent, rgb_hex(0x706392));
        assert_eq!(day_t.weather_tiles.air_accent, rgb_hex(0x387559));
        assert_eq!(day_t.chat.your_bubble, rgb_hex(0xF3D7C1));
        assert_eq!(day_t.chat.chat_paper, rgb_hex(0xFBF4E9));

        let mv_t = Theme::resolve(
            StyleKind::Soft,
            DayScheme::MorningSky,
            NightScheme::MidnightViolet,
            true,
        );
        assert_eq!(mv_t.weather_tiles.cool_bg, mv_t.surface_elevated);
        assert_eq!(mv_t.weather_tiles.cool_accent, rgb_hex(0x8BE9FD));
        assert_eq!(mv_t.weather_tiles.precip_accent, rgb_hex(0xBD93F9));
        assert_eq!(mv_t.weather_tiles.air_accent, rgb_hex(0x50FA7B));
        assert_eq!(mv_t.chat.your_bubble, rgb_hex(0x45304A));
        assert_eq!(mv_t.chat.special_question, rgb_hex(0xF1FA8C));
    }

    #[test]
    fn control_idle_meets_non_text_contrast_on_every_page() {
        for style in StyleKind::ALL {
            let days = DayScheme::ALL.map(|d| Theme::resolve(style, d, NightScheme::Starry, false));
            let nights =
                NightScheme::ALL.map(|n| Theme::resolve(style, DayScheme::MorningSky, n, true));
            for t in days.into_iter().chain(nights) {
                for page in [t.canvas, t.canvas_alt] {
                    let ratio = contrast_ratio(t.control_idle(), page);
                    assert!(
                        ratio >= 3.0,
                        "{style:?} {:?}/{:?} night={}: {ratio:.2}",
                        t.day,
                        t.night,
                        t.is_night
                    );
                }
            }
        }
    }

    #[test]
    fn section_tints_keep_text_readable_in_every_palette() {
        for style in StyleKind::ALL {
            let days = DayScheme::ALL.map(|d| Theme::resolve(style, d, NightScheme::Starry, false));
            let nights =
                NightScheme::ALL.map(|n| Theme::resolve(style, DayScheme::MorningSky, n, true));
            for t in days.into_iter().chain(nights) {
                let s = t.section_tints;
                for (name, tint) in [
                    ("today", s.today),
                    ("tasks", s.tasks),
                    ("schedule", s.schedule),
                    ("attention", s.attention),
                    ("stocks", s.stocks),
                    ("news", s.news),
                    ("weather", s.weather),
                    ("episodes", s.episodes),
                    ("deals", s.deals),
                    ("other", s.other),
                    ("unconfirmed event", t.muted),
                ] {
                    let fill = t.tint_fill(tint);
                    for (role, fg, bg) in [
                        ("ink/fill", t.ink, fill),
                        ("muted/fill", t.muted, fill),
                        ("muted/wash", t.muted, t.tint_wash(t.surface_elevated, tint)),
                        ("tint_ink/fill", t.tint_ink(tint), fill),
                        ("tint_ink/surface", t.tint_ink(tint), t.surface),
                    ] {
                        let ratio = contrast_ratio(fg, bg);
                        assert!(
                            ratio >= 4.5,
                            "{style:?} {:?}/{:?} night={} {name} {role}: {ratio:.2}",
                            t.day,
                            t.night,
                            t.is_night
                        );
                    }
                    let stroke = t.open_marker_stroke(Some(tint));
                    assert_eq!(stroke.a, 1.0, "open marker stroke must stay opaque");
                    for (bg_name, bg) in [
                        ("surface", t.surface),
                        ("surface_elevated", t.surface_elevated),
                        ("field", t.field),
                    ] {
                        let ratio = contrast_ratio(stroke, bg);
                        assert!(
                            ratio >= 3.0,
                            "{style:?} {:?}/{:?} night={} {name} open_marker/{bg_name}: {ratio:.2}",
                            t.day,
                            t.night,
                            t.is_night
                        );
                    }
                }
                let untinted = t.open_marker_stroke(None);
                assert_eq!(
                    untinted.a, 1.0,
                    "untinted open marker stroke must stay opaque"
                );
                for (bg_name, bg) in [
                    ("surface", t.surface),
                    ("surface_elevated", t.surface_elevated),
                    ("field", t.field),
                ] {
                    let ratio = contrast_ratio(untinted, bg);
                    assert!(
                        ratio >= 3.0,
                        "{style:?} {:?}/{:?} night={} untinted open_marker/{bg_name}: {ratio:.2}",
                        t.day,
                        t.night,
                        t.is_night
                    );
                }
            }
        }
    }

    #[test]
    fn weather_precip_bars_meet_graphical_contrast_in_every_palette() {
        for style in StyleKind::ALL {
            let days = DayScheme::ALL.map(|d| Theme::resolve(style, d, NightScheme::Starry, false));
            let nights =
                NightScheme::ALL.map(|n| Theme::resolve(style, DayScheme::MorningSky, n, true));
            for t in days.into_iter().chain(nights) {
                let accent = t.weather_tiles.precip_accent;
                let base_bg = t.weather_tiles.precip_bg;
                let night_alpha = if t.is_night { 0.11 } else { 0.09 };
                let night_bg = base_bg.mix(accent, night_alpha);
                for (role, color) in [
                    ("wet", accent),
                    ("moderate", t.precip_bar_muted(accent, true)),
                    ("low_outline", t.precip_bar_muted(accent, false)),
                ] {
                    assert_eq!(color.a, 1.0, "{style:?} {role} bar must stay opaque");
                    for (bg_name, bg) in [("precip_bg", base_bg), ("night_overlay", night_bg)] {
                        let ratio = contrast_ratio(color, bg);
                        assert!(
                            ratio >= 3.0,
                            "{style:?} {:?}/{:?} night={} {role}/{bg_name}: {ratio:.2}",
                            t.day,
                            t.night,
                            t.is_night
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn surface_ladder_keeps_nested_cards_visible() {
        let check = |label: String, t: Theme| {
            // Day headroom above near-white `surface` is tiny, so Day nests with `wash`/`line`.
            let (canvas_min, wash_min, line_min, raised_min) = if t.is_night {
                (1.15, 1.25, 1.65, 1.17)
            } else {
                (1.11, 1.12, 1.44, 1.0)
            };
            for (step, a, b, min) in [
                ("surface/canvas", t.surface, t.canvas, canvas_min),
                ("wash/surface", t.wash, t.surface, wash_min),
                ("line/surface", t.line, t.surface, line_min),
                ("line/wash", t.line, t.wash, 1.2),
                ("field/surface", t.field, t.surface, 1.04),
                (
                    "surface_elevated/surface",
                    t.surface_elevated,
                    t.surface,
                    raised_min,
                ),
            ] {
                let ratio = contrast_ratio(a, b);
                assert!(ratio >= min, "{label}: {step} {ratio:.3} < {min}");
            }
        };
        for day in DayScheme::ALL {
            let t = Theme::resolve(StyleKind::Soft, day, NightScheme::Starry, false);
            check(format!("day {day:?}"), t);
        }
        for night in NightScheme::ALL {
            let t = Theme::resolve(StyleKind::Soft, DayScheme::MorningSky, night, true);
            check(format!("night {night:?}"), t);
        }
        let t = Appearance::default().resolve(false);
        assert_eq!(
            t.gain_loss(true, Locale::Zh),
            t.gain_loss(false, Locale::En),
            "zh-CN shows gains in red"
        );
    }

    #[test]
    fn defaults_and_codes_match_color_schemes_py() {
        let def = Appearance::default();
        assert_eq!(def.style, StyleKind::Soft);
        assert_eq!(def.day, DayScheme::MorningSky);
        assert_eq!(def.night, NightScheme::Starry);

        for d in DayScheme::ALL {
            assert_eq!(DayScheme::from_code(d.code()), Some(d));
        }
        assert_eq!(
            DayScheme::from_code("sunlit-garden"),
            Some(DayScheme::MorningSky)
        );
        for n in NightScheme::ALL {
            assert_eq!(NightScheme::from_code(n.code()), Some(n));
        }
        for s in StyleKind::ALL {
            assert_eq!(StyleKind::from_code(s.code()), Some(s));
        }
    }

    #[test]
    fn srgb_lut_matches_rune_srgb_u8() {
        for v in [0u8, 1, 10, 11, 128, 200, 255] {
            let lut = rgb_hex(((v as u32) << 16) | ((v as u32) << 8) | (v as u32));
            let rune_c = Color::srgb_u8(v, v, v);
            assert!(
                (lut.r - rune_c.r).abs() < 1e-6,
                "LUT mismatch at {v}: {} vs {}",
                lut.r,
                rune_c.r
            );
        }
    }
}
