//! Launch configuration, persisted non-sensitive UI preferences, and deep-link URL parsing
//! for `gm_android`.
//!
//! Credentials (`app_token`, `session_cookie`) are NEVER read from or written to plaintext disk
//! files; they are passed strictly in memory over JNI (`jni_bridge.rs`) and persisted only in
//! Android Keystore-encrypted storage on the Java side.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use gm_core::appearance::{AppRoute, EditionKind};
use gm_core::format::{TemperatureUnit, validate_hex32_id, validate_iso_date};
use serde::{Deserialize, Serialize};

/// Default hosted GoodMorning origin matching `android/.../Server.java`.
pub const DEFAULT_SERVER_URL: &str = "https://gm.love765.me";

/// Legacy plaintext file name from early builds; proactively deleted on startup if present.
pub const LEGACY_AUTH_FILE: &str = "gm_android_auth.json";

/// Private file inside `Context.getFilesDir()` persisting local non-sensitive UI preferences.
pub const PREFS_FILE: &str = "gm_android_prefs.json";

static TMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// Non-sensitive launch context passed from `WebActivity` to the native Rust runtime.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LaunchConfig {
    #[serde(default)]
    pub server_url: String,
    #[serde(default)]
    pub initial_url: Option<String>,
    #[serde(default)]
    pub device_id: Option<String>,
    #[serde(default)]
    pub app_version_code: Option<u32>,
    #[serde(default)]
    pub app_version_name: Option<String>,
}

/// In-memory Android session credentials passed privately from `WebActivity` over JNI.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AuthConfig {
    pub app_token: Option<String>,
    pub cookie: Option<String>,
    pub signed_out: bool,
}

/// Persisted local preferences stored inside `files_dir()/gm_android_prefs.json`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LocalPrefs {
    #[serde(default)]
    pub temperature_unit: Option<String>,
}

impl LaunchConfig {
    /// Returns the normalized HTTP(S) server origin (without trailing slash).
    pub fn normalized_server_url(&self) -> String {
        normalize_origin(&self.server_url).unwrap_or_else(|| DEFAULT_SERVER_URL.to_string())
    }

    /// Formats the GoodMorning Android `User-Agent` matching `WebActivity.java`.
    pub fn user_agent(&self) -> String {
        let ver = self
            .app_version_name
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .unwrap_or("0.22");
        let mut ua = format!("GoodMorningAndroidRune GoodMorningApp/{ver}");
        if let Some(dev) = self
            .device_id
            .as_deref()
            .map(str::trim)
            .filter(|s| s.len() == 16 && s.bytes().all(|b| b.is_ascii_hexdigit()))
        {
            ua.push_str(" GoodMorningLink/");
            ua.push_str(&dev.to_ascii_lowercase());
        }
        ua
    }
}

/// Resolved destination parsed from an Android deep link or `Launcher` URL.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeepLinkTarget {
    Route(AppRoute),
    Edition {
        date: Option<String>,
        kind: EditionKind,
    },
    Chat {
        chat_id: String,
    },
    LinkPhone {
        code: String,
    },
    Initialize,
}

fn strip_prefix_ascii_case_insensitive<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    let head = s.get(..prefix.len())?;
    if head.eq_ignore_ascii_case(prefix) {
        Some(&s[prefix.len()..])
    } else {
        None
    }
}

/// Normalizes an `http://` or `https://` origin string, stripping any path/query/fragment,
/// stripping default ports (`:80` for `http`, `:443` for `https`), lowercasing host/scheme,
/// and rejecting embedded credentials or malformed schemes.
pub fn normalize_origin(raw: &str) -> Option<String> {
    let trimmed = raw.trim().trim_end_matches('/');
    let (scheme, rest) = if let Some(r) = strip_prefix_ascii_case_insensitive(trimmed, "https://") {
        ("https", r)
    } else {
        let r = strip_prefix_ascii_case_insensitive(trimmed, "http://")?;
        ("http", r)
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty()
        || authority.contains('@')
        || authority.bytes().any(|b| b <= 0x20 || b == 0x7f)
    {
        return None;
    }
    let lowered = authority.to_ascii_lowercase();
    let canonical_authority = match (scheme, lowered.rsplit_once(':')) {
        ("https", Some((host, "443"))) if !host.is_empty() => host.to_string(),
        ("http", Some((host, "80"))) if !host.is_empty() => host.to_string(),
        _ => lowered,
    };
    Some(format!("{scheme}://{canonical_authority}"))
}

/// Returns `true` strictly when `raw` is a local loopback/emulator HTTP(S) origin
/// (`127.0.0.1`, `localhost`, or `10.0.2.2`, with optional port).
pub fn is_loopback_origin(raw: &str) -> bool {
    let Some(norm) = normalize_origin(raw) else {
        return false;
    };
    let authority = norm
        .strip_prefix("https://")
        .or_else(|| norm.strip_prefix("http://"))
        .unwrap_or("");
    let host = authority.split(':').next().unwrap_or("");
    matches!(host, "127.0.0.1" | "localhost" | "10.0.2.2")
}

/// Maps `gm_app` auth routes (`/login`, `/change-password`, `/password`) to GoodMorning's real
/// gateway paths (`/login`, `/password`).
pub fn canonical_auth_path(route: &str) -> Option<&'static str> {
    match route.trim() {
        "/login" => Some("/login"),
        "/change-password" | "/password" => Some("/password"),
        _ => None,
    }
}

