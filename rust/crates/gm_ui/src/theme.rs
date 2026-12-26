//! GoodMorning Rune theme & appearance system: all 12 Day & Night color schemes matching
//! `src/goodmorning/web/color_schemes.py`, `assets/web/color-schemes.css`,
//! `assets/web/briefing.css`, and `assets/web/pixel.css` verbatim, across both Soft and Pixel
//! chrome styles.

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
/// Includes OS CJK fallbacks plus `Fusion Pixel 12px Prop zh-Hans` so Simplified Chinese renders
/// crisply across Windows, macOS, Android, and minimal headless Linux containers.
pub const FONT_FAMILIES: (&str, &str) = (
    "Inter, \"PingFang SC\", \"Microsoft YaHei\", \"Noto Sans CJK SC\", \"Noto Sans SC\", \"Fusion Pixel 12px Prop zh-Hans\"",
    "ui-monospace, \"Fusion Pixel 12px Prop zh-Hans\"",
);

pub const FAMILY_SANS: Family = Family::Sans;
pub const FAMILY_MONO: Family = Family::Mono;
pub const FAMILY_LORA: Family = Family::Named("Lora");
pub const FAMILY_PIXELIFY: Family = Family::Named("Pixelify Sans");
pub const FAMILY_SILKSCREEN: Family = Family::Named("Silkscreen");
pub const FAMILY_JERSEY10: Family = Family::Named("Jersey 10");
pub const FAMILY_PIXEL_ZH: Family = Family::Named("Fusion Pixel 12px Prop zh-Hans");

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
    /// Standard Pixelify Sans headings & labels.
    Standard,
    /// Grass Block: Pixelify Sans headings + Silkscreen uppercase labels/eyebrows.
    GrassBlock,
    /// Picnic: Jersey 10 wordmarks/titles + Pixelify Sans headings/buttons.
    Picnic,
}

/// Chart & weather visualization color tokens matching `assets/web/briefing.css`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChartTokens {
    pub temp_line: Color,
    pub temp_fill: Color,
    pub rain_bar: Color,
    pub rain_wet: Color,
    pub aqi_good: Color,
    pub aqi_moderate: Color,
    pub aqi_poor: Color,
    pub gridline: Color,
    pub axis_label: Color,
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

    // Surfaces
    pub canvas: Color,
    pub canvas_alt: Color,
    pub surface: Color,
    pub surface_elevated: Color,
    pub field: Color,
    pub wash: Color,
    pub scrim: Color,

    // Text
    pub ink: Color,
    pub muted: Color,
    pub accent_ink: Color,

    // Borders & Pixel 3D bevels
    pub line: Color,
    pub outline: Color,
    pub bevel_high: Color,
    pub bevel_low: Color,
    pub drop_shadow: Color,
    pub soft_shadow: Color,
    pub focus_ring: Color,

    // Secondary tactile keycap chrome (stone on Grass Block, warm cream on Picnic, etc.)
    pub button_fill: Color,
    pub button_high: Color,
    pub button_low: Color,
    pub button_ink: Color,

    // Interactive & semantic accents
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

    // Chart tokens
    pub chart: ChartTokens,

    // Geometry tokens
    pub pixel_unit: f32,
    pub card_radius: f32,
    pub control_radius: f32,
    pub pill_radius: f32,
}

