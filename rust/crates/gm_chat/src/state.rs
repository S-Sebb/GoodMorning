//! State model and typed action boundary for Secretary Chat and Floating Quick Chat (`gm_chat`).

use std::collections::hash_map::RandomState;
use std::collections::{BTreeMap, BTreeSet, HashMap, VecDeque};
use std::hash::{BuildHasher, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};

use gm_core::appearance::{EditionKind, Locale as CoreLocale};
use gm_core::chat::{
    ChatAttachment, ChatDetailResponse, ChatListResponse, ChatMode, ChatRefResponse, ChatRunState,
    ChatSummary, ChatUploadResponse, DEFAULT_CHAT_LIMIT, MAX_CHAT_LIMIT, PermissionDecision,
    QuestionField, QuestionForm, RESUME_INACTIVITY_SECONDS, ReplyResponse,
};
use gm_core::i18n::Translator;
use gm_ui::assets::{DeskVariant, SecretaryAvatar};
use gm_ui::theme::Locale;
use rune::{Image, TextEdit};
use serde_json::Value;

use crate::{is_valid_calendar_date, tr, tr_args};

static TOKEN_COUNTER: AtomicU64 = AtomicU64::new(1);

/// Generates a fresh 128-bit lowercase hexadecimal page token using OS-seeded `RandomState`
/// entropy mixed with a monotonic counter (zero external crate dependencies; works on host,
/// `wasm32`, and Android).
pub fn generate_page_token() -> String {
    let seq = TOKEN_COUNTER.fetch_add(1, Ordering::Relaxed);
    let mut h1 = RandomState::new().build_hasher();
    h1.write_u64(seq);
    h1.write_u64(0x9E37_79B9_7F4A_7C15);
    let hi = h1.finish();

    let mut h2 = RandomState::new().build_hasher();
    h2.write_u64(seq.wrapping_mul(0xBF58_476D_1CE4_E5B9));
    h2.write_u64(hi.rotate_left(17));
    let lo = h2.finish();

    format!("{hi:016x}{lo:016x}")
}

/// Translation key shown when a conversation is genuinely unavailable (HTTP 404 and not queued).
pub const CONVERSATION_UNAVAILABLE_KEY: &str =
    "This conversation is no longer available. Start a new one.";

/// Returns `true` for high-impact website settings that the GoodMorning server allows ONLY with
/// explicit user tap confirmation (`tap: true`), matching `assets/web/chat-settings.js::TAP`.
pub fn is_tap_only_setting(setting: &str) -> bool {
    matches!(setting, "link_phone" | "unlink_phone" | "sign_out")
}

/// Maps a GoodMorning avatar ID (`"f1"`, `"f2"`, `"m1"`, `"m2"`) to its [`DeskVariant`].
pub fn desk_variant_from_avatar_id(avatar: &str) -> DeskVariant {
    match avatar {
        "f2" => DeskVariant::F2,
        "m1" => DeskVariant::M1,
        "m2" => DeskVariant::M2,
        _ => DeskVariant::Default,
    }
}

/// Maps a GoodMorning avatar ID (`"f1"`, `"f2"`, `"m1"`, `"m2"`) to its cropped smiling close-up
/// [`SecretaryAvatar`].
pub fn secretary_avatar_from_id(avatar: &str) -> SecretaryAvatar {
    desk_variant_from_avatar_id(avatar).portrait()
}

/// Active turn / streaming / queue lifecycle state for the currently displayed conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ChatTurnStatus {
    #[default]
    Idle,
    Running {
        label: Option<String>,
    },
    Queued {
        position: u32,
        depth: u32,
    },
    Waiting {
        label: Option<String>,
    },
    /// Delivery or run state is uncertain (`ChatRunState::Uncertain`): displayed calmly and blocks
    /// duplicate sends until refreshed.
    Uncertain {
        label: Option<String>,
    },
    /// Secretary service is unavailable (`ChatRunState::Unavailable`): blocks sends.
    Unavailable {
        label: Option<String>,
    },
    Error(String),
}

impl ChatTurnStatus {
    /// Derives a [`ChatTurnStatus`] from a server [`ChatDetailResponse`].
    pub fn from_detail(detail: &ChatDetailResponse) -> Self {
        let label = (!detail.label.trim().is_empty()).then(|| detail.label.clone());
        match detail.state {
            ChatRunState::Idle => Self::Idle,
            ChatRunState::Starting | ChatRunState::Running => Self::Running { label },
            ChatRunState::Waiting => Self::Waiting { label },
            ChatRunState::Uncertain => Self::Uncertain { label },
            ChatRunState::Unavailable => Self::Unavailable { label },
            ChatRunState::Unknown => Self::Idle,
        }
    }

    pub const fn is_queued(&self) -> bool {
        matches!(self, Self::Queued { .. })
    }

    pub const fn is_waiting(&self) -> bool {
        matches!(self, Self::Waiting { .. })
    }

    pub const fn is_busy(&self) -> bool {
        matches!(self, Self::Running { .. } | Self::Queued { .. })
    }

    /// Returns `true` when the conversation state blocks sending new messages (`Uncertain` or
    /// `Unavailable`), matching `assets/web/chat.js::composeState`.
    pub const fn blocks_send(&self) -> bool {
        matches!(self, Self::Uncertain { .. } | Self::Unavailable { .. })
    }
}

/// Upload lifecycle state for a pending composer attachment.
#[derive(Debug, Clone, PartialEq)]
pub enum AttachmentUploadState {
    Uploading { progress: f32 },
    Uploaded,
    Failed(String),
}

/// One pending attachment staged inside the chat composer bar before sending.
#[derive(Clone)]
pub struct PendingAttachment {
    pub id: String,
    pub name: String,
    pub size: u64,
    pub mime: Option<String>,
    pub state: AttachmentUploadState,
    pub preview: Option<Image>,
}

impl std::fmt::Debug for PendingAttachment {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PendingAttachment")
            .field("id", &self.id)
            .field("name", &self.name)
            .field("size", &self.size)
            .field("mime", &self.mime)
            .field("state", &self.state)
            .field("has_preview", &self.preview.is_some())
            .finish()
    }
}

impl PendingAttachment {
    pub fn from_upload(upload: &ChatUploadResponse) -> Self {
        Self {
            id: upload.id.clone(),
            name: upload.name.clone(),
            size: upload.size,
            mime: upload.mime.clone(),
            state: AttachmentUploadState::Uploaded,
            preview: None,
        }
    }

    pub fn is_uploaded(&self) -> bool {
        matches!(self.state, AttachmentUploadState::Uploaded)
    }

    pub fn is_uploading(&self) -> bool {
        matches!(self.state, AttachmentUploadState::Uploading { .. })
    }
}

/// Saved per-conversation draft text and staged attachments preserved across chat switches.
#[derive(Debug, Clone, Default)]
pub struct ConversationDraft {
    pub text: String,
    pub attachments: Vec<PendingAttachment>,
}

/// Tracked HTTP 202 queued turn metadata so a stale `Idle` detail poll cannot silently wipe an
/// active queued banner before delivery is observed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QueuedTurn {
    pub chat_id: String,
    pub position: u32,
    pub depth: u32,
    pub baseline_message_count: usize,
}

/// Bounded post-dequeue confirmation window so a detail fetch that races ahead of the gateway's
/// localhost `POST` dispatch does not permanently stop polling on the pre-dispatch `Idle` or
/// `Waiting` snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PendingDispatch {
    pub chat_id: String,
    pub baseline_message_count: usize,
    pub from_reply: bool,
    pub remaining_polls: u8,
}

const POST_DISPATCH_SETTLE_POLLS: u8 = 3;

/// Visual category for compact tool & activity status pills shown in the transcript.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActivityKind {
    Thinking,
    Searching,
    Calendar,
    Tasks,
    Settings,
    Tool,
}

/// Compact collapsible tool/activity status pill displayed above or below active turns.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ActivityPill {
    pub id: String,
    pub kind: ActivityKind,
    pub label: String,
    pub detail: Option<String>,
    pub active: bool,
}

/// Resolved UI state for an interactive chat setting card (`/api/chats/<id>/settings/<seq>/claim`),
/// mirroring `assets/web/chat-settings.js`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SettingClaimStatus {
    /// Tap-only setting (`link_phone` / `unlink_phone` / `sign_out`) owned by this page whose turn
    /// has finished and is awaiting the user's explicit button tap (`tap: true`).
    #[default]
    AwaitingTap,
    /// Ordinary setting owned by this page whose turn has finished and is ready for automatic
    /// `tap: false` claim.
    PendingAutoClaim,
    /// Originating turn has not yet reached `Idle`; card waits before enabling claim.
    WaitingForReply,
    /// Claim request is currently in flight.
    Claiming,
    /// Applied on this device or saved on the server.
    Claimed(String),
    /// Wire state `used` on another page (`"Handled on the page it was asked from."`).
    UsedElsewhere,
    /// Wire state `stale` or owned by a different page/session (`"Not changed..."`).
    NotChanged,
    /// Wire state `failed` or claim error.
    Failed(String),
}

/// In-progress user draft answers for one interactive [`QuestionForm`], keyed by `request_id`.
#[derive(Clone, Default)]
pub struct FormDraft {
    /// Selected option values keyed by `field.key` (single-select holds 0 or 1 item).
    pub selected: BTreeMap<String, Vec<String>>,
    /// Free-text or custom option inputs keyed by `field.key`.
    pub custom_text: BTreeMap<String, TextEdit>,
    /// Boolean switch values keyed by `field.key`.
    pub booleans: BTreeMap<String, bool>,
    /// Last client-side validation or server reply error message shown on the form card.
    pub validation_error: Option<String>,
    /// True while a form submission is in flight.
    pub submitting: bool,
}

impl std::fmt::Debug for FormDraft {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FormDraft")
            .field("selected", &self.selected)
            .field(
                "custom_text",
                &self
                    .custom_text
                    .iter()
                    .map(|(k, v)| (k.as_str(), v.text.as_str()))
                    .collect::<Vec<_>>(),
            )
            .field("booleans", &self.booleans)
            .field("validation_error", &self.validation_error)
            .field("submitting", &self.submitting)
            .finish()
    }
}

/// Returns `true` if `field` uses a schema type supported by the GoodMorning form renderer.
pub fn is_supported_field(field: &QuestionField) -> bool {
    field.options.is_some()
        || matches!(
            field.field_type.as_deref(),
            Some("string" | "number" | "integer" | "boolean")
        )
}

/// Compares two JSON values for `when` visibility conditions, matching JavaScript numeric
/// equality (`5` == `5.0`).
fn json_values_equal(a: &Value, b: &Value) -> bool {
    if let (Some(fa), Some(fb)) = (a.as_f64(), b.as_f64()) {
        return (fa - fb).abs() < 1e-9;
    }
    a == b
}

impl FormDraft {
    /// Seeds draft defaults from a [`QuestionForm`] without clobbering existing user edits.
    pub fn seed_defaults(&mut self, form: &QuestionForm) {
        for field in &form.fields {
            if field.options.is_some() {
                if !self.selected.contains_key(&field.key) {
                    let mut initial = Vec::new();
                    if let Some(def) = &field.default {
                        match def {
                            Value::Array(arr) => {
                                for v in arr {
                                    if let Some(s) = v.as_str() {
                                        initial.push(s.to_owned());
                                    }
                                }
                            }
                            Value::String(s) if !s.is_empty() => initial.push(s.clone()),
                            _ => {}
                        }
                    }
                    self.selected.insert(field.key.clone(), initial);
                }
                if field.custom && !self.custom_text.contains_key(&field.key) {
                    self.custom_text
                        .insert(field.key.clone(), TextEdit::new(""));
                }
            } else if field.field_type.as_deref() == Some("boolean") {
                self.booleans.entry(field.key.clone()).or_insert_with(|| {
                    field
                        .default
                        .as_ref()
                        .and_then(Value::as_bool)
                        .unwrap_or(false)
                });
            } else if is_supported_field(field) {
                self.custom_text
                    .entry(field.key.clone())
                    .or_insert_with(|| {
                        let text = match &field.default {
                            Some(Value::String(s)) => s.clone(),
                            Some(Value::Number(n)) => n.to_string(),
                            _ => String::new(),
                        };
                        TextEdit::new(text)
                    });
            }
        }
    }

    /// Returns whether `option_value` is effectively selected for `field`.
    ///
    /// For single-choice fields with `custom: true`, any non-empty custom text immediately
    /// supersedes a preset selection (matching `assets/web/questions.js`).
    pub fn is_option_selected(&self, field: &QuestionField, option_value: &str) -> bool {
        if is_single_select(field)
            && field.custom
            && self
                .custom_text
                .get(&field.key)
                .is_some_and(|e| !e.text.trim().is_empty())
        {
            return false;
        }
        self.selected
            .get(&field.key)
            .is_some_and(|vals| vals.iter().any(|v| v == option_value))
    }

    /// Toggles or selects an option according to single-select vs. multi-select rules.
    pub fn toggle_option(&mut self, field: &QuestionField, option_value: &str) {
        self.validation_error = None;
        let single = is_single_select(field);
        let entry = self.selected.entry(field.key.clone()).or_default();
        if single {
            if entry.len() == 1 && entry[0] == option_value && !field.required {
                entry.clear();
            } else {
                entry.clear();
                entry.push(option_value.to_owned());
            }
            if let Some(edit) = self.custom_text.get_mut(&field.key) {
                *edit = TextEdit::new("");
            }
        } else if let Some(pos) = entry.iter().position(|v| v == option_value) {
            entry.remove(pos);
        } else {
            entry.push(option_value.to_owned());
        }
    }

