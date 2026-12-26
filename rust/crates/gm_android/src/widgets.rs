//! Android home-screen widget snapshot & refresh hook (`gm_android::widgets`).
//!
//! Writes a compact atomic `widget_snapshot.json` into `rune::android::files_dir()` off the UI
//! thread and broadcasts explicit `APPWIDGET_UPDATE` refreshes via
//! `rune::android::request_widget_update` so GoodMorning's Java `Widgets$*` providers stay in
//! sync without ever loading `libgoodmorning_android.so` on launcher broadcasts.

use std::path::Path;

use gm_core::appearance::{Appearance, Locale};
use gm_core::format::TemperatureUnit;
use serde::Serialize;

use crate::config::{app_files_dir, write_file_atomic};

/// Atomic snapshot filename written under `Context.getFilesDir()`.
pub const WIDGET_SNAPSHOT_FILE: &str = "widget_snapshot.json";

/// All GoodMorning Java `AppWidgetProvider` subclasses declared in `AndroidManifest.xml`.
pub const WIDGET_PROVIDERS: &[&str] = &[
    ".Widgets$Today",
    ".Widgets$Checklist",
    ".Widgets$Week",
    ".Widgets$Chat",
    ".Widgets$Portrait",
    ".Widgets$Briefing",
    ".Widgets$News",
    ".Widgets$Weather",
    ".Widgets$WeatherFull",
    ".Widgets$Temperature",
    ".Widgets$Rain",
    ".Widgets$Air",
    ".Widgets$QuickNote",
];

/// Compact snapshot payload exposed to Android home-screen widgets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct WidgetSnapshot {
    pub updated_epoch_ms: u64,
    pub style: String,
    pub day_scheme: String,
    pub night_scheme: String,
    pub language: String,
    pub temperature_unit: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub today: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub secretary_name: Option<String>,
}

impl WidgetSnapshot {
    pub fn new(
        appearance: Appearance,
        locale: Locale,
        temp_unit: TemperatureUnit,
        today: Option<String>,
        secretary_name: Option<String>,
    ) -> Self {
        let updated_epoch_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        Self {
            updated_epoch_ms,
            style: appearance.style.as_str().to_string(),
            day_scheme: appearance.day.as_str().to_string(),
            night_scheme: appearance.night.as_str().to_string(),
            language: locale.as_str().to_string(),
            temperature_unit: match temp_unit {
                TemperatureUnit::Celsius => "C".to_string(),
                TemperatureUnit::Fahrenheit => "F".to_string(),
            },
            today,
            secretary_name,
        }
    }
}

/// Writes `snapshot` atomically into `dir/widget_snapshot.json`.
pub fn write_widget_snapshot(dir: &Path, snapshot: &WidgetSnapshot) -> std::io::Result<()> {
    let payload = serde_json::to_vec(snapshot)
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    write_file_atomic(dir, WIDGET_SNAPSHOT_FILE, &payload)
}

/// Persists `snapshot` atomically inside `rune::android::files_dir()` and notifies pinned
/// GoodMorning Java `AppWidgetProvider`s to redraw. Safe to call from any background thread.
pub fn publish_widget_snapshot(snapshot: &WidgetSnapshot) -> bool {
    let Some(dir) = app_files_dir() else {
        return false;
    };
    if write_widget_snapshot(&dir, snapshot).is_err() {
        return false;
    }
    notify_all_widgets()
}

/// Broadcasts `APPWIDGET_UPDATE` to every pinned GoodMorning widget provider through Rune's
/// AndroidX-free `RuneAppWidget` JNI bridge.
pub fn notify_all_widgets() -> bool {
    #[cfg(target_os = "android")]
    {
        let mut any = false;
        for provider in WIDGET_PROVIDERS {
            if rune::android::request_widget_update(provider) {
                any = true;
            }
        }
        any
    }
    #[cfg(not(target_os = "android"))]
    {
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_widget_snapshot_atomically() {
        let dir = std::env::temp_dir().join(format!("gm_android_widget_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let snap = WidgetSnapshot::new(
            Appearance::default(),
            Locale::En,
            TemperatureUnit::Celsius,
            Some("2026-10-13".to_string()),
            Some("Aria".to_string()),
        );
        write_widget_snapshot(&dir, &snap).unwrap();

        let text = std::fs::read_to_string(dir.join(WIDGET_SNAPSHOT_FILE)).unwrap();
        let json: serde_json::Value = serde_json::from_str(&text).unwrap();
        assert_eq!(json["today"], "2026-10-13");
        assert_eq!(json["secretary_name"], "Aria");
        assert_eq!(json["temperature_unit"], "C");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
