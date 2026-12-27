//! Pure-Rust URL parsing, deep-link resolution, and History URL formatting for `gm_web`.
//!
//! Kept platform-independent so all route, deep-link, auth-route, and query-preservation rules
//! are directly unit-testable on host Linux as well as inside `wasm32-unknown-unknown`.

use gm_core::appearance::{AppRoute, EditionKind};
use gm_core::format::{validate_hex32_id, validate_iso_date};
use gm_core::schedule::ScheduleMode;

/// Parsed browser URL state for GoodMorning's web routes and query parameters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedWebLocation {
    pub route: AppRoute,
    pub edition_date: Option<String>,
    pub schedule_mode: Option<ScheduleMode>,
    pub schedule_offset: Option<i32>,
    pub chat_id: Option<String>,
    pub letter_week: Option<String>,
    pub link_code: Option<String>,
    pub preserve_ui_rune: bool,
    pub preserve_cpu: bool,
    pub preserve_webgl2: bool,
}

impl Default for ParsedWebLocation {
    fn default() -> Self {
        Self {
            route: AppRoute::Morning,
            edition_date: None,
            schedule_mode: None,
            schedule_offset: None,
            chat_id: None,
            letter_week: None,
            link_code: None,
            preserve_ui_rune: false,
            preserve_cpu: false,
            preserve_webgl2: false,
        }
    }
}

/// Splits an absolute or root-relative URL string into `(pathname, search_without_question_mark)`.
pub fn split_url_path_and_query(raw: &str) -> (&str, &str) {
    let without_hash = raw.split_once('#').map_or(raw, |(head, _)| head);
    let path_and_query = if let Some(rest) = without_hash
        .strip_prefix("https://")
        .or_else(|| without_hash.strip_prefix("http://"))
    {
        match rest.find(['/', '?']) {
            Some(idx) => &rest[idx..],
            None => "/",
        }
    } else {
        without_hash
    };
    match path_and_query.split_once('?') {
        Some((p, q)) => (if p.is_empty() { "/" } else { p }, q),
        None => (
            if path_and_query.is_empty() {
                "/"
            } else {
                path_and_query
            },
            "",
        ),
    }
}

fn find_query_param<'a>(search: &'a str, key: &str) -> Option<&'a str> {
    let trimmed = search.strip_prefix('?').unwrap_or(search);
    for pair in trimmed.split('&') {
        if pair.is_empty() {
            continue;
        }
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == key {
            return Some(v);
        }
    }
    None
}

/// Parses GoodMorning's browser pathname and search query into a [`ParsedWebLocation`].
pub fn parse_web_location(pathname: &str, search: &str) -> ParsedWebLocation {
    parse_web_location_with_default(pathname, search, None)
}

/// Parses GoodMorning's browser pathname and search query, applying `default_route_hint` (from
/// `<meta name="gm-default-route">`, e.g. `"/gn"` or `"/chat"` on hosted subdomains) when the
/// browser pathname is `/` or `/index.html`.
pub fn parse_web_location_with_default(
    pathname: &str,
    search: &str,
    default_route_hint: Option<&str>,
) -> ParsedWebLocation {
    let query = search.strip_prefix('?').unwrap_or(search);
    let preserve_ui_rune = find_query_param(query, "ui") == Some("rune");
    let preserve_cpu = find_query_param(query, "cpu") == Some("1");
    let preserve_webgl2 = find_query_param(query, "webgl2") == Some("1");
    let link_code = find_query_param(query, "link")
        .map(gm_core::secondary::format_phone_link_code)
        .filter(|s| !s.is_empty());
    let raw_clean = pathname.strip_suffix(".html").unwrap_or(pathname);
    let clean = if matches!(raw_clean, "" | "/" | "/index")
        && let Some(hint) = default_route_hint.filter(|h| h.starts_with('/'))
    {
        hint.strip_suffix(".html").unwrap_or(hint)
    } else {
        raw_clean
    };

    let mut parsed = ParsedWebLocation {
        link_code,
        preserve_ui_rune,
        preserve_cpu,
        preserve_webgl2,
        ..ParsedWebLocation::default()
    };

    if clean == "/initialize" {
        parsed.route = AppRoute::Initialize;
        return parsed;
    }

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
            parsed.route = match kind {
                EditionKind::Gm => AppRoute::Morning,
                EditionKind::Gn => AppRoute::Evening,
            };
            parsed.edition_date = Some(date.to_string());
            return parsed;
        }
    }

    if let Some(week) = clean.strip_prefix("/letters/")
        && validate_iso_date(week).is_ok()
    {
        parsed.route = AppRoute::Letters;
        parsed.letter_week = Some(week.to_string());
        return parsed;
    }

    if clean == "/letters" {
        parsed.route = AppRoute::Letters;
        if let Some(week) = find_query_param(query, "week")
            && validate_iso_date(week).is_ok()
        {
            parsed.letter_week = Some(week.to_string());
        }
        return parsed;
    }

    if clean == "/schedule" {
        parsed.route = AppRoute::Schedule;
        let view = find_query_param(query, "view");
        if view == Some("day") {
            parsed.schedule_mode = Some(ScheduleMode::Day);
            if let Some(raw_day) = find_query_param(query, "day")
                && let Ok(offset) = raw_day.parse::<i32>()
            {
                parsed.schedule_offset = Some(offset.clamp(-21, 21));
            }
        } else if view == Some("week") || find_query_param(query, "week").is_some() {
            parsed.schedule_mode = Some(ScheduleMode::Week);
            if let Some(raw_week) = find_query_param(query, "week")
                && let Ok(offset) = raw_week.parse::<i32>()
            {
                parsed.schedule_offset = Some(offset.clamp(-3, 3));
            }
        }
        return parsed;
    }

    if clean == "/chat" {
        if find_query_param(query, "mode") == Some("initialize") {
            parsed.route = AppRoute::Initialize;
            return parsed;
        }
        parsed.route = AppRoute::Chat;
        if let Some(id) = find_query_param(query, "id")
            && validate_hex32_id(id, "chat_id").is_ok()
        {
            parsed.chat_id = Some(id.to_string());
        }
        return parsed;
    }

    let path_with_query = if query.is_empty() {
        clean.to_string()
    } else {
        format!("{clean}?{query}")
    };
    parsed.route = AppRoute::from_path(&path_with_query).unwrap_or(AppRoute::Morning);
    parsed
}

