//! Strong domain and navigation types matching `src/goodmorning/web/color_schemes.py` and web routes.

use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

/// Cookie name used by GoodMorning to persist per-device appearance (`"soft.morning-sky.starry"`).
pub const APPEARANCE_COOKIE_NAME: &str = "GoodMorningAppearance";

/// Retired day color scheme code that falls back to [`DayScheme::MorningSky`].
pub const RETIRED_DAY_SCHEME: &str = "sunlit-garden";

/// Error returned when parsing appearance values, cookies, or enums.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppearanceError(pub String);

impl fmt::Display for AppearanceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for AppearanceError {}

/// Supported website interface languages (`"en"` and `"zh-CN"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub enum Locale {
    #[default]
    #[serde(rename = "en")]
    En,
    #[serde(rename = "zh-CN")]
    ZhCn,
}

impl Locale {
    pub const ALL: [Locale; 2] = [Locale::En, Locale::ZhCn];

    pub const fn as_str(self) -> &'static str {
        match self {
            Locale::En => "en",
            Locale::ZhCn => "zh-CN",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            Locale::En => "English",
            Locale::ZhCn => "简体中文",
        }
    }

    pub const fn other(self) -> Self {
        match self {
            Locale::En => Locale::ZhCn,
            Locale::ZhCn => Locale::En,
        }
    }
}

impl fmt::Display for Locale {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for Locale {
    type Err = AppearanceError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "en" => Ok(Locale::En),
            "zh-CN" => Ok(Locale::ZhCn),
            _ => Err(AppearanceError(format!("Unsupported locale: {s}"))),
        }
    }
}

/// Visual component style (`"soft"` or `"pixel"`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StyleKind {
    #[default]
    Soft,
    Pixel,
}

impl StyleKind {
    pub const ALL: [StyleKind; 2] = [StyleKind::Soft, StyleKind::Pixel];

    pub const fn as_str(self) -> &'static str {
        match self {
            StyleKind::Soft => "soft",
            StyleKind::Pixel => "pixel",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            StyleKind::Soft => "Soft",
            StyleKind::Pixel => "Pixel",
        }
    }
}

impl fmt::Display for StyleKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for StyleKind {
    type Err = AppearanceError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "soft" => Ok(StyleKind::Soft),
            "pixel" => Ok(StyleKind::Pixel),
            _ => Err(AppearanceError(format!("Unsupported style: {s}"))),
        }
    }
}

/// Daytime color scheme and scenery palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum DayScheme {
    Classic,
    Warm,
    #[default]
    #[serde(alias = "sunlit-garden")]
    MorningSky,
    FirstLight,
    GrassBlock,
    Picnic,
}

impl DayScheme {
    pub const ALL: [DayScheme; 6] = [
        DayScheme::Classic,
        DayScheme::Warm,
        DayScheme::MorningSky,
        DayScheme::FirstLight,
        DayScheme::GrassBlock,
        DayScheme::Picnic,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            DayScheme::Classic => "classic",
            DayScheme::Warm => "warm",
            DayScheme::MorningSky => "morning-sky",
            DayScheme::FirstLight => "first-light",
            DayScheme::GrassBlock => "grass-block",
            DayScheme::Picnic => "picnic",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            DayScheme::Classic => "Classic",
            DayScheme::Warm => "Warm",
            DayScheme::MorningSky => "Morning Sky",
            DayScheme::FirstLight => "First Light",
            DayScheme::GrassBlock => "Grass Block",
            DayScheme::Picnic => "Picnic",
        }
    }

    /// Strict parser rejecting retired palettes (matches `color_schemes.validate`).
    pub fn parse_strict(s: &str) -> Result<Self, AppearanceError> {
        match s {
            "classic" => Ok(DayScheme::Classic),
            "warm" => Ok(DayScheme::Warm),
            "morning-sky" => Ok(DayScheme::MorningSky),
            "first-light" => Ok(DayScheme::FirstLight),
            "grass-block" => Ok(DayScheme::GrassBlock),
            "picnic" => Ok(DayScheme::Picnic),
            _ => Err(AppearanceError(format!("Unsupported day scheme: {s}"))),
        }
    }

    /// Lenient parser mapping retired `"sunlit-garden"` to [`DayScheme::MorningSky`]
    /// (matches `color_schemes.saved`).
    pub fn parse_saved(s: &str) -> Result<Self, AppearanceError> {
        if s == RETIRED_DAY_SCHEME {
            return Ok(DayScheme::default());
        }
        Self::parse_strict(s)
    }
}

impl fmt::Display for DayScheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for DayScheme {
    type Err = AppearanceError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::parse_saved(s)
    }
}

/// Nighttime color scheme and scenery palette.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum NightScheme {
    Classic,
    #[default]
    Starry,
    CityLights,
    MidnightViolet,
    GrassBlock,
    Picnic,
}

impl NightScheme {
    pub const ALL: [NightScheme; 6] = [
        NightScheme::Classic,
        NightScheme::Starry,
        NightScheme::CityLights,
        NightScheme::MidnightViolet,
        NightScheme::GrassBlock,
        NightScheme::Picnic,
    ];