    /// Evaluates the current draft value of one field (used for conditional `when` checks and
    /// final answer serialization).
    pub fn field_value(&self, field: &QuestionField) -> Option<Value> {
        if !is_supported_field(field) {
            return None;
        }
        if field.options.is_some() {
            let single = is_single_select(field);
            let custom_val = if field.custom {
                self.custom_text
                    .get(&field.key)
                    .map(|e| e.text.trim())
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            } else {
                None
            };
            let mut vals = if single && custom_val.is_some() {
                Vec::new()
            } else {
                self.selected.get(&field.key).cloned().unwrap_or_default()
            };
            if let Some(cv) = custom_val {
                vals.push(cv);
            }
            if field.field_type.as_deref() == Some("multiselect") {
                Some(Value::Array(vals.into_iter().map(Value::String).collect()))
            } else {
                Some(Value::String(vals.into_iter().next().unwrap_or_default()))
            }
        } else if field.field_type.as_deref() == Some("boolean") {
            Some(Value::Bool(
                self.booleans.get(&field.key).copied().unwrap_or(false),
            ))
        } else if matches!(field.field_type.as_deref(), Some("number" | "integer")) {
            let raw = self
                .custom_text
                .get(&field.key)
                .map(|e| e.text.trim())
                .unwrap_or("");
            if raw.is_empty() {
                None
            } else if field.field_type.as_deref() == Some("integer") {
                raw.parse::<i64>().ok().map(|n| Value::Number(n.into()))
            } else {
                raw.parse::<f64>()
                    .ok()
                    .and_then(serde_json::Number::from_f64)
                    .map(Value::Number)
            }
        } else {
            let text = self
                .custom_text
                .get(&field.key)
                .map(|e| e.text.clone())
                .unwrap_or_default();
            Some(Value::String(text))
        }
    }

    /// Evaluates whether `field` should be visible given `hidden` and `when` conditions.
    pub fn is_field_visible(&self, form: &QuestionForm, field: &QuestionField) -> bool {
        if field.hidden {
            return false;
        }
        for cond in &field.when {
            let other_val = form
                .fields
                .iter()
                .find(|f| f.key == cond.key)
                .and_then(|f| self.field_value(f));
            let equal = other_val
                .as_ref()
                .is_some_and(|v| json_values_equal(v, &cond.value));
            let satisfied = if cond.op == "eq" { equal } else { !equal };
            if !satisfied {
                return false;
            }
        }
        true
    }

    /// Returns `true` if any visible field in `form` has an unsupported type.
    pub fn has_unsupported_visible_field(&self, form: &QuestionForm) -> bool {
        form.fields
            .iter()
            .any(|f| self.is_field_visible(form, f) && !is_supported_field(f))
    }

    /// Validates all visible fields and builds the serialized `answers` map for
    /// [`ChatAction::SubmitFormReply`].
    pub fn validate_and_build(
        &self,
        form: &QuestionForm,
        locale: Locale,
    ) -> Result<BTreeMap<String, Value>, String> {
        if self.has_unsupported_visible_field(form) {
            return Err(tr(
                locale,
                "This question needs your administrator’s help. Your answers remain unchanged.",
            ));
        }

        let mut answers = BTreeMap::new();
        for field in &form.fields {
            if !self.is_field_visible(form, field) {
                continue;
            }
            let val = self.field_value(field);
            if field.options.is_some() && field.field_type.as_deref() == Some("multiselect") {
                let count = val.as_ref().and_then(Value::as_array).map_or(0, Vec::len);
                let min = field.min_items.unwrap_or(usize::from(field.required));
                let max = field.max_items.unwrap_or(usize::MAX);
                if count < min || count > max {
                    let min_s = min.to_string();
                    let max_s = if max == usize::MAX {
                        tr(locale, "all available")
                    } else {
                        max.to_string()
                    };
                    return Err(tr_args(
                        locale,
                        "Please select between {min} and {max} answers.",
                        &[("min", &min_s), ("max", &max_s)],
                    ));
                }
            } else if matches!(field.field_type.as_deref(), Some("number" | "integer")) {
                let raw = self
                    .custom_text
                    .get(&field.key)
                    .map(|e| e.text.trim())
                    .unwrap_or("");
                if raw.is_empty() {
                    if field.required {
                        return Err(tr(locale, "Please answer the required questions."));
                    }
                    continue;
                }
                let Some(num) = val.as_ref().and_then(Value::as_f64) else {
                    return Err(tr(locale, "Please enter a valid number."));
                };
                if let Some(min) = field.minimum
                    && num < min
                {
                    return Err(tr(locale, "Value is below the allowed minimum."));
                }
                if let Some(max) = field.maximum
                    && num > max
                {
                    return Err(tr(locale, "Value exceeds the allowed maximum."));
                }
            } else if field.required {
                let empty = match &val {
                    None => true,
                    Some(Value::String(s)) => s.trim().is_empty(),
                    Some(Value::Array(a)) => a.is_empty(),
                    _ => false,
                };
                if empty {
                    return Err(tr(locale, "Please answer the required questions."));
                }
            }

            if let Some(Value::String(s)) = &val {
                let trimmed = s.trim();
                if field.format.as_deref() == Some("date")
                    && !trimmed.is_empty()
                    && !is_valid_calendar_date(trimmed)
                {
                    return Err(locale
                        .pick(
                            "Please enter a valid date (YYYY-MM-DD).",
                            "请输入有效日期（YYYY-MM-DD）。",
                        )
                        .to_owned());
                }
                // Blank optional text fields are valid even when `minLength` is set (HTML5 parity).
                let char_len = trimmed.chars().count();
                if let Some(min_len) = field.min_length
                    && !trimmed.is_empty()
                    && char_len < min_len
                {
                    return Err(tr(locale, "Answer is too short."));
                }
                if let Some(max_len) = field.max_length
                    && char_len > max_len
                {
                    return Err(tr(locale, "Answer is too long."));
                }
            }

            if let Some(v) = val {
                answers.insert(field.key.clone(), v);
            }
        }
        Ok(answers)
    }
}

/// Returns `true` when an option-bearing field behaves as single-select (radio), matching
/// `assets/web/questions.js`.
pub fn is_single_select(field: &QuestionField) -> bool {
    field.field_type.as_deref() != Some("multiselect") || field.max_items == Some(1)
}

/// Typed UI action boundary emitted by Secretary Chat and Floating Quick Chat views.
#[derive(Debug, Clone, PartialEq)]
pub enum ChatAction {
    SelectChat(String),
    StartNewChat,
    LoadOlderMessages {
        chat_id: String,
        limit: u32,
    },
    SendMessage {
        chat_id: Option<String>,
        text: String,
        attachment_ids: Vec<String>,
    },
    SubmitFormReply {
        chat_id: String,
        request_id: String,
        answers: BTreeMap<String, Value>,
    },
    SubmitPermissionReply {
        chat_id: String,
        request_id: String,
        decision: PermissionDecision,
    },
    ClaimSetting {
        chat_id: String,
        seq: u64,
        setting: String,
        page: String,
        tap: bool,
    },
    RequestFilePicker,
    RemoveAttachment(String),
    OpenExternalUrl(String),
    CloseQuickChat,
}

/// Snapshot of composer text & uploaded attachment IDs captured when a send begins so that:
/// - follow-up edits typed while `sending == true` are never wiped on completion, and
/// - switching chats mid-send still clears only the originating chat's submitted content.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct InFlightSendSnapshot {
    pub text: String,
    pub attachment_ids: Vec<String>,
}

/// Complete client-side UI state for both Full Secretary Chat (`/chat`) and Floating Quick Chat.
pub struct ChatViewState {
    pub list: ChatListResponse,
    pub active_chat_id: Option<String>,
    pub detail: Option<ChatDetailResponse>,
    pub turn_status: ChatTurnStatus,
    pub sending: bool,
    pub has_more: bool,
    pub loading_older: bool,
    pub history_limit: u32,
    pub composer: TextEdit,
    pub pending_attachments: Vec<PendingAttachment>,
    pub drafts: BTreeMap<Option<String>, ConversationDraft>,
    pub form_drafts: BTreeMap<String, FormDraft>,
    pub permission_submitting: BTreeSet<String>,
    pub permission_errors: BTreeMap<String, String>,
    pub setting_claims: BTreeMap<(String, u64), SettingClaimStatus>,
    pub owned_turns: BTreeSet<String>,
    pub page_token: String,
    pub active_queued: Option<QueuedTurn>,
    pub pending_dispatch: Option<PendingDispatch>,
    queued_is_reply: bool,
    queued_baseline_last_id: Option<String>,
    pub activities: Vec<ActivityPill>,
    pub expanded_activities: BTreeSet<String>,
    pub quick_chat_open: bool,
    pub quick_chat_unread: bool,
    pub starter_prompts: Vec<String>,
    pub help_guide_open: bool,
    pub transcript_scrolled_up: bool,
    pub mobile_sidebar_open: bool,
    pub desktop_sidebar_collapsed: bool,
    pub custom_avatar_is_photo: bool,
    pub custom_avatar_image: Option<Image>,
    pub custom_desk_day: Option<Image>,
    pub custom_desk_night: Option<Image>,
    /// `true` once `GET /api/chats` has been applied (used on `wasm32` to avoid flashing/fetching
    /// empty-chat desk art before the conversation list & avatar settle).
    pub list_loaded: bool,
    pub avatar_variant_images: HashMap<(DeskVariant, bool), Image>,
    pub attachment_thumbnails: BTreeMap<String, Image>,
    pub error_banner: Option<String>,
    /// Whether `full_chat_view` paints its own full-bleed `SceneBackdrop` (default `true` for
    /// standalone use; set to `false` when embedded inside `gm_app`'s shared backdrop).
    pub render_backdrop: bool,
    pub pending_actions: Vec<ChatAction>,
    pub(crate) in_flight_send_chat: Option<Option<String>>,
    pub(crate) in_flight_sends: BTreeMap<Option<String>, InFlightSendSnapshot>,
    pub(crate) empty_edit: TextEdit,
    owned_turns_order: VecDeque<String>,
    draft_order: VecDeque<Option<String>>,
    form_draft_chats: BTreeMap<String, String>,
}

impl Default for ChatViewState {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatViewState {
    /// Creates a new [`ChatViewState`] with a randomly generated 128-bit hex per-page token.
    pub fn new() -> Self {
        Self::with_page_token(generate_page_token())
    }

    /// Creates a new [`ChatViewState`] with an explicit host-provided per-page token.
    pub fn with_page_token(page_token: impl Into<String>) -> Self {
        let token = page_token.into();
        let page_token = if token.trim().is_empty() {
            generate_page_token()
        } else {
            token
        };
        Self {
            list: ChatListResponse {
                default_mode: "secretary".to_owned(),
                connected: true,
                timezone: None,
                theme: EditionKind::Gm,
                secretary_name: None,
                avatar: "f1".to_owned(),
                avatars: Vec::new(),
                chats: Vec::new(),
            },
            active_chat_id: None,
            detail: None,
            turn_status: ChatTurnStatus::Idle,
            sending: false,
            has_more: false,
            loading_older: false,
            history_limit: DEFAULT_CHAT_LIMIT,
            composer: TextEdit::new(""),
            pending_attachments: Vec::new(),
            drafts: BTreeMap::new(),
            form_drafts: BTreeMap::new(),
            permission_submitting: BTreeSet::new(),
            permission_errors: BTreeMap::new(),
            setting_claims: BTreeMap::new(),
            owned_turns: BTreeSet::new(),
            page_token,
            active_queued: None,
            pending_dispatch: None,
            queued_is_reply: false,
            queued_baseline_last_id: None,
            activities: Vec::new(),
            expanded_activities: BTreeSet::new(),
            quick_chat_open: false,
            quick_chat_unread: false,
            starter_prompts: Vec::new(),
            help_guide_open: false,
            transcript_scrolled_up: false,
            mobile_sidebar_open: false,
            desktop_sidebar_collapsed: false,
            custom_avatar_is_photo: false,
            custom_avatar_image: None,
            custom_desk_day: None,
            custom_desk_night: None,
            list_loaded: false,
            avatar_variant_images: HashMap::new(),
            attachment_thumbnails: BTreeMap::new(),
            error_banner: None,
            render_backdrop: true,
            pending_actions: Vec::new(),
            in_flight_send_chat: None,
            in_flight_sends: BTreeMap::new(),
            empty_edit: TextEdit::new(""),
            owned_turns_order: VecDeque::new(),
            draft_order: VecDeque::new(),
            form_draft_chats: BTreeMap::new(),
        }
    }

    /// Records a typed [`ChatAction`] in the internal queue (for host consumers or tests).
    pub fn push_action(&mut self, action: ChatAction) {
        self.pending_actions.push(action);
    }

    /// Drains all queued [`ChatAction`]s in emission order.
    pub fn take_actions(&mut self) -> Vec<ChatAction> {
        std::mem::take(&mut self.pending_actions)
    }

    /// Records a turn ID originated by this page so settings emitted in that turn can be claimed.
    pub fn remember_owned_turn(&mut self, turn_id: impl Into<String>) {
        const MAX_OWNED_TURNS: usize = 128;
        let id = turn_id.into();
        if id.is_empty() {
            return;
        }
        if self.owned_turns.insert(id.clone()) {
            self.owned_turns_order.push_back(id);
        }
        while self.owned_turns.len() > MAX_OWNED_TURNS {
            if let Some(oldest) = self.owned_turns_order.pop_front() {
                self.owned_turns.remove(&oldest);
            } else if let Some(first) = self.owned_turns.first().cloned() {
                self.owned_turns.remove(&first);
            } else {
                break;
            }
        }
    }