/// Formats a canonical root-relative browser URL for `history.pushState`, preserving `?ui=rune`,
/// `?cpu=1`, and `?webgl2=1` flags when the session was launched with them.
pub fn format_web_url(
    route: AppRoute,
    edition_date: Option<&str>,
    chat_id: Option<&str>,
    letter_week: Option<&str>,
    preserve_ui_rune: bool,
    preserve_cpu: bool,
    preserve_webgl2: bool,
) -> String {
    let mut query_parts: Vec<String> = Vec::new();

    let base_path = match route {
        AppRoute::Morning => {
            if let Some(date) = edition_date.filter(|d| validate_iso_date(d).is_ok()) {
                format!("/d/{date}/gm")
            } else {
                "/gm".to_string()
            }
        }
        AppRoute::Evening => {
            if let Some(date) = edition_date.filter(|d| validate_iso_date(d).is_ok()) {
                format!("/d/{date}/gn")
            } else {
                "/gn".to_string()
            }
        }
        AppRoute::Schedule => "/schedule".to_string(),
        AppRoute::Chat => {
            if let Some(id) = chat_id.filter(|id| validate_hex32_id(id, "chat_id").is_ok()) {
                query_parts.push(format!("id={id}"));
            }
            "/chat".to_string()
        }
        AppRoute::Initialize => {
            query_parts.push("mode=initialize".to_string());
            "/chat".to_string()
        }
        AppRoute::Letters => {
            if let Some(week) = letter_week.filter(|w| validate_iso_date(w).is_ok()) {
                format!("/letters/{week}")
            } else {
                "/letters".to_string()
            }
        }
        AppRoute::AboutMe => "/about-me".to_string(),
        AppRoute::Offline(EditionKind::Gm) => "/offline/gm".to_string(),
        AppRoute::Offline(EditionKind::Gn) => "/offline/gn".to_string(),
    };

    if preserve_ui_rune {
        query_parts.push("ui=rune".to_string());
    }
    if preserve_cpu {
        query_parts.push("cpu=1".to_string());
    }
    if preserve_webgl2 {
        query_parts.push("webgl2=1".to_string());
    }

    if query_parts.is_empty() {
        base_path
    } else {
        format!("{base_path}?{}", query_parts.join("&"))
    }
}

