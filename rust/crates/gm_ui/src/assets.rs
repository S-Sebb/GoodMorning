//! Unified GoodMorning asset & font registry (`gm_ui::assets`).
//!
//! Manages:
//! - GoodMorning's 6 WOFF2 fonts (`ebgaramond-regular`, `lora-italic`, `pixelify-sans`,
//!   `silkscreen`, `jersey-10`, and lazy CJK `fusion-pixel-zh` via `App::font_url_for` on `wasm32`,
//!   or embedded under `embedded-assets` for hermetic headless tests & gallery renders),
//! - 54-frame APNG desk scenes using native `StreamMotion` (`16 MiB` streaming threshold) and
//!   pure-Rust `load_scaled_with_limits` (`256 MiB` eager budget) on `wasm32`,
//! - All 4 cropped smiling secretary close-up portraits (`SecretaryAvatar`),
//! - All 17 `desk-*.svg` kawaii icons (`DeskIcon`),
//! - All 13 `gen-*.png` kawaii pixel-art icons (`GenIcon`, sampled with `ImageFilter::Nearest`),
//! - All 5 `todo-*.svg` task type icons (`TodoIcon`),
//! - All 13 atmospheric scenery SVGs & WebPs (`SceneArt`),
//! - Explicit `ImageFilter::Nearest` (pixel art, portraits & icons) vs `ImageFilter::Linear`
//!   (smooth cloud backdrops & user photographic avatars).

use std::collections::HashMap;
use std::ops::RangeInclusive;
use std::sync::{Arc, OnceLock, RwLock};

use rune::{
    AnimationControl, App, AppSpec, El, Image, ImageCache, ImageFilter, ImageLimits, Pixels,
    SurfaceFit, el,
};

use crate::theme::FONT_FAMILIES;

/// Unicode ranges triggering on-demand `fusion-pixel-zh.woff2` loading on `wasm32`
/// (CJK symbols, ideographs, and fullwidth punctuation only, leaving Latin curly quotes/dashes
/// to proportional sans/serif fonts).
pub const CJK_FONT_RANGES: &[RangeInclusive<u32>] =
    &[0x3000..=0x303F, 0x4E00..=0x9FFF, 0xFF00..=0xFFEF];

/// Relative web asset paths for GoodMorning's WOFF2 fonts (under `/fonts/`).
pub mod font_paths {
    pub const EB_GARAMOND_REGULAR: &str = "fonts/ebgaramond-regular.woff2";
    pub const LORA_ITALIC: &str = "fonts/lora-italic.woff2";
    pub const PIXELIFY_SANS: &str = "fonts/pixelify-sans.woff2";
    pub const SILKSCREEN: &str = "fonts/silkscreen.woff2";
    pub const JERSEY_10: &str = "fonts/jersey-10.woff2";
    pub const FUSION_PIXEL_ZH: &str = "fonts/fusion-pixel-zh.woff2";
}

/// Embedded WOFF2 fonts and GoodMorning visual assets for hermetic headless tests and gallery
/// builds (`embedded-assets` feature).
#[cfg(feature = "embedded-assets")]
pub mod bundled {
    pub const FONT_EB_GARAMOND_REGULAR: &[u8] =
        include_bytes!("../../../../assets/web/fonts/ebgaramond-regular.woff2");
    pub const FONT_LORA_ITALIC: &[u8] =
        include_bytes!("../../../../assets/web/fonts/lora-italic.woff2");
    pub const FONT_PIXELIFY_SANS: &[u8] =
        include_bytes!("../../../../assets/web/fonts/pixelify-sans.woff2");
    pub const FONT_SILKSCREEN: &[u8] =
        include_bytes!("../../../../assets/web/fonts/silkscreen.woff2");
    pub const FONT_JERSEY_10: &[u8] =
        include_bytes!("../../../../assets/web/fonts/jersey-10.woff2");
    pub const FONT_FUSION_PIXEL_ZH: &[u8] =
        include_bytes!("../../../../assets/web/fonts/fusion-pixel-zh.woff2");

    pub const FONTS: &[&[u8]] = &[
        FONT_EB_GARAMOND_REGULAR,
        FONT_LORA_ITALIC,
        FONT_PIXELIFY_SANS,
        FONT_SILKSCREEN,
        FONT_JERSEY_10,
        FONT_FUSION_PIXEL_ZH,
    ];

    pub const DESK_APNG_DAY: &[u8] =
        include_bytes!("../../../../assets/web/desk-secretary-day-animated.png");
    pub const DESK_APNG_NIGHT: &[u8] =
        include_bytes!("../../../../assets/web/desk-secretary-animated.png");

    // 4 cropped smiling secretary portraits
    pub const PORTRAIT_F1: &[u8] =
        include_bytes!("../../../../assets/web/desk-secretary-profile.png");
    pub const PORTRAIT_F2: &[u8] =
        include_bytes!("../../../../assets/web/desk-secretary-f2-profile.png");
    pub const PORTRAIT_M1: &[u8] =
        include_bytes!("../../../../assets/web/desk-secretary-m1-profile.png");
    pub const PORTRAIT_M2: &[u8] =
        include_bytes!("../../../../assets/web/desk-secretary-m2-profile.png");

    // Person pixel icons
    pub const PIXEL_PERSON_WOMAN: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-person-woman.png");
    pub const PIXEL_PERSON_MAN: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-person-man.png");
    pub const PIXEL_PERSON_NEUTRAL: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-person-neutral.png");

    // All 17 kawaii desk-*.svg icons
    pub const SVG_DESK_MORNING: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-morning.svg");
    pub const SVG_DESK_EVENING: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-evening.svg");
    pub const SVG_DESK_SCHEDULE: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-schedule.svg");
    pub const SVG_DESK_SECRETARY: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-secretary.svg");
    pub const SVG_DESK_LETTERS: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-letters.svg");
    pub const SVG_DESK_IDEA: &[u8] = include_bytes!("../../../../assets/web/icons/desk-idea.svg");
    pub const SVG_DESK_GIFT: &[u8] = include_bytes!("../../../../assets/web/icons/desk-gift.svg");
    pub const SVG_DESK_HABIT: &[u8] = include_bytes!("../../../../assets/web/icons/desk-habit.svg");
    pub const SVG_DESK_DONE: &[u8] = include_bytes!("../../../../assets/web/icons/desk-done.svg");
    pub const SVG_DESK_STOCKS: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-stocks.svg");
    pub const SVG_DESK_TV: &[u8] = include_bytes!("../../../../assets/web/icons/desk-tv.svg");
    pub const SVG_DESK_TAG: &[u8] = include_bytes!("../../../../assets/web/icons/desk-tag.svg");
    pub const SVG_DESK_APPEARANCE: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-appearance.svg");
    pub const SVG_DESK_LANGUAGE: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-language.svg");
    pub const SVG_DESK_LOCATION: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-location.svg");
    pub const SVG_DESK_NOTIFICATIONS: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-notifications.svg");
    pub const SVG_DESK_PHONE: &[u8] = include_bytes!("../../../../assets/web/icons/desk-phone.svg");

    // All 13 kawaii pixel-art gen-*.png icons
    pub const GEN_WEATHER: &[u8] = include_bytes!("../../../../assets/web/icons/gen-weather.png");
    pub const GEN_NEWS: &[u8] = include_bytes!("../../../../assets/web/icons/gen-news.png");
    pub const GEN_SCHEDULE: &[u8] = include_bytes!("../../../../assets/web/icons/gen-schedule.png");
    pub const GEN_TASKS: &[u8] = include_bytes!("../../../../assets/web/icons/gen-tasks.png");
    pub const GEN_STOCKS: &[u8] = include_bytes!("../../../../assets/web/icons/gen-stocks.png");
    pub const GEN_ANIME: &[u8] = include_bytes!("../../../../assets/web/icons/gen-anime.png");
    pub const GEN_GAMES: &[u8] = include_bytes!("../../../../assets/web/icons/gen-games.png");
    pub const GEN_LETTER: &[u8] = include_bytes!("../../../../assets/web/icons/gen-letter.png");
    pub const GEN_TODAY: &[u8] = include_bytes!("../../../../assets/web/icons/gen-today.png");
    pub const GEN_ATTENTION: &[u8] =
        include_bytes!("../../../../assets/web/icons/gen-attention.png");
    pub const GEN_DESK_MORNING: &[u8] =
        include_bytes!("../../../../assets/web/icons/gen-desk-morning.png");
    pub const GEN_DESK_EVENING: &[u8] =
        include_bytes!("../../../../assets/web/icons/gen-desk-evening.png");
    pub const GEN_ACTIVITY_DESK: &[u8] =
        include_bytes!("../../../../assets/web/icons/gen-activity-desk.png");

    // All 5 todo-*.svg task type icons
    pub const SVG_TODO_DEADLINE: &[u8] =
        include_bytes!("../../../../assets/web/icons/todo-deadline.svg");
    pub const SVG_TODO_ONEOFF: &[u8] =
        include_bytes!("../../../../assets/web/icons/todo-oneoff.svg");
    pub const SVG_TODO_PREP: &[u8] = include_bytes!("../../../../assets/web/icons/todo-prep.svg");
    pub const SVG_TODO_PROJECT: &[u8] =
        include_bytes!("../../../../assets/web/icons/todo-project.svg");
    pub const SVG_TODO_ROUTINE: &[u8] =
        include_bytes!("../../../../assets/web/icons/todo-routine.svg");

    // All 13 atmospheric scenery SVGs & WebPs
    pub const SVG_MORNING_SKY: &[u8] = include_bytes!("../../../../assets/web/morning-sky.svg");
    pub const SVG_MORNING_SKY_BRIEFING: &[u8] =
        include_bytes!("../../../../assets/web/morning-sky-briefing.svg");
    pub const WEBP_MORNING_CLOUDS: &[u8] =
        include_bytes!("../../../../assets/web/morning-clouds.webp");
    pub const WEBP_MORNING_CLOUDS_CONT: &[u8] =
        include_bytes!("../../../../assets/web/morning-clouds-continuation.webp");
    pub const SVG_FIRST_LIGHT: &[u8] = include_bytes!("../../../../assets/web/first-light.svg");
    pub const SVG_STARRY_SKY: &[u8] = include_bytes!("../../../../assets/web/starry-sky.svg");
    pub const SVG_CITY_LIGHTS: &[u8] = include_bytes!("../../../../assets/web/city-lights.svg");
    pub const SVG_GRASS_BLOCK_DAY: &[u8] =
        include_bytes!("../../../../assets/web/grass-block-day.svg");
    pub const SVG_GRASS_BLOCK_NIGHT: &[u8] =
        include_bytes!("../../../../assets/web/grass-block-night.svg");
    pub const SVG_GRASS_BLOCK_STONE_DAY: &[u8] =
        include_bytes!("../../../../assets/web/grass-block-stone-day.svg");
    pub const SVG_GRASS_BLOCK_STONE_NIGHT: &[u8] =
        include_bytes!("../../../../assets/web/grass-block-stone-night.svg");
    pub const SVG_PICNIC_DAY: &[u8] = include_bytes!("../../../../assets/web/picnic-day.svg");
    pub const SVG_PICNIC_NIGHT: &[u8] = include_bytes!("../../../../assets/web/picnic-night.svg");
}