    pub const fn as_str(self) -> &'static str {
        match self {
            NightScheme::Classic => "classic",
            NightScheme::Starry => "starry",
            NightScheme::CityLights => "city-lights",
            NightScheme::MidnightViolet => "midnight-violet",
            NightScheme::GrassBlock => "grass-block",
            NightScheme::Picnic => "picnic",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            NightScheme::Classic => "Classic",
            NightScheme::Starry => "Starry",
            NightScheme::CityLights => "City Lights",
            NightScheme::MidnightViolet => "Midnight Violet",
            NightScheme::GrassBlock => "Grass Block",
            NightScheme::Picnic => "Picnic",
        }
    }
}

impl fmt::Display for NightScheme {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for NightScheme {
    type Err = AppearanceError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "classic" => Ok(NightScheme::Classic),
            "starry" => Ok(NightScheme::Starry),
            "city-lights" => Ok(NightScheme::CityLights),
            "midnight-violet" => Ok(NightScheme::MidnightViolet),
            "grass-block" => Ok(NightScheme::GrassBlock),
            "picnic" => Ok(NightScheme::Picnic),
            _ => Err(AppearanceError(format!("Unsupported night scheme: {s}"))),
        }
    }
}

/// Combined device appearance settings (`style`, `day`, `night`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
pub struct Appearance {
    #[serde(default)]
    pub style: StyleKind,
    pub day: DayScheme,
    pub night: NightScheme,
}

impl Appearance {
    pub const fn new(style: StyleKind, day: DayScheme, night: NightScheme) -> Self {
        Self { style, day, night }
    }

    /// Serializes to the `GoodMorningAppearance` cookie value (`"soft.morning-sky.starry"`).
    pub fn to_cookie(self) -> String {
        format!(
            "{}.{}.{}",
            self.style.as_str(),
            self.day.as_str(),
            self.night.as_str()
        )
    }

    /// Parses a `GoodMorningAppearance` cookie value, applying the retired `"sunlit-garden"`
    /// fallback to [`DayScheme::MorningSky`] without modifying `style` or `night`.
    pub fn from_cookie(raw: &str) -> Result<Self, AppearanceError> {
        let mut parts = raw.split('.');
        let style_raw = parts
            .next()
            .ok_or_else(|| AppearanceError("Invalid color scheme cookie".to_string()))?;
        let day_raw = parts
            .next()
            .ok_or_else(|| AppearanceError("Invalid color scheme cookie".to_string()))?;
        let night_raw = parts
            .next()
            .ok_or_else(|| AppearanceError("Invalid color scheme cookie".to_string()))?;
        if parts.next().is_some() {
            return Err(AppearanceError("Invalid color scheme cookie".to_string()));
        }
        Ok(Self {
            style: StyleKind::from_str(style_raw)?,
            day: DayScheme::parse_saved(day_raw)?,
            night: NightScheme::from_str(night_raw)?,
        })
    }
}

/// Daily briefing edition (`"gm"` Morning or `"gn"` Evening).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum EditionKind {
    #[default]
    Gm,
    Gn,
}

impl EditionKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            EditionKind::Gm => "gm",
            EditionKind::Gn => "gn",
        }
    }

    pub const fn label(self) -> &'static str {
        match self {
            EditionKind::Gm => "Morning",
            EditionKind::Gn => "Evening",
        }
    }

    pub const fn is_night(self) -> bool {
        matches!(self, EditionKind::Gn)
    }
}

impl fmt::Display for EditionKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for EditionKind {
    type Err = AppearanceError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "gm" => Ok(EditionKind::Gm),
            "gn" => Ok(EditionKind::Gn),
            _ => Err(AppearanceError(format!("Unsupported edition kind: {s}"))),
        }
    }
}

/// Top-level GoodMorning application routes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AppRoute {
    Morning,
    Evening,
    Schedule,
    Chat,
    Letters,
    AboutMe,
    Initialize,
    Offline(EditionKind),
}