/// Validates and normalizes a same-origin auth route for GoodMorning's hosted gateway.
/// Maps `gm_app`'s `"/change-password"` to GoodMorning's actual gateway route `"/password"`.
pub fn normalize_web_auth_route(path: &str) -> Option<&'static str> {
    match path {
        "/login" => Some("/login"),
        "/password" | "/change-password" => Some("/password"),
        "/logout" => Some("/logout"),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_goodmorning_routes_and_deep_links() {
        assert_eq!(parse_web_location("/", "").route, AppRoute::Morning);
        assert_eq!(
            parse_web_location_with_default("/", "?ui=rune", Some("/gn")).route,
            AppRoute::Evening
        );
        assert_eq!(
            parse_web_location_with_default("/index.html", "?ui=rune", Some("/chat")).route,
            AppRoute::Chat
        );
        assert_eq!(
            parse_web_location("/gm", "?ui=rune&cpu=1&webgl2=1"),
            ParsedWebLocation {
                route: AppRoute::Morning,
                preserve_ui_rune: true,
                preserve_cpu: true,
                preserve_webgl2: true,
                ..Default::default()
            }
        );
        assert_eq!(parse_web_location("/gn", "").route, AppRoute::Evening);
        assert_eq!(
            parse_web_location("/initialize", "").route,
            AppRoute::Initialize
        );
        assert_eq!(
            parse_web_location("/chat", "?mode=initialize").route,
            AppRoute::Initialize
        );
        assert_eq!(
            parse_web_location("/offline/gm", "").route,
            AppRoute::Offline(EditionKind::Gm)
        );
        assert_eq!(
            parse_web_location("/offline/gn", "").route,
            AppRoute::Offline(EditionKind::Gn)
        );
        assert_eq!(parse_web_location("/about-me", "").route, AppRoute::AboutMe);

        let pinned = parse_web_location("/d/2026-10-12/gn", "?ui=rune");
        assert_eq!(pinned.route, AppRoute::Evening);
        assert_eq!(pinned.edition_date.as_deref(), Some("2026-10-12"));
        assert!(pinned.preserve_ui_rune);

        let sched = parse_web_location("/schedule", "?view=day&day=-2&ui=rune");
        assert_eq!(sched.route, AppRoute::Schedule);
        assert_eq!(sched.schedule_mode, Some(ScheduleMode::Day));
        assert_eq!(sched.schedule_offset, Some(-2));

        let cid = "a".repeat(32);
        let chat = parse_web_location("/chat", &format!("?id={cid}&ui=rune"));
        assert_eq!(chat.route, AppRoute::Chat);
        assert_eq!(chat.chat_id.as_deref(), Some(cid.as_str()));

        let letter = parse_web_location("/letters/2026-10-12", "");
        assert_eq!(letter.route, AppRoute::Letters);
        assert_eq!(letter.letter_week.as_deref(), Some("2026-10-12"));

        let linked = parse_web_location("/chat", "?link=abcd2345&ui=rune");
        assert_eq!(linked.route, AppRoute::Chat);
        assert_eq!(linked.link_code.as_deref(), Some("ABCD-2345"));
        assert!(linked.preserve_ui_rune);
    }

    #[test]
    fn formats_urls_preserving_ui_cpu_and_webgl2_flags() {
        assert_eq!(
            format_web_url(AppRoute::Schedule, None, None, None, true, false, false),
            "/schedule?ui=rune"
        );
        assert_eq!(
            format_web_url(
                AppRoute::Morning,
                Some("2026-10-12"),
                None,
                None,
                true,
                true,
                false
            ),
            "/d/2026-10-12/gm?ui=rune&cpu=1"
        );
        assert_eq!(
            format_web_url(AppRoute::Evening, None, None, None, false, false, true),
            "/gn?webgl2=1"
        );
        let cid = "b".repeat(32);
        assert_eq!(
            format_web_url(AppRoute::Chat, None, Some(&cid), None, true, false, true),
            format!("/chat?id={cid}&ui=rune&webgl2=1")
        );
        assert_eq!(
            format_web_url(AppRoute::Initialize, None, None, None, true, false, false),
            "/chat?mode=initialize&ui=rune"
        );
        assert_eq!(
            format_web_url(
                AppRoute::Letters,
                None,
                None,
                Some("2026-10-12"),
                false,
                false,
                false
            ),
            "/letters/2026-10-12"
        );
    }

    #[test]
    fn splits_absolute_and_relative_urls() {
        assert_eq!(
            split_url_path_and_query("http://127.0.0.1:8765/schedule?view=day&ui=rune#top"),
            ("/schedule", "view=day&ui=rune")
        );
        assert_eq!(
            split_url_path_and_query("/d/2026-10-13/gm?ui=rune"),
            ("/d/2026-10-13/gm", "ui=rune")
        );
    }

    #[test]
    fn auth_route_normalization() {
        assert_eq!(normalize_web_auth_route("/login"), Some("/login"));
        assert_eq!(normalize_web_auth_route("/password"), Some("/password"));
        assert_eq!(
            normalize_web_auth_route("/change-password"),
            Some("/password")
        );
        assert_eq!(normalize_web_auth_route("/logout"), Some("/logout"));
        assert_eq!(normalize_web_auth_route("https://evil.example/login"), None);
        assert_eq!(normalize_web_auth_route("//evil.example"), None);
    }
}