    fn cap_setting_claims(&mut self) {
        const MAX_SETTING_CLAIMS: usize = 256;
        if self.setting_claims.len() <= MAX_SETTING_CLAIMS {
            return;
        }
        let excess = self.setting_claims.len() - MAX_SETTING_CLAIMS;
        let active = self.active_chat_id.as_deref();
        let mut to_remove: Vec<(String, u64)> = self
            .setting_claims
            .keys()
            .filter(|(cid, _)| active != Some(cid.as_str()))
            .take(excess)
            .cloned()
            .collect();
        if to_remove.len() < excess {
            let remaining = excess - to_remove.len();
            to_remove.extend(
                self.setting_claims
                    .keys()
                    .filter(|(cid, _)| active == Some(cid.as_str()))
                    .take(remaining)
                    .cloned(),
            );
        }
        for key in to_remove {
            self.setting_claims.remove(&key);
        }
    }

    fn cap_form_drafts(&mut self) {
        const MAX_FORM_DRAFTS: usize = 64;
        if self.form_drafts.len() <= MAX_FORM_DRAFTS {
            return;
        }
        let excess = self.form_drafts.len() - MAX_FORM_DRAFTS;
        let active = self.active_chat_id.as_deref();
        let to_remove: Vec<String> = self
            .form_drafts
            .keys()
            .filter(|fid| {
                let owner = self.form_draft_chats.get(*fid).map(String::as_str);
                owner != active
            })
            .take(excess)
            .cloned()
            .collect();
        for fid in to_remove {
            self.form_drafts.remove(&fid);
            self.form_draft_chats.remove(&fid);
        }
    }

    /// Saves the current conversation's draft text and staged attachments keyed by conversation ID.
    pub fn save_current_draft(&mut self) {
        const MAX_DRAFTS: usize = 100;
        let key = self.active_chat_id.clone();
        if self.composer.text.is_empty() && self.pending_attachments.is_empty() {
            self.drafts.remove(&key);
            self.draft_order.retain(|k| k != &key);
        } else {
            self.drafts.insert(
                key.clone(),
                ConversationDraft {
                    text: self.composer.text.clone(),
                    attachments: self.pending_attachments.clone(),
                },
            );
            self.draft_order.retain(|k| k != &key);
            self.draft_order.push_back(key.clone());
            if self.drafts.len() > MAX_DRAFTS {
                // Drop any empty drafts first before evicting active unsent text/attachments.
                let empty_keys: Vec<Option<String>> = self
                    .drafts
                    .iter()
                    .filter(|(k, d)| *k != &key && d.text.is_empty() && d.attachments.is_empty())
                    .map(|(k, _)| k.clone())
                    .collect();
                for ek in empty_keys {
                    self.drafts.remove(&ek);
                    self.draft_order.retain(|k| k != &ek);
                }
            }
            while self.drafts.len() > MAX_DRAFTS {
                if let Some(oldest) = self.draft_order.pop_front() {
                    if oldest != key {
                        self.drafts.remove(&oldest);
                    } else {
                        self.draft_order.push_back(oldest);
                        break;
                    }
                } else if let Some(evict) = self.drafts.keys().find(|k| **k != key).cloned() {
                    self.drafts.remove(&evict);
                } else {
                    break;
                }
            }
        }
    }

    fn restore_draft(&mut self, key: &Option<String>) {
        self.draft_order.retain(|k| k != key);
        if let Some(saved) = self.drafts.remove(key) {
            self.composer = TextEdit::new(saved.text);
            self.pending_attachments = saved.attachments;
        } else {
            self.composer = TextEdit::new("");
            self.pending_attachments.clear();
        }
    }

    /// Switches to an existing conversation, saving the previous conversation's draft/attachments,
    /// clearing the previous transcript/cards while loading, and restoring the target's draft.
    pub fn select_chat(&mut self, chat_id: impl Into<String>) {
        let target_id = chat_id.into();
        if self.active_chat_id.as_deref() == Some(target_id.as_str()) {
            return;
        }
        self.save_current_draft();
        self.active_chat_id = Some(target_id);
        self.detail = None;
        self.turn_status = ChatTurnStatus::Idle;
        self.sending = self.in_flight_sends.contains_key(&self.active_chat_id);
        self.in_flight_send_chat = self.sending.then(|| self.active_chat_id.clone());
        self.has_more = false;
        self.loading_older = false;
        self.history_limit = DEFAULT_CHAT_LIMIT;
        self.active_queued = None;
        self.pending_dispatch = None;
        self.queued_is_reply = false;
        self.queued_baseline_last_id = None;
        self.activities.clear();
        self.expanded_activities.clear();
        self.attachment_thumbnails.clear();
        self.transcript_scrolled_up = false;
        self.error_banner = None;
        let key = self.active_chat_id.clone();
        self.restore_draft(&key);
    }

    /// Starts a fresh empty conversation, saving the previous conversation's draft/attachments
    /// and restoring any saved new-chat draft.
    pub fn start_new_chat(&mut self) {
        if self.active_chat_id.is_none() && self.detail.is_none() {
            self.error_banner = None;
            return;
        }
        self.save_current_draft();
        self.active_chat_id = None;
        self.detail = None;
        self.turn_status = ChatTurnStatus::Idle;
        self.sending = self.in_flight_sends.contains_key(&None);
        self.in_flight_send_chat = self.sending.then_some(None);
        self.has_more = false;
        self.loading_older = false;
        self.history_limit = DEFAULT_CHAT_LIMIT;
        self.active_queued = None;
        self.pending_dispatch = None;
        self.queued_is_reply = false;
        self.queued_baseline_last_id = None;
        self.activities.clear();
        self.expanded_activities.clear();
        self.attachment_thumbnails.clear();
        self.transcript_scrolled_up = false;
        self.error_banner = None;
        self.restore_draft(&None);
    }

    /// Applies a `GET /api/chats` response, sorting conversations newest-first by activity time.
    pub fn apply_list(&mut self, mut list: ChatListResponse) {
        list.chats.sort_by(|a, b| b.active.total_cmp(&a.active));
        self.custom_avatar_is_photo = list.avatar == "custom";
        if !self.setting_claims.is_empty() || !self.form_draft_chats.is_empty() {
            let known_ids: BTreeSet<&str> = list.chats.iter().map(|c| c.id.as_str()).collect();
            if !self.setting_claims.is_empty() {
                let active = self.active_chat_id.as_deref();
                self.setting_claims.retain(|(cid, _), _| {
                    known_ids.contains(cid.as_str()) || active == Some(cid.as_str())
                });
                self.cap_setting_claims();
            }
            if !self.form_draft_chats.is_empty() {
                let active = self.active_chat_id.as_deref();
                let form_drafts = &mut self.form_drafts;
                self.form_draft_chats.retain(|fid, cid| {
                    let keep = known_ids.contains(cid.as_str()) || active == Some(cid.as_str());
                    if !keep {
                        form_drafts.remove(fid);
                    }
                    keep
                });
                self.cap_form_drafts();
            }
        }
        self.list = list;
        self.list_loaded = true;
    }

    /// Applies a `GET /api/chats/<id>` response ONLY when `detail.chat` matches the currently
    /// selected `active_chat_id`, rejecting late responses from previously visited chats.
    ///
    /// Returns `true` if applied, or `false` if rejected as stale.
    pub fn set_detail(&mut self, detail: ChatDetailResponse) -> bool {
        if self.active_chat_id.as_deref() != Some(detail.chat.as_str()) {
            return false;
        }
        self.apply_detail_unchecked(detail);
        true
    }

    /// Convenience for initial hydration: selects `detail.chat` if no chat is active, then applies
    /// `detail` (still rejecting if a different chat is already selected).
    pub fn apply_detail(&mut self, detail: ChatDetailResponse) -> bool {
        if self.active_chat_id.is_none() {
            self.active_chat_id = Some(detail.chat.clone());
        }
        self.set_detail(detail)
    }

    fn apply_detail_unchecked(&mut self, mut detail: ChatDetailResponse) {
        self.has_more = detail.history_limited;
        self.loading_older = false;
        if detail.messages.len() as u32 > self.history_limit {
            self.history_limit = (detail.messages.len() as u32).min(MAX_CHAT_LIMIT);
        }

        let detail_tail_id = detail.messages.last().map(|m| m.id.as_str());
        let no_new_tail_message = |baseline_count: usize, baseline_last: Option<&str>| -> bool {
            if let Some(last_id) = baseline_last {
                detail_tail_id == Some(last_id)
            } else {
                detail.messages.len() <= baseline_count
            }
        };

        // Preserve an active HTTP 202 queued banner until delivery is actually observed.
        let keep_queued = if let Some(q) = &self.active_queued {
            q.chat_id == detail.chat
                && detail.state == ChatRunState::Idle
                && no_new_tail_message(
                    q.baseline_message_count,
                    self.queued_baseline_last_id.as_deref(),
                )
                && detail.forms.is_empty()
                && detail.permissions.is_empty()
        } else {
            false
        };

        if keep_queued {
            if let Some(q) = &self.active_queued {
                self.turn_status = ChatTurnStatus::Queued {
                    position: q.position,
                    depth: q.depth,
                };
            }
        } else {
            if self
                .active_queued
                .as_ref()
                .is_some_and(|q| q.chat_id == detail.chat)
            {
                self.active_queued = None;
                self.queued_is_reply = false;
            }
            let keep_dispatching = if let Some(pd) = self.pending_dispatch.as_mut()
                && pd.chat_id == detail.chat
            {
                let unchanged_pre_dispatch = if pd.from_reply {
                    detail.state == ChatRunState::Waiting
                        && no_new_tail_message(
                            pd.baseline_message_count,
                            self.queued_baseline_last_id.as_deref(),
                        )
                        && (!detail.forms.is_empty() || !detail.permissions.is_empty())
                } else {
                    detail.state == ChatRunState::Idle
                        && no_new_tail_message(
                            pd.baseline_message_count,
                            self.queued_baseline_last_id.as_deref(),
                        )
                        && detail.forms.is_empty()
                        && detail.permissions.is_empty()
                };
                if unchanged_pre_dispatch && pd.remaining_polls > 0 {
                    pd.remaining_polls -= 1;
                    if pd.from_reply {
                        detail.forms.clear();
                        detail.permissions.clear();
                    }
                    true
                } else {
                    false
                }
            } else {
                false
            };
            if keep_dispatching {
                self.turn_status = ChatTurnStatus::Running { label: None };
            } else {
                if self
                    .pending_dispatch
                    .as_ref()
                    .is_some_and(|pd| pd.chat_id == detail.chat)
                {
                    self.pending_dispatch = None;
                }
                self.queued_baseline_last_id = None;
                self.turn_status = ChatTurnStatus::from_detail(&detail);
            }
        }

        // Prune form drafts ONLY for forms belonging to `detail.chat` that are no longer pending
        // on the server, preserving unfinished form answers in other chats across chat switches.
        let active_form_ids: BTreeSet<&str> = detail.forms.iter().map(|f| f.id.as_str()).collect();
        let form_draft_chats = &mut self.form_draft_chats;
        self.form_drafts.retain(|id, _| {
            let belongs_to_this_chat = form_draft_chats
                .get(id)
                .is_some_and(|cid| cid == &detail.chat);
            if belongs_to_this_chat && !active_form_ids.contains(id.as_str()) {
                form_draft_chats.remove(id);
                false
            } else {
                true
            }
        });
        for form in &detail.forms {
            self.form_draft_chats
                .insert(form.id.clone(), detail.chat.clone());
            self.form_drafts
                .entry(form.id.clone())
                .or_default()
                .seed_defaults(form);
        }
        self.cap_form_drafts();

        // Prune cached attachment thumbnails to only attachments referenced by the active chat's
        // messages (plus pending uploads) so large chats never rotate/evict active thumbnails.
        if !self.attachment_thumbnails.is_empty() {
            let mut active_att_ids: BTreeSet<&str> = BTreeSet::new();
            for msg in &detail.messages {
                for att in &msg.attachments {
                    if att.is_image() {
                        active_att_ids.insert(att.id.as_str());
                    }
                }
            }
            for att in &self.pending_attachments {
                active_att_ids.insert(att.id.as_str());
            }
            self.attachment_thumbnails
                .retain(|id, _| active_att_ids.contains(id.as_str()));
        }
        // Clear stale permission locks for requests no longer pending on the server.
        let active_perm_ids: BTreeSet<&str> =
            detail.permissions.iter().map(|p| p.id.as_str()).collect();
        self.permission_submitting
            .retain(|id| active_perm_ids.contains(id.as_str()));
        self.permission_errors
            .retain(|id, _| active_perm_ids.contains(id.as_str()));

        self.detail = Some(detail);
    }

    /// Collects automatic `tap: false` [`ChatAction::ClaimSetting`] actions for ordinary settings
    /// emitted by turns owned by this page once the active conversation reaches `Idle`, matching
    /// `assets/web/chat-settings.js::update`.
    pub fn pending_auto_claims(&mut self) -> Vec<ChatAction> {
        let Some(detail) = self.detail.as_ref() else {
            return Vec::new();
        };
        if detail.state != ChatRunState::Idle {
            return Vec::new();
        }
        let chat_id = detail.chat.clone();
        let mut out = Vec::new();
        for msg in &detail.messages {
            let Some(action) = msg.action.as_ref() else {
                continue;
            };
            if action.target != "setting" || action.state.as_deref() != Some("open") {
                continue;
            }
            let Some(setting) = action.setting.as_deref() else {
                continue;
            };
            if is_tap_only_setting(setting) {
                continue;
            }
            let Some(seq) = action.seq.filter(|&s| s > 0) else {
                continue;
            };
            let is_owned = msg
                .from_turn
                .as_deref()
                .is_some_and(|t| self.owned_turns.contains(t));
            if !is_owned {
                continue;
            }
            if self.setting_claims.contains_key(&(chat_id.clone(), seq)) {
                continue;
            }
            self.setting_claims
                .insert((chat_id.clone(), seq), SettingClaimStatus::Claiming);
            out.push(ChatAction::ClaimSetting {
                chat_id: chat_id.clone(),
                seq,
                setting: setting.to_owned(),
                page: self.page_token.clone(),
                tap: false,
            });
        }
        self.cap_setting_claims();
        out
    }