/// Applies GoodMorning's sans/mono family chain (and embedded WOFF2 fonts when enabled) onto an
/// [`AppSpec`].
pub fn apply_spec_fonts<S>(spec: &mut AppSpec<S>) {
    spec.families = FONT_FAMILIES;
    #[cfg(feature = "embedded-assets")]
    {
        spec.fonts = bundled::FONTS;
    }
    // Phase 4 (Android non-embedded APK): register WOFF2 fonts packaged under Android APK
    // `assets/fonts/` via `rune::android` asset extraction / `AppSpec::fonts` so `--no-default-features`
    // Android builds avoid duplicating font bytes inside `libgoodmorning_android.so`.
}

static ASSET_URL_MAP: OnceLock<RwLock<HashMap<String, String>>> = OnceLock::new();

fn asset_url_store() -> &'static RwLock<HashMap<String, String>> {
    ASSET_URL_MAP.get_or_init(|| RwLock::new(HashMap::new()))
}

/// Validates that a mapped static asset URL is a clean root-relative same-origin path
/// (e.g. `/assets/<sha256>/fonts/lora-italic.woff2` or `/rune-app/<hash>/media/...`).
pub fn is_safe_same_origin_asset_url(url: &str) -> bool {
    !url.is_empty()
        && url.starts_with('/')
        && !url.starts_with("//")
        && !url.contains("://")
        && !url.contains("..")
        && !url.contains('\\')
        && !url.bytes().any(|b| b <= 0x20 || b == 0x7f)
}

/// Registers content-hashed immutable URLs (e.g. from GoodMorning's `<meta name="gm-asset-urls">`
/// map) so fonts, icons, portraits, scenery, and pre-scaled APNGs resolve to immutable URLs on
/// web while falling back cleanly to `join_asset_prefix(base_prefix, rel)` when unmapped.
pub fn register_asset_urls(urls: HashMap<String, String>) {
    let mut sanitized = HashMap::with_capacity(urls.len());
    for (raw_key, raw_val) in urls {
        let key = raw_key.trim_start_matches('/').to_string();
        let val = raw_val.trim().to_string();
        if !key.is_empty() && is_safe_same_origin_asset_url(&val) {
            sanitized.insert(key, val);
        }
    }
    if let Ok(mut guard) = asset_url_store().write() {
        *guard = sanitized;
    }
}

/// Resolves a relative asset path `rel` against an optional explicit URL map, falling back to
/// [`join_asset_prefix`] when unmapped or unsafe.
pub fn resolve_asset_url_with_map(
    map: Option<&HashMap<String, String>>,
    base_prefix: &str,
    rel: &str,
) -> String {
    let key = rel.trim_start_matches('/');
    if let Some(m) = map
        && let Some(mapped) = m.get(key)
        && is_safe_same_origin_asset_url(mapped)
    {
        return mapped.clone();
    }
    join_asset_prefix(base_prefix, key)
}

/// Resolves a relative asset path `rel` through the registered immutable web asset URL map when
/// present, falling back to [`join_asset_prefix`].
pub fn resolve_asset_url(base_prefix: &str, rel: &str) -> String {
    let key = rel.trim_start_matches('/');
    if let Ok(guard) = asset_url_store().read()
        && let Some(mapped) = guard.get(key)
        && is_safe_same_origin_asset_url(mapped)
    {
        return mapped.clone();
    }
    join_asset_prefix(base_prefix, key)
}

/// Joins `base_prefix` with a relative asset path `rel`, preserving a root-relative `"/"`
/// prefix so nested web routes (like `/d/2026-10-13/gm` or `/letters/2026-10-12`) resolve
/// cleanly against the server root.
pub fn join_asset_prefix(base_prefix: &str, rel: &str) -> String {
    let rel = rel.trim_start_matches('/');
    if base_prefix.is_empty() {
        rel.to_string()
    } else if base_prefix == "/" {
        format!("/{rel}")
    } else {
        format!("{}/{rel}", base_prefix.trim_end_matches('/'))
    }
}

/// Registers first-frame WOFF2 font URLs on `wasm32` (when `embedded-assets` is disabled).
/// Only `ebgaramond-regular.woff2` and `lora-italic.woff2` load at startup; Pixel display faces
/// and `fusion-pixel-zh.woff2` are fetched strictly on demand via [`ensure_web_style_fonts`] when
/// Pixel style is active so Soft English sessions transfer 0 bytes of pixel/CJK fonts.
#[allow(unused_variables)]
pub fn configure_app_fonts<S: 'static>(app: App<S>, base_prefix: &str) -> App<S> {
    #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
    {
        app.font_url(&resolve_asset_url(
            base_prefix,
            font_paths::EB_GARAMOND_REGULAR,
        ))
        .font_url(&resolve_asset_url(base_prefix, font_paths::LORA_ITALIC))
    }
    #[cfg(not(all(target_arch = "wasm32", not(feature = "embedded-assets"))))]
    {
        app
    }
}

/// Fetches Pixel WOFF2 fonts (and `fusion-pixel-zh.woff2` for Pixel `zh-CN`) on demand on
/// `wasm32`. Safe no-op on native or when `is_pixel == false`.
#[allow(unused_variables)]
pub fn ensure_web_style_fonts(is_pixel: bool, is_zh: bool, base_prefix: &str) {
    #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
    if is_pixel {
        rune::web::font_url_now(&resolve_asset_url(base_prefix, font_paths::SILKSCREEN));
        rune::web::font_url_now(&resolve_asset_url(base_prefix, font_paths::JERSEY_10));
        rune::web::font_url_now(&resolve_asset_url(base_prefix, font_paths::PIXELIFY_SANS));
        if is_zh {
            rune::web::font_url_now(&resolve_asset_url(base_prefix, font_paths::FUSION_PIXEL_ZH));
        }
    }
}

/// Secretary desk avatar character variants matching `assets/web/desk-secretary-*.png`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum DeskVariant {
    #[default]
    Default,
    F2,
    M1,
    M2,
}

impl DeskVariant {
    /// Returns the relative asset path for the animated APNG desk scene.
    pub const fn animated_apng_path(self, is_night: bool) -> &'static str {
        match (self, is_night) {
            (Self::Default, false) => "desk-secretary-day-animated.png",
            (Self::Default, true) => "desk-secretary-animated.png",
            (Self::F2, false) => "desk-secretary-f2-day-animated.png",
            (Self::F2, true) => "desk-secretary-f2-animated.png",
            (Self::M1, false) => "desk-secretary-m1-day-animated.png",
            (Self::M1, true) => "desk-secretary-m1-animated.png",
            (Self::M2, false) => "desk-secretary-m2-day-animated.png",
            (Self::M2, true) => "desk-secretary-m2-animated.png",
        }
    }

    /// Returns the relative asset path for the static PNG desk scene.
    pub const fn static_png_path(self, is_night: bool) -> &'static str {
        match (self, is_night) {
            (Self::Default, false) => "desk-secretary-day.png",
            (Self::Default, true) => "desk-secretary.png",
            (Self::F2, false) => "desk-secretary-f2-day.png",
            (Self::F2, true) => "desk-secretary-f2.png",
            (Self::M1, false) => "desk-secretary-m1-day.png",
            (Self::M1, true) => "desk-secretary-m1.png",
            (Self::M2, false) => "desk-secretary-m2-day.png",
            (Self::M2, true) => "desk-secretary-m2.png",
        }
    }

    /// Converts a [`SecretaryAvatar`] into its matching [`DeskVariant`].
    pub const fn from_avatar(avatar: SecretaryAvatar) -> Self {
        match avatar {
            SecretaryAvatar::F1 => Self::Default,
            SecretaryAvatar::F2 => Self::F2,
            SecretaryAvatar::M1 => Self::M1,
            SecretaryAvatar::M2 => Self::M2,
        }
    }

    /// Converts this desk variant into its matching smiling close-up [`SecretaryAvatar`].
    pub const fn portrait(self) -> SecretaryAvatar {
        match self {
            Self::Default => SecretaryAvatar::F1,
            Self::F2 => SecretaryAvatar::F2,
            Self::M1 => SecretaryAvatar::M1,
            Self::M2 => SecretaryAvatar::M2,
        }
    }
}

/// All 4 cropped smiling close-up secretary portraits (`desk-secretary*-profile.png`) for
/// Chat headers, Quick Chat bubbles, and floating `Ask Secretary` pills.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SecretaryAvatar {
    #[default]
    F1,
    F2,
    M1,
    M2,
}

impl SecretaryAvatar {
    pub const ALL: [Self; 4] = [Self::F1, Self::F2, Self::M1, Self::M2];

    pub const fn path(self) -> &'static str {
        match self {
            Self::F1 => "desk-secretary-profile.png",
            Self::F2 => "desk-secretary-f2-profile.png",
            Self::M1 => "desk-secretary-m1-profile.png",
            Self::M2 => "desk-secretary-m2-profile.png",
        }
    }
}

impl From<DeskVariant> for SecretaryAvatar {
    fn from(variant: DeskVariant) -> Self {
        variant.portrait()
    }
}

/// Built-in crisp pixel-art person icons rendered with [`ImageFilter::Nearest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PixelIcon {
    PersonWoman,
    PersonMan,
    PersonNeutral,
}

impl PixelIcon {
    pub const ALL: [Self; 3] = [Self::PersonWoman, Self::PersonMan, Self::PersonNeutral];

    pub const fn path(self) -> &'static str {
        match self {
            Self::PersonWoman => "icons/desk-person-woman.png",
            Self::PersonMan => "icons/desk-person-man.png",
            Self::PersonNeutral => "icons/desk-person-neutral.png",
        }
    }
}

/// All 17 GoodMorning kawaii `desk-*.svg` icons rasterized through `rune-svg`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum DeskIcon {
    Morning,
    Evening,
    Schedule,
    Secretary,
    Letters,
    Idea,
    Gift,
    Habit,
    Done,
    Stocks,
    Tv,
    Tag,
    Appearance,
    Language,
    Location,
    Notifications,
    Phone,
}

impl DeskIcon {
    pub const ALL: [Self; 17] = [
        Self::Morning,
        Self::Evening,
        Self::Schedule,
        Self::Secretary,
        Self::Letters,
        Self::Idea,
        Self::Gift,
        Self::Habit,
        Self::Done,
        Self::Stocks,
        Self::Tv,
        Self::Tag,
        Self::Appearance,
        Self::Language,
        Self::Location,
        Self::Notifications,
        Self::Phone,
    ];

    pub const fn path(self) -> &'static str {
        match self {
            Self::Morning => "icons/desk-morning.svg",
            Self::Evening => "icons/desk-evening.svg",
            Self::Schedule => "icons/desk-schedule.svg",
            Self::Secretary => "icons/desk-secretary.svg",
            Self::Letters => "icons/desk-letters.svg",
            Self::Idea => "icons/desk-idea.svg",
            Self::Gift => "icons/desk-gift.svg",
            Self::Habit => "icons/desk-habit.svg",
            Self::Done => "icons/desk-done.svg",
            Self::Stocks => "icons/desk-stocks.svg",
            Self::Tv => "icons/desk-tv.svg",
            Self::Tag => "icons/desk-tag.svg",
            Self::Appearance => "icons/desk-appearance.svg",
            Self::Language => "icons/desk-language.svg",
            Self::Location => "icons/desk-location.svg",
            Self::Notifications => "icons/desk-notifications.svg",
            Self::Phone => "icons/desk-phone.svg",
        }
    }
}

