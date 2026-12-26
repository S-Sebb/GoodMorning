//! Unified GoodMorning asset & font registry (`gm_ui::assets`).
//!
//! Manages:
//! - GoodMorning's 5 WOFF2 fonts (`lora-italic`, `pixelify-sans`, `silkscreen`, `jersey-10`, and
//!   lazy CJK `fusion-pixel-zh` via `App::font_url_for` on `wasm32`, or embedded under
//!   `embedded-assets` for hermetic headless tests & gallery renders),
//! - 54-frame APNG desk scenes using native `StreamMotion` (`16 MiB` streaming threshold) and
//!   pure-Rust `load_scaled_with_limits` (`256 MiB` eager budget) on `wasm32`,
//! - WebP atmospheric backgrounds (`morning-clouds.webp`, `morning-clouds-continuation.webp`),
//! - `rune-svg` scene & desk icon rasterization (including `first-light.svg`, `city-lights.svg`,
//!   `grass-block-day.svg`, `grass-block-night.svg`, `starry-sky.svg`, `picnic-day.svg`, and
//!   `picnic-night.svg`),
//! - Explicit `ImageFilter::Nearest` (pixel art & icons) vs `ImageFilter::Linear` (user avatars
//!   & smooth cloud backdrops).

use std::ops::RangeInclusive;
use std::sync::Arc;

use rune::{
    AnimationControl, App, AppSpec, El, Image, ImageCache, ImageFilter, ImageLimits, Pixels,
    SurfaceFit, el,
};

use crate::theme::FONT_FAMILIES;

/// Unicode ranges triggering on-demand `fusion-pixel-zh.woff2` loading on `wasm32`
/// (verbatim match to `assets/web/pixel.css`).
pub const CJK_FONT_RANGES: &[RangeInclusive<u32>] = &[
    0x2014..=0x2014,
    0x2018..=0x2019,
    0x201C..=0x201D,
    0x2026..=0x2026,
    0x3000..=0x303F,
    0x4E00..=0x9FFF,
    0xFF00..=0xFFEF,
];

/// Relative web asset paths for GoodMorning's WOFF2 fonts (under `/fonts/`).
pub mod font_paths {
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

    pub const WEBP_MORNING_CLOUDS: &[u8] =
        include_bytes!("../../../../assets/web/morning-clouds.webp");
    pub const WEBP_MORNING_CLOUDS_CONT: &[u8] =
        include_bytes!("../../../../assets/web/morning-clouds-continuation.webp");

    pub const PIXEL_PERSON_WOMAN: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-person-woman.png");
    pub const PIXEL_PERSON_MAN: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-person-man.png");
    pub const PIXEL_PERSON_NEUTRAL: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-person-neutral.png");

    pub const SVG_DESK_MORNING: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-morning.svg");
    pub const SVG_DESK_EVENING: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-evening.svg");
    pub const SVG_DESK_SCHEDULE: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-schedule.svg");
    pub const SVG_DESK_LETTERS: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-letters.svg");
    pub const SVG_DESK_SECRETARY: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-secretary.svg");
    pub const SVG_DESK_APPEARANCE: &[u8] =
        include_bytes!("../../../../assets/web/icons/desk-appearance.svg");