    /// Marks an in-flight setting claim as succeeded.
    pub fn on_setting_claim_succeeded(&mut self, chat_id: &str, seq: u64, note: impl Into<String>) {
        self.setting_claims.insert(
            (chat_id.to_owned(), seq),
            SettingClaimStatus::Claimed(note.into()),
        );
        self.cap_setting_claims();
    }

    /// Marks an in-flight setting claim as failed.
    pub fn on_setting_claim_failed(&mut self, chat_id: &str, seq: u64, err: impl Into<String>) {
        self.setting_claims.insert(
            (chat_id.to_owned(), seq),
            SettingClaimStatus::Failed(err.into()),
        );
        self.cap_setting_claims();
    }

    /// Completes a `POST /api/chats` or `POST /api/chats/<id>/messages` send for the active
    /// in-flight origin recorded by [`Self::submit_composer`]. Never falls back to
    /// `self.active_chat_id` when no in-flight origin is recorded, preventing cross-chat corruption
    /// when a user switches conversations mid-send.
    pub fn on_send_succeeded(&mut self, receipt: &ChatRefResponse) {
        let Some(origin_key) = self.in_flight_send_chat.take() else {
            return;
        };
        self.on_send_succeeded_for_origin(origin_key.as_deref(), receipt);
    }

    /// Request-correlated send completion for an explicit originating conversation (`None` for a
    /// newly started conversation, `Some(chat_id)` for an existing one).
    ///
    /// Preserves any follow-up text typed while `sending == true` (by comparing against the
    /// submitted text snapshot) and routes draft cleanup to `self.drafts[origin]` if the user
    /// already switched to another conversation.
    pub fn on_send_succeeded_for_origin(
        &mut self,
        origin_chat_id: Option<&str>,
        receipt: &ChatRefResponse,
    ) {
        let origin_key = origin_chat_id.map(str::to_owned);
        let snapshot = self.in_flight_sends.remove(&origin_key);
        if self.in_flight_send_chat.as_ref() == Some(&origin_key) {
            self.in_flight_send_chat = None;
        }

        let clear_submitted_attachments =
            |attachments: &mut Vec<PendingAttachment>, snap: Option<&InFlightSendSnapshot>| {
                if let Some(s) = snap {
                    if !s.attachment_ids.is_empty() {
                        attachments.retain(|a| !s.attachment_ids.iter().any(|id| id == &a.id));
                    }
                } else {
                    attachments.retain(|a| !a.is_uploaded());
                }
            };

        if self.active_chat_id == origin_key {
            self.sending = false;
            self.error_banner = None;
            if snapshot
                .as_ref()
                .is_none_or(|snap| self.composer.text == snap.text)
            {
                self.composer = TextEdit::new("");
            }
            clear_submitted_attachments(&mut self.pending_attachments, snapshot.as_ref());

            self.transcript_scrolled_up = false;
            self.help_guide_open = false;
            if !receipt.chat.is_empty() {
                self.active_chat_id = Some(receipt.chat.clone());
            }
            if receipt.queued {
                let pos = receipt.position.unwrap_or(1).max(1);
                let depth = receipt.depth.unwrap_or(pos).max(pos);
                let baseline = self.detail.as_ref().map_or(0, |d| d.messages.len());
                self.queued_baseline_last_id = self
                    .detail
                    .as_ref()
                    .and_then(|d| d.messages.last())
                    .map(|m| m.id.clone());
                self.active_queued = Some(QueuedTurn {
                    chat_id: self.active_chat_id.clone().unwrap_or_default(),
                    position: pos,
                    depth,
                    baseline_message_count: baseline,
                });
                self.pending_dispatch = None;
                self.queued_is_reply = false;
                self.turn_status = ChatTurnStatus::Queued {
                    position: pos,
                    depth,
                };
            } else {
                self.active_queued = None;
                self.pending_dispatch = None;
                self.queued_is_reply = false;
                self.queued_baseline_last_id = None;
                self.turn_status = ChatTurnStatus::Running { label: None };
            }
        } else if let Some(saved) = self.drafts.get_mut(&origin_key) {
            if snapshot.as_ref().is_none_or(|snap| saved.text == snap.text) {
                saved.text.clear();
            }
            clear_submitted_attachments(&mut saved.attachments, snapshot.as_ref());
            if saved.text.is_empty() && saved.attachments.is_empty() {
                self.drafts.remove(&origin_key);
                self.draft_order.retain(|k| k != &origin_key);
            }
        }
    }

    /// Handles a failed send request for the active in-flight origin: re-enables composer,
    /// preserves the user's draft text and attachments intact, and displays the error message
    /// only if still viewing the originating chat.
    pub fn on_send_failed(&mut self, err: impl Into<String>) {
        let Some(origin_key) = self.in_flight_send_chat.take() else {
            return;
        };
        self.on_send_failed_for_origin(origin_key.as_deref(), err);
    }

    /// Request-correlated send failure handler for an explicit originating conversation.
    pub fn on_send_failed_for_origin(
        &mut self,
        origin_chat_id: Option<&str>,
        err: impl Into<String>,
    ) {
        let origin_key = origin_chat_id.map(str::to_owned);
        self.in_flight_sends.remove(&origin_key);
        if self.in_flight_send_chat.as_ref() == Some(&origin_key) {
            self.in_flight_send_chat = None;
        }
        if self.active_chat_id == origin_key {
            self.sending = false;
            self.error_banner = Some(err.into());
        }
    }

    /// Handles a failed `LoadOlderMessages` fetch so the button re-enables cleanly.
    pub fn on_load_older_failed(&mut self, err: impl Into<String>) {
        self.loading_older = false;
        self.error_banner = Some(err.into());
    }

    /// Returns `true` when `chat_id` is currently the active conversation and has a queued turn
    /// or reply awaiting gateway dispatch.
    pub fn is_queued_for(&self, chat_id: &str) -> bool {
        self.active_chat_id.as_deref() == Some(chat_id)
            && (self.turn_status.is_queued()
                || self
                    .active_queued
                    .as_ref()
                    .is_some_and(|q| q.chat_id == chat_id))
    }

    /// Updates or restores the live `(position, depth)` queue status for `chat_id` from
    /// `GET /api/queue`, clearing any transient error banner.
    ///
    /// Returns `true` when state changed (or `false` if `chat_id` is not active or unchanged).
    pub fn update_queued_position(&mut self, chat_id: &str, position: u32, depth: u32) -> bool {
        if self.active_chat_id.as_deref() != Some(chat_id) {
            return false;
        }
        let pos = position.max(1);
        let norm_depth = depth.max(pos);
        let baseline = self
            .active_queued
            .as_ref()
            .filter(|q| q.chat_id == chat_id)
            .map(|q| q.baseline_message_count)
            .unwrap_or_else(|| {
                self.detail
                    .as_ref()
                    .filter(|d| d.chat == chat_id)
                    .map_or(0, |d| d.messages.len())
            });
        let next_queued = QueuedTurn {
            chat_id: chat_id.to_owned(),
            position: pos,
            depth: norm_depth,
            baseline_message_count: baseline,
        };
        let next_status = ChatTurnStatus::Queued {
            position: pos,
            depth: norm_depth,
        };
        let changed = self.active_queued.as_ref() != Some(&next_queued)
            || self.turn_status != next_status
            || self.error_banner.is_some();
        if self
            .active_queued
            .as_ref()
            .is_none_or(|q| q.chat_id != chat_id)
        {
            self.queued_is_reply = false;
            self.queued_baseline_last_id = self
                .detail
                .as_ref()
                .filter(|d| d.chat == chat_id)
                .and_then(|d| d.messages.last())
                .map(|m| m.id.clone());
        }
        self.pending_dispatch = None;
        self.active_queued = Some(next_queued);
        self.turn_status = next_status;
        self.error_banner = None;
        changed
    }

    /// Transitions a queued conversation out of `Queued` into `Running` once its entry leaves
    /// `GET /api/queue` and `GET /api/chats/<id>` is about to be polled, preserving a bounded
    /// pre-dispatch settle window in case the first detail fetch races ahead of the gateway's
    /// localhost `POST` dispatch.
    pub fn clear_queued_for_dispatch(&mut self, chat_id: &str) -> bool {
        if self.active_chat_id.as_deref() != Some(chat_id) {
            return false;
        }
        let mut changed = false;
        let baseline_message_count = self
            .active_queued
            .as_ref()
            .filter(|q| q.chat_id == chat_id)
            .map(|q| q.baseline_message_count)
            .unwrap_or_else(|| {
                self.detail
                    .as_ref()
                    .filter(|d| d.chat == chat_id)
                    .map_or(0, |d| d.messages.len())
            });
        let had_queued = self
            .active_queued
            .as_ref()
            .is_some_and(|q| q.chat_id == chat_id)
            || self.turn_status.is_queued();
        let from_reply = self.queued_is_reply;
        if self
            .active_queued
            .as_ref()
            .is_some_and(|q| q.chat_id == chat_id)
        {
            self.active_queued = None;
            changed = true;
        }
        self.queued_is_reply = false;
        if had_queued {
            self.pending_dispatch = Some(PendingDispatch {
                chat_id: chat_id.to_owned(),
                baseline_message_count,
                from_reply,
                remaining_polls: POST_DISPATCH_SETTLE_POLLS,
            });
        }
        if self.turn_status.is_queued() {
            self.turn_status = ChatTurnStatus::Running { label: None };
            changed = true;
        }
        changed
    }

    /// Applies a queued form/permission reply detected via `GET /api/queue` when
    /// `ChatDetailResponse.reservation_required == Some(false)`, hiding stale pending cards and
    /// displaying the live queue position until the reply is dispatched.
    pub fn on_queued_reply_detected(&mut self, chat_id: &str, position: u32, depth: u32) -> bool {
        if self.active_chat_id.as_deref() != Some(chat_id) {
            return false;
        }
        let mut cleared_cards = false;
        if let Some(detail) = self.detail.as_mut().filter(|d| d.chat == chat_id) {
            if !detail.forms.is_empty() {
                for form in detail.forms.drain(..) {
                    self.form_drafts.remove(&form.id);
                    self.form_draft_chats.remove(&form.id);
                }
                cleared_cards = true;
            }
            if !detail.permissions.is_empty() {
                for perm in detail.permissions.drain(..) {
                    self.permission_submitting.remove(&perm.id);
                    self.permission_errors.remove(&perm.id);
                }
                cleared_cards = true;
            }
        }
        let queue_changed = self.update_queued_position(chat_id, position, depth);
        self.queued_is_reply = true;
        cleared_cards || queue_changed
    }

    /// Resets the active chat to a fresh conversation with the localized unavailable-conversation
    /// message when `GET /api/chats/<id>` returns HTTP 404 and the conversation is absent from
    /// `GET /api/queue`.
    pub fn on_conversation_unavailable(&mut self, chat_id: &str, locale: CoreLocale) -> bool {
        if self.active_chat_id.as_deref() != Some(chat_id) {
            return false;
        }
        self.list.chats.retain(|c| c.id != chat_id);
        let dead_key = Some(chat_id.to_owned());
        self.drafts.remove(&dead_key);
        self.draft_order.retain(|k| k != &dead_key);
        self.active_chat_id = None;
        self.detail = None;
        self.turn_status = ChatTurnStatus::Idle;
        self.sending = self.in_flight_sends.contains_key(&None);
        self.in_flight_send_chat = self.sending.then_some(None);
        self.has_more = false;
        self.loading_older = false;
        self.history_limit = DEFAULT_CHAT_LIMIT;
        self.active_queued = None;
        self.pending_dispatch = None;
        self.queued_is_reply = false;
        self.queued_baseline_last_id = None;
        self.activities.clear();
        self.expanded_activities.clear();
        self.attachment_thumbnails.clear();
        self.transcript_scrolled_up = false;
        self.restore_draft(&None);
        self.error_banner = Some(Translator::embedded().t(locale, CONVERSATION_UNAVAILABLE_KEY));
        true
    }

    /// Handles a succeeded `SubmitFormReply` request.
    pub fn on_form_reply_succeeded(&mut self, request_id: &str) {
        self.form_drafts.remove(request_id);
        self.form_draft_chats.remove(request_id);
        if let Some(detail) = self.detail.as_mut() {
            detail.forms.retain(|f| f.id != request_id);
        }
    }

    /// Handles a succeeded `SubmitFormReply` request with its full [`ReplyResponse`], recording
    /// owned turns and entering `Queued` state when the gateway queued the reply (`HTTP 202`).
    pub fn on_form_reply_succeeded_with_receipt(
        &mut self,
        chat_id: &str,
        request_id: &str,
        receipt: &ReplyResponse,
    ) {
        self.form_drafts.remove(request_id);
        self.form_draft_chats.remove(request_id);
        if receipt.owner == Some(true)
            && let Some(turn) = receipt.turn.as_deref().filter(|t| !t.is_empty())
        {
            self.remember_owned_turn(turn);
        }
        if let Some(detail) = self.detail.as_mut().filter(|d| d.chat == chat_id) {
            detail.forms.retain(|f| f.id != request_id);
        }
        if self.active_chat_id.as_deref() == Some(chat_id) {
            self.error_banner = None;
            if receipt.queued {
                let pos = receipt.position.unwrap_or(1).max(1);
                let depth = receipt.depth.unwrap_or(pos).max(pos);
                self.update_queued_position(chat_id, pos, depth);
                self.queued_is_reply = true;
            } else {
                self.active_queued = None;
                self.pending_dispatch = None;
                self.queued_is_reply = false;
                self.turn_status = ChatTurnStatus::Running { label: None };
            }
        }
    }