/// All 13 GoodMorning kawaii pixel-art `gen-*.png` icons (rendered with [`ImageFilter::Nearest`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum GenIcon {
    Weather,
    News,
    Schedule,
    Tasks,
    Stocks,
    Anime,
    Games,
    Letter,
    Today,
    Attention,
    DeskMorning,
    DeskEvening,
    ActivityDesk,
}

impl GenIcon {
    pub const ALL: [Self; 13] = [
        Self::Weather,
        Self::News,
        Self::Schedule,
        Self::Tasks,
        Self::Stocks,
        Self::Anime,
        Self::Games,
        Self::Letter,
        Self::Today,
        Self::Attention,
        Self::DeskMorning,
        Self::DeskEvening,
        Self::ActivityDesk,
    ];

    pub const fn path(self) -> &'static str {
        match self {
            Self::Weather => "icons/gen-weather.png",
            Self::News => "icons/gen-news.png",
            Self::Schedule => "icons/gen-schedule.png",
            Self::Tasks => "icons/gen-tasks.png",
            Self::Stocks => "icons/gen-stocks.png",
            Self::Anime => "icons/gen-anime.png",
            Self::Games => "icons/gen-games.png",
            Self::Letter => "icons/gen-letter.png",
            Self::Today => "icons/gen-today.png",
            Self::Attention => "icons/gen-attention.png",
            Self::DeskMorning => "icons/gen-desk-morning.png",
            Self::DeskEvening => "icons/gen-desk-evening.png",
            Self::ActivityDesk => "icons/gen-activity-desk.png",
        }
    }
}

/// All 5 GoodMorning `todo-*.svg` task type icons rasterized through `rune-svg`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TodoIcon {
    Deadline,
    OneOff,
    Prep,
    Project,
    Routine,
}

impl TodoIcon {
    pub const ALL: [Self; 5] = [
        Self::Deadline,
        Self::OneOff,
        Self::Prep,
        Self::Project,
        Self::Routine,
    ];

    pub const fn path(self) -> &'static str {
        match self {
            Self::Deadline => "icons/todo-deadline.svg",
            Self::OneOff => "icons/todo-oneoff.svg",
            Self::Prep => "icons/todo-prep.svg",
            Self::Project => "icons/todo-project.svg",
            Self::Routine => "icons/todo-routine.svg",
        }
    }
}

/// All 13 atmospheric scene & backdrop assets (WebP + SVG) across GoodMorning's 12 color schemes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SceneArt {
    MorningSkySvg,
    MorningSkyBriefingSvg,
    MorningCloudsWebp,
    MorningCloudsContinuationWebp,
    FirstLightSvg,
    StarrySkySvg,
    CityLightsSvg,
    GrassBlockDaySvg,
    GrassBlockNightSvg,
    GrassBlockStoneDaySvg,
    GrassBlockStoneNightSvg,
    PicnicDaySvg,
    PicnicNightSvg,
}

impl SceneArt {
    pub const ALL: [Self; 13] = [
        Self::MorningSkySvg,
        Self::MorningSkyBriefingSvg,
        Self::MorningCloudsWebp,
        Self::MorningCloudsContinuationWebp,
        Self::FirstLightSvg,
        Self::StarrySkySvg,
        Self::CityLightsSvg,
        Self::GrassBlockDaySvg,
        Self::GrassBlockNightSvg,
        Self::GrassBlockStoneDaySvg,
        Self::GrassBlockStoneNightSvg,
        Self::PicnicDaySvg,
        Self::PicnicNightSvg,
    ];

    pub const fn path(self) -> &'static str {
        match self {
            Self::MorningSkySvg => "morning-sky.svg",
            Self::MorningSkyBriefingSvg => "morning-sky-briefing.svg",
            Self::MorningCloudsWebp => "morning-clouds.webp",
            Self::MorningCloudsContinuationWebp => "morning-clouds-continuation.webp",
            Self::FirstLightSvg => "first-light.svg",
            Self::StarrySkySvg => "starry-sky.svg",
            Self::CityLightsSvg => "city-lights.svg",
            Self::GrassBlockDaySvg => "grass-block-day.svg",
            Self::GrassBlockNightSvg => "grass-block-night.svg",
            Self::GrassBlockStoneDaySvg => "grass-block-stone-day.svg",
            Self::GrassBlockStoneNightSvg => "grass-block-stone-night.svg",
            Self::PicnicDaySvg => "picnic-day.svg",
            Self::PicnicNightSvg => "picnic-night.svg",
        }
    }

    /// Whether this scene artwork is pixel art that should use `ImageFilter::Nearest`.
    pub const fn is_pixel_art(self) -> bool {
        matches!(
            self,
            Self::GrassBlockDaySvg
                | Self::GrassBlockNightSvg
                | Self::GrassBlockStoneDaySvg
                | Self::GrassBlockStoneNightSvg
                | Self::PicnicDaySvg
                | Self::PicnicNightSvg
        )
    }
}

/// Native `StreamMotion` animation streaming limit (`16 MiB`, without unused CPU mipmaps since
/// [`animated_apng_el`] always renders with `ImageFilter::Nearest`), paired with `240×240` scaled
/// decoding under `embedded-assets` so GoodMorning's 54-frame desk APNGs stay strictly below the
/// streaming threshold (including Rune's conservative `16/3` bytes-per-pixel estimate) and decode
/// once into memory with near-zero playback CPU.
pub fn native_apng_limits() -> ImageLimits {
    ImageLimits::new()
        .with_stream_animations_over(16 * 1024 * 1024)
        .with_mips(false)
}

/// Scale target for embedded 54-frame desk APNGs (`120.0 × 2.0 = 240×240 px`).
///
/// Actual RGBA footprint without mipmaps (`with_mips(false)`) is `240 × 240 × 4 × 54 =
/// 12,441,600 B` (`11.87 MiB`). Rune's `eager_frame_bytes` budgets `w × h × 16 / 3` bytes per
/// frame even when `with_mips(false)` (`16,588,800 B` = `15.82 MiB` for 54 frames), so `240×240`
/// fits strictly inside [`native_apng_limits`]'s `16 MiB` limit and stays eager (`Motion::Eager`)
/// instead of falling back to continuous `StreamMotion` re-decoding. (At `256×256`, Rune's `16/3`
/// estimate is `18,874,350 B > 16 MiB`, which still triggers `Motion::Stream`.)
#[cfg(feature = "embedded-assets")]
pub(crate) const EMBEDDED_DESK_APNG_SIZE_PT: f32 = 120.0;
#[cfg(feature = "embedded-assets")]
pub(crate) const EMBEDDED_DESK_APNG_SCALE: f32 = 2.0;
#[cfg(all(test, feature = "embedded-assets"))]
pub(crate) const EMBEDDED_DESK_APNG_SIDE_PX: u32 = 240;
#[cfg(all(test, feature = "embedded-assets"))]
pub(crate) const EMBEDDED_DESK_APNG_FRAMES: u32 = 54;

#[cfg(any(
    feature = "embedded-assets",
    all(target_arch = "wasm32", not(feature = "embedded-assets"))
))]
type LazyAssetSlot = std::cell::OnceCell<Image>;

/// Lazy on-demand GoodMorning asset registry backed by Rune's [`ImageCache`] for `embedded-assets`
/// builds (including Android and desktop tests/galleries).
///
/// Every APNG, portrait, icon, and scenery asset is populated lazily on first access
/// (`OnceCell<Image>`) so startup decodes zero unused secretary avatars, icons, or inactive theme
/// backdrops.
#[cfg(feature = "embedded-assets")]
pub struct AssetRegistry {
    pub cache: ImageCache,
    pub desk_anim: AnimationControl,
    desk_apng_day: LazyAssetSlot,
    desk_apng_night: LazyAssetSlot,

    // 4 cropped smiling secretary portraits (full-res + smooth pre-scaled small mips for 28–48pt)
    portrait_f1: LazyAssetSlot,
    portrait_f2: LazyAssetSlot,
    portrait_m1: LazyAssetSlot,
    portrait_m2: LazyAssetSlot,
    portrait_f1_sm: LazyAssetSlot,
    portrait_f2_sm: LazyAssetSlot,
    portrait_m1_sm: LazyAssetSlot,
    portrait_m2_sm: LazyAssetSlot,

    // Person pixel icons
    person_woman: LazyAssetSlot,
    person_man: LazyAssetSlot,
    person_neutral: LazyAssetSlot,

    // All 17 desk-*.svg kawaii icons
    icon_morning: LazyAssetSlot,
    icon_evening: LazyAssetSlot,
    icon_schedule: LazyAssetSlot,
    icon_secretary: LazyAssetSlot,
    icon_letters: LazyAssetSlot,
    icon_idea: LazyAssetSlot,
    icon_gift: LazyAssetSlot,
    icon_habit: LazyAssetSlot,
    icon_done: LazyAssetSlot,
    icon_stocks: LazyAssetSlot,
    icon_tv: LazyAssetSlot,
    icon_tag: LazyAssetSlot,
    icon_appearance: LazyAssetSlot,
    icon_language: LazyAssetSlot,
    icon_location: LazyAssetSlot,
    icon_notifications: LazyAssetSlot,
    icon_phone: LazyAssetSlot,

    // All 13 gen-*.png kawaii pixel-art icons
    gen_weather: LazyAssetSlot,
    gen_news: LazyAssetSlot,
    gen_schedule: LazyAssetSlot,
    gen_tasks: LazyAssetSlot,
    gen_stocks: LazyAssetSlot,
    gen_anime: LazyAssetSlot,
    gen_games: LazyAssetSlot,
    gen_letter: LazyAssetSlot,
    gen_today: LazyAssetSlot,
    gen_attention: LazyAssetSlot,
    gen_desk_morning: LazyAssetSlot,
    gen_desk_evening: LazyAssetSlot,
    gen_activity_desk: LazyAssetSlot,

    // All 5 todo-*.svg task type icons
    todo_deadline: LazyAssetSlot,
    todo_oneoff: LazyAssetSlot,
    todo_prep: LazyAssetSlot,
    todo_project: LazyAssetSlot,
    todo_routine: LazyAssetSlot,

    // All 13 scenery assets
    scene_morning_sky: LazyAssetSlot,
    scene_morning_sky_briefing: LazyAssetSlot,
    morning_clouds: LazyAssetSlot,
    morning_clouds_continuation: LazyAssetSlot,
    scene_first_light: LazyAssetSlot,
    scene_starry: LazyAssetSlot,
    scene_city_lights: LazyAssetSlot,
    scene_grass_block_day: LazyAssetSlot,
    scene_grass_block_night: LazyAssetSlot,
    scene_grass_block_stone_day: LazyAssetSlot,
    scene_grass_block_stone_night: LazyAssetSlot,
    scene_picnic_day: LazyAssetSlot,
    scene_picnic_night: LazyAssetSlot,
}