/// Parses a GoodMorning deep-link URL (`https://.../gm`, `http://10.0.2.2:18792/app?next=/chat?id=...`,
/// `goodmorning://schedule`, or a root-relative path `/letters`) into a typed [`DeepLinkTarget`].
pub fn parse_deep_link(raw: &str) -> Option<DeepLinkTarget> {
    let trimmed = raw.trim();
    if trimmed.is_empty()
        || trimmed
            .bytes()
            .any(|b| b <= 0x20 || b == 0x7f || b == b'\\' || b == b'<' || b == b'>')
    {
        return None;
    }

    let path_and_query = if trimmed.starts_with('/') {
        if trimmed.starts_with("//") {
            return None;
        }
        trimmed.to_string()
    } else if let Some(rest) = strip_prefix_ascii_case_insensitive(trimmed, "goodmorning://") {
        let cleaned = rest.trim_start_matches('/');
        if cleaned.is_empty() {
            return Some(DeepLinkTarget::Route(AppRoute::Morning));
        }
        format!("/{cleaned}")
    } else {
        let rest = strip_prefix_ascii_case_insensitive(trimmed, "https://")
            .or_else(|| strip_prefix_ascii_case_insensitive(trimmed, "http://"))?;
        let idx = rest.find(['/', '?', '#']);
        let tail = idx.map_or("/", |i| &rest[i..]);
        if tail.starts_with('/') {
            tail.to_string()
        } else {
            format!("/{tail}")
        }
    };

    parse_path_and_query(&path_and_query)
}