    pub const SVG_FIRST_LIGHT: &[u8] = include_bytes!("../../../../assets/web/first-light.svg");
    pub const SVG_STARRY_SKY: &[u8] = include_bytes!("../../../../assets/web/starry-sky.svg");
    pub const SVG_CITY_LIGHTS: &[u8] = include_bytes!("../../../../assets/web/city-lights.svg");
    pub const SVG_GRASS_BLOCK_DAY: &[u8] =
        include_bytes!("../../../../assets/web/grass-block-day.svg");
    pub const SVG_GRASS_BLOCK_NIGHT: &[u8] =
        include_bytes!("../../../../assets/web/grass-block-night.svg");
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

/// Registers lazy web WOFF2 font URLs on `wasm32` (when `embedded-assets` is disabled) so pure
/// English sessions fetch zero CJK bytes until Simplified Chinese glyphs appear on screen.
#[allow(unused_variables)]
pub fn configure_app_fonts<S: 'static>(app: App<S>, base_prefix: &str) -> App<S> {
    #[cfg(all(target_arch = "wasm32", not(feature = "embedded-assets")))]
    {
        let prefix = base_prefix.trim_end_matches('/');
        let join = |rel: &str| {
            if prefix.is_empty() {
                rel.to_string()
            } else {
                format!("{prefix}/{rel}")
            }
        };
        app.font_url(&join(font_paths::SILKSCREEN))
            .font_url_later(&join(font_paths::JERSEY_10))
            .font_url_later(&join(font_paths::PIXELIFY_SANS))
            .font_url_later(&join(font_paths::LORA_ITALIC))
            .font_url_for(&join(font_paths::FUSION_PIXEL_ZH), CJK_FONT_RANGES)
    }
    #[cfg(not(all(target_arch = "wasm32", not(feature = "embedded-assets"))))]
    {
        app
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
}

/// Built-in crisp pixel-art icons rendered with [`ImageFilter::Nearest`].
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum PixelIcon {
    PersonWoman,
    PersonMan,
    PersonNeutral,
}

impl PixelIcon {
    pub const fn path(self) -> &'static str {
        match self {
            Self::PersonWoman => "icons/desk-person-woman.png",
            Self::PersonMan => "icons/desk-person-man.png",
            Self::PersonNeutral => "icons/desk-person-neutral.png",
        }
    }
}

/// Built-in desk SVG icons rasterized through `rune-svg`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SvgIcon {
    Morning,
    Evening,
    Schedule,
    Letters,
    Secretary,
    Appearance,
}

impl SvgIcon {
    pub const fn path(self) -> &'static str {
        match self {
            Self::Morning => "icons/desk-morning.svg",
            Self::Evening => "icons/desk-evening.svg",
            Self::Schedule => "icons/desk-schedule.svg",
            Self::Letters => "icons/desk-letters.svg",
            Self::Secretary => "icons/desk-secretary.svg",
            Self::Appearance => "icons/desk-appearance.svg",
        }
    }
}

/// Atmospheric scene & backdrop assets (WebP + SVG) across all GoodMorning themes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SceneArt {
    MorningCloudsWebp,
    MorningCloudsContinuationWebp,
    FirstLightSvg,
    StarrySkySvg,
    CityLightsSvg,
    GrassBlockDaySvg,
    GrassBlockNightSvg,
    PicnicDaySvg,
    PicnicNightSvg,
}

impl SceneArt {
    pub const fn path(self) -> &'static str {
        match self {
            Self::MorningCloudsWebp => "morning-clouds.webp",
            Self::MorningCloudsContinuationWebp => "morning-clouds-continuation.webp",
            Self::FirstLightSvg => "first-light.svg",
            Self::StarrySkySvg => "starry-sky.svg",
            Self::CityLightsSvg => "city-lights.svg",
            Self::GrassBlockDaySvg => "grass-block-day.svg",
            Self::GrassBlockNightSvg => "grass-block-night.svg",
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
                | Self::PicnicDaySvg
                | Self::PicnicNightSvg
        )
    }
}

/// Native `StreamMotion` animation streaming limit (`16 MiB`), verified in Phase 0 for
/// GoodMorning's 54-frame 1024×1024 APNGs (`~288 MiB` expanded).
pub fn native_apng_limits() -> ImageLimits {
    ImageLimits::new().with_stream_animations_over(16 * 1024 * 1024)
}

/// Pure-Rust `wasm32` animation limit (`256 MiB` eager budget for scaled-down APNG decoding via
/// `ImageCache::load_scaled_with_limits`), verified in Phase 0 across Chromium, Firefox, and Safari.
pub fn wasm_scaled_apng_limits() -> ImageLimits {
    ImageLimits::new().with_stream_animations_over(256 * 1024 * 1024)
}