/// Unified GoodMorning asset registry backed by Rune's [`ImageCache`] for native non-embedded
/// builds loading files from disk.
#[cfg(all(not(target_arch = "wasm32"), not(feature = "embedded-assets")))]
pub struct AssetRegistry {
    pub cache: ImageCache,
    pub desk_anim: AnimationControl,
    pub desk_apng_day: Option<Image>,
    pub desk_apng_night: Option<Image>,

    // 4 cropped smiling secretary portraits (full-res + smooth pre-scaled small mips for 28–48pt)
    pub portrait_f1: Image,
    pub portrait_f2: Image,
    pub portrait_m1: Image,
    pub portrait_m2: Image,
    pub portrait_f1_sm: Image,
    pub portrait_f2_sm: Image,
    pub portrait_m1_sm: Image,
    pub portrait_m2_sm: Image,

    // Person pixel icons
    pub person_woman: Image,
    pub person_man: Image,
    pub person_neutral: Image,

    // All 17 desk-*.svg kawaii icons
    pub icon_morning: Image,
    pub icon_evening: Image,
    pub icon_schedule: Image,
    pub icon_secretary: Image,
    pub icon_letters: Image,
    pub icon_idea: Image,
    pub icon_gift: Image,
    pub icon_habit: Image,
    pub icon_done: Image,
    pub icon_stocks: Image,
    pub icon_tv: Image,
    pub icon_tag: Image,
    pub icon_appearance: Image,
    pub icon_language: Image,
    pub icon_location: Image,
    pub icon_notifications: Image,
    pub icon_phone: Image,

    // All 13 gen-*.png kawaii pixel-art icons
    pub gen_weather: Image,
    pub gen_news: Image,
    pub gen_schedule: Image,
    pub gen_tasks: Image,
    pub gen_stocks: Image,
    pub gen_anime: Image,
    pub gen_games: Image,
    pub gen_letter: Image,
    pub gen_today: Image,
    pub gen_attention: Image,
    pub gen_desk_morning: Image,
    pub gen_desk_evening: Image,
    pub gen_activity_desk: Image,

    // All 5 todo-*.svg task type icons
    pub todo_deadline: Image,
    pub todo_oneoff: Image,
    pub todo_prep: Image,
    pub todo_project: Image,
    pub todo_routine: Image,

    // All 13 scenery assets
    pub scene_morning_sky: Image,
    pub scene_morning_sky_briefing: Image,
    pub morning_clouds: Image,
    pub morning_clouds_continuation: Image,
    pub scene_first_light: Image,
    pub scene_starry: Image,
    pub scene_city_lights: Image,
    pub scene_grass_block_day: Image,
    pub scene_grass_block_night: Image,
    pub scene_grass_block_stone_day: Image,
    pub scene_grass_block_stone_night: Image,
    pub scene_picnic_day: Image,
    pub scene_picnic_night: Image,
}

/// Lazy on-demand `wasm32` GoodMorning asset registry backed by Rune's [`ImageCache`].
#[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
pub struct AssetRegistry {
    pub cache: ImageCache,
    pub desk_anim: AnimationControl,
    pub desk_apng_day: Option<Image>,
    pub desk_apng_night: Option<Image>,
    base_prefix: String,

    desk_static_f1_day: LazyAssetSlot,
    desk_static_f1_night: LazyAssetSlot,
    desk_static_f2_day: LazyAssetSlot,
    desk_static_f2_night: LazyAssetSlot,
    desk_static_m1_day: LazyAssetSlot,
    desk_static_m1_night: LazyAssetSlot,
    desk_static_m2_day: LazyAssetSlot,
    desk_static_m2_night: LazyAssetSlot,

    portrait_f1: LazyAssetSlot,
    portrait_f2: LazyAssetSlot,
    portrait_m1: LazyAssetSlot,
    portrait_m2: LazyAssetSlot,
    portrait_f1_sm: LazyAssetSlot,
    portrait_f2_sm: LazyAssetSlot,
    portrait_m1_sm: LazyAssetSlot,
    portrait_m2_sm: LazyAssetSlot,

    person_woman: LazyAssetSlot,
    person_man: LazyAssetSlot,
    person_neutral: LazyAssetSlot,

    icon_morning: LazyAssetSlot,
    icon_evening: LazyAssetSlot,
    icon_schedule: LazyAssetSlot,
    icon_secretary: LazyAssetSlot,
    icon_letters: LazyAssetSlot,
    icon_idea: LazyAssetSlot,
    icon_gift: LazyAssetSlot,
    icon_habit: LazyAssetSlot,
    icon_done: LazyAssetSlot,
    icon_stocks: LazyAssetSlot,
    icon_tv: LazyAssetSlot,
    icon_tag: LazyAssetSlot,
    icon_appearance: LazyAssetSlot,
    icon_language: LazyAssetSlot,
    icon_location: LazyAssetSlot,
    icon_notifications: LazyAssetSlot,
    icon_phone: LazyAssetSlot,

    gen_weather: LazyAssetSlot,
    gen_news: LazyAssetSlot,
    gen_schedule: LazyAssetSlot,
    gen_tasks: LazyAssetSlot,
    gen_stocks: LazyAssetSlot,
    gen_anime: LazyAssetSlot,
    gen_games: LazyAssetSlot,
    gen_letter: LazyAssetSlot,
    gen_today: LazyAssetSlot,
    gen_attention: LazyAssetSlot,
    gen_desk_morning: LazyAssetSlot,
    gen_desk_evening: LazyAssetSlot,
    gen_activity_desk: LazyAssetSlot,

    todo_deadline: LazyAssetSlot,
    todo_oneoff: LazyAssetSlot,
    todo_prep: LazyAssetSlot,
    todo_project: LazyAssetSlot,
    todo_routine: LazyAssetSlot,

    scene_morning_sky: LazyAssetSlot,
    scene_morning_sky_briefing: LazyAssetSlot,
    morning_clouds: LazyAssetSlot,
    morning_clouds_continuation: LazyAssetSlot,
    scene_first_light: LazyAssetSlot,
    scene_starry: LazyAssetSlot,
    scene_city_lights: LazyAssetSlot,
    scene_grass_block_day: LazyAssetSlot,
    scene_grass_block_night: LazyAssetSlot,
    scene_grass_block_stone_day: LazyAssetSlot,
    scene_grass_block_stone_night: LazyAssetSlot,
    scene_picnic_day: LazyAssetSlot,
    scene_picnic_night: LazyAssetSlot,
}