fn parse_path_and_query(raw: &str) -> Option<DeepLinkTarget> {
    let without_frag = raw.split_once('#').map_or(raw, |(p, _)| p);
    let (path, query) = match without_frag.split_once('?') {
        Some((p, q)) => (p, Some(q)),
        None => (without_frag, None),
    };
    let clean = path.strip_suffix(".html").unwrap_or(path);

    // `/app?next=/schedule` or `/app?app=25&link=<16-hex-device-id>` (emitted by `Launcher.java`).
    // Handle `/app` and `/` BEFORE `?link=` so an already-linked phone's device ID query param
    // never opens Settings -> Phones on launch.
    if clean == "/app" || clean == "/" || clean.is_empty() {
        if let Some(q) = query {
            for pair in q.split('&') {
                if let Some(next_raw) = pair.strip_prefix("next=") {
                    let decoded = percent_decode(next_raw);
                    if decoded.starts_with('/') && !decoded.starts_with("//") {
                        return parse_path_and_query(&decoded);
                    }
                }
            }
        }
        return Some(DeepLinkTarget::Route(AppRoute::Morning));
    }

    // `?link=CODE` (from LinkActivity / "Link in GoodMorning") opens Settings -> Phones prefilled.
    // Ignore 16-hex linked device IDs (only 8-char pairing codes open the pairing flow).
    if let Some(q) = query {
        for pair in q.split('&') {
            if let Some(raw_code) = pair.strip_prefix("link=") {
                let decoded = percent_decode(raw_code);
                let is_device_id = decoded.len() == 16
                    && decoded.bytes().all(|b| b.is_ascii_hexdigit());
                if !is_device_id {
                    let formatted = gm_core::secondary::format_phone_link_code(&decoded);
                    if !formatted.is_empty() {
                        return Some(DeepLinkTarget::LinkPhone { code: formatted });
                    }
                }
            }
        }
    }

    if clean == "/chat" {
        if let Some(q) = query {
            for pair in q.split('&') {
                if pair == "mode=initialize" {
                    return Some(DeepLinkTarget::Initialize);
                }
                if let Some(id) = pair.strip_prefix("id=")
                    && validate_hex32_id(id, "chat_id").is_ok()
                {
                    return Some(DeepLinkTarget::Chat {
                        chat_id: id.to_string(),
                    });
                }
            }
        }
        return Some(DeepLinkTarget::Route(AppRoute::Chat));
    }

    // `/d/YYYY-MM-DD/gm` or `/d/YYYY-MM-DD/gn`
    if let Some(rest) = clean.strip_prefix("/d/")
        && let Some((date, edition_str)) = rest.split_once('/')
        && validate_iso_date(date).is_ok()
    {
        let kind = match edition_str {
            "gm" => Some(EditionKind::Gm),
            "gn" => Some(EditionKind::Gn),
            _ => None,
        };
        if let Some(kind) = kind {
            return Some(DeepLinkTarget::Edition {
                date: Some(date.to_string()),
                kind,
            });
        }
    }

    // `/gm/YYYY-MM-DD` or `/gn/YYYY-MM-DD`
    if let Some(date) = clean.strip_prefix("/gm/")
        && validate_iso_date(date).is_ok()
    {
        return Some(DeepLinkTarget::Edition {
            date: Some(date.to_string()),
            kind: EditionKind::Gm,
        });
    }
    if let Some(date) = clean.strip_prefix("/gn/")
        && validate_iso_date(date).is_ok()
    {
        return Some(DeepLinkTarget::Edition {
            date: Some(date.to_string()),
            kind: EditionKind::Gn,
        });
    }

    if clean == "/initialize" {
        return Some(DeepLinkTarget::Initialize);
    }

    AppRoute::from_path(without_frag).map(DeepLinkTarget::Route)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

const fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// Returns the Android app private files directory (or `None` when not running inside Android).
pub fn app_files_dir() -> Option<PathBuf> {
    #[cfg(target_os = "android")]
    {
        rune::android::files_dir()
    }
    #[cfg(not(target_os = "android"))]
    {
        None
    }
}

/// Proactively removes any legacy plaintext `gm_android_auth.json` file if present on disk.
pub fn remove_legacy_auth_file(dir: Option<&Path>) {
    if let Some(dir) = dir {
        let _ = std::fs::remove_file(dir.join(LEGACY_AUTH_FILE));
    }
}

/// Loads the saved [`TemperatureUnit`] preference from `dir/gm_android_prefs.json`.
pub fn load_temperature_unit(dir: Option<&Path>) -> TemperatureUnit {
    let Some(dir) = dir else {
        return TemperatureUnit::Celsius;
    };
    let path = dir.join(PREFS_FILE);
    let prefs = std::fs::read_to_string(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<LocalPrefs>(&s).ok())
        .unwrap_or_default();
    match prefs.temperature_unit.as_deref() {
        Some("F" | "f" | "fahrenheit") => TemperatureUnit::Fahrenheit,
        _ => TemperatureUnit::Celsius,
    }
}

/// Persists [`TemperatureUnit`] atomically into `dir/gm_android_prefs.json`.
pub fn save_temperature_unit(dir: Option<&Path>, unit: TemperatureUnit) {
    let Some(dir) = dir else {
        return;
    };
    let prefs = LocalPrefs {
        temperature_unit: Some(match unit {
            TemperatureUnit::Celsius => "C".to_string(),
            TemperatureUnit::Fahrenheit => "F".to_string(),
        }),
    };
    if let Ok(json) = serde_json::to_string(&prefs) {
        let _ = write_file_atomic(dir, PREFS_FILE, json.as_bytes());
    }
}

/// Atomically writes `bytes` to `dir/filename` via a uniquely named sibling temp file + `rename`.
pub fn write_file_atomic(dir: &Path, filename: &str, bytes: &[u8]) -> std::io::Result<()> {
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!(".{filename}.{}.{seq}.tmp", std::process::id()));
    let dst = dir.join(filename);
    if let Err(err) = std::fs::write(&tmp, bytes) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp, &dst) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_launcher_and_direct_deep_links() {
        assert_eq!(
            parse_deep_link("https://gm.love765.me/app?app=24&next=/schedule"),
            Some(DeepLinkTarget::Route(AppRoute::Schedule))
        );
        assert_eq!(
            parse_deep_link(
                "http://10.0.2.2:18792/app?next=%2Fchat%3Fid%3Daaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"
            ),
            Some(DeepLinkTarget::Chat {
                chat_id: "a".repeat(32)
            })
        );
        assert_eq!(
            parse_deep_link("https://gm.love765.me/d/2026-10-13/gn"),
            Some(DeepLinkTarget::Edition {
                date: Some("2026-10-13".to_string()),
                kind: EditionKind::Gn,
            })
        );
        assert_eq!(
            parse_deep_link("goodmorning://letters"),
            Some(DeepLinkTarget::Route(AppRoute::Letters))
        );
        assert_eq!(
            parse_deep_link("/about-me"),
            Some(DeepLinkTarget::Route(AppRoute::AboutMe))
        );
        assert_eq!(
            parse_deep_link("https://gm.love765.me/chat?mode=initialize"),
            Some(DeepLinkTarget::Initialize)
        );
        assert_eq!(
            parse_deep_link("https://gm.love765.me/gm?link=abcd2345"),
            Some(DeepLinkTarget::LinkPhone {
                code: "ABCD-2345".to_string()
            })
        );
        assert_eq!(
            parse_deep_link("https://gm.love765.me/app?next=%2Fchat%3Flink%3Dabcd-2345"),
            Some(DeepLinkTarget::LinkPhone {
                code: "ABCD-2345".to_string()
            })
        );
        // Launcher.java always appends `?app=25&link=<16-hex-device-id>` on `/app` for linked
        // phones — must open Morning (or `next=`), NEVER Settings -> Phones.
        assert_eq!(
            parse_deep_link("https://gm.love765.me/app?app=25&link=0123456789abcdef"),
            Some(DeepLinkTarget::Route(AppRoute::Morning))
        );
        assert_eq!(
            parse_deep_link(
                "https://gm.love765.me/app?app=25&link=0123456789abcdef&next=%2Fschedule"
            ),
            Some(DeepLinkTarget::Route(AppRoute::Schedule))
        );
        assert_eq!(
            parse_deep_link("https://gm.love765.me/chat?link=abcd2345"),
            Some(DeepLinkTarget::LinkPhone {
                code: "ABCD-2345".to_string()
            })
        );
        assert_eq!(
            parse_deep_link("https://gm.love765.me/chat?link=0123456789abcdef"),
            Some(DeepLinkTarget::Route(AppRoute::Chat))
        );
    }

    #[test]
    fn normalizes_origins_checks_loopback_and_maps_auth_paths() {
        assert_eq!(
            normalize_origin("https://GM.Love765.me:443/gm"),
            Some("https://gm.love765.me".to_string())
        );
        assert_eq!(
            normalize_origin("http://10.0.2.2:18792/"),
            Some("http://10.0.2.2:18792".to_string())
        );
        assert_eq!(normalize_origin("https://user:pw@gm.love765.me"), None);
        assert_eq!(normalize_origin("javascript:alert(1)"), None);

        assert!(is_loopback_origin("http://127.0.0.1:18792"));
        assert!(is_loopback_origin("http://localhost:8080"));
        assert!(is_loopback_origin("http://10.0.2.2:18792"));
        assert!(!is_loopback_origin("https://gm.love765.me"));
        assert!(!is_loopback_origin("http://evil.example:8080"));

        assert_eq!(canonical_auth_path("/login"), Some("/login"));
        assert_eq!(canonical_auth_path("/change-password"), Some("/password"));
        assert_eq!(canonical_auth_path("/password"), Some("/password"));
        assert_eq!(canonical_auth_path("/logout"), None);
    }

    #[test]
    fn parses_schemes_ascii_case_insensitively() {
        assert_eq!(
            normalize_origin("HTTPS://GM.Love765.me:443/gm"),
            Some("https://gm.love765.me".to_string())
        );
        assert_eq!(
            normalize_origin("HTTP://10.0.2.2:18792/"),
            Some("http://10.0.2.2:18792".to_string())
        );
        assert!(is_loopback_origin("HTTP://LOCALHOST:8080"));
        assert_eq!(
            parse_deep_link("HTTPS://gm.love765.me/app?next=/schedule"),
            Some(DeepLinkTarget::Route(AppRoute::Schedule))
        );
        assert_eq!(
            parse_deep_link("HTTP://127.0.0.1:18792/d/2026-10-13/gm"),
            Some(DeepLinkTarget::Edition {
                date: Some("2026-10-13".to_string()),
                kind: EditionKind::Gm,
            })
        );
        assert_eq!(
            parse_deep_link("GoodMorning://letters"),
            Some(DeepLinkTarget::Route(AppRoute::Letters))
        );
        assert_eq!(
            parse_deep_link("GOODMORNING://"),
            Some(DeepLinkTarget::Route(AppRoute::Morning))
        );
        assert_eq!(parse_deep_link("中文://letters"), None);
    }

    #[test]
    fn temperature_unit_persists_atomically_and_legacy_auth_removed() {
        let dir = std::env::temp_dir().join(format!("gm_android_prefs_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(LEGACY_AUTH_FILE), b"{}").unwrap();
        remove_legacy_auth_file(Some(&dir));
        assert!(!dir.join(LEGACY_AUTH_FILE).exists());

        assert_eq!(load_temperature_unit(Some(&dir)), TemperatureUnit::Celsius);
        save_temperature_unit(Some(&dir), TemperatureUnit::Fahrenheit);
        assert_eq!(
            load_temperature_unit(Some(&dir)),
            TemperatureUnit::Fahrenheit
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