    /// Handles a failed `SubmitFormReply` request: unlocks the form and shows the error.
    pub fn on_form_reply_failed(&mut self, request_id: &str, err: impl Into<String>) {
        let draft = self.form_drafts.entry(request_id.to_owned()).or_default();
        draft.submitting = false;
        draft.validation_error = Some(err.into());
    }

    /// Handles a succeeded `SubmitPermissionReply` request.
    pub fn on_permission_reply_succeeded(&mut self, request_id: &str) {
        self.permission_submitting.remove(request_id);
        self.permission_errors.remove(request_id);
        if let Some(detail) = self.detail.as_mut() {
            detail.permissions.retain(|p| p.id != request_id);
        }
    }

    /// Handles a succeeded `SubmitPermissionReply` request with its full [`ReplyResponse`],
    /// entering `Queued` state when the gateway queued the reply (`HTTP 202`).
    pub fn on_permission_reply_succeeded_with_receipt(
        &mut self,
        chat_id: &str,
        request_id: &str,
        receipt: &ReplyResponse,
    ) {
        self.permission_submitting.remove(request_id);
        self.permission_errors.remove(request_id);
        if let Some(detail) = self.detail.as_mut().filter(|d| d.chat == chat_id) {
            detail.permissions.retain(|p| p.id != request_id);
        }
        if self.active_chat_id.as_deref() == Some(chat_id) {
            self.error_banner = None;
            if receipt.queued {
                let pos = receipt.position.unwrap_or(1).max(1);
                let depth = receipt.depth.unwrap_or(pos).max(pos);
                self.update_queued_position(chat_id, pos, depth);
                self.queued_is_reply = true;
            } else {
                self.active_queued = None;
                self.pending_dispatch = None;
                self.queued_is_reply = false;
                self.turn_status = ChatTurnStatus::Running { label: None };
            }
        }
    }

    /// Handles a failed `SubmitPermissionReply` request: unlocks buttons and shows the error.
    pub fn on_permission_reply_failed(&mut self, request_id: &str, err: impl Into<String>) {
        self.permission_submitting.remove(request_id);
        self.permission_errors
            .insert(request_id.to_owned(), err.into());
    }

    /// Stages a newly picked attachment in `Uploading { progress: 0.0 }` state.
    pub fn stage_upload(
        &mut self,
        id: impl Into<String>,
        name: impl Into<String>,
        size: u64,
        mime: Option<String>,
        preview: Option<Image>,
    ) {
        self.pending_attachments.push(PendingAttachment {
            id: id.into(),
            name: name.into(),
            size,
            mime,
            state: AttachmentUploadState::Uploading { progress: 0.0 },
            preview,
        });
    }

    /// Updates in-flight upload progress for `upload_id` in the active conversation or a saved
    /// background draft. Returns `true` when the displayed progress changed meaningfully.
    pub fn on_upload_progress(
        &mut self,
        origin_chat_id: Option<&str>,
        upload_id: &str,
        progress: f32,
    ) -> bool {
        let clamped = if progress.is_finite() {
            progress.clamp(0.0, 1.0)
        } else {
            return false;
        };
        let apply = |existing: &mut PendingAttachment| -> bool {
            if let AttachmentUploadState::Uploading { progress: prev } = existing.state
                && ((clamped - prev).abs() >= 0.005 || (prev == 0.0 && clamped > 0.0))
            {
                existing.state = AttachmentUploadState::Uploading { progress: clamped };
                return true;
            }
            false
        };

        if (self.active_chat_id.as_deref() == origin_chat_id || origin_chat_id.is_none())
            && let Some(existing) = self
                .pending_attachments
                .iter_mut()
                .find(|a| a.id == upload_id && a.is_uploading())
        {
            return apply(existing);
        }
        if let Some(saved) = self.drafts.get_mut(&origin_chat_id.map(str::to_owned))
            && let Some(existing) = saved
                .attachments
                .iter_mut()
                .find(|a| a.id == upload_id && a.is_uploading())
        {
            return apply(existing);
        }
        for (chat_key, saved) in &mut self.drafts {
            if chat_key == &self.active_chat_id {
                continue;
            }
            if let Some(existing) = saved
                .attachments
                .iter_mut()
                .find(|a| a.id == upload_id && a.is_uploading())
            {
                return apply(existing);
            }
        }
        if let Some(existing) = self
            .pending_attachments
            .iter_mut()
            .find(|a| a.id == upload_id && a.is_uploading())
        {
            return apply(existing);
        }
        false
    }

    /// Completes an in-flight upload ONLY if `upload.id` is still present and uploading in the
    /// originating conversation's draft (never re-adding a removed upload!).
    ///
    /// Returns `true` if updated, or `false` if the user already removed the attachment.
    pub fn on_upload_completed(
        &mut self,
        origin_chat_id: Option<&str>,
        upload: &ChatUploadResponse,
    ) -> bool {
        let apply = |existing: &mut PendingAttachment| {
            existing.name = upload.name.clone();
            existing.size = upload.size;
            existing.mime = upload.mime.clone();
            existing.state = AttachmentUploadState::Uploaded;
        };

        if (self.active_chat_id.as_deref() == origin_chat_id || origin_chat_id.is_none())
            && let Some(existing) = self
                .pending_attachments
                .iter_mut()
                .find(|a| a.id == upload.id && a.is_uploading())
        {
            apply(existing);
            return true;
        }
        if let Some(saved) = self.drafts.get_mut(&origin_chat_id.map(str::to_owned))
            && let Some(existing) = saved
                .attachments
                .iter_mut()
                .find(|a| a.id == upload.id && a.is_uploading())
        {
            apply(existing);
            return true;
        }
        // Fallback: if an upload started in New Chat (`origin == None`), received an assigned
        // chat ID mid-flight, and the user then switched away, the attachment now lives under
        // `drafts[Some(assigned_id)]`. Upload IDs are unique tokens, so scan background drafts.
        for (chat_key, saved) in &mut self.drafts {
            if chat_key == &self.active_chat_id {
                continue;
            }
            if let Some(existing) = saved
                .attachments
                .iter_mut()
                .find(|a| a.id == upload.id && a.is_uploading())
            {
                apply(existing);
                return true;
            }
        }
        if let Some(existing) = self
            .pending_attachments
            .iter_mut()
            .find(|a| a.id == upload.id && a.is_uploading())
        {
            apply(existing);
            return true;
        }
        false
    }

    /// Marks an in-flight upload as failed in the originating conversation (routing to
    /// `self.drafts[origin]` — or locating by unique `upload_id` across `self.drafts` if a New
    /// Chat received an ID before the user switched away) and only updates `error_banner` when
    /// still viewing the conversation holding that upload.
    pub fn on_upload_failed(
        &mut self,
        origin_chat_id: Option<&str>,
        upload_id: &str,
        err: impl Into<String>,
    ) {
        let msg = err.into();
        if self.active_chat_id.as_deref() == origin_chat_id || origin_chat_id.is_none() {
            let mut matched = false;
            for att in &mut self.pending_attachments {
                if att.id == upload_id && att.is_uploading() {
                    att.state = AttachmentUploadState::Failed(msg.clone());
                    matched = true;
                }
            }
            if matched {
                self.error_banner = Some(msg);
                return;
            }
        }
        if let Some(saved) = self.drafts.get_mut(&origin_chat_id.map(str::to_owned)) {
            let mut matched = false;
            for att in &mut saved.attachments {
                if att.id == upload_id && att.is_uploading() {
                    att.state = AttachmentUploadState::Failed(msg.clone());
                    matched = true;
                }
            }
            if matched {
                return;
            }
        }
        for (chat_key, saved) in &mut self.drafts {
            if chat_key == &self.active_chat_id {
                continue;
            }
            let mut matched = false;
            for att in &mut saved.attachments {
                if att.id == upload_id && att.is_uploading() {
                    att.state = AttachmentUploadState::Failed(msg.clone());
                    matched = true;
                }
            }
            if matched {
                return;
            }
        }
        let mut matched = false;
        for att in &mut self.pending_attachments {
            if att.id == upload_id && att.is_uploading() {
                att.state = AttachmentUploadState::Failed(msg.clone());
                matched = true;
            }
        }
        if matched {
            self.error_banner = Some(msg);
        }
    }

    /// Convenience helper for pre-populating an uploaded attachment in fixtures/tests.
    pub fn apply_upload_response(&mut self, upload: &ChatUploadResponse) {
        if let Some(existing) = self
            .pending_attachments
            .iter_mut()
            .find(|a| a.id == upload.id)
        {
            existing.name = upload.name.clone();
            existing.size = upload.size;
            existing.mime = upload.mime.clone();
            existing.state = AttachmentUploadState::Uploaded;
        } else {
            self.pending_attachments
                .push(PendingAttachment::from_upload(upload));
        }
    }

    /// Removes a staged attachment by ID and returns true if one was removed.
    pub fn remove_pending_attachment(&mut self, id: &str) -> bool {
        let before = self.pending_attachments.len();
        self.pending_attachments.retain(|a| a.id != id);
        self.pending_attachments.len() < before
    }

    /// Returns the next `limit` page size up to [`MAX_CHAT_LIMIT`], or `None` once at the cap.
    pub fn next_history_limit(&self) -> Option<u32> {
        if self.history_limit >= MAX_CHAT_LIMIT {
            return None;
        }
        Some(
            self.history_limit
                .saturating_add(DEFAULT_CHAT_LIMIT)
                .min(MAX_CHAT_LIMIT),
        )
    }

    /// Returns the display name of the secretary, falling back to a localized default.
    pub fn secretary_display_name(&self, locale: Locale) -> String {
        self.detail
            .as_ref()
            .and_then(|d| d.secretary_name.as_deref())
            .or(self.list.secretary_name.as_deref())
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| tr(locale, "Your secretary"))
    }

    /// Returns the active conversation title, falling back to a localized default.
    pub fn active_title(&self, locale: Locale) -> String {
        if let Some(id) = self.active_chat_id.as_deref()
            && let Some(summary) = self.list.chats.iter().find(|c| c.id == id)
            && !summary.title.trim().is_empty()
        {
            return summary.title.clone();
        }
        if self.active_chat_id.is_some() {
            tr(locale, "Conversation")
        } else {
            tr(locale, "New conversation")
        }
    }

    /// Returns true if a pending permission request currently blocks composer submission.
    pub fn has_pending_permission(&self) -> bool {
        self.detail
            .as_ref()
            .is_some_and(|d| !d.permissions.is_empty())
    }

    /// Returns true if any staged attachment is still uploading.
    pub fn has_uploading_attachment(&self) -> bool {
        self.pending_attachments
            .iter()
            .any(PendingAttachment::is_uploading)
    }

    /// Returns true if the composer currently has text or uploaded attachments and is allowed to send.
    ///
    /// Matches `assets/web/chat.js`: sending remains allowed while a reply is running (interrupting
    /// cleanly on the server), and is blocked while another send is in-flight, offline, awaiting
    /// permission, in `Uncertain`/`Unavailable` state, or while an attachment is still uploading.
    pub fn can_send(&self) -> bool {
        if !self.list.connected
            || self.sending
            || self.has_pending_permission()
            || self.turn_status.blocks_send()
            || self.has_uploading_attachment()
        {
            return false;
        }
        let has_text = !self.composer.text.trim().is_empty();
        let has_uploaded = self
            .pending_attachments
            .iter()
            .any(PendingAttachment::is_uploaded);
        has_text || has_uploaded
    }

    /// Emits [`ChatAction::SendMessage`] without destructively wiping the draft; callers clear the
    /// draft on [`Self::on_send_succeeded`] or recover cleanly on [`Self::on_send_failed`].
    pub fn submit_composer(&mut self) -> Option<ChatAction> {
        if !self.can_send() {
            return None;
        }
        let text = self.composer.text.trim().to_owned();
        let attachment_ids: Vec<String> = self
            .pending_attachments
            .iter()
            .filter(|a| a.is_uploaded())
            .map(|a| a.id.clone())
            .collect();
        if text.is_empty() && attachment_ids.is_empty() {
            return None;
        }
        let raw_text = self.composer.text.clone();
        let origin_key = self.active_chat_id.clone();
        self.sending = true;
        self.in_flight_send_chat = Some(origin_key.clone());
        self.in_flight_sends.insert(
            origin_key.clone(),
            InFlightSendSnapshot {
                text: raw_text,
                attachment_ids: attachment_ids.clone(),
            },
        );
        self.error_banner = None;
        Some(ChatAction::SendMessage {
            chat_id: origin_key,
            text,
            attachment_ids,
        })
    }

    /// Returns the starter `ActionChip` prompts to display (using localized curated defaults when
    /// `starter_prompts` is empty).
    pub fn effective_starters(&self, locale: Locale) -> Vec<String> {
        if !self.starter_prompts.is_empty() {
            return self.starter_prompts.clone();
        }
        match locale {
            Locale::En => vec![
                "Plan my day".to_owned(),
                "Add a quick to-do".to_owned(),
                "Check tomorrow's schedule".to_owned(),
                "Save a quick note".to_owned(),
            ],
            Locale::Zh => vec![
                "帮我规划今天".to_owned(),
                "记一条待办".to_owned(),
                "看看明天的日程".to_owned(),
                "记一条灵感".to_owned(),
            ],
        }
    }

    /// Returns the `TextEdit` reference for a form field's custom input (never panics).
    pub fn form_text_edit(&self, request_id: &str, field_key: &str) -> &TextEdit {
        self.form_drafts
            .get(request_id)
            .and_then(|d| d.custom_text.get(field_key))
            .unwrap_or(&self.empty_edit)
    }