impl AssetRegistry {
    /// Creates the registry using embedded bytes (when `embedded-assets` is enabled) or
    /// relative asset paths under `base_prefix` (e.g. `"assets"` or `""`).
    #[allow(unused_variables)]
    pub fn load(waker: Arc<dyn Fn() + Send + Sync>, base_prefix: &str) -> Self {
        let cache = ImageCache::new(waker);
        let desk_anim = AnimationControl::new();

        #[cfg(feature = "embedded-assets")]
        {
            Self {
                cache,
                desk_anim,
                desk_apng_day: LazyAssetSlot::new(),
                desk_apng_night: LazyAssetSlot::new(),
                portrait_f1: LazyAssetSlot::new(),
                portrait_f2: LazyAssetSlot::new(),
                portrait_m1: LazyAssetSlot::new(),
                portrait_m2: LazyAssetSlot::new(),
                portrait_f1_sm: LazyAssetSlot::new(),
                portrait_f2_sm: LazyAssetSlot::new(),
                portrait_m1_sm: LazyAssetSlot::new(),
                portrait_m2_sm: LazyAssetSlot::new(),
                person_woman: LazyAssetSlot::new(),
                person_man: LazyAssetSlot::new(),
                person_neutral: LazyAssetSlot::new(),
                icon_morning: LazyAssetSlot::new(),
                icon_evening: LazyAssetSlot::new(),
                icon_schedule: LazyAssetSlot::new(),
                icon_secretary: LazyAssetSlot::new(),
                icon_letters: LazyAssetSlot::new(),
                icon_idea: LazyAssetSlot::new(),
                icon_gift: LazyAssetSlot::new(),
                icon_habit: LazyAssetSlot::new(),
                icon_done: LazyAssetSlot::new(),
                icon_stocks: LazyAssetSlot::new(),
                icon_tv: LazyAssetSlot::new(),
                icon_tag: LazyAssetSlot::new(),
                icon_appearance: LazyAssetSlot::new(),
                icon_language: LazyAssetSlot::new(),
                icon_location: LazyAssetSlot::new(),
                icon_notifications: LazyAssetSlot::new(),
                icon_phone: LazyAssetSlot::new(),
                gen_weather: LazyAssetSlot::new(),
                gen_news: LazyAssetSlot::new(),
                gen_schedule: LazyAssetSlot::new(),
                gen_tasks: LazyAssetSlot::new(),
                gen_stocks: LazyAssetSlot::new(),
                gen_anime: LazyAssetSlot::new(),
                gen_games: LazyAssetSlot::new(),
                gen_letter: LazyAssetSlot::new(),
                gen_today: LazyAssetSlot::new(),
                gen_attention: LazyAssetSlot::new(),
                gen_desk_morning: LazyAssetSlot::new(),
                gen_desk_evening: LazyAssetSlot::new(),
                gen_activity_desk: LazyAssetSlot::new(),
                todo_deadline: LazyAssetSlot::new(),
                todo_oneoff: LazyAssetSlot::new(),
                todo_prep: LazyAssetSlot::new(),
                todo_project: LazyAssetSlot::new(),
                todo_routine: LazyAssetSlot::new(),
                scene_morning_sky: LazyAssetSlot::new(),
                scene_morning_sky_briefing: LazyAssetSlot::new(),
                morning_clouds: LazyAssetSlot::new(),
                morning_clouds_continuation: LazyAssetSlot::new(),
                scene_first_light: LazyAssetSlot::new(),
                scene_starry: LazyAssetSlot::new(),
                scene_city_lights: LazyAssetSlot::new(),
                scene_grass_block_day: LazyAssetSlot::new(),
                scene_grass_block_night: LazyAssetSlot::new(),
                scene_grass_block_stone_day: LazyAssetSlot::new(),
                scene_grass_block_stone_night: LazyAssetSlot::new(),
                scene_picnic_day: LazyAssetSlot::new(),
                scene_picnic_night: LazyAssetSlot::new(),
            }
        }

        #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
        {
            Self {
                cache,
                desk_anim,
                desk_apng_day: None,
                desk_apng_night: None,
                base_prefix: base_prefix.to_string(),
                desk_static_f1_day: LazyAssetSlot::new(),
                desk_static_f1_night: LazyAssetSlot::new(),
                desk_static_f2_day: LazyAssetSlot::new(),
                desk_static_f2_night: LazyAssetSlot::new(),
                desk_static_m1_day: LazyAssetSlot::new(),
                desk_static_m1_night: LazyAssetSlot::new(),
                desk_static_m2_day: LazyAssetSlot::new(),
                desk_static_m2_night: LazyAssetSlot::new(),
                portrait_f1: LazyAssetSlot::new(),
                portrait_f2: LazyAssetSlot::new(),
                portrait_m1: LazyAssetSlot::new(),
                portrait_m2: LazyAssetSlot::new(),
                portrait_f1_sm: LazyAssetSlot::new(),
                portrait_f2_sm: LazyAssetSlot::new(),
                portrait_m1_sm: LazyAssetSlot::new(),
                portrait_m2_sm: LazyAssetSlot::new(),
                person_woman: LazyAssetSlot::new(),
                person_man: LazyAssetSlot::new(),
                person_neutral: LazyAssetSlot::new(),
                icon_morning: LazyAssetSlot::new(),
                icon_evening: LazyAssetSlot::new(),
                icon_schedule: LazyAssetSlot::new(),
                icon_secretary: LazyAssetSlot::new(),
                icon_letters: LazyAssetSlot::new(),
                icon_idea: LazyAssetSlot::new(),
                icon_gift: LazyAssetSlot::new(),
                icon_habit: LazyAssetSlot::new(),
                icon_done: LazyAssetSlot::new(),
                icon_stocks: LazyAssetSlot::new(),
                icon_tv: LazyAssetSlot::new(),
                icon_tag: LazyAssetSlot::new(),
                icon_appearance: LazyAssetSlot::new(),
                icon_language: LazyAssetSlot::new(),
                icon_location: LazyAssetSlot::new(),
                icon_notifications: LazyAssetSlot::new(),
                icon_phone: LazyAssetSlot::new(),
                gen_weather: LazyAssetSlot::new(),
                gen_news: LazyAssetSlot::new(),
                gen_schedule: LazyAssetSlot::new(),
                gen_tasks: LazyAssetSlot::new(),
                gen_stocks: LazyAssetSlot::new(),
                gen_anime: LazyAssetSlot::new(),
                gen_games: LazyAssetSlot::new(),
                gen_letter: LazyAssetSlot::new(),
                gen_today: LazyAssetSlot::new(),
                gen_attention: LazyAssetSlot::new(),
                gen_desk_morning: LazyAssetSlot::new(),
                gen_desk_evening: LazyAssetSlot::new(),
                gen_activity_desk: LazyAssetSlot::new(),
                todo_deadline: LazyAssetSlot::new(),
                todo_oneoff: LazyAssetSlot::new(),
                todo_prep: LazyAssetSlot::new(),
                todo_project: LazyAssetSlot::new(),
                todo_routine: LazyAssetSlot::new(),
                scene_morning_sky: LazyAssetSlot::new(),
                scene_morning_sky_briefing: LazyAssetSlot::new(),
                morning_clouds: LazyAssetSlot::new(),
                morning_clouds_continuation: LazyAssetSlot::new(),
                scene_first_light: LazyAssetSlot::new(),
                scene_starry: LazyAssetSlot::new(),
                scene_city_lights: LazyAssetSlot::new(),
                scene_grass_block_day: LazyAssetSlot::new(),
                scene_grass_block_night: LazyAssetSlot::new(),
                scene_grass_block_stone_day: LazyAssetSlot::new(),
                scene_grass_block_stone_night: LazyAssetSlot::new(),
                scene_picnic_day: LazyAssetSlot::new(),
                scene_picnic_night: LazyAssetSlot::new(),
            }
        }

        #[cfg(all(not(target_arch = "wasm32"), not(feature = "embedded-assets")))]
        {
            let path = |rel: &str| join_asset_prefix(base_prefix, rel);
            let limits = native_apng_limits();
            let desk_apng_day = Some(cache.file_with_limits(
                path(DeskVariant::Default.animated_apng_path(false)),
                168.0,
                2.0,
                limits,
            ));
            let desk_apng_night = Some(cache.file_with_limits(
                path(DeskVariant::Default.animated_apng_path(true)),
                168.0,
                2.0,
                limits,
            ));

            Self {
                desk_apng_day,
                desk_apng_night,
                portrait_f1: cache.file(path(SecretaryAvatar::F1.path()), 96.0, 2.0),
                portrait_f2: cache.file(path(SecretaryAvatar::F2.path()), 96.0, 2.0),
                portrait_m1: cache.file(path(SecretaryAvatar::M1.path()), 96.0, 2.0),
                portrait_m2: cache.file(path(SecretaryAvatar::M2.path()), 96.0, 2.0),
                portrait_f1_sm: cache.file(path(SecretaryAvatar::F1.path()), 44.0, 2.0),
                portrait_f2_sm: cache.file(path(SecretaryAvatar::F2.path()), 44.0, 2.0),
                portrait_m1_sm: cache.file(path(SecretaryAvatar::M1.path()), 44.0, 2.0),
                portrait_m2_sm: cache.file(path(SecretaryAvatar::M2.path()), 44.0, 2.0),
                person_woman: cache.file(path(PixelIcon::PersonWoman.path()), 48.0, 2.0),
                person_man: cache.file(path(PixelIcon::PersonMan.path()), 48.0, 2.0),
                person_neutral: cache.file(path(PixelIcon::PersonNeutral.path()), 48.0, 2.0),
                icon_morning: cache.file(path(DeskIcon::Morning.path()), 32.0, 2.0),
                icon_evening: cache.file(path(DeskIcon::Evening.path()), 32.0, 2.0),
                icon_schedule: cache.file(path(DeskIcon::Schedule.path()), 32.0, 2.0),
                icon_secretary: cache.file(path(DeskIcon::Secretary.path()), 32.0, 2.0),
                icon_letters: cache.file(path(DeskIcon::Letters.path()), 32.0, 2.0),
                icon_idea: cache.file(path(DeskIcon::Idea.path()), 32.0, 2.0),
                icon_gift: cache.file(path(DeskIcon::Gift.path()), 32.0, 2.0),
                icon_habit: cache.file(path(DeskIcon::Habit.path()), 32.0, 2.0),
                icon_done: cache.file(path(DeskIcon::Done.path()), 32.0, 2.0),
                icon_stocks: cache.file(path(DeskIcon::Stocks.path()), 32.0, 2.0),
                icon_tv: cache.file(path(DeskIcon::Tv.path()), 32.0, 2.0),
                icon_tag: cache.file(path(DeskIcon::Tag.path()), 32.0, 2.0),
                icon_appearance: cache.file(path(DeskIcon::Appearance.path()), 32.0, 2.0),
                icon_language: cache.file(path(DeskIcon::Language.path()), 32.0, 2.0),
                icon_location: cache.file(path(DeskIcon::Location.path()), 32.0, 2.0),
                icon_notifications: cache.file(path(DeskIcon::Notifications.path()), 32.0, 2.0),
                icon_phone: cache.file(path(DeskIcon::Phone.path()), 32.0, 2.0),
                gen_weather: cache.file(path(GenIcon::Weather.path()), 48.0, 2.0),
                gen_news: cache.file(path(GenIcon::News.path()), 48.0, 2.0),
                gen_schedule: cache.file(path(GenIcon::Schedule.path()), 48.0, 2.0),
                gen_tasks: cache.file(path(GenIcon::Tasks.path()), 48.0, 2.0),
                gen_stocks: cache.file(path(GenIcon::Stocks.path()), 48.0, 2.0),
                gen_anime: cache.file(path(GenIcon::Anime.path()), 48.0, 2.0),
                gen_games: cache.file(path(GenIcon::Games.path()), 48.0, 2.0),
                gen_letter: cache.file(path(GenIcon::Letter.path()), 48.0, 2.0),
                gen_today: cache.file(path(GenIcon::Today.path()), 48.0, 2.0),
                gen_attention: cache.file(path(GenIcon::Attention.path()), 48.0, 2.0),
                gen_desk_morning: cache.file(path(GenIcon::DeskMorning.path()), 48.0, 2.0),
                gen_desk_evening: cache.file(path(GenIcon::DeskEvening.path()), 48.0, 2.0),
                gen_activity_desk: cache.file(path(GenIcon::ActivityDesk.path()), 48.0, 2.0),
                todo_deadline: cache.file(path(TodoIcon::Deadline.path()), 32.0, 2.0),
                todo_oneoff: cache.file(path(TodoIcon::OneOff.path()), 32.0, 2.0),
                todo_prep: cache.file(path(TodoIcon::Prep.path()), 32.0, 2.0),
                todo_project: cache.file(path(TodoIcon::Project.path()), 32.0, 2.0),
                todo_routine: cache.file(path(TodoIcon::Routine.path()), 32.0, 2.0),
                scene_morning_sky: cache.file(path(SceneArt::MorningSkySvg.path()), 640.0, 2.0),
                scene_morning_sky_briefing: cache.file(
                    path(SceneArt::MorningSkyBriefingSvg.path()),
                    640.0,
                    2.0,
                ),
                morning_clouds: cache.file(path(SceneArt::MorningCloudsWebp.path()), 480.0, 2.0),
                morning_clouds_continuation: cache.file(
                    path(SceneArt::MorningCloudsContinuationWebp.path()),
                    480.0,
                    2.0,
                ),
                scene_first_light: cache.file(path(SceneArt::FirstLightSvg.path()), 640.0, 2.0),
                scene_starry: cache.file(path(SceneArt::StarrySkySvg.path()), 640.0, 2.0),
                scene_city_lights: cache.file(path(SceneArt::CityLightsSvg.path()), 640.0, 2.0),
                scene_grass_block_day: cache.file(
                    path(SceneArt::GrassBlockDaySvg.path()),
                    480.0,
                    2.0,
                ),
                scene_grass_block_night: cache.file(
                    path(SceneArt::GrassBlockNightSvg.path()),
                    480.0,
                    2.0,
                ),
                scene_grass_block_stone_day: cache.file(
                    path(SceneArt::GrassBlockStoneDaySvg.path()),
                    128.0,
                    2.0,
                ),
                scene_grass_block_stone_night: cache.file(
                    path(SceneArt::GrassBlockStoneNightSvg.path()),
                    128.0,
                    2.0,
                ),
                scene_picnic_day: cache.file(path(SceneArt::PicnicDaySvg.path()), 64.0, 2.0),
                scene_picnic_night: cache.file(path(SceneArt::PicnicNightSvg.path()), 64.0, 2.0),
                cache,
                desk_anim,
            }
        }
    }

    /// Loads an arbitrary user avatar (PNG/WebP/etc.) from memory; render via [`smooth_image_el`].
    pub fn load_avatar_bytes(&self, bytes: impl Into<Arc<[u8]>>) -> Image {
        self.cache.load(bytes.into())
    }

    /// Returns the active Day or Night desk APNG image, decoding lazily under `embedded-assets`.
    pub fn desk_apng(&self, is_night: bool) -> Option<&Image> {
        #[cfg(feature = "embedded-assets")]
        {
            let (slot, bytes) = if is_night {
                (&self.desk_apng_night, bundled::DESK_APNG_NIGHT)
            } else {
                (&self.desk_apng_day, bundled::DESK_APNG_DAY)
            };
            Some(slot.get_or_init(|| {
                self.cache.load_scaled_with_limits(
                    bytes,
                    EMBEDDED_DESK_APNG_SIZE_PT,
                    EMBEDDED_DESK_APNG_SCALE,
                    native_apng_limits(),
                )
            }))
        }
        #[cfg(not(feature = "embedded-assets"))]
        {
            if is_night {
                self.desk_apng_night.as_ref()
            } else {
                self.desk_apng_day.as_ref()
            }
        }
    }