/// Unified GoodMorning asset registry backed by Rune's [`ImageCache`].
pub struct AssetRegistry {
    pub cache: ImageCache,
    pub desk_anim: AnimationControl,
    pub desk_apng_day: Option<Image>,
    pub desk_apng_night: Option<Image>,
    pub morning_clouds: Image,
    pub person_woman: Image,
    pub person_man: Image,
    pub person_neutral: Image,
    pub icon_morning: Image,
    pub icon_evening: Image,
    pub icon_schedule: Image,
    pub icon_letters: Image,
    pub icon_secretary: Image,
    pub icon_appearance: Image,
    pub scene_first_light: Image,
    pub scene_starry: Image,
    pub scene_city_lights: Image,
    pub scene_grass_block_day: Image,
    pub scene_grass_block_night: Image,
    pub scene_picnic_day: Image,
    pub scene_picnic_night: Image,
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
            let apng_limits = native_apng_limits();
            Self {
                desk_apng_day: Some(cache.load_with_limits(bundled::DESK_APNG_DAY, apng_limits)),
                desk_apng_night: Some(
                    cache.load_with_limits(bundled::DESK_APNG_NIGHT, apng_limits),
                ),
                morning_clouds: cache.load(bundled::WEBP_MORNING_CLOUDS),
                person_woman: cache.load(bundled::PIXEL_PERSON_WOMAN),
                person_man: cache.load(bundled::PIXEL_PERSON_MAN),
                person_neutral: cache.load(bundled::PIXEL_PERSON_NEUTRAL),
                icon_morning: cache.svg(bundled::SVG_DESK_MORNING, 32.0, 2.0),
                icon_evening: cache.svg(bundled::SVG_DESK_EVENING, 32.0, 2.0),
                icon_schedule: cache.svg(bundled::SVG_DESK_SCHEDULE, 32.0, 2.0),
                icon_letters: cache.svg(bundled::SVG_DESK_LETTERS, 32.0, 2.0),
                icon_secretary: cache.svg(bundled::SVG_DESK_SECRETARY, 32.0, 2.0),
                icon_appearance: cache.svg(bundled::SVG_DESK_APPEARANCE, 32.0, 2.0),
                scene_first_light: cache.svg(bundled::SVG_FIRST_LIGHT, 240.0, 2.0),
                scene_starry: cache.svg(bundled::SVG_STARRY_SKY, 240.0, 2.0),
                scene_city_lights: cache.svg(bundled::SVG_CITY_LIGHTS, 240.0, 2.0),
                scene_grass_block_day: cache.svg(bundled::SVG_GRASS_BLOCK_DAY, 240.0, 2.0),
                scene_grass_block_night: cache.svg(bundled::SVG_GRASS_BLOCK_NIGHT, 240.0, 2.0),
                scene_picnic_day: cache.svg(bundled::SVG_PICNIC_DAY, 64.0, 2.0),
                scene_picnic_night: cache.svg(bundled::SVG_PICNIC_NIGHT, 64.0, 2.0),
                cache,
                desk_anim,
            }
        }

        #[cfg(not(feature = "embedded-assets"))]
        {
            let prefix = base_prefix.trim_end_matches('/');
            let path = |rel: &str| {
                if prefix.is_empty() {
                    rel.to_string()
                } else {
                    format!("{prefix}/{rel}")
                }
            };

            // On `wasm32`, APNG bytes are fetched explicitly and decoded via
            // `Self::install_apng_bytes_scaled` so pure-Rust `png`+`animated` bypasses browser
            // WebCodecs `ImageDecoder` limits and Safari's lack of APNG support.
            #[cfg(target_arch = "wasm32")]
            let (desk_apng_day, desk_apng_night) = (None, None);
            #[cfg(not(target_arch = "wasm32"))]
            let (desk_apng_day, desk_apng_night) = {
                let limits = native_apng_limits();
                (
                    Some(cache.file_with_limits(
                        path(DeskVariant::Default.animated_apng_path(false)),
                        168.0,
                        2.0,
                        limits,
                    )),
                    Some(cache.file_with_limits(
                        path(DeskVariant::Default.animated_apng_path(true)),
                        168.0,
                        2.0,
                        limits,
                    )),
                )
            };

            Self {
                desk_apng_day,
                desk_apng_night,
                morning_clouds: cache.file(path(SceneArt::MorningCloudsWebp.path()), 240.0, 2.0),
                person_woman: cache.file(path(PixelIcon::PersonWoman.path()), 48.0, 2.0),
                person_man: cache.file(path(PixelIcon::PersonMan.path()), 48.0, 2.0),
                person_neutral: cache.file(path(PixelIcon::PersonNeutral.path()), 48.0, 2.0),
                icon_morning: cache.file(path(SvgIcon::Morning.path()), 32.0, 2.0),
                icon_evening: cache.file(path(SvgIcon::Evening.path()), 32.0, 2.0),
                icon_schedule: cache.file(path(SvgIcon::Schedule.path()), 32.0, 2.0),
                icon_letters: cache.file(path(SvgIcon::Letters.path()), 32.0, 2.0),
                icon_secretary: cache.file(path(SvgIcon::Secretary.path()), 32.0, 2.0),
                icon_appearance: cache.file(path(SvgIcon::Appearance.path()), 32.0, 2.0),
                scene_first_light: cache.file(path(SceneArt::FirstLightSvg.path()), 240.0, 2.0),
                scene_starry: cache.file(path(SceneArt::StarrySkySvg.path()), 240.0, 2.0),
                scene_city_lights: cache.file(path(SceneArt::CityLightsSvg.path()), 240.0, 2.0),
                scene_grass_block_day: cache.file(
                    path(SceneArt::GrassBlockDaySvg.path()),
                    240.0,
                    2.0,
                ),
                scene_grass_block_night: cache.file(
                    path(SceneArt::GrassBlockNightSvg.path()),
                    240.0,
                    2.0,
                ),
                scene_picnic_day: cache.file(path(SceneArt::PicnicDaySvg.path()), 64.0, 2.0),
                scene_picnic_night: cache.file(path(SceneArt::PicnicNightSvg.path()), 64.0, 2.0),
                cache,
                desk_anim,
            }
        }
    }

    /// Decodes fetched APNG bytes using pure-Rust scaled decoding (`wasm32`-safe across Chromium,
    /// Firefox, and Safari) and installs the resulting animated [`Image`] for Day or Night.
    pub fn install_apng_bytes_scaled(
        &mut self,
        is_night: bool,
        bytes: Arc<[u8]>,
        display_pt: f32,
        scale: f32,
    ) {
        let img =
            self.cache
                .load_scaled_with_limits(bytes, display_pt, scale, wasm_scaled_apng_limits());
        if is_night {
            self.desk_apng_night = Some(img);
        } else {
            self.desk_apng_day = Some(img);
        }
    }

    /// Loads an arbitrary user avatar (PNG/WebP/etc.) from memory; render via [`smooth_image_el`].
    pub fn load_avatar_bytes(&self, bytes: impl Into<Arc<[u8]>>) -> Image {
        self.cache.load(bytes.into())
    }

    /// Returns the active Day or Night desk APNG image, if loaded.
    pub fn desk_apng(&self, is_night: bool) -> Option<&Image> {
        if is_night {
            self.desk_apng_night.as_ref()
        } else {
            self.desk_apng_day.as_ref()
        }
    }

    pub fn pixel_icon(&self, icon: PixelIcon) -> &Image {
        match icon {
            PixelIcon::PersonWoman => &self.person_woman,
            PixelIcon::PersonMan => &self.person_man,
            PixelIcon::PersonNeutral => &self.person_neutral,
        }
    }

    pub fn svg_icon(&self, icon: SvgIcon) -> &Image {
        match icon {
            SvgIcon::Morning => &self.icon_morning,
            SvgIcon::Evening => &self.icon_evening,
            SvgIcon::Schedule => &self.icon_schedule,
            SvgIcon::Letters => &self.icon_letters,
            SvgIcon::Secretary => &self.icon_secretary,
            SvgIcon::Appearance => &self.icon_appearance,
        }
    }

    /// Blocks until loaded assets decode (for deterministic headless tests & gallery snapshots).
    #[cfg(not(target_arch = "wasm32"))]
    pub fn wait_ready(&self) {
        if let Some(img) = &self.desk_apng_day {
            let _ = img.wait();
        }
        if let Some(img) = &self.desk_apng_night {
            let _ = img.wait();
        }
        let _ = self.morning_clouds.wait();
        let _ = self.person_woman.wait();
        let _ = self.person_man.wait();
        let _ = self.person_neutral.wait();
        let _ = self.icon_morning.wait();
        let _ = self.icon_evening.wait();
        let _ = self.icon_schedule.wait();
        let _ = self.icon_letters.wait();
        let _ = self.icon_secretary.wait();
        let _ = self.icon_appearance.wait();
        let _ = self.scene_first_light.wait();
        let _ = self.scene_starry.wait();
        let _ = self.scene_city_lights.wait();
        let _ = self.scene_grass_block_day.wait();
        let _ = self.scene_grass_block_night.wait();
        let _ = self.scene_picnic_day.wait();
        let _ = self.scene_picnic_night.wait();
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