impl AppRoute {
    /// Canonical root-relative URL path for this route.
    pub const fn path(self) -> &'static str {
        match self {
            AppRoute::Morning => "/gm",
            AppRoute::Evening => "/gn",
            AppRoute::Schedule => "/schedule",
            AppRoute::Chat => "/chat",
            AppRoute::Letters => "/letters",
            AppRoute::AboutMe => "/about-me",
            AppRoute::Initialize => "/chat?mode=initialize",
            AppRoute::Offline(EditionKind::Gm) => "/offline/gm",
            AppRoute::Offline(EditionKind::Gn) => "/offline/gn",
        }
    }

    /// Corresponding `page` query value for `GET /api/ui/bootstrap?page=<name>`.
    pub const fn bootstrap_page(self) -> Option<&'static str> {
        match self {
            AppRoute::Morning => Some("gm"),
            AppRoute::Evening => Some("gn"),
            AppRoute::Schedule => Some("schedule"),
            AppRoute::Chat => Some("chat"),
            AppRoute::Letters => Some("letters"),
            AppRoute::AboutMe => Some("about-me"),
            AppRoute::Initialize => Some("initialize"),
            AppRoute::Offline(_) => None,
        }
    }

    /// Parses a root-relative path (optionally including `?mode=initialize` or `.html` suffix).
    pub fn from_path(path: &str) -> Option<Self> {
        let (clean, query) = match path.split_once('?') {
            Some((p, q)) => (p, Some(q)),
            None => (path, None),
        };
        let clean = clean.strip_suffix(".html").unwrap_or(clean);
        match clean {
            "/" | "/index" | "/gm" => Some(AppRoute::Morning),
            "/gn" => Some(AppRoute::Evening),
            "/schedule" => Some(AppRoute::Schedule),
            "/chat" => {
                if query.is_some_and(|q| q.split('&').any(|pair| pair == "mode=initialize")) {
                    Some(AppRoute::Initialize)
                } else {
                    Some(AppRoute::Chat)
                }
            }
            "/letters" => Some(AppRoute::Letters),
            "/about-me" => Some(AppRoute::AboutMe),
            "/offline/gm" => Some(AppRoute::Offline(EditionKind::Gm)),
            "/offline/gn" => Some(AppRoute::Offline(EditionKind::Gn)),
            _ if clean.starts_with("/letters/") => Some(AppRoute::Letters),
            _ if clean.starts_with("/d/") && clean.ends_with("/gm") => Some(AppRoute::Morning),
            _ if clean.starts_with("/d/") && clean.ends_with("/gn") => Some(AppRoute::Evening),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_appearance_matches_python() {
        let default = Appearance::default();
        assert_eq!(default.style, StyleKind::Soft);
        assert_eq!(default.day, DayScheme::MorningSky);
        assert_eq!(default.night, NightScheme::Starry);
        assert_eq!(default.to_cookie(), "soft.morning-sky.starry");
    }

    #[test]
    fn cookie_round_trip_and_retired_sunlit_garden_fallback() {
        let parsed = Appearance::from_cookie("pixel.picnic.city-lights").unwrap();
        assert_eq!(
            parsed,
            Appearance::new(StyleKind::Pixel, DayScheme::Picnic, NightScheme::CityLights)
        );
        assert_eq!(parsed.to_cookie(), "pixel.picnic.city-lights");

        // Retired "sunlit-garden" maps to morning-sky without changing style or night.
        let retired = Appearance::from_cookie("pixel.sunlit-garden.midnight-violet").unwrap();
        assert_eq!(
            retired,
            Appearance::new(
                StyleKind::Pixel,
                DayScheme::MorningSky,
                NightScheme::MidnightViolet
            )
        );
        assert_eq!(retired.to_cookie(), "pixel.morning-sky.midnight-violet");
    }

    #[test]
    fn cookie_rejects_invalid_shapes_and_codes() {
        assert!(Appearance::from_cookie("soft.morning-sky").is_err());
        assert!(Appearance::from_cookie("soft.morning-sky.starry.extra").is_err());
        assert!(Appearance::from_cookie("unknown.morning-sky.starry").is_err());
        assert!(Appearance::from_cookie("soft.unknown.starry").is_err());
        assert!(Appearance::from_cookie("soft.morning-sky.unknown").is_err());
        assert!(DayScheme::parse_strict("sunlit-garden").is_err());
    }

    #[test]
    fn appearance_json_defaults_missing_style_to_soft_and_accepts_retired() {
        let legacy: Appearance =
            serde_json::from_str(r#"{"day":"sunlit-garden","night":"city-lights"}"#).unwrap();
        assert_eq!(
            legacy,
            Appearance::new(
                StyleKind::Soft,
                DayScheme::MorningSky,
                NightScheme::CityLights
            )
        );
    }

    #[test]
    fn locale_and_routes() {
        assert_eq!(serde_json::to_string(&Locale::En).unwrap(), r#""en""#);
        assert_eq!(serde_json::to_string(&Locale::ZhCn).unwrap(), r#""zh-CN""#);
        assert_eq!(Locale::from_str("zh-CN").unwrap(), Locale::ZhCn);
        assert_eq!(Locale::En.other(), Locale::ZhCn);

        assert_eq!(AppRoute::from_path("/"), Some(AppRoute::Morning));
        assert_eq!(AppRoute::from_path("/gn.html"), Some(AppRoute::Evening));
        assert_eq!(
            AppRoute::from_path("/chat?mode=initialize"),
            Some(AppRoute::Initialize)
        );
        assert_eq!(
            AppRoute::from_path("/offline/gn"),
            Some(AppRoute::Offline(EditionKind::Gn))
        );
        assert_eq!(
            AppRoute::from_path("/d/2026-10-10/gm"),
            Some(AppRoute::Morning)
        );
        assert_eq!(AppRoute::AboutMe.bootstrap_page(), Some("about-me"));
        assert_eq!(AppRoute::Offline(EditionKind::Gm).bootstrap_page(), None);
    }
}