    /// Lazily fetches the single-frame static desk PNG for `(variant, is_night)` on `wasm32`
    /// (used when a canvas modal/drawer covers the scene or when `prefers-reduced-motion` is on).
    #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
    pub fn desk_static_png(&self, variant: DeskVariant, is_night: bool) -> &Image {
        let slot = match (variant, is_night) {
            (DeskVariant::Default, false) => &self.desk_static_f1_day,
            (DeskVariant::Default, true) => &self.desk_static_f1_night,
            (DeskVariant::F2, false) => &self.desk_static_f2_day,
            (DeskVariant::F2, true) => &self.desk_static_f2_night,
            (DeskVariant::M1, false) => &self.desk_static_m1_day,
            (DeskVariant::M1, true) => &self.desk_static_m1_night,
            (DeskVariant::M2, false) => &self.desk_static_m2_day,
            (DeskVariant::M2, true) => &self.desk_static_m2_night,
        };
        self.lazy_file(slot, variant.static_png_path(is_night), 168.0)
    }

    /// Renders the desk secretary scene (54-frame animated APNG or static canvas fallback).
    ///
    /// - On `wasm32` (non-embedded web builds):
    ///   - When `allow_web_apng` is `true` (`!reduced_motion` and NO canvas overlay, drawer,
    ///     modal, or popover is covering the canvas), renders via browser-native
    ///     `El::web_image_fit(apng_url, fit).image_filter(ImageFilter::Nearest)` so the browser
    ///     composites the 54-frame APNG with zero WASM decode stall, zero 49 MiB RAM spike, and
    ///     zero idle `CpuPainter` wakes.
    ///   - When `allow_web_apng` is `false`, renders the single-frame static canvas PNG so canvas
    ///     modals paint cleanly over the desk scene and reduced-motion stays still.
    /// - On native, headless, embedded-assets, and Android builds:
    ///   renders the loaded `desk_apng(is_night)` via [`animated_apng_el`].
    pub fn desk_scene_el(
        &self,
        variant: DeskVariant,
        is_night: bool,
        fit: SurfaceFit,
        allow_web_apng: bool,
    ) -> Option<El> {
        #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
        {
            if allow_web_apng {
                let url =
                    resolve_asset_url(&self.base_prefix, variant.animated_apng_path(is_night));
                let key = format!("desk-web-apng-{url}");
                // On opaque `CpuCanvas` (`suppress_under_punch == true`), Rune `fe9b5cf`'s
                // `record_web_image` skips spilling an enclosing scroll `SpatialScope` and drops
                // the DOM `<img>` instead. Marking the leaf `paint_contained_self()` triggers the
                // intended scroll-scope spill on retry so the browser `<img>` stays visible across
                // delayed bootstrap paints, scrolls, and overlay open/close cycles.
                Some(
                    el().key(key)
                        .w_full()
                        .h_full()
                        .web_image_fit(url, fit)
                        .image_filter(ImageFilter::Nearest)
                        .paint_contained_self(),
                )
            } else {
                let img = self.desk_static_png(variant, is_night);
                Some(
                    pixel_image_el(img.pixels(), fit)
                        .key(format!("desk-static-png-{variant:?}-{is_night}")),
                )
            }
        }
        #[cfg(not(all(target_arch = "wasm32", not(feature = "embedded-assets"))))]
        {
            let _ = (variant, allow_web_apng);
            self.desk_apng(is_night)
                .map(|apng| animated_apng_el(apng, &self.desk_anim, fit))
        }
    }

    #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
    fn lazy_file<'a>(&'a self, slot: &'a LazyAssetSlot, rel: &str, size_pt: f32) -> &'a Image {
        slot.get_or_init(|| {
            self.cache
                .file(resolve_asset_url(&self.base_prefix, rel), size_pt, 2.0)
        })
    }

    #[cfg(feature = "embedded-assets")]
    fn scene_slot(&self, art: SceneArt) -> &LazyAssetSlot {
        match art {
            SceneArt::MorningSkySvg => &self.scene_morning_sky,
            SceneArt::MorningSkyBriefingSvg => &self.scene_morning_sky_briefing,
            SceneArt::MorningCloudsWebp => &self.morning_clouds,
            SceneArt::MorningCloudsContinuationWebp => &self.morning_clouds_continuation,
            SceneArt::FirstLightSvg => &self.scene_first_light,
            SceneArt::StarrySkySvg => &self.scene_starry,
            SceneArt::CityLightsSvg => &self.scene_city_lights,
            SceneArt::GrassBlockDaySvg => &self.scene_grass_block_day,
            SceneArt::GrassBlockNightSvg => &self.scene_grass_block_night,
            SceneArt::GrassBlockStoneDaySvg => &self.scene_grass_block_stone_day,
            SceneArt::GrassBlockStoneNightSvg => &self.scene_grass_block_stone_night,
            SceneArt::PicnicDaySvg => &self.scene_picnic_day,
            SceneArt::PicnicNightSvg => &self.scene_picnic_night,
        }
    }

    /// Returns the cropped smiling close-up portrait for the given [`SecretaryAvatar`].
    pub fn secretary_avatar(&self, avatar: SecretaryAvatar) -> &Image {
        #[cfg(feature = "embedded-assets")]
        {
            let (slot, bytes) = match avatar {
                SecretaryAvatar::F1 => (&self.portrait_f1, bundled::PORTRAIT_F1),
                SecretaryAvatar::F2 => (&self.portrait_f2, bundled::PORTRAIT_F2),
                SecretaryAvatar::M1 => (&self.portrait_m1, bundled::PORTRAIT_M1),
                SecretaryAvatar::M2 => (&self.portrait_m2, bundled::PORTRAIT_M2),
            };
            slot.get_or_init(|| self.cache.load(bytes))
        }
        #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
        {
            let slot = match avatar {
                SecretaryAvatar::F1 => &self.portrait_f1,
                SecretaryAvatar::F2 => &self.portrait_f2,
                SecretaryAvatar::M1 => &self.portrait_m1,
                SecretaryAvatar::M2 => &self.portrait_m2,
            };
            self.lazy_file(slot, avatar.path(), 96.0)
        }
        #[cfg(all(not(target_arch = "wasm32"), not(feature = "embedded-assets")))]
        match avatar {
            SecretaryAvatar::F1 => &self.portrait_f1,
            SecretaryAvatar::F2 => &self.portrait_f2,
            SecretaryAvatar::M1 => &self.portrait_m1,
            SecretaryAvatar::M2 => &self.portrait_m2,
        }
    }

    /// Returns a pre-scaled smooth portrait when rendered small (`<= 48pt`) so the smiling mouth
    /// stays crisp and cheerful at 28–44px without aliasing into a worried dot.
    pub fn secretary_avatar_for_size(&self, avatar: SecretaryAvatar, size_pt: f32) -> &Image {
        if size_pt > 48.0 {
            return self.secretary_avatar(avatar);
        }
        #[cfg(feature = "embedded-assets")]
        {
            let (slot, bytes) = match avatar {
                SecretaryAvatar::F1 => (&self.portrait_f1_sm, bundled::PORTRAIT_F1),
                SecretaryAvatar::F2 => (&self.portrait_f2_sm, bundled::PORTRAIT_F2),
                SecretaryAvatar::M1 => (&self.portrait_m1_sm, bundled::PORTRAIT_M1),
                SecretaryAvatar::M2 => (&self.portrait_m2_sm, bundled::PORTRAIT_M2),
            };
            slot.get_or_init(|| self.cache.load_scaled(bytes, 44.0, 2.0))
        }
        #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
        {
            let slot = match avatar {
                SecretaryAvatar::F1 => &self.portrait_f1_sm,
                SecretaryAvatar::F2 => &self.portrait_f2_sm,
                SecretaryAvatar::M1 => &self.portrait_m1_sm,
                SecretaryAvatar::M2 => &self.portrait_m2_sm,
            };
            self.lazy_file(slot, avatar.path(), 44.0)
        }
        #[cfg(all(not(target_arch = "wasm32"), not(feature = "embedded-assets")))]
        match avatar {
            SecretaryAvatar::F1 => &self.portrait_f1_sm,
            SecretaryAvatar::F2 => &self.portrait_f2_sm,
            SecretaryAvatar::M1 => &self.portrait_m1_sm,
            SecretaryAvatar::M2 => &self.portrait_m2_sm,
        }
    }

    pub fn pixel_icon(&self, icon: PixelIcon) -> &Image {
        #[cfg(feature = "embedded-assets")]
        {
            let (slot, bytes) = match icon {
                PixelIcon::PersonWoman => (&self.person_woman, bundled::PIXEL_PERSON_WOMAN),
                PixelIcon::PersonMan => (&self.person_man, bundled::PIXEL_PERSON_MAN),
                PixelIcon::PersonNeutral => (&self.person_neutral, bundled::PIXEL_PERSON_NEUTRAL),
            };
            slot.get_or_init(|| self.cache.load(bytes))
        }
        #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
        {
            let slot = match icon {
                PixelIcon::PersonWoman => &self.person_woman,
                PixelIcon::PersonMan => &self.person_man,
                PixelIcon::PersonNeutral => &self.person_neutral,
            };
            self.lazy_file(slot, icon.path(), 48.0)
        }
        #[cfg(all(not(target_arch = "wasm32"), not(feature = "embedded-assets")))]
        match icon {
            PixelIcon::PersonWoman => &self.person_woman,
            PixelIcon::PersonMan => &self.person_man,
            PixelIcon::PersonNeutral => &self.person_neutral,
        }
    }