    /// Resolves the [`SettingClaimStatus`] for a setting action receipt using the exact
    /// ownership, finished-turn, tap-only, and wire-state rules from `assets/web/chat-settings.js`.
    pub fn resolve_setting_status(
        &self,
        chat_id: &str,
        receipt: &gm_core::chat::ChatActionReceipt,
        from_turn: Option<&str>,
        conversation_finished: bool,
    ) -> SettingClaimStatus {
        let valid_seq = receipt.seq.filter(|&s| s > 0);
        let setting = receipt.setting.as_deref().unwrap_or("setting");
        if let Some(s) = valid_seq
            && let Some(local) = self.setting_claims.get(&(chat_id.to_owned(), s))
        {
            return local.clone();
        }
        match receipt.state.as_deref() {
            Some("saved") => SettingClaimStatus::Claimed("Done.".to_owned()),
            Some("used") => {
                if receipt.source.as_deref() == Some("widget") {
                    SettingClaimStatus::Claimed("Done.".to_owned())
                } else {
                    SettingClaimStatus::UsedElsewhere
                }
            }
            Some("applying") => SettingClaimStatus::Claiming,
            Some("failed") => SettingClaimStatus::Failed(
                "Couldn’t change it. Ask again here, or use the pop-up.".to_owned(),
            ),
            Some("stale") => SettingClaimStatus::NotChanged,
            _ => {
                let is_owned = from_turn.is_some_and(|t| self.owned_turns.contains(t));
                if valid_seq.is_none() || !is_owned {
                    return SettingClaimStatus::NotChanged;
                }
                if !conversation_finished {
                    return SettingClaimStatus::WaitingForReply;
                }
                if is_tap_only_setting(setting) {
                    SettingClaimStatus::AwaitingTap
                } else {
                    SettingClaimStatus::PendingAutoClaim
                }
            }
        }
    }

    /// Helper to attach an optional thumbnail preview image for a transcript [`ChatAttachment`].
    pub fn register_attachment_thumbnail(&mut self, attachment_id: impl Into<String>, img: Image) {
        self.attachment_thumbnails.insert(attachment_id.into(), img);
    }

    /// Returns the thumbnail [`Image`] for a transcript attachment, if loaded.
    pub fn attachment_thumbnail(&self, att: &ChatAttachment) -> Option<&Image> {
        if !att.is_image() {
            return None;
        }
        self.attachment_thumbnails.get(&att.id)
    }

    /// Returns `true` when the user has unsent input, an in-flight upload/send, an active/waiting
    /// turn, or open forms/permissions in the active conversation.
    pub fn has_unsent_or_active_work(&self) -> bool {
        if self.sending
            || !self.in_flight_sends.is_empty()
            || !self.composer.text.trim().is_empty()
            || !self.pending_attachments.is_empty()
            || matches!(
                self.turn_status,
                ChatTurnStatus::Running { .. }
                    | ChatTurnStatus::Waiting { .. }
                    | ChatTurnStatus::Queued { .. }
            )
        {
            return true;
        }
        if let Some(detail) = self.detail.as_ref()
            && (!detail.forms.is_empty() || !detail.permissions.is_empty())
        {
            return true;
        }
        if let Some(saved) = self.drafts.get(&self.active_chat_id)
            && (!saved.text.trim().is_empty() || !saved.attachments.is_empty())
        {
            return true;
        }
        false
    }

    /// Returns `true` when the currently selected settled, read conversation should give way to a
    /// fresh empty conversation after at least [`RESUME_INACTIVITY_SECONDS`] away.
    pub fn should_reset_to_fresh_after_idle(
        &self,
        now_epoch_secs: f64,
        away_since_secs: Option<f64>,
        is_active_in_activity: bool,
        setup_incomplete: bool,
    ) -> bool {
        let Some(active_id) = self.active_chat_id.as_deref() else {
            return false;
        };
        if self.has_unsent_or_active_work() || is_active_in_activity {
            return false;
        }
        if let Some(summary) = self.list.chats.iter().find(|c| c.id == active_id)
            && (summary.unread || (setup_incomplete && summary.mode == ChatMode::Initialize))
        {
            return false;
        }
        away_since_secs.is_some_and(|t| {
            t > 0.0
                && now_epoch_secs >= t
                && (now_epoch_secs - t) >= RESUME_INACTIVITY_SECONDS as f64
        })
    }
}

fn summary_last_activity_secs(summary: &ChatSummary) -> f64 {
    if summary.active > 0.0 {
        summary.active
    } else {
        summary.created.unwrap_or(0.0)
    }
}

