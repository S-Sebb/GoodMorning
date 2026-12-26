//! Unified app-shell bootstrap JSON models matching `GET /api/ui/bootstrap`
//! (`src/goodmorning/web/ui_json.py::bootstrap_json` and `enrich_bootstrap_for_gateway`).

use crate::appearance::{Appearance, DayScheme, EditionKind, Locale, NightScheme, StyleKind};
use crate::briefing::WeekDayChip;
use crate::chat::AvatarOption;
use crate::secondary::LocationSettings;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LanguageOption {
    pub code: Locale,
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppearanceOption {
    pub code: String,
    pub label: String,
    pub localized_label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct AppearanceOptions {
    #[serde(default)]
    pub style: Vec<AppearanceOption>,
    #[serde(default)]
    pub day: Vec<AppearanceOption>,
    #[serde(default)]
    pub night: Vec<AppearanceOption>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapAppearance {
    #[serde(default)]
    pub style: StyleKind,
    pub day: DayScheme,
    pub night: NightScheme,
    pub defaults: Appearance,
    #[serde(default)]
    pub options: AppearanceOptions,
}

impl BootstrapAppearance {
    pub const fn current(&self) -> Appearance {
        Appearance::new(self.style, self.day, self.night)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapSecretary {
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub tone: String,
    #[serde(default)]
    pub gender: String,
    #[serde(default)]
    pub person_icon: String,
    pub avatar: String,
    #[serde(default)]
    pub avatars: Vec<AvatarOption>,
    pub theme: EditionKind,
    pub scene: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapModel {
    pub id: String,
    #[serde(rename = "providerID", default)]
    pub provider_id: String,
    #[serde(default)]
    pub variant: String,
    #[serde(default)]
    pub label: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseStatus {
    pub version: String,
    #[serde(default)]
    pub latest: Option<String>,
    #[serde(default)]
    pub seen: Option<String>,
    pub seen_enabled: bool,
    pub has_unseen: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapEditionSummary {
    pub date: String,
    pub kind: EditionKind,
    pub state: String,
    pub missing: bool,
    #[serde(default)]
    pub job: Option<String>,
    #[serde(default)]
    pub job_state: Option<String>,
    #[serde(default)]
    pub regeneration_request: Option<String>,
    pub can_generate: bool,
    pub can_regenerate: bool,
    #[serde(default)]
    pub prepared_time: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BootstrapBriefings {
    #[serde(default)]
    pub today: Option<String>,
    #[serde(default)]
    pub editions: BTreeMap<String, BootstrapEditionSummary>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BootstrapOwner {
    pub authenticated: bool,
    pub owner_tag: String,
    #[serde(default)]
    pub username: Option<String>,
    pub account_mode: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct GatewayPushConfig {
    pub enabled: bool,
    #[serde(default)]
    pub public_key: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct BootstrapGateway {
    pub hosted: bool,
    #[serde(default)]
    pub hosts: Vec<String>,
    #[serde(default)]
    pub push: GatewayPushConfig,
    #[serde(default)]
    pub app_link_id: Option<String>,
    #[serde(default)]
    pub can_change_password: bool,
    #[serde(default)]
    pub can_logout: bool,
}

/// Optional page-specific context included when `GET /api/ui/bootstrap?page=<name>` is requested.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum BootstrapPageContext {
    Briefing {
        kind: EditionKind,
        #[serde(default)]
        edition: Option<BootstrapEditionSummary>,
        #[serde(default)]
        week_days: Vec<WeekDayChip>,
    },
    Schedule {
        ready: bool,
        #[serde(default)]
        today: Option<String>,
        default_mode: String,
    },
    AboutMe {
        ready: bool,
        readonly: bool,
    },
    Letters {
        enabled: bool,
        #[serde(default)]
        latest_week: Option<String>,
    },
    Chat {
        default_mode: String,
        connected: bool,
    },
    Unknown(serde_json::Value),
}

/// Complete response payload for `GET /api/ui/bootstrap`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct BootstrapResponse {
    pub schema_version: u32,
    #[serde(default)]
    pub page: Option<String>,
    #[serde(default)]
    pub csrf: String,
    #[serde(default)]
    pub workspace_scope: String,
    pub language: Locale,
    #[serde(default)]
    pub languages: Vec<LanguageOption>,
    pub appearance: BootstrapAppearance,
    pub initialized: bool,
    pub default_mode: String,
    pub connected: bool,
    pub max_upload_bytes: u64,
    pub max_avatar_bytes: u64,
    #[serde(default)]
    pub today: Option<String>,
    #[serde(default)]
    pub timezone: Option<String>,
    pub location: LocationSettings,
    pub secretary: BootstrapSecretary,
    pub model: BootstrapModel,
    pub release: ReleaseStatus,
    #[serde(default)]
    pub gen_icons: BTreeMap<String, String>,
    pub briefings: BootstrapBriefings,
    pub owner: BootstrapOwner,
    pub gateway: BootstrapGateway,
    #[serde(default)]
    pub page_context: Option<BootstrapPageContext>,
}