    /// Returns any of the 17 GoodMorning kawaii `desk-*.svg` icons.
    pub fn desk_icon(&self, icon: DeskIcon) -> &Image {
        #[cfg(feature = "embedded-assets")]
        {
            let (slot, bytes) = match icon {
                DeskIcon::Morning => (&self.icon_morning, bundled::SVG_DESK_MORNING),
                DeskIcon::Evening => (&self.icon_evening, bundled::SVG_DESK_EVENING),
                DeskIcon::Schedule => (&self.icon_schedule, bundled::SVG_DESK_SCHEDULE),
                DeskIcon::Secretary => (&self.icon_secretary, bundled::SVG_DESK_SECRETARY),
                DeskIcon::Letters => (&self.icon_letters, bundled::SVG_DESK_LETTERS),
                DeskIcon::Idea => (&self.icon_idea, bundled::SVG_DESK_IDEA),
                DeskIcon::Gift => (&self.icon_gift, bundled::SVG_DESK_GIFT),
                DeskIcon::Habit => (&self.icon_habit, bundled::SVG_DESK_HABIT),
                DeskIcon::Done => (&self.icon_done, bundled::SVG_DESK_DONE),
                DeskIcon::Stocks => (&self.icon_stocks, bundled::SVG_DESK_STOCKS),
                DeskIcon::Tv => (&self.icon_tv, bundled::SVG_DESK_TV),
                DeskIcon::Tag => (&self.icon_tag, bundled::SVG_DESK_TAG),
                DeskIcon::Appearance => (&self.icon_appearance, bundled::SVG_DESK_APPEARANCE),
                DeskIcon::Language => (&self.icon_language, bundled::SVG_DESK_LANGUAGE),
                DeskIcon::Location => (&self.icon_location, bundled::SVG_DESK_LOCATION),
                DeskIcon::Notifications => {
                    (&self.icon_notifications, bundled::SVG_DESK_NOTIFICATIONS)
                }
                DeskIcon::Phone => (&self.icon_phone, bundled::SVG_DESK_PHONE),
            };
            slot.get_or_init(|| self.cache.svg(bytes, 32.0, 2.0))
        }
        #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
        {
            let slot = match icon {
                DeskIcon::Morning => &self.icon_morning,
                DeskIcon::Evening => &self.icon_evening,
                DeskIcon::Schedule => &self.icon_schedule,
                DeskIcon::Secretary => &self.icon_secretary,
                DeskIcon::Letters => &self.icon_letters,
                DeskIcon::Idea => &self.icon_idea,
                DeskIcon::Gift => &self.icon_gift,
                DeskIcon::Habit => &self.icon_habit,
                DeskIcon::Done => &self.icon_done,
                DeskIcon::Stocks => &self.icon_stocks,
                DeskIcon::Tv => &self.icon_tv,
                DeskIcon::Tag => &self.icon_tag,
                DeskIcon::Appearance => &self.icon_appearance,
                DeskIcon::Language => &self.icon_language,
                DeskIcon::Location => &self.icon_location,
                DeskIcon::Notifications => &self.icon_notifications,
                DeskIcon::Phone => &self.icon_phone,
            };
            self.lazy_file(slot, icon.path(), 32.0)
        }
        #[cfg(all(not(target_arch = "wasm32"), not(feature = "embedded-assets")))]
        match icon {
            DeskIcon::Morning => &self.icon_morning,
            DeskIcon::Evening => &self.icon_evening,
            DeskIcon::Schedule => &self.icon_schedule,
            DeskIcon::Secretary => &self.icon_secretary,
            DeskIcon::Letters => &self.icon_letters,
            DeskIcon::Idea => &self.icon_idea,
            DeskIcon::Gift => &self.icon_gift,
            DeskIcon::Habit => &self.icon_habit,
            DeskIcon::Done => &self.icon_done,
            DeskIcon::Stocks => &self.icon_stocks,
            DeskIcon::Tv => &self.icon_tv,
            DeskIcon::Tag => &self.icon_tag,
            DeskIcon::Appearance => &self.icon_appearance,
            DeskIcon::Language => &self.icon_language,
            DeskIcon::Location => &self.icon_location,
            DeskIcon::Notifications => &self.icon_notifications,
            DeskIcon::Phone => &self.icon_phone,
        }
    }

    /// Returns any of the 13 GoodMorning kawaii pixel-art `gen-*.png` icons.
    pub fn gen_icon(&self, icon: GenIcon) -> &Image {
        #[cfg(feature = "embedded-assets")]
        {
            let (slot, bytes) = match icon {
                GenIcon::Weather => (&self.gen_weather, bundled::GEN_WEATHER),
                GenIcon::News => (&self.gen_news, bundled::GEN_NEWS),
                GenIcon::Schedule => (&self.gen_schedule, bundled::GEN_SCHEDULE),
                GenIcon::Tasks => (&self.gen_tasks, bundled::GEN_TASKS),
                GenIcon::Stocks => (&self.gen_stocks, bundled::GEN_STOCKS),
                GenIcon::Anime => (&self.gen_anime, bundled::GEN_ANIME),
                GenIcon::Games => (&self.gen_games, bundled::GEN_GAMES),
                GenIcon::Letter => (&self.gen_letter, bundled::GEN_LETTER),
                GenIcon::Today => (&self.gen_today, bundled::GEN_TODAY),
                GenIcon::Attention => (&self.gen_attention, bundled::GEN_ATTENTION),
                GenIcon::DeskMorning => (&self.gen_desk_morning, bundled::GEN_DESK_MORNING),
                GenIcon::DeskEvening => (&self.gen_desk_evening, bundled::GEN_DESK_EVENING),
                GenIcon::ActivityDesk => (&self.gen_activity_desk, bundled::GEN_ACTIVITY_DESK),
            };
            slot.get_or_init(|| self.cache.load(bytes))
        }
        #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
        {
            let slot = match icon {
                GenIcon::Weather => &self.gen_weather,
                GenIcon::News => &self.gen_news,
                GenIcon::Schedule => &self.gen_schedule,
                GenIcon::Tasks => &self.gen_tasks,
                GenIcon::Stocks => &self.gen_stocks,
                GenIcon::Anime => &self.gen_anime,
                GenIcon::Games => &self.gen_games,
                GenIcon::Letter => &self.gen_letter,
                GenIcon::Today => &self.gen_today,
                GenIcon::Attention => &self.gen_attention,
                GenIcon::DeskMorning => &self.gen_desk_morning,
                GenIcon::DeskEvening => &self.gen_desk_evening,
                GenIcon::ActivityDesk => &self.gen_activity_desk,
            };
            self.lazy_file(slot, icon.path(), 48.0)
        }
        #[cfg(all(not(target_arch = "wasm32"), not(feature = "embedded-assets")))]
        match icon {
            GenIcon::Weather => &self.gen_weather,
            GenIcon::News => &self.gen_news,
            GenIcon::Schedule => &self.gen_schedule,
            GenIcon::Tasks => &self.gen_tasks,
            GenIcon::Stocks => &self.gen_stocks,
            GenIcon::Anime => &self.gen_anime,
            GenIcon::Games => &self.gen_games,
            GenIcon::Letter => &self.gen_letter,
            GenIcon::Today => &self.gen_today,
            GenIcon::Attention => &self.gen_attention,
            GenIcon::DeskMorning => &self.gen_desk_morning,
            GenIcon::DeskEvening => &self.gen_desk_evening,
            GenIcon::ActivityDesk => &self.gen_activity_desk,
        }
    }

    /// Returns any of the 5 GoodMorning `todo-*.svg` task type icons.
    pub fn todo_icon(&self, icon: TodoIcon) -> &Image {
        #[cfg(feature = "embedded-assets")]
        {
            let (slot, bytes) = match icon {
                TodoIcon::Deadline => (&self.todo_deadline, bundled::SVG_TODO_DEADLINE),
                TodoIcon::OneOff => (&self.todo_oneoff, bundled::SVG_TODO_ONEOFF),
                TodoIcon::Prep => (&self.todo_prep, bundled::SVG_TODO_PREP),
                TodoIcon::Project => (&self.todo_project, bundled::SVG_TODO_PROJECT),
                TodoIcon::Routine => (&self.todo_routine, bundled::SVG_TODO_ROUTINE),
            };
            slot.get_or_init(|| self.cache.svg(bytes, 32.0, 2.0))
        }
        #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
        {
            let slot = match icon {
                TodoIcon::Deadline => &self.todo_deadline,
                TodoIcon::OneOff => &self.todo_oneoff,
                TodoIcon::Prep => &self.todo_prep,
                TodoIcon::Project => &self.todo_project,
                TodoIcon::Routine => &self.todo_routine,
            };
            self.lazy_file(slot, icon.path(), 32.0)
        }
        #[cfg(all(not(target_arch = "wasm32"), not(feature = "embedded-assets")))]
        match icon {
            TodoIcon::Deadline => &self.todo_deadline,
            TodoIcon::OneOff => &self.todo_oneoff,
            TodoIcon::Prep => &self.todo_prep,
            TodoIcon::Project => &self.todo_project,
            TodoIcon::Routine => &self.todo_routine,
        }
    }

    /// Returns any of the 13 atmospheric scenery SVGs & WebPs.
    pub fn scene_art(&self, art: SceneArt) -> &Image {
        #[cfg(feature = "embedded-assets")]
        {
            let slot = self.scene_slot(art);
            slot.get_or_init(|| match art {
                SceneArt::MorningSkySvg => self.cache.svg(bundled::SVG_MORNING_SKY, 640.0, 2.0),
                SceneArt::MorningSkyBriefingSvg => {
                    self.cache.svg(bundled::SVG_MORNING_SKY_BRIEFING, 640.0, 2.0)
                }
                SceneArt::MorningCloudsWebp => self.cache.load(bundled::WEBP_MORNING_CLOUDS),
                SceneArt::MorningCloudsContinuationWebp => {
                    self.cache.load(bundled::WEBP_MORNING_CLOUDS_CONT)
                }
                SceneArt::FirstLightSvg => self.cache.svg(bundled::SVG_FIRST_LIGHT, 640.0, 2.0),
                SceneArt::StarrySkySvg => self.cache.svg(bundled::SVG_STARRY_SKY, 640.0, 2.0),
                SceneArt::CityLightsSvg => self.cache.svg(bundled::SVG_CITY_LIGHTS, 640.0, 2.0),
                SceneArt::GrassBlockDaySvg => {
                    self.cache.svg(bundled::SVG_GRASS_BLOCK_DAY, 480.0, 2.0)
                }
                SceneArt::GrassBlockNightSvg => {
                    self.cache.svg(bundled::SVG_GRASS_BLOCK_NIGHT, 480.0, 2.0)
                }
                SceneArt::GrassBlockStoneDaySvg => {
                    self.cache
                        .svg(bundled::SVG_GRASS_BLOCK_STONE_DAY, 128.0, 2.0)
                }
                SceneArt::GrassBlockStoneNightSvg => {
                    self.cache
                        .svg(bundled::SVG_GRASS_BLOCK_STONE_NIGHT, 128.0, 2.0)
                }
                SceneArt::PicnicDaySvg => self.cache.svg(bundled::SVG_PICNIC_DAY, 64.0, 2.0),
                SceneArt::PicnicNightSvg => self.cache.svg(bundled::SVG_PICNIC_NIGHT, 64.0, 2.0),
            })
        }
        #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
        {
            let (slot, size_pt) = match art {
                SceneArt::MorningSkySvg => (&self.scene_morning_sky, 640.0),
                SceneArt::MorningSkyBriefingSvg => (&self.scene_morning_sky_briefing, 640.0),
                SceneArt::MorningCloudsWebp => (&self.morning_clouds, 480.0),
                SceneArt::MorningCloudsContinuationWebp => {
                    (&self.morning_clouds_continuation, 480.0)
                }
                SceneArt::FirstLightSvg => (&self.scene_first_light, 640.0),
                SceneArt::StarrySkySvg => (&self.scene_starry, 640.0),
                SceneArt::CityLightsSvg => (&self.scene_city_lights, 640.0),
                SceneArt::GrassBlockDaySvg => (&self.scene_grass_block_day, 480.0),
                SceneArt::GrassBlockNightSvg => (&self.scene_grass_block_night, 480.0),
                SceneArt::GrassBlockStoneDaySvg => (&self.scene_grass_block_stone_day, 128.0),
                SceneArt::GrassBlockStoneNightSvg => (&self.scene_grass_block_stone_night, 128.0),
                SceneArt::PicnicDaySvg => (&self.scene_picnic_day, 64.0),
                SceneArt::PicnicNightSvg => (&self.scene_picnic_night, 64.0),
            };
            self.lazy_file(slot, art.path(), size_pt)
        }
        #[cfg(all(not(target_arch = "wasm32"), not(feature = "embedded-assets")))]
        match art {
            SceneArt::MorningSkySvg => &self.scene_morning_sky,
            SceneArt::MorningSkyBriefingSvg => &self.scene_morning_sky_briefing,
            SceneArt::MorningCloudsWebp => &self.morning_clouds,
            SceneArt::MorningCloudsContinuationWebp => &self.morning_clouds_continuation,
            SceneArt::FirstLightSvg => &self.scene_first_light,
            SceneArt::StarrySkySvg => &self.scene_starry,
            SceneArt::CityLightsSvg => &self.scene_city_lights,
            SceneArt::GrassBlockDaySvg => &self.scene_grass_block_day,
            SceneArt::GrassBlockNightSvg => &self.scene_grass_block_night,
            SceneArt::GrassBlockStoneDaySvg => &self.scene_grass_block_stone_day,
            SceneArt::GrassBlockStoneNightSvg => &self.scene_grass_block_stone_night,
            SceneArt::PicnicDaySvg => &self.scene_picnic_day,
            SceneArt::PicnicNightSvg => &self.scene_picnic_night,
        }
    }