/// Returns `true` when opening Secretary Chat without an explicit target conversation should
/// resume `summary` rather than starting a fresh empty conversation.
///
/// Matches GoodMorning's 15-minute idle rule (`RESUME_INACTIVITY_SECONDS`): unread, active,
/// incomplete-setup Initialize, or recently active (`< 15 min`) conversations resume; older
/// settled, read conversations open fresh.
pub fn should_auto_resume_chat(
    summary: &ChatSummary,
    now_epoch_secs: f64,
    is_active_in_activity: bool,
    setup_incomplete: bool,
) -> bool {
    if summary.unread
        || is_active_in_activity
        || (setup_incomplete && summary.mode == ChatMode::Initialize)
    {
        return true;
    }
    let last_ts = summary_last_activity_secs(summary);
    if last_ts <= 0.0 {
        return false;
    }
    // Treat future timestamps (clock skew) as recent so active threads are never discarded.
    if last_ts > now_epoch_secs {
        return true;
    }
    (now_epoch_secs - last_ts) < RESUME_INACTIVITY_SECONDS as f64
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_core::chat::{
        ChatActionReceipt, ChatMessage, ChatMessageKind, ChatMode, ChatRole, QuestionCondition,
        QuestionOption,
    };
    use serde_json::json;

    #[test]
    fn page_token_is_random_128_bit_hex() {
        let a = generate_page_token();
        let b = generate_page_token();
        assert_eq!(a.len(), 32);
        assert!(a.bytes().all(|c| c.is_ascii_hexdigit()));
        assert_ne!(a, b);
    }

    #[test]
    fn form_rules_numeric_when_optional_minlength_date_and_unsupported() {
        let form = QuestionForm {
            id: "frm_rules".into(),
            title: Some("Rules".into()),
            fields: vec![
                QuestionField {
                    key: "count".into(),
                    field_type: Some("integer".into()),
                    title: Some("Count".into()),
                    description: None,
                    placeholder: None,
                    format: None,
                    required: true,
                    hidden: false,
                    custom: false,
                    custom_first: false,
                    tidy: false,
                    default: Some(json!(5)),
                    min_items: None,
                    max_items: None,
                    min_length: None,
                    max_length: None,
                    minimum: Some(1.0),
                    maximum: Some(10.0),
                    options: None,
                    when: Vec::new(),
                },
                QuestionField {
                    key: "note".into(),
                    field_type: Some("string".into()),
                    title: Some("Optional note".into()),
                    description: None,
                    placeholder: None,
                    format: None,
                    required: false,
                    hidden: false,
                    custom: false,
                    custom_first: false,
                    tidy: false,
                    default: None,
                    min_items: None,
                    max_items: None,
                    min_length: Some(5),
                    max_length: None,
                    minimum: None,
                    maximum: None,
                    options: None,
                    when: vec![QuestionCondition {
                        key: "count".into(),
                        op: "eq".into(),
                        value: json!(5.0),
                    }],
                },
                QuestionField {
                    key: "when_date".into(),
                    field_type: Some("string".into()),
                    title: Some("Date".into()),
                    description: None,
                    placeholder: None,
                    format: Some("date".into()),
                    required: false,
                    hidden: false,
                    custom: false,
                    custom_first: false,
                    tidy: false,
                    default: None,
                    min_items: None,
                    max_items: None,
                    min_length: None,
                    max_length: None,
                    minimum: None,
                    maximum: None,
                    options: None,
                    when: Vec::new(),
                },
            ],
            setup: None,
            checkin: false,
            already_done: vec![],
            metadata: None,
        };

        let mut draft = FormDraft::default();
        draft.seed_defaults(&form);
        // Numeric `when` condition: integer 5 == float 5.0
        assert!(draft.is_field_visible(&form, &form.fields[1]));
        // Blank optional text field with minLength passes
        assert!(draft.validate_and_build(&form, Locale::En).is_ok());

        // Non-empty text shorter than minLength fails
        draft
            .custom_text
            .insert("note".into(), TextEdit::new("abc"));
        assert!(draft.validate_and_build(&form, Locale::En).is_err());
        draft.custom_text.insert("note".into(), TextEdit::new(""));

        // Invalid calendar date fails, valid ISO date passes
        draft
            .custom_text
            .insert("when_date".into(), TextEdit::new("2026-02-30"));
        assert!(draft.validate_and_build(&form, Locale::En).is_err());
        draft
            .custom_text
            .insert("when_date".into(), TextEdit::new("2026-10-10"));
        assert!(draft.validate_and_build(&form, Locale::En).is_ok());

        // Unsupported field type disables form submission
        let unsupported_form = QuestionForm {
            id: "frm_bad".into(),
            title: None,
            fields: vec![QuestionField {
                key: "mystery".into(),
                field_type: Some("object".into()),
                title: Some("Mystery".into()),
                description: None,
                placeholder: None,
                format: None,
                required: false,
                hidden: false,
                custom: false,
                custom_first: false,
                tidy: false,
                default: None,
                min_items: None,
                max_items: None,
                min_length: None,
                max_length: None,
                minimum: None,
                maximum: None,
                options: None,
                when: Vec::new(),
            }],
            setup: None,
            checkin: false,
            already_done: vec![],
            metadata: None,
        };
        let d2 = FormDraft::default();
        assert!(d2.has_unsupported_visible_field(&unsupported_form));
        assert!(
            d2.validate_and_build(&unsupported_form, Locale::En)
                .is_err()
        );
    }

    #[test]
    fn single_select_custom_text_immediately_deselects_preset() {
        let field = QuestionField {
            key: "choice".into(),
            field_type: Some("select".into()),
            title: Some("Pick one".into()),
            description: None,
            placeholder: None,
            format: None,
            required: true,
            hidden: false,
            custom: true,
            custom_first: false,
            tidy: false,
            default: Some(json!("a")),
            min_items: None,
            max_items: Some(1),
            min_length: None,
            max_length: None,
            minimum: None,
            maximum: None,
            options: Some(vec![QuestionOption {
                value: "a".into(),
                label: "Option A".into(),
                description: None,
                group: None,
                rest: false,
            }]),
            when: Vec::new(),
        };
        let mut draft = FormDraft::default();
        draft.toggle_option(&field, "a");
        assert!(draft.is_option_selected(&field, "a"));

        draft
            .custom_text
            .insert("choice".into(), TextEdit::new("Custom value"));
        assert!(!draft.is_option_selected(&field, "a"));
        assert_eq!(draft.field_value(&field), Some(json!("Custom value")));
    }

    #[test]
    fn per_chat_drafts_late_detail_rejection_and_removed_upload_safety() {
        let mut st = ChatViewState::new();
        st.select_chat("chat_a");
        st.composer = TextEdit::new("Draft for A");
        st.stage_upload("up_1", "a.txt", 10, Some("text/plain".into()), None);

        // Switch to chat B -> saves A's draft, clears composer
        st.select_chat("chat_b");
        assert_eq!(st.composer.text, "");
        assert!(st.pending_attachments.is_empty());

        // Late detail for chat_a is rejected while chat_b is selected
        let late_a = ChatDetailResponse {
            chat: "chat_a".into(),
            mode: ChatMode::Secretary,
            state: ChatRunState::Idle,
            label: String::new(),
            forms: Vec::new(),
            permissions: Vec::new(),
            language: None,
            secretary_name: None,
            unread: false,
            reservation_required: None,
            messages: Vec::new(),
            action_history_unavailable: false,
            history_limited: false,
        };
        assert!(!st.set_detail(late_a));
        assert!(st.detail.is_none());

        // Switch back to A -> restores A's draft and attachment
        st.select_chat("chat_a");
        assert_eq!(st.composer.text, "Draft for A");
        assert_eq!(st.pending_attachments.len(), 1);

        // Remove upload before completion -> late completion must NOT re-add it
        assert!(st.remove_pending_attachment("up_1"));
        assert!(!st.on_upload_completed(
            Some("chat_a"),
            &ChatUploadResponse {
                id: "up_1".into(),
                name: "a.txt".into(),
                size: 10,
                mime: Some("text/plain".into()),
                removed: false,
            }
        ));
        assert!(st.pending_attachments.is_empty());
    }

    #[test]
    fn switching_chat_mid_send_and_followup_typing_never_corrupt_drafts() {
        let mut st = ChatViewState::new();
        st.select_chat("chat_a");
        st.composer = TextEdit::new("Message for A");
        let _ = st.submit_composer().expect("send emitted for A");

        // Switch to chat B while A's send is in flight and type a draft for B
        st.select_chat("chat_b");
        st.composer = TextEdit::new("Draft for B");

        // Uncorrelated on_send_succeeded must NOT fall back to active chat B!
        st.on_send_succeeded(&ChatRefResponse {
            chat: "chat_a".into(),
            queued: false,
            position: None,
            depth: None,
        });
        assert_eq!(st.active_chat_id.as_deref(), Some("chat_b"));
        assert_eq!(st.composer.text, "Draft for B");
        assert_eq!(st.turn_status, ChatTurnStatus::Idle);

        // Origin-correlated completion clears A's saved draft while leaving B untouched
        st.on_send_succeeded_for_origin(
            Some("chat_a"),
            &ChatRefResponse {
                chat: "chat_a".into(),
                queued: false,
                position: None,
                depth: None,
            },
        );
        assert_eq!(st.active_chat_id.as_deref(), Some("chat_b"));
        assert_eq!(st.composer.text, "Draft for B");
        assert!(!st.drafts.contains_key(&Some("chat_a".to_string())));

        // Follow-up text typed while sending == true must NOT be wiped when send completes
        let _ = st.submit_composer().expect("send emitted for B");
        st.composer = TextEdit::new("Follow-up thought typed mid-send");
        st.on_send_succeeded_for_origin(
            Some("chat_b"),
            &ChatRefResponse {
                chat: "chat_b".into(),
                queued: false,
                position: None,
                depth: None,
            },
        );
        assert!(!st.sending);
        assert_eq!(st.composer.text, "Follow-up thought typed mid-send");

        // Upload failure in origin chat A while viewing chat B routes to drafts[A] without setting error_banner on B
        st.select_chat("chat_a");
        st.stage_upload("up_err", "doc.pdf", 42, None, None);
        st.select_chat("chat_b");
        st.on_upload_failed(Some("chat_a"), "up_err", "Upload rejected");
        assert!(st.error_banner.is_none());
        let saved_a = st.drafts.get(&Some("chat_a".to_string())).expect("draft A");
        assert_eq!(
            saved_a.attachments[0].state,
            AttachmentUploadState::Failed("Upload rejected".to_string())
        );

        // New Chat upload (`origin == None`) still completes/fails cleanly if New Chat receives an ID mid-upload
        st.start_new_chat();
        st.stage_upload("up_new_ok", "ok.png", 12, Some("image/png".into()), None);
        st.stage_upload("up_new_err", "bad.png", 12, Some("image/png".into()), None);
        st.active_chat_id = Some("chat_newly_created".into());
        assert!(st.on_upload_completed(
            None,
            &ChatUploadResponse {
                id: "up_new_ok".into(),
                name: "ok.png".into(),
                size: 12,
                mime: Some("image/png".into()),
                removed: false,
            }
        ));
        assert!(st.pending_attachments[0].is_uploaded());
        st.on_upload_failed(None, "up_new_err", "Too large");
        assert_eq!(
            st.pending_attachments[1].state,
            AttachmentUploadState::Failed("Too large".to_string())
        );
        assert_eq!(st.error_banner.as_deref(), Some("Too large"));
    }

    #[test]
    fn queued_202_persists_across_idle_poll_and_auto_claims_ordinary_settings() {
        let mut st = ChatViewState::new();
        st.select_chat("chat_q");
        st.composer = TextEdit::new("Hello queued");
        let _ = st.submit_composer().expect("send emitted");
        // Draft stays intact until on_send_succeeded
        assert_eq!(st.composer.text, "Hello queued");
        assert!(st.sending);

        st.on_send_succeeded(&ChatRefResponse {
            chat: "chat_q".into(),
            queued: true,
            position: Some(1),
            depth: Some(2),
        });
        assert!(!st.sending);
        assert_eq!(st.composer.text, "");
        assert_eq!(
            st.turn_status,
            ChatTurnStatus::Queued {
                position: 1,
                depth: 2
            }
        );

        // Stale Idle detail with 0 messages must NOT clear the active queue banner
        assert!(st.set_detail(ChatDetailResponse {
            chat: "chat_q".into(),
            mode: ChatMode::Secretary,
            state: ChatRunState::Idle,
            label: String::new(),
            forms: Vec::new(),
            permissions: Vec::new(),
            language: None,
            secretary_name: None,
            unread: false,
            reservation_required: None,
            messages: Vec::new(),
            action_history_unavailable: false,
            history_limited: false,
        }));
        assert_eq!(
            st.turn_status,
            ChatTurnStatus::Queued {
                position: 1,
                depth: 2
            }
        );

        // Owned turn completes with ordinary `style` setting -> auto-claims with `tap: false`
        st.remember_owned_turn("turn_owned");
        assert!(st.set_detail(ChatDetailResponse {
            chat: "chat_q".into(),
            mode: ChatMode::Secretary,
            state: ChatRunState::Idle,
            label: String::new(),
            forms: Vec::new(),
            permissions: Vec::new(),
            language: None,
            secretary_name: None,
            unread: false,
            reservation_required: None,
            messages: vec![ChatMessage {
                id: "s1".into(),
                role: ChatRole::Assistant,
                text: String::new(),
                kind: Some(ChatMessageKind::Action),
                language: None,
                attachments: Vec::new(),
                turn: None,
                from_turn: Some("turn_owned".into()),
                reason: None,
                action: Some(ChatActionReceipt {
                    operation: "updated".into(),
                    target: "setting".into(),
                    setting: Some("style".into()),
                    value: Some(json!("pixel")),
                    seq: Some(4),
                    state: Some("open".into()),
                    source: None,
                    target_ref: None,
                }),
                at: None,
            }],
            action_history_unavailable: false,
            history_limited: false,
        }));
        let auto = st.pending_auto_claims();
        assert_eq!(
            auto,
            vec![ChatAction::ClaimSetting {
                chat_id: "chat_q".into(),
                seq: 4,
                setting: "style".into(),
                page: st.page_token.clone(),
                tap: false,
            }]
        );
        // Second call produces none (already Claiming)
        assert!(st.pending_auto_claims().is_empty());
    }

    #[test]
    fn new_chat_mid_send_upload_updates_assigned_draft_after_switching_away() {
        let mut st = ChatViewState::default();
        assert_eq!(st.active_chat_id, None);

        // User starts sending a first message in New Chat (`origin == None`).
        st.composer = TextEdit::new("Hello from new chat");
        assert!(st.submit_composer().is_some());

        // While that send is in flight, user stages two follow-up uploads (both capture origin = None).
        st.stage_upload("up_mid_ok", "ok.png", 128, Some("image/png".into()), None);
        st.stage_upload(
            "up_mid_err",
            "bad.pdf",
            256,
            Some("application/pdf".into()),
            None,
        );

        // First send succeeds and assigns `chat_assigned` as `active_chat_id`.
        st.on_send_succeeded_for_origin(
            None,
            &ChatRefResponse {
                chat: "chat_assigned".into(),
                queued: false,
                position: None,
                depth: None,
            },
        );
        assert_eq!(st.active_chat_id.as_deref(), Some("chat_assigned"));

        // User switches away to another chat -> mid-send uploads move to `drafts[Some("chat_assigned")]`.
        st.select_chat("chat_other");
        assert_eq!(st.active_chat_id.as_deref(), Some("chat_other"));
        assert!(st.pending_attachments.is_empty());

        // Uploads finish / fail with original `origin = None`.
        let completed = st.on_upload_completed(
            None,
            &ChatUploadResponse {
                id: "up_mid_ok".into(),
                name: "ok.png".into(),
                size: 128,
                mime: Some("image/png".into()),
                removed: false,
            },
        );
        assert!(
            completed,
            "on_upload_completed must locate upload moved into drafts[Some(assigned_id)]"
        );
        st.on_upload_failed(None, "up_mid_err", "Upload failed");
        assert_eq!(
            st.error_banner, None,
            "failing background draft upload must not show error_banner in chat_other"
        );

        // Returning to `chat_assigned` restores both updated attachment states.
        st.select_chat("chat_assigned");
        assert_eq!(st.pending_attachments.len(), 2);
        assert_eq!(st.pending_attachments[0].id, "up_mid_ok");
        assert_eq!(
            st.pending_attachments[0].state,
            AttachmentUploadState::Uploaded
        );
        assert_eq!(st.pending_attachments[1].id, "up_mid_err");
        assert_eq!(
            st.pending_attachments[1].state,
            AttachmentUploadState::Failed("Upload failed".into())
        );
    }

    #[test]
    fn new_chat_mid_send_upload_updates_assigned_draft_after_starting_fresh_new_chat() {
        let mut st = ChatViewState::default();
        assert_eq!(st.active_chat_id, None);

        // User starts sending a first message in New Chat (`origin == None`).
        st.composer = TextEdit::new("Hello from new chat");
        assert!(st.submit_composer().is_some());

        // While that send is in flight, user stages two follow-up uploads (both capture origin = None).
        st.stage_upload("up_fresh_ok", "ok.png", 128, Some("image/png".into()), None);
        st.stage_upload(
            "up_fresh_err",
            "bad.pdf",
            256,
            Some("application/pdf".into()),
            None,
        );

        // First send succeeds and assigns `chat_assigned` as `active_chat_id`.
        st.on_send_succeeded_for_origin(
            None,
            &ChatRefResponse {
                chat: "chat_assigned".into(),
                queued: false,
                position: None,
                depth: None,
            },
        );
        assert_eq!(st.active_chat_id.as_deref(), Some("chat_assigned"));

        // User opens a fresh New Chat -> mid-send uploads move to `drafts[Some("chat_assigned")]`.
        st.start_new_chat();
        assert_eq!(st.active_chat_id, None);
        assert!(st.pending_attachments.is_empty());

        // Uploads finish / fail with original `origin = None`.
        let completed = st.on_upload_completed(
            None,
            &ChatUploadResponse {
                id: "up_fresh_ok".into(),
                name: "ok.png".into(),
                size: 128,
                mime: Some("image/png".into()),
                removed: false,
            },
        );
        assert!(
            completed,
            "on_upload_completed must scan drafts when fresh new chat lacks upload_id"
        );
        st.on_upload_failed(None, "up_fresh_err", "Upload failed");
        assert_eq!(
            st.error_banner, None,
            "failing background draft upload must not show error_banner in fresh new chat"
        );

        // Returning to `chat_assigned` restores both updated attachment states.
        st.select_chat("chat_assigned");
        assert_eq!(st.pending_attachments.len(), 2);
        assert_eq!(st.pending_attachments[0].id, "up_fresh_ok");
        assert_eq!(
            st.pending_attachments[0].state,
            AttachmentUploadState::Uploaded
        );
        assert_eq!(st.pending_attachments[1].id, "up_fresh_err");
        assert_eq!(
            st.pending_attachments[1].state,
            AttachmentUploadState::Failed("Upload failed".into())
        );
    }

    #[test]
    fn on_upload_failed_skips_already_uploaded_attachments() {
        let mut st = ChatViewState::default();
        st.select_chat("chat_a");
        st.stage_upload("up_done", "photo.png", 64, Some("image/png".into()), None);
        assert!(st.on_upload_completed(
            Some("chat_a"),
            &ChatUploadResponse {
                id: "up_done".into(),
                name: "photo.png".into(),
                size: 64,
                mime: Some("image/png".into()),
                removed: false,
            },
        ));
        assert_eq!(
            st.pending_attachments[0].state,
            AttachmentUploadState::Uploaded
        );

        // Late failure for an already-uploaded attachment must NOT downgrade it or set error_banner.
        st.on_upload_failed(Some("chat_a"), "up_done", "Late timeout");
        assert_eq!(
            st.pending_attachments[0].state,
            AttachmentUploadState::Uploaded
        );
        assert_eq!(st.error_banner, None);

        // Same when moved into background drafts.
        st.select_chat("chat_b");
        st.on_upload_failed(Some("chat_a"), "up_done", "Late timeout");
        st.select_chat("chat_a");
        assert_eq!(
            st.pending_attachments[0].state,
            AttachmentUploadState::Uploaded
        );
    }

    #[test]
    fn unfinished_form_draft_survives_switching_chats_and_back() {
        let mut st = ChatViewState::default();
        st.select_chat("chat_a");
        let form_a = QuestionForm {
            id: "frm_a".into(),
            title: Some("Check-in".into()),
            fields: vec![QuestionField {
                key: "note".into(),
                field_type: Some("string".into()),
                title: Some("Note".into()),
                description: None,
                placeholder: None,
                format: None,
                required: false,
                hidden: false,
                custom: false,
                custom_first: false,
                tidy: false,
                default: None,
                min_items: None,
                max_items: None,
                min_length: None,
                max_length: None,
                minimum: None,
                maximum: None,
                options: None,
                when: Vec::new(),
            }],
            setup: None,
            checkin: false,
            already_done: vec![],
            metadata: None,
        };
        let detail_a = ChatDetailResponse {
            chat: "chat_a".into(),
            mode: ChatMode::Secretary,
            state: ChatRunState::Waiting,
            label: String::new(),
            forms: vec![form_a],
            permissions: vec![],
            language: None,
            secretary_name: None,
            unread: false,
            reservation_required: None,
            messages: vec![],
            action_history_unavailable: false,
            history_limited: false,
        };
        assert!(st.set_detail(detail_a.clone()));
        st.form_drafts
            .get_mut("frm_a")
            .unwrap()
            .custom_text
            .insert("note".into(), TextEdit::new("WIP answer"));

        // Switch to chat B with no forms -> must NOT delete chat A's unfinished form draft!
        st.select_chat("chat_b");
        let detail_b = ChatDetailResponse {
            chat: "chat_b".into(),
            mode: ChatMode::Secretary,
            state: ChatRunState::Idle,
            label: String::new(),
            forms: vec![],
            permissions: vec![],
            language: None,
            secretary_name: None,
            unread: false,
            reservation_required: None,
            messages: vec![],
            action_history_unavailable: false,
            history_limited: false,
        };
        assert!(st.set_detail(detail_b));
        assert!(
            st.form_drafts.contains_key("frm_a"),
            "switching to chat_b must preserve chat_a's unfinished form draft"
        );

        // Switch back to chat A -> draft answer is still intact.
        st.select_chat("chat_a");
        assert!(st.set_detail(detail_a));
        assert_eq!(
            st.form_drafts
                .get("frm_a")
                .and_then(|d| d.custom_text.get("note"))
                .map(|e| e.text.as_str()),
            Some("WIP answer")
        );
    }

    #[test]
    fn on_upload_progress_updates_active_and_background_drafts_safely() {
        let mut st = ChatViewState::default();
        st.select_chat("chat_a");
        st.stage_upload("up_prog", "photo.png", 1024, Some("image/png".into()), None);

        assert!(st.on_upload_progress(Some("chat_a"), "up_prog", 0.25));
        assert_eq!(
            st.pending_attachments[0].state,
            AttachmentUploadState::Uploading { progress: 0.25 }
        );
        // Tiny jitter is ignored.
        assert!(!st.on_upload_progress(Some("chat_a"), "up_prog", 0.252));
        // Values are clamped to 0.0..=1.0 and non-finite inputs are ignored.
        assert!(!st.on_upload_progress(Some("chat_a"), "up_prog", f32::NAN));
        assert!(st.on_upload_progress(Some("chat_a"), "up_prog", 1.5));
        assert_eq!(
            st.pending_attachments[0].state,
            AttachmentUploadState::Uploading { progress: 1.0 }
        );

        // Switching chats moves the attachment into drafts[Some("chat_a")]; progress still updates it.
        st.select_chat("chat_b");
        assert!(st.on_upload_progress(Some("chat_a"), "up_prog", 0.5));
        // Fallback by unique upload_id updates even when origin_chat_id drifted.
        st.select_chat("chat_a");
        assert!(st.on_upload_progress(Some("stale_chat"), "up_prog", 0.75));
        assert_eq!(
            st.pending_attachments[0].state,
            AttachmentUploadState::Uploading { progress: 0.75 }
        );

        // Already-uploaded or removed attachments ignore late progress updates.
        assert!(st.on_upload_completed(
            Some("chat_a"),
            &ChatUploadResponse {
                id: "up_prog".into(),
                name: "photo.png".into(),
                size: 1024,
                mime: Some("image/png".into()),
                removed: false,
            },
        ));
        assert!(!st.on_upload_progress(Some("chat_a"), "up_prog", 0.9));
        assert!(!st.on_upload_progress(Some("chat_a"), "missing", 0.5));
    }

    #[test]
    fn auto_resume_and_idle_reset_enforce_fifteen_minute_window() {
        let now = 1_800_000_000.0;
        let stale = ChatSummary {
            id: "c_stale".into(),
            mode: ChatMode::Secretary,
            title: "Old chat".into(),
            title_pending: false,
            unread: false,
            created: Some(now - 3.0 * 86_400.0),
            active: now - 2.0 * 86_400.0,
        };
        assert!(!should_auto_resume_chat(&stale, now, false, false));
        // Exactly at 15 minutes -> fresh.
        let at_limit = ChatSummary {
            active: now - RESUME_INACTIVITY_SECONDS as f64,
            ..stale.clone()
        };
        assert!(!should_auto_resume_chat(&at_limit, now, false, false));
        // Unread, active in /api/activity, incomplete setup Initialize, or <15 min -> resume.
        let recent = ChatSummary {
            active: now - (RESUME_INACTIVITY_SECONDS as f64 - 30.0),
            ..stale.clone()
        };
        assert!(should_auto_resume_chat(&recent, now, false, false));
        let unread = ChatSummary {
            unread: true,
            ..stale.clone()
        };
        assert!(should_auto_resume_chat(&unread, now, false, false));
        assert!(should_auto_resume_chat(&stale, now, true, false));
        let init = ChatSummary {
            mode: ChatMode::Initialize,
            ..stale.clone()
        };
        assert!(should_auto_resume_chat(&init, now, false, true));
        assert!(!should_auto_resume_chat(&init, now, false, false));
        // Future clock skew stays resumed.
        let future = ChatSummary {
            active: now + 60.0,
            ..stale.clone()
        };
        assert!(should_auto_resume_chat(&future, now, false, false));

        // Returning after 15 min away resets a settled read chat, unless unsent draft exists.
        let mut st = ChatViewState::new();
        st.apply_list(ChatListResponse {
            default_mode: "secretary".into(),
            connected: true,
            timezone: Some("UTC".into()),
            theme: EditionKind::Gm,
            secretary_name: None,
            avatar: "f1".into(),
            avatars: Vec::new(),
            chats: vec![stale.clone()],
        });
        st.select_chat("c_stale");
        assert!(!st.should_reset_to_fresh_after_idle(now, Some(now - 300.0), false, false));
        assert!(!st.should_reset_to_fresh_after_idle(now, None, false, false));
        assert!(st.should_reset_to_fresh_after_idle(
            now,
            Some(now - RESUME_INACTIVITY_SECONDS as f64),
            false,
            false
        ));
        assert!(!st.should_reset_to_fresh_after_idle(
            now,
            Some(now - RESUME_INACTIVITY_SECONDS as f64),
            true,
            false
        ));
        st.composer = TextEdit::new("unsent draft");
        assert!(!st.should_reset_to_fresh_after_idle(
            now,
            Some(now - RESUME_INACTIVITY_SECONDS as f64),
            false,
            false
        ));
    }

    #[test]
    fn queued_position_updates_dispatch_transition_and_unavailable_reset() {
        let mut st = ChatViewState::new();
        st.composer = TextEdit::new("Start new queued chat");
        let _ = st.submit_composer().expect("send emitted");
        st.on_send_succeeded_for_origin(
            None,
            &ChatRefResponse {
                chat: "new_q".into(),
                queued: true,
                position: Some(2),
                depth: Some(3),
            },
        );
        assert!(st.is_queued_for("new_q"));
        assert_eq!(
            st.turn_status,
            ChatTurnStatus::Queued {
                position: 2,
                depth: 3
            }
        );

        // Live queue poll advances position and clears any transient banner.
        st.error_banner = Some("transient".into());
        assert!(st.update_queued_position("new_q", 1, 2));
        assert_eq!(
            st.turn_status,
            ChatTurnStatus::Queued {
                position: 1,
                depth: 2
            }
        );
        assert_eq!(st.error_banner, None);
        // Unchanged poll reports false to skip redundant redraws.
        assert!(!st.update_queued_position("new_q", 1, 2));
        // Wrong chat id is ignored.
        assert!(!st.update_queued_position("other", 1, 1));

        // Leaving the queue transitions to Running while detail is fetched.
        assert!(st.clear_queued_for_dispatch("new_q"));
        assert!(!st.is_queued_for("new_q"));
        assert_eq!(st.turn_status, ChatTurnStatus::Running { label: None });

        // Genuinely unavailable chat resets to a new conversation with localized message.
        st.list.chats.push(ChatSummary {
            id: "new_q".into(),
            title: "Gone".into(),
            title_pending: false,
            mode: ChatMode::Secretary,
            created: Some(1.0),
            active: 1.0,
            unread: false,
        });
        assert!(st.on_conversation_unavailable("new_q", CoreLocale::ZhCn));
        assert_eq!(st.active_chat_id, None);
        assert_eq!(st.detail, None);
        assert_eq!(st.active_queued, None);
        assert_eq!(st.turn_status, ChatTurnStatus::Idle);
        assert!(st.list.chats.is_empty());
        assert_eq!(
            st.error_banner.as_deref(),
            Some("这个对话已经不可用了，开个新的吧。")
        );
    }

    #[test]
    fn queued_form_and_permission_replies_track_queue_and_hide_cards() {
        let mut st = ChatViewState::new();
        st.select_chat("chat_reply");
        assert!(st.set_detail(ChatDetailResponse {
            chat: "chat_reply".into(),
            mode: ChatMode::Secretary,
            state: ChatRunState::Waiting,
            label: "Waiting".into(),
            forms: vec![QuestionForm {
                id: "f1".into(),
                title: Some("Confirm".into()),
                fields: Vec::new(),
                setup: None,
                checkin: false,
                already_done: Vec::new(),
                metadata: None,
            }],
            permissions: vec![gm_core::chat::PermissionRequest {
                id: "p1".into(),
                action: "edit".into(),
                resources: vec!["tasks".into()],
            }],
            language: None,
            secretary_name: None,
            unread: false,
            reservation_required: Some(false),
            messages: Vec::new(),
            action_history_unavailable: false,
            history_limited: false,
        }));

        // Queued form reply (HTTP 202) remembers owned turn and enters Queued status.
        st.on_form_reply_succeeded_with_receipt(
            "chat_reply",
            "f1",
            &ReplyResponse {
                answered: None,
                turn: Some("turn_form_1".into()),
                owner: Some(true),
                queued: true,
                position: Some(2),
                depth: Some(2),
                chat: Some("chat_reply".into()),
                job: None,
            },
        );
        assert!(st.owned_turns.contains("turn_form_1"));
        assert!(st.is_queued_for("chat_reply"));
        assert_eq!(
            st.turn_status,
            ChatTurnStatus::Queued {
                position: 2,
                depth: 2
            }
        );
        assert!(st.detail.as_ref().unwrap().forms.is_empty());

        // Reload/other-tab detection on reservation_required == Some(false) clears remaining cards.
        assert!(st.on_queued_reply_detected("chat_reply", 1, 1));
        assert!(st.detail.as_ref().unwrap().permissions.is_empty());
        assert_eq!(
            st.turn_status,
            ChatTurnStatus::Queued {
                position: 1,
                depth: 1
            }
        );

        // Immediate (non-queued) permission reply enters Running status.
        st.on_permission_reply_succeeded_with_receipt(
            "chat_reply",
            "p1",
            &ReplyResponse {
                answered: Some(true),
                turn: None,
                owner: None,
                queued: false,
                position: None,
                depth: None,
                chat: Some("chat_reply".into()),
                job: None,
            },
        );
        assert!(!st.is_queued_for("chat_reply"));
        assert_eq!(st.turn_status, ChatTurnStatus::Running { label: None });
    }

    #[test]
    fn post_dispatch_settle_window_keeps_polling_on_unchanged_idle_and_waiting_detail() {
        // 1. Existing Idle conversation: unchanged Idle right after dequeue stays Running up to
        //    the bounded settle window, then settles once Running/new messages arrive or budget ends.
        let mut st = ChatViewState::new();
        st.select_chat("chat_existing");
        let existing_idle = ChatDetailResponse {
            chat: "chat_existing".into(),
            mode: ChatMode::Secretary,
            state: ChatRunState::Idle,
            label: String::new(),
            forms: Vec::new(),
            permissions: Vec::new(),
            language: None,
            secretary_name: None,
            unread: false,
            reservation_required: None,
            messages: vec![ChatMessage {
                id: "m1".into(),
                role: ChatRole::Assistant,
                text: "Old reply".into(),
                kind: None,
                language: None,
                attachments: Vec::new(),
                turn: None,
                from_turn: None,
                reason: None,
                action: None,
                at: None,
            }],
            action_history_unavailable: false,
            history_limited: false,
        };
        assert!(st.set_detail(existing_idle.clone()));
        st.composer = TextEdit::new("Follow-up");
        let _ = st.submit_composer().expect("send");
        st.on_send_succeeded_for_origin(
            Some("chat_existing"),
            &ChatRefResponse {
                chat: "chat_existing".into(),
                queued: true,
                position: Some(1),
                depth: Some(1),
            },
        );
        assert!(st.clear_queued_for_dispatch("chat_existing"));
        // Stale unchanged Idle poll #1 -> must stay Running (is_busy() == true)
        assert!(st.set_detail(existing_idle.clone()));
        assert!(st.turn_status.is_busy());
        // Once Running arrives, settle window clears immediately.
        let mut running_detail = existing_idle.clone();
        running_detail.state = ChatRunState::Running;
        assert!(st.set_detail(running_detail));
        assert!(st.pending_dispatch.is_none());
        assert!(st.turn_status.is_busy());

        // Bounded budget: if backend truly stayed Idle (e.g. dropped), eventually settles to Idle.
        assert!(st.update_queued_position("chat_existing", 1, 1));
        assert!(st.clear_queued_for_dispatch("chat_existing"));
        for _ in 0..POST_DISPATCH_SETTLE_POLLS {
            assert!(st.set_detail(existing_idle.clone()));
            assert!(st.turn_status.is_busy());
        }
        assert!(st.set_detail(existing_idle));
        assert_eq!(st.turn_status, ChatTurnStatus::Idle);
        assert!(st.pending_dispatch.is_none());

        // 2. Queued reply: unchanged Waiting detail with the old form stays Running and hides the
        //    stale form until backend clears it or budget ends.
        let mut st_reply = ChatViewState::new();
        st_reply.select_chat("chat_wait");
        let waiting_detail = ChatDetailResponse {
            chat: "chat_wait".into(),
            mode: ChatMode::Secretary,
            state: ChatRunState::Waiting,
            label: "Waiting".into(),
            forms: vec![QuestionForm {
                id: "f1".into(),
                title: Some("Confirm".into()),
                fields: Vec::new(),
                setup: None,
                checkin: false,
                already_done: Vec::new(),
                metadata: None,
            }],
            permissions: Vec::new(),
            language: None,
            secretary_name: None,
            unread: false,
            reservation_required: Some(false),
            messages: Vec::new(),
            action_history_unavailable: false,
            history_limited: false,
        };
        assert!(st_reply.set_detail(waiting_detail.clone()));
        st_reply.on_form_reply_succeeded_with_receipt(
            "chat_wait",
            "f1",
            &ReplyResponse {
                answered: None,
                turn: None,
                owner: None,
                queued: true,
                position: Some(1),
                depth: Some(1),
                chat: Some("chat_wait".into()),
                job: None,
            },
        );
        assert!(st_reply.clear_queued_for_dispatch("chat_wait"));
        // Stale Waiting response right after dequeue stays Running and keeps stale form hidden.
        assert!(st_reply.set_detail(waiting_detail));
        assert!(st_reply.turn_status.is_busy());
        assert!(st_reply.detail.as_ref().unwrap().forms.is_empty());
    }
}