/// Shared raw palette definition before style geometry is resolved.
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
    scrim: Color,
    ink: Color,
    muted: Color,
    accent: Color,
    accent_high: Color,
    accent_low: Color,
    accent_wash: Color,
    accent_ink: Color,
    line: Color,
    outline: Color,
    bevel_high: Color,
    bevel_low: Color,
    drop_shadow: Color,
    soft_shadow: Color,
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
            DayScheme::Classic => Self {
                scene: SceneKind::ClassicDay,
                pixel_font_flavor: PixelFontFlavor::Standard,
                canvas: rgb_hex(0xF4F2EC),
                canvas_alt: rgb_hex(0xECEAE2),
                surface: rgb_hex(0xFFFEFA),
                surface_elevated: rgb_hex(0xFFFFFF),
                field: rgb_hex(0xF8F7F2),
                wash: rgb_hex(0xE8EEE3),
                scrim: rgba_hex(0x101820, 0x80),
                ink: rgb_hex(0x233C36),
                muted: rgb_hex(0x52645C),
                accent: rgb_hex(0x35765B),
                accent_high: rgb_hex(0x50987A),
                accent_low: rgb_hex(0x23523E),
                accent_wash: rgb_hex(0xE3EFE8),
                accent_ink: rgb_hex(0xFFFEFA),
                line: rgb_hex(0xD8DFD4),
                outline: rgb_hex(0x233C36),
                bevel_high: rgb_hex(0xFFFFFF),
                bevel_low: rgb_hex(0xCED8C9),
                drop_shadow: rgba_hex(0x233C36, 0x2E),
                soft_shadow: rgba_hex(0x233C36, 0x16),
                button_fill: rgb_hex(0xFFFEFA),
                button_high: rgb_hex(0xFFFFFF),
                button_low: rgb_hex(0xD3DDD0),
                button_ink: rgb_hex(0x233C36),
                danger: rgb_hex(0xB43C32),
                danger_high: rgb_hex(0xDF6358),
                danger_low: rgb_hex(0x82261F),
                danger_ink: rgb_hex(0xFFFFFF),
                success: rgb_hex(0x347D4E),
                warning: rgb_hex(0xA8532E),
                warm: rgb_hex(0xD8B471),
                rain: rgb_hex(0x7EA3D9),
                rain_wet: rgb_hex(0x3F6DB3),
                aqi_good: rgb_hex(0x3F9B5A),
                aqi_moderate: rgb_hex(0xD9B02A),
                aqi_poor: rgb_hex(0xD64545),
                your_bubble: rgb_hex(0xE8EEE3),
                your_line: rgb_hex(0xB9C7B4),
            },
            // color-schemes.css [data-day-scheme="warm"]
            // Uses --accent-fill (#8a6247) as filled accent for >= 4.5:1 contrast with #fffbf5.
            DayScheme::Warm => Self {
                scene: SceneKind::WarmDay,
                pixel_font_flavor: PixelFontFlavor::Standard,
                canvas: rgb_hex(0xF6EEE3),
                canvas_alt: rgb_hex(0xFBF4E9),
                surface: rgb_hex(0xFFFBF5),
                surface_elevated: rgb_hex(0xFFFDF9),
                field: rgb_hex(0xFFFDF9),
                wash: rgb_hex(0xF1E4D4),
                scrim: rgba_hex(0x261B14, 0x80),
                ink: rgb_hex(0x554032),
                muted: rgb_hex(0x755F4F),
                accent: rgb_hex(0x8A6247),
                accent_high: rgb_hex(0xAE8366),
                accent_low: rgb_hex(0x664631),
                accent_wash: rgb_hex(0xF3E2D1),
                accent_ink: rgb_hex(0xFFFBF5),
                line: rgb_hex(0xE0CBB8),
                outline: rgb_hex(0x554032),
                bevel_high: rgb_hex(0xFFFFFF),
                bevel_low: rgb_hex(0xDEC5AE),
                drop_shadow: rgba_hex(0x554032, 0x2E),
                soft_shadow: rgba_hex(0x554032, 0x16),
                button_fill: rgb_hex(0xFFFBF5),
                button_high: rgb_hex(0xFFFFFF),
                button_low: rgb_hex(0xDFC7B0),
                button_ink: rgb_hex(0x554032),
                danger: rgb_hex(0xA8382F),
                danger_high: rgb_hex(0xD85E53),
                danger_low: rgb_hex(0x78231D),
                danger_ink: rgb_hex(0xFFFBF5),
                success: rgb_hex(0x3F7D4C),
                warning: rgb_hex(0xA8532E),
                warm: rgb_hex(0xD8B471),
                rain: rgb_hex(0x7EA3D9),
                rain_wet: rgb_hex(0x3F6DB3),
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
                canvas: rgb_hex(0xF3F8F9),
                canvas_alt: rgb_hex(0xE8F1F5),
                surface: rgb_hex(0xFFFDF7),
                surface_elevated: rgb_hex(0xFFFFFF),
                field: rgb_hex(0xF9FCFD),
                wash: rgb_hex(0xE5EEF3),
                scrim: rgba_hex(0x142230, 0x80),
                ink: rgb_hex(0x293E50),
                muted: rgb_hex(0x304758),
                accent: rgb_hex(0x27465E),
                accent_high: rgb_hex(0x466D8A),
                accent_low: rgb_hex(0x1B3143),
                accent_wash: rgb_hex(0xDCE9F2),
                accent_ink: rgb_hex(0xFFFDF7),
                line: rgb_hex(0xCFDAE0),
                outline: rgb_hex(0x293E50),
                bevel_high: rgb_hex(0xFFFFFF),
                bevel_low: rgb_hex(0xC5D4DD),
                drop_shadow: rgba_hex(0x293E50, 0x2E),
                soft_shadow: rgba_hex(0x1D2B3A, 0x16),
                button_fill: rgb_hex(0xFFFDF7),
                button_high: rgb_hex(0xFFFFFF),
                button_low: rgb_hex(0xC8D6DF),
                button_ink: rgb_hex(0x293E50),
                danger: rgb_hex(0xB43C34),
                danger_high: rgb_hex(0xDE645B),
                danger_low: rgb_hex(0x822620),
                danger_ink: rgb_hex(0xFFFFFF),
                success: rgb_hex(0x2F7B55),
                warning: rgb_hex(0xA8532E),
                warm: rgb_hex(0xD3AF64),
                rain: rgb_hex(0x7EA3D9),
                rain_wet: rgb_hex(0x3F6DB3),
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
                field: rgb_hex(0xFCF7F0),
                wash: rgb_hex(0xF4EBDC),
                scrim: rgba_hex(0x241E18, 0x80),
                ink: rgb_hex(0x48443C),
                muted: rgb_hex(0x594F43),
                accent: rgb_hex(0x784A30),
                accent_high: rgb_hex(0xA16B4C),
                accent_low: rgb_hex(0x553320),
                accent_wash: rgb_hex(0xF2E2D0),
                accent_ink: rgb_hex(0xFFFAF5),
                line: rgb_hex(0xE3D8C7),
                outline: rgb_hex(0x48443C),
                bevel_high: rgb_hex(0xFFFFFF),
                bevel_low: rgb_hex(0xDBCDB8),
                drop_shadow: rgba_hex(0x48443C, 0x2E),
                soft_shadow: rgba_hex(0x48443C, 0x16),
                button_fill: rgb_hex(0xFFFAF5),
                button_high: rgb_hex(0xFFFFFF),
                button_low: rgb_hex(0xDECDB7),
                button_ink: rgb_hex(0x48443C),
                danger: rgb_hex(0xAE3830),
                danger_high: rgb_hex(0xDC6259),
                danger_low: rgb_hex(0x7C231D),
                danger_ink: rgb_hex(0xFFFAF5),
                success: rgb_hex(0x3B7D4E),
                warning: rgb_hex(0xA8532E),
                warm: rgb_hex(0xC69C55),
                rain: rgb_hex(0x7EA3D9),
                rain_wet: rgb_hex(0x3F6DB3),
                aqi_good: rgb_hex(0x3F9B5A),
                aqi_moderate: rgb_hex(0xD9B02A),
                aqi_poor: rgb_hex(0xD64545),
                your_bubble: rgb_hex(0xF5E5CE),
                your_line: rgb_hex(0xC6B798),
            },
            // color-schemes.css & pixel.css [data-day-scheme="grass-block"]
            DayScheme::GrassBlock => Self {
                scene: SceneKind::GrassBlockDay,
                pixel_font_flavor: PixelFontFlavor::GrassBlock,
                canvas: rgb_hex(0xCFE6F7),
                canvas_alt: rgb_hex(0xBDD9EE),
                surface: rgb_hex(0xFBF6E9),
                surface_elevated: rgb_hex(0xFFFDF6),
                field: rgb_hex(0xFFFDF6),
                wash: rgb_hex(0xF1E8D0),
                scrim: rgba_hex(0x181410, 0x80),
                ink: rgb_hex(0x2D2620),
                muted: rgb_hex(0x5E5246),
                accent: rgb_hex(0x3A7D22),
                accent_high: rgb_hex(0x5FA83B),
                accent_low: rgb_hex(0x275716),
                accent_wash: rgb_hex(0xE3F1D3),
                accent_ink: rgb_hex(0xFFFFFF),
                line: rgb_hex(0xC9B997),
                outline: rgb_hex(0x2D2620),
                bevel_high: rgb_hex(0xFFFFFF),
                bevel_low: rgb_hex(0xDDCFA8),
                drop_shadow: rgba_hex(0x000000, 0x2A),
                soft_shadow: rgba_hex(0x2D2620, 0x18),
                // Stone buttons matching pixel.css (--px-btn: #c6c6c6 / #f4f4f4 / #7d7d7d)
                button_fill: rgb_hex(0xC6C6C6),
                button_high: rgb_hex(0xF4F4F4),
                button_low: rgb_hex(0x7D7D7D),
                button_ink: rgb_hex(0x2B2B2B),
                danger: rgb_hex(0xB83932),
                danger_high: rgb_hex(0xE8645B),
                danger_low: rgb_hex(0x82231E),
                danger_ink: rgb_hex(0xFFFFFF),
                success: rgb_hex(0x3A7D22),
                warning: rgb_hex(0xB56816),
                warm: rgb_hex(0xE0A93A),
                rain: rgb_hex(0x7EA3D9),
                rain_wet: rgb_hex(0x3F6DB3),
                aqi_good: rgb_hex(0x3F9B5A),
                aqi_moderate: rgb_hex(0xD9B02A),
                aqi_poor: rgb_hex(0xD64545),
                your_bubble: rgb_hex(0xE3F1D3),
                your_line: rgb_hex(0xB9D69F),
            },
            // color-schemes.css & pixel.css [data-day-scheme="picnic"] (SebChat Picnic warmth!)
            DayScheme::Picnic => Self {
                scene: SceneKind::PicnicDay,
                pixel_font_flavor: PixelFontFlavor::Picnic,
                canvas: rgb_hex(0xFBE9D6),
                canvas_alt: rgb_hex(0xF8E2CC),
                surface: rgb_hex(0xFFF7E8),
                surface_elevated: rgb_hex(0xFFFBF2),
                field: rgb_hex(0xFFFBF2),
                wash: rgb_hex(0xFDEEDB),
                scrim: rgba_hex(0x2E1A0E, 0x73),
                ink: rgb_hex(0x4A2F22),
                muted: rgb_hex(0x73533F),
                accent: rgb_hex(0xB8445F),
                accent_high: rgb_hex(0xE8778F),
                accent_low: rgb_hex(0x92384E),
                accent_wash: rgb_hex(0xFDE0E6),
                accent_ink: rgb_hex(0xFFFFFF),
                line: rgb_hex(0xECD0AE),
                outline: rgb_hex(0x5B331C),
                bevel_high: rgb_hex(0xFFFFFF),
                bevel_low: rgb_hex(0xE7C9A4),
                drop_shadow: rgba_hex(0x5B331C, 0x30),
                soft_shadow: rgba_hex(0x5B331C, 0x18),
                button_fill: rgb_hex(0xFFF7E8),
                button_high: rgb_hex(0xFFFFFF),
                button_low: rgb_hex(0xE7C9A4),
                button_ink: rgb_hex(0x4A2F22),
                danger: rgb_hex(0xA8322D),
                danger_high: rgb_hex(0xFF5B55),
                danger_low: rgb_hex(0x7A211D),
                danger_ink: rgb_hex(0xFFFFFF),
                success: rgb_hex(0x4F8F5A),
                warning: rgb_hex(0xB86A1E),
                warm: rgb_hex(0xF0B443),
                rain: rgb_hex(0x7EA3D9),
                rain_wet: rgb_hex(0x3F6DB3),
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
                surface: rgb_hex(0x192638),
                surface_elevated: rgb_hex(0x203047),
                field: rgb_hex(0x142030),
                wash: rgb_hex(0x223248),
                scrim: rgba_hex(0x040810, 0x99),
                ink: rgb_hex(0xEDECE7),
                muted: rgb_hex(0xB1BAC8),
                accent: rgb_hex(0xD8BD8B),
                accent_high: rgb_hex(0xEBDAAD),
                accent_low: rgb_hex(0x9C8357),
                accent_wash: rgb_hex(0x2C3542),
                accent_ink: rgb_hex(0x111C2A),
                line: rgb_hex(0x334156),
                outline: rgb_hex(0x6D82A1),
                bevel_high: rgb_hex(0x2F4461),
                bevel_low: rgb_hex(0x0E1622),
                drop_shadow: rgba_hex(0x040810, 0x7A),
                soft_shadow: rgba_hex(0x040810, 0x52),
                button_fill: rgb_hex(0x223248),
                button_high: rgb_hex(0x344B6A),
                button_low: rgb_hex(0x111C2A),
                button_ink: rgb_hex(0xEDECE7),
                danger: rgb_hex(0xC93832),
                danger_high: rgb_hex(0xEE665F),
                danger_low: rgb_hex(0x8C231F),
                danger_ink: rgb_hex(0xFFFFFF),
                success: rgb_hex(0x7CC47F),
                warning: rgb_hex(0xF2B08A),
                warm: rgb_hex(0xD8BD8B),
                rain: rgb_hex(0x6F8FC4),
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
                surface: rgb_hex(0x111C32),
                surface_elevated: rgb_hex(0x172542),
                field: rgb_hex(0x0D1629),
                wash: rgb_hex(0x1B2A44),
                scrim: rgba_hex(0x02050D, 0x9E),
                ink: rgb_hex(0xEEF2FB),
                muted: rgb_hex(0xB0BED6),
                accent: rgb_hex(0xB8C9F4),
                accent_high: rgb_hex(0xD6E1FC),
                accent_low: rgb_hex(0x7A90C4),
                accent_wash: rgb_hex(0x1E2F50),
                accent_ink: rgb_hex(0x080F20),
                line: rgb_hex(0x2D3D59),
                outline: rgb_hex(0x6880AA),
                bevel_high: rgb_hex(0x26385C),
                bevel_low: rgb_hex(0x080F1E),
                drop_shadow: rgba_hex(0x02050D, 0x80),
                soft_shadow: rgba_hex(0x02050D, 0x58),
                button_fill: rgb_hex(0x1B2A44),
                button_high: rgb_hex(0x2C4269),
                button_low: rgb_hex(0x0B1324),
                button_ink: rgb_hex(0xEEF2FB),
                danger: rgb_hex(0xC93832),
                danger_high: rgb_hex(0xEE665F),
                danger_low: rgb_hex(0x8C231F),
                danger_ink: rgb_hex(0xFFFFFF),
                success: rgb_hex(0x7CC47F),
                warning: rgb_hex(0xF2B08A),
                warm: rgb_hex(0xD8C493),
                rain: rgb_hex(0x6F8FC4),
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
                surface: rgb_hex(0x151B31),
                surface_elevated: rgb_hex(0x1C2440),
                field: rgb_hex(0x101528),
                wash: rgb_hex(0x1D2442),
                scrim: rgba_hex(0x03050C, 0x9E),
                ink: rgb_hex(0xF2EFE8),
                muted: rgb_hex(0xBDB9CB),
                accent: rgb_hex(0xF2C27B),
                accent_high: rgb_hex(0xFAD8A5),
                accent_low: rgb_hex(0xB48746),
                accent_wash: rgb_hex(0x2C283B),
                accent_ink: rgb_hex(0x0B1020),
                line: rgb_hex(0x2E3452),
                outline: rgb_hex(0x7078A2),
                bevel_high: rgb_hex(0x2B3357),
                bevel_low: rgb_hex(0x0B0F1F),
                drop_shadow: rgba_hex(0x03050C, 0x80),
                soft_shadow: rgba_hex(0x03050C, 0x58),
                button_fill: rgb_hex(0x1D2442),
                button_high: rgb_hex(0x313C66),
                button_low: rgb_hex(0x0D1224),
                button_ink: rgb_hex(0xF2EFE8),
                danger: rgb_hex(0xC93832),
                danger_high: rgb_hex(0xEE665F),
                danger_low: rgb_hex(0x8C231F),
                danger_ink: rgb_hex(0xFFFFFF),
                success: rgb_hex(0x7CC47F),
                warning: rgb_hex(0xF2B08A),
                warm: rgb_hex(0xF2C27B),
                rain: rgb_hex(0x6F8FC4),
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
                surface: rgb_hex(0x2A2B37),
                surface_elevated: rgb_hex(0x323444),
                field: rgb_hex(0x232430),
                wash: rgb_hex(0x33354A),
                scrim: rgba_hex(0x0A0A10, 0x9E),
                ink: rgb_hex(0xF8F8F2),
                muted: rgb_hex(0xB6BBD6),
                accent: rgb_hex(0xFF79C6),
                accent_high: rgb_hex(0xFFA6DA),
                accent_low: rgb_hex(0xB54788),
                accent_wash: rgb_hex(0x45304A),
                accent_ink: rgb_hex(0x1F2029),
                line: rgb_hex(0x3D4052),
                outline: rgb_hex(0x7C81A6),
                bevel_high: rgb_hex(0x41445B),
                bevel_low: rgb_hex(0x191A24),
                drop_shadow: rgba_hex(0x0A0A10, 0x80),
                soft_shadow: rgba_hex(0x0A0A10, 0x58),
                button_fill: rgb_hex(0x33354A),
                button_high: rgb_hex(0x494C69),
                button_low: rgb_hex(0x1E1F2B),
                button_ink: rgb_hex(0xF8F8F2),
                danger: rgb_hex(0xFF5555),
                danger_high: rgb_hex(0xFF8585),
                danger_low: rgb_hex(0xB32B2B),
                danger_ink: rgb_hex(0x1F2029),
                success: rgb_hex(0x50FA7B),
                warning: rgb_hex(0xFFB86C),
                warm: rgb_hex(0xFFB86C),
                rain: rgb_hex(0xBD93F9),
                rain_wet: rgb_hex(0x8BE9FD),
                aqi_good: rgb_hex(0x50FA7B),
                aqi_moderate: rgb_hex(0xF1FA8C),
                aqi_poor: rgb_hex(0xFF5555),
                your_bubble: rgb_hex(0x45304A),
                your_line: rgb_hex(0x6D6A9C),
            },
            // color-schemes.css & pixel.css [data-night-scheme="grass-block"]
            NightScheme::GrassBlock => Self {
                scene: SceneKind::GrassBlockNight,
                pixel_font_flavor: PixelFontFlavor::GrassBlock,
                canvas: rgb_hex(0x141A38),
                canvas_alt: rgb_hex(0x1C2242),
                surface: rgb_hex(0x262B45),
                surface_elevated: rgb_hex(0x2C3150),
                field: rgb_hex(0x1E233C),
                wash: rgb_hex(0x30365A),
                scrim: rgba_hex(0x060916, 0x9E),
                ink: rgb_hex(0xEEF0F8),
                muted: rgb_hex(0xB9BFD9),
                accent: rgb_hex(0xFFD166),
                accent_high: rgb_hex(0xFFE39E),
                accent_low: rgb_hex(0xB88C28),
                accent_wash: rgb_hex(0x3B3266),
                accent_ink: rgb_hex(0x141A38),
                line: rgb_hex(0x444B70),
                outline: rgb_hex(0x07091A),
                bevel_high: rgb_hex(0x3D4468),
                bevel_low: rgb_hex(0x1A1E33),
                drop_shadow: rgba_hex(0x060916, 0x80),
                soft_shadow: rgba_hex(0x060916, 0x58),
                button_fill: rgb_hex(0x3A3F5C),
                button_high: rgb_hex(0x565C82),
                button_low: rgb_hex(0x22263A),
                button_ink: rgb_hex(0xEEF0F8),
                danger: rgb_hex(0xC93832),
                danger_high: rgb_hex(0xEE665F),
                danger_low: rgb_hex(0x8C231F),
                danger_ink: rgb_hex(0xFFFFFF),
                success: rgb_hex(0x9BE59B),
                warning: rgb_hex(0xFFD166),
                warm: rgb_hex(0xFFD166),
                rain: rgb_hex(0x7B9ED4),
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
                surface_elevated: rgb_hex(0x3D3055),
                field: rgb_hex(0x2E2242),
                wash: rgb_hex(0x403257),
                scrim: rgba_hex(0x0F091A, 0x9E),
                ink: rgb_hex(0xF8EEFF),
                muted: rgb_hex(0xD2C3E4),
                accent: rgb_hex(0xFFB3C7),
                accent_high: rgb_hex(0xFFD3E0),
                accent_low: rgb_hex(0xB86A80),
                accent_wash: rgb_hex(0x5A3A62),
                accent_ink: rgb_hex(0x271D3A),
                line: rgb_hex(0x54446E),
                outline: rgb_hex(0x140B1F),
                bevel_high: rgb_hex(0x5A4878),
                bevel_low: rgb_hex(0x231934),
                drop_shadow: rgba_hex(0x000000, 0x55),
                soft_shadow: rgba_hex(0x0F091A, 0x58),
                button_fill: rgb_hex(0x403257),
                button_high: rgb_hex(0x5B4A78),
                button_low: rgb_hex(0x2A1F3C),
                button_ink: rgb_hex(0xF8EEFF),
                danger: rgb_hex(0xC93832),
                danger_high: rgb_hex(0xEE665F),
                danger_low: rgb_hex(0x8C231F),
                danger_ink: rgb_hex(0xFFFFFF),
                success: rgb_hex(0x9BE59B),
                warning: rgb_hex(0xFFD38A),
                warm: rgb_hex(0xFFD38A),
                rain: rgb_hex(0x88AEE0),
                rain_wet: rgb_hex(0xA2CDE9),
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
    /// Resolves complete semantic, chart, border/bevel, and geometry tokens for the given
    /// style, Day/Night schemes, and edition polarity (`is_night`).
    pub const fn resolve(
        style: StyleKind,
        day: DayScheme,
        night: NightScheme,
        is_night: bool,
    ) -> Self {
        let mut raw = if is_night {
            RawPalette::night(night)
        } else {
            RawPalette::day(day)
        };

        // In Pixel mode, honor `pixel.css`'s dedicated keycap colors for Grass Block Night
        // (amethyst `#7650c4`) and Picnic Day/Night (berry `#c2506a` / lavender `#b796ec`).
        if matches!(style, StyleKind::Pixel) {
            if is_night {
                match night {
                    NightScheme::GrassBlock => {
                        raw.accent = rgb_hex(0x7650C4);
                        raw.accent_high = rgb_hex(0x9D7EE0);
                        raw.accent_low = rgb_hex(0x4E3290);
                        raw.accent_ink = rgb_hex(0xFFFFFF);
                    }
                    NightScheme::Picnic => {
                        raw.accent = rgb_hex(0xB796EC);
                        raw.accent_high = rgb_hex(0xD6C2F7);
                        raw.accent_low = rgb_hex(0x7D5CB8);
                        raw.accent_ink = rgb_hex(0x23183A);
                    }
                    _ => {}
                }
            } else if matches!(day, DayScheme::Picnic) {
                raw.accent = rgb_hex(0xC2506A);
                raw.accent_high = rgb_hex(0xE8778F);
                raw.accent_low = rgb_hex(0x92384E);
                raw.accent_ink = rgb_hex(0xFFFFFF);
            }
        }

        let (pixel_unit, card_radius, control_radius, pill_radius) = match style {
            StyleKind::Soft => (0.0, 16.0, 10.0, 999.0),
            StyleKind::Pixel => (2.0, 0.0, 0.0, 0.0),
        };

        let chart = ChartTokens {
            temp_line: raw.accent,
            temp_fill: Color {
                r: raw.accent.r,
                g: raw.accent.g,
                b: raw.accent.b,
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
            canvas: raw.canvas,
            canvas_alt: raw.canvas_alt,
            surface: raw.surface,
            surface_elevated: raw.surface_elevated,
            field: raw.field,
            wash: raw.wash,
            scrim: raw.scrim,
            ink: raw.ink,
            muted: raw.muted,
            accent_ink: raw.accent_ink,
            line: raw.line,
            outline: raw.outline,
            bevel_high: raw.bevel_high,
            bevel_low: raw.bevel_low,
            drop_shadow: raw.drop_shadow,
            soft_shadow: raw.soft_shadow,
            focus_ring: raw.accent,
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

    /// Card elevation shadow adapting cleanly to Soft vs. Pixel chrome.
    pub const fn card_shadow(&self) -> Shadow {
        match self.style {
            StyleKind::Soft => Shadow {
                x: 0.0,
                y: 6.0,
                blur: 20.0,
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

    /// Tactile button elevation shadow for Soft vs. Pixel.
    pub const fn button_shadow(&self, pressed: bool) -> Shadow {
        match self.style {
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

    /// Returns a `rune_kit::MarkdownStyle` tuned to this resolved theme and chrome style.
    pub fn markdown_style(&self) -> MarkdownStyle {
        let radius = match self.style {
            StyleKind::Soft => 10.0,
            StyleKind::Pixel => 0.0,
        };
        MarkdownStyle::neutral(self.is_night)
            .text(self.ink)
            .muted(self.muted)
            .link_underline(self.accent)
            .inline_code_bg(self.wash)
            .inline_code_text(self.accent)
            .code_block(self.wash, self.line)
            .code_block_radius(radius)
    }

    /// App wordmark typography (Jersey 10 on Picnic Pixel, Pixelify Sans on other Pixel EN,
    /// snapped 24px Fusion Pixel on Pixel zh-CN, bold Sans on Soft).
    pub const fn font_wordmark(&self, locale: Locale) -> TextStyle {
        match (self.style, locale, self.pixel_font_flavor) {
            (StyleKind::Pixel, Locale::En, PixelFontFlavor::Picnic) => {
                TextStyle::new(36.0, 400.0).family(FAMILY_JERSEY10)
            }
            (StyleKind::Pixel, Locale::En, _) => {
                TextStyle::new(28.0, 600.0).family(FAMILY_PIXELIFY)
            }
            (StyleKind::Pixel, Locale::Zh, _) => {
                TextStyle::new(24.0, 400.0).family(FAMILY_PIXEL_ZH)
            }
            (StyleKind::Soft, _, _) => TextStyle::new(25.0, 700.0).family(FAMILY_SANS),
        }
    }

    /// Section / card heading typography.
    pub const fn font_heading(&self, locale: Locale, size: f32) -> TextStyle {
        match (self.style, locale) {
            (StyleKind::Pixel, Locale::En) => TextStyle::new(size, 600.0).family(FAMILY_PIXELIFY),
            // Fusion Pixel 12px Prop snaps cleanly to 12/24px steps without synthetic bold
            // (matching `assets/web/pixel.css`: h2 = 24px, h3/labels = 12px).
            (StyleKind::Pixel, Locale::Zh) => {
                let snapped = if size >= 16.5 { 24.0 } else { 12.0 };
                TextStyle::new(snapped, 400.0).family(FAMILY_PIXEL_ZH)
            }
            (StyleKind::Soft, _) => TextStyle::new(size, 600.0).family(FAMILY_SANS),
        }
    }

    /// Small uppercase eyebrow / weather tile label typography (Silkscreen on Grass Block Pixel).
    pub const fn font_eyebrow(&self, locale: Locale) -> TextStyle {
        match (self.style, locale, self.pixel_font_flavor) {
            (StyleKind::Pixel, Locale::En, PixelFontFlavor::GrassBlock) => {
                TextStyle::new(11.0, 400.0).family(FAMILY_SILKSCREEN)
            }
            (StyleKind::Pixel, Locale::En, _) => {
                TextStyle::new(12.0, 600.0).family(FAMILY_PIXELIFY)
            }
            (StyleKind::Pixel, Locale::Zh, _) => {
                TextStyle::new(12.0, 400.0).family(FAMILY_PIXEL_ZH)
            }
            (StyleKind::Soft, _, _) => TextStyle::new(11.5, 600.0).family(FAMILY_SANS),
        }
    }

    /// Editorial subtitle typography (Lora italic on Soft EN, crisp Sans/Pixel otherwise).
    pub const fn font_subtitle(&self, locale: Locale) -> TextStyle {
        match (self.style, locale) {
            (StyleKind::Soft, Locale::En) => {
                TextStyle::new(15.0, 400.0).italic().family(FAMILY_LORA)
            }
            (StyleKind::Pixel, Locale::En) => TextStyle::new(14.0, 400.0).family(FAMILY_PIXELIFY),
            (StyleKind::Pixel, Locale::Zh) => TextStyle::new(12.0, 400.0).family(FAMILY_PIXEL_ZH),
            (StyleKind::Soft, Locale::Zh) => TextStyle::new(14.0, 400.0).family(FAMILY_SANS),
        }
    }

    /// Interactive button / segmented tab label typography.
    pub const fn font_button(&self, locale: Locale, compact: bool) -> TextStyle {
        match (self.style, locale) {
            (StyleKind::Pixel, Locale::En) => {
                TextStyle::new(if compact { 13.0 } else { 15.0 }, 600.0).family(FAMILY_PIXELIFY)
            }
            (StyleKind::Pixel, Locale::Zh) => TextStyle::new(12.0, 400.0).family(FAMILY_PIXEL_ZH),
            (StyleKind::Soft, _) => {
                TextStyle::new(if compact { 13.0 } else { 14.0 }, 600.0).family(FAMILY_SANS)
            }
        }
    }

    /// Readable body copy (always system/sans for sustained reading comfort).
    pub const fn font_body(&self) -> TextStyle {
        TextStyle::new(14.5, 400.0).family(FAMILY_SANS)
    }

    /// Emphasized body copy / card item title.
    pub const fn font_body_strong(&self) -> TextStyle {
        TextStyle::new(14.5, 600.0).family(FAMILY_SANS)
    }

    /// Secondary metadata caption.
    pub const fn font_caption(&self) -> TextStyle {
        TextStyle::new(12.5, 500.0).family(FAMILY_SANS)
    }

    /// Compact pill / badge text.
    pub const fn font_badge(&self, locale: Locale) -> TextStyle {
        match (self.style, locale, self.pixel_font_flavor) {
            (StyleKind::Pixel, Locale::En, PixelFontFlavor::GrassBlock) => {
                TextStyle::new(10.5, 400.0).family(FAMILY_SILKSCREEN)
            }
            (StyleKind::Pixel, Locale::En, _) => {
                TextStyle::new(12.0, 600.0).family(FAMILY_PIXELIFY)
            }
            (StyleKind::Pixel, Locale::Zh, _) => {
                TextStyle::new(12.0, 400.0).family(FAMILY_PIXEL_ZH)
            }
            (StyleKind::Soft, _, _) => TextStyle::new(11.5, 600.0).family(FAMILY_SANS),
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

    #[test]
    fn all_12_palettes_have_wcag_aa_contrast_and_distinct_tokens() {
        let mut day_surfaces = HashSet::new();
        let mut night_surfaces = HashSet::new();

        for style in StyleKind::ALL {
            for day in DayScheme::ALL {
                let t = Theme::resolve(style, day, NightScheme::Starry, false);
                assert!(!t.is_night);
                let ink_ratio = contrast_ratio(t.ink, t.surface);
                let accent_ratio = contrast_ratio(t.accent_ink, t.accent);
                let btn_ratio = contrast_ratio(t.button_ink, t.button_fill);
                let danger_ratio = contrast_ratio(t.danger_ink, t.danger);
                assert!(
                    ink_ratio >= 4.5,
                    "day {day:?} ({style:?}) ink vs surface contrast too low: {ink_ratio:.2}"
                );
                assert!(
                    accent_ratio >= 4.5,
                    "day {day:?} ({style:?}) accent_ink vs accent contrast too low: {accent_ratio:.2}"
                );
                assert!(
                    btn_ratio >= 4.5,
                    "day {day:?} ({style:?}) button_ink vs button_fill contrast too low: {btn_ratio:.2}"
                );
                assert!(
                    danger_ratio >= 4.5,
                    "day {day:?} ({style:?}) danger_ink vs danger contrast too low: {danger_ratio:.2}"
                );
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
                let ink_ratio = contrast_ratio(t.ink, t.surface);
                let accent_ratio = contrast_ratio(t.accent_ink, t.accent);
                let btn_ratio = contrast_ratio(t.button_ink, t.button_fill);
                let danger_ratio = contrast_ratio(t.danger_ink, t.danger);
                assert!(
                    ink_ratio >= 4.5,
                    "night {night:?} ({style:?}) ink vs surface contrast too low: {ink_ratio:.2}"
                );
                assert!(
                    accent_ratio >= 4.5,
                    "night {night:?} ({style:?}) accent_ink vs accent contrast too low: {accent_ratio:.2}"
                );
                assert!(
                    btn_ratio >= 4.5,
                    "night {night:?} ({style:?}) button_ink vs button_fill contrast too low: {btn_ratio:.2}"
                );
                assert!(
                    danger_ratio >= 4.5,
                    "night {night:?} ({style:?}) danger_ink vs danger contrast too low: {danger_ratio:.2}"
                );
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