    /// Blocks until loaded assets decode (for deterministic headless tests & gallery snapshots).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait_ready(&self) {
        if let Some(img) = self.desk_apng(false) {
            let _ = img.wait();
        }
        if let Some(img) = self.desk_apng(true) {
            let _ = img.wait();
        }
        for avatar in SecretaryAvatar::ALL {
            let _ = self.secretary_avatar(avatar).wait();
            let _ = self.secretary_avatar_for_size(avatar, 36.0).wait();
        }
        for icon in PixelIcon::ALL {
            let _ = self.pixel_icon(icon).wait();
        }
        for icon in DeskIcon::ALL {
            let _ = self.desk_icon(icon).wait();
        }
        for icon in GenIcon::ALL {
            let _ = self.gen_icon(icon).wait();
        }
        for icon in TodoIcon::ALL {
            let _ = self.todo_icon(icon).wait();
        }
        for art in SceneArt::ALL {
            let _ = self.scene_art(art).wait();
        }
    }
}

/// Renders a crisp pixel-art image or icon with explicit [`ImageFilter::Nearest`] sampling.
pub fn pixel_image_el(pixels: &Pixels, fit: SurfaceFit) -> El {
    el().w_full()
        .h_full()
        .pixels_fit(pixels, fit)
        .image_filter(ImageFilter::Nearest)
}

/// Renders a smooth photographic/avatar or cloud backdrop image with [`ImageFilter::Linear`].
pub fn smooth_image_el(pixels: &Pixels, fit: SurfaceFit) -> El {
    el().w_full()
        .h_full()
        .pixels_fit(pixels, fit)
        .image_filter(ImageFilter::Linear)
}

/// Renders an animated APNG scene controlled by [`AnimationControl`] with crisp pixel sampling.
pub fn animated_apng_el(img: &Image, anim: &AnimationControl, fit: SurfaceFit) -> El {
    el().w_full()
        .h_full()
        .pixels_fit(&img.controlled(anim), fit)
        .image_filter(ImageFilter::Nearest)
}

/// Renders a kawaii `desk-*.svg` icon at `size × size` pt with smooth vector sampling.
pub fn desk_icon_el(assets: &AssetRegistry, icon: DeskIcon, size: f32) -> El {
    el().size(size, size).child(smooth_image_el(
        assets.desk_icon(icon).pixels(),
        SurfaceFit::Fit,
    ))
}

/// Renders a kawaii pixel-art `gen-*.png` icon at `size × size` pt with crisp `ImageFilter::Nearest`.
pub fn gen_icon_el(assets: &AssetRegistry, icon: GenIcon, size: f32) -> El {
    el().size(size, size).child(pixel_image_el(
        assets.gen_icon(icon).pixels(),
        SurfaceFit::Fit,
    ))
}

/// Renders a `todo-*.svg` task type icon at `size × size` pt with smooth vector sampling.
pub fn todo_icon_el(assets: &AssetRegistry, icon: TodoIcon, size: f32) -> El {
    el().size(size, size).child(smooth_image_el(
        assets.todo_icon(icon).pixels(),
        SurfaceFit::Fit,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_icon_portrait_and_scenery_registries_decode_with_non_empty_dimensions() {
        let reg = AssetRegistry::load(Arc::new(|| {}), "");
        reg.wait_ready();

        assert_eq!(DeskIcon::ALL.len(), 17);
        for icon in DeskIcon::ALL {
            let [w, h] = reg
                .desk_icon(icon)
                .size()
                .unwrap_or_else(|| panic!("DeskIcon::{icon:?} ({}) failed to decode", icon.path()));
            assert!(w > 0 && h > 0, "DeskIcon::{icon:?} decoded empty");
        }

        assert_eq!(GenIcon::ALL.len(), 13);
        for icon in GenIcon::ALL {
            let [w, h] = reg
                .gen_icon(icon)
                .size()
                .unwrap_or_else(|| panic!("GenIcon::{icon:?} ({}) failed to decode", icon.path()));
            assert!(w > 0 && h > 0, "GenIcon::{icon:?} decoded empty");
        }

        assert_eq!(TodoIcon::ALL.len(), 5);
        for icon in TodoIcon::ALL {
            let [w, h] = reg
                .todo_icon(icon)
                .size()
                .unwrap_or_else(|| panic!("TodoIcon::{icon:?} ({}) failed to decode", icon.path()));
            assert!(w > 0 && h > 0, "TodoIcon::{icon:?} decoded empty");
        }

        assert_eq!(SecretaryAvatar::ALL.len(), 4);
        for avatar in SecretaryAvatar::ALL {
            let [w, h] = reg.secretary_avatar(avatar).size().unwrap_or_else(|| {
                panic!(
                    "SecretaryAvatar::{avatar:?} ({}) failed to decode",
                    avatar.path()
                )
            });
            assert!(w > 0 && h > 0, "SecretaryAvatar::{avatar:?} decoded empty");
        }

        assert_eq!(SceneArt::ALL.len(), 13);
        for art in SceneArt::ALL {
            let [w, h] = reg
                .scene_art(art)
                .size()
                .unwrap_or_else(|| panic!("SceneArt::{art:?} ({}) failed to decode", art.path()));
            assert!(w > 0 && h > 0, "SceneArt::{art:?} decoded empty");
        }
    }

    #[cfg(feature = "embedded-assets")]
    #[test]
    fn embedded_registry_loads_lazily_and_only_decodes_requested_scene() {
        let reg = AssetRegistry::load(Arc::new(|| {}), "");

        assert!(reg.desk_apng_day.get().is_none());
        assert!(reg.desk_apng_night.get().is_none());
        for art in SceneArt::ALL {
            assert!(
                reg.scene_slot(art).get().is_none(),
                "SceneArt::{art:?} must not decode during AssetRegistry::load"
            );
        }

        let clouds = reg.scene_art(SceneArt::MorningCloudsWebp);
        let [w, h] = clouds.wait().expect("MorningCloudsWebp decodes");
        assert!(w > 0 && h > 0);
        assert!(reg.scene_slot(SceneArt::MorningCloudsWebp).get().is_some());
        for art in SceneArt::ALL {
            if art != SceneArt::MorningCloudsWebp {
                assert!(
                    reg.scene_slot(art).get().is_none(),
                    "inactive SceneArt::{art:?} must stay uninitialized"
                );
            }
        }
        assert!(reg.desk_apng_day.get().is_none());
        assert!(reg.desk_apng_night.get().is_none());
    }

    #[cfg(feature = "embedded-assets")]
    #[test]
    fn embedded_desk_apng_fits_strictly_eager_under_native_stream_threshold() {
        let side = u64::from(EMBEDDED_DESK_APNG_SIDE_PX);
        let frames = u64::from(EMBEDDED_DESK_APNG_FRAMES);
        let rgba_bytes = side * side * 4 * frames;
        // Mirrors Rune's `animated::eager_frame_bytes(w, h) = (w * h * 16 / 3).max(1)`.
        let rune_estimated_bytes = (side * side * 16 / 3) * frames;
        let threshold = native_apng_limits()
            .stream_animations_over()
            .expect("native APNG stream threshold configured");

        assert!(
            rgba_bytes < threshold,
            "raw RGBA footprint {rgba_bytes} must be strictly below {threshold}"
        );
        assert!(
            rune_estimated_bytes < threshold,
            "Rune eager_frame_bytes estimate {rune_estimated_bytes} must be strictly below {threshold}"
        );

        let reg = AssetRegistry::load(Arc::new(|| {}), "");
        let day = reg.desk_apng(false).expect("day APNG initialized");
        assert!(reg.desk_apng_night.get().is_none());
        assert_eq!(
            day.wait(),
            Ok([EMBEDDED_DESK_APNG_SIDE_PX, EMBEDDED_DESK_APNG_SIDE_PX])
        );
        assert!(day.is_animated());
        assert_eq!(day.frame_count(), EMBEDDED_DESK_APNG_FRAMES as usize);
        // Proves all 54 frames are retained eagerly (Motion::Eager) without mipmaps rather than
        // falling back to StreamMotion (which reports encoded bytes + <=2 frames).
        assert_eq!(day.decoded_bytes(), rgba_bytes as usize);
    }

    #[test]
    fn resolve_asset_url_uses_hashed_map_and_rejects_unsafe_entries() {
        let mut map = HashMap::new();
        map.insert(
            "fonts/lora-italic.woff2".to_string(),
            "/assets/abcdef0123456789/fonts/lora-italic.woff2".to_string(),
        );
        map.insert(
            "desk-secretary-day-animated.png".to_string(),
            "/rune-app/0123456789abcdef/media/desk-secretary-day-animated.png".to_string(),
        );
        map.insert(
            "icons/desk-morning.svg".to_string(),
            "https://evil.example/x.svg".to_string(),
        );
        map.insert(
            "icons/desk-evening.svg".to_string(),
            "//evil.example/x.svg".to_string(),
        );

        assert_eq!(
            resolve_asset_url_with_map(Some(&map), "/", "fonts/lora-italic.woff2"),
            "/assets/abcdef0123456789/fonts/lora-italic.woff2"
        );
        assert_eq!(
            resolve_asset_url_with_map(Some(&map), "/", "/desk-secretary-day-animated.png"),
            "/rune-app/0123456789abcdef/media/desk-secretary-day-animated.png"
        );
        // Unsafe external/protocol-relative URLs fall back cleanly to local unhashed path.
        assert_eq!(
            resolve_asset_url_with_map(Some(&map), "/", "icons/desk-morning.svg"),
            "/icons/desk-morning.svg"
        );
        assert_eq!(
            resolve_asset_url_with_map(Some(&map), "/", "icons/desk-evening.svg"),
            "/icons/desk-evening.svg"
        );
        // Unmapped asset falls back cleanly to base_prefix + rel.
        assert_eq!(
            resolve_asset_url_with_map(Some(&map), "/", "icons/todo-project.svg"),
            "/icons/todo-project.svg"
        );
    }
}
