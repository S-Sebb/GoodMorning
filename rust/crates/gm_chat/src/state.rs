//! State model and typed action boundary for Secretary Chat and Floating Quick Chat (`gm_chat`).

use std::collections::{BTreeMap, BTreeSet};

use gm_core::appearance::EditionKind;
use gm_core::chat::{
    ChatAttachment, ChatDetailResponse, ChatListResponse, ChatRefResponse, ChatRunState,
    ChatUploadResponse, PermissionDecision, QuestionField, QuestionForm,
};
use gm_ui::theme::Locale;
use rune::{Image, TextEdit};
use serde_json::Value;

use crate::{tr, tr_args};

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
            ChatRunState::Uncertain | ChatRunState::Unavailable => Self::Error(
                label.unwrap_or_else(|| "The secretary is temporarily unavailable.".to_owned()),
            ),
            ChatRunState::Unknown => Self::Idle,
        }
    }

    pub const fn is_running(&self) -> bool {
        matches!(self, Self::Running { .. })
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

/// Decision emitted by the interactive [`gm_core::chat::PermissionRequest`] card.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PermissionReplyDecision {
    Once,
    Always,
    Deny,
}

impl PermissionReplyDecision {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Once => "once",
            Self::Always => "always",
            Self::Deny => "deny",
        }
    }

    /// Maps to the core wire [`PermissionDecision`] (`Once` / `Reject`).
    pub const fn to_core_decision(self) -> PermissionDecision {
        match self {
            Self::Once | Self::Always => PermissionDecision::Once,
            Self::Deny => PermissionDecision::Reject,
        }
    }
}

/// Local UI state for an interactive chat setting claim card (`/api/chats/<id>/settings/<seq>/claim`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum SettingClaimStatus {
    #[default]
    Pending,
    Claiming,
    Claimed(String),
    Error(String),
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
    /// Last client-side validation error message shown on the form card.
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
            } else {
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

    /// Returns whether `option_value` is currently selected for `field_key`.
    pub fn is_selected(&self, field_key: &str, option_value: &str) -> bool {
        self.selected
            .get(field_key)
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
            // Selecting an explicit radio option clears the mutually-exclusive custom text box.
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
        if field.options.is_some() {
            let mut vals = self.selected.get(&field.key).cloned().unwrap_or_default();
            if field.custom
                && let Some(edit) = self.custom_text.get(&field.key)
            {
                let trimmed = edit.text.trim();
                if !trimmed.is_empty() {
                    if is_single_select(field) {
                        vals.clear();
                    }
                    vals.push(trimmed.to_owned());
                }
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
            let equal = other_val.as_ref() == Some(&cond.value);
            let satisfied = if cond.op == "eq" { equal } else { !equal };
            if !satisfied {
                return false;
            }
        }
        true
    }

    /// Validates all visible fields and builds the serialized `answers` map for
    /// [`ChatAction::SubmitFormReply`].
    pub fn validate_and_build(
        &self,
        form: &QuestionForm,
        locale: Locale,
    ) -> Result<BTreeMap<String, Value>, String> {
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
                let char_len = s.trim().chars().count();
                if let Some(min_len) = field.min_length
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
        before: Option<String>,
    },
    SendMessage {
        chat_id: Option<String>,
        text: String,
        attachment_ids: Vec<String>,
    },
    AbortTurn {
        chat_id: String,
    },
    SubmitFormReply {
        chat_id: String,
        request_id: String,
        answers: BTreeMap<String, Value>,
    },
    SubmitPermissionReply {
        chat_id: String,
        request_id: String,
        decision: PermissionReplyDecision,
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

/// Complete client-side UI state for both Full Secretary Chat (`/chat`) and Floating Quick Chat.
pub struct ChatViewState {
    pub list: ChatListResponse,
    pub active_chat_id: Option<String>,
    pub detail: Option<ChatDetailResponse>,
    pub turn_status: ChatTurnStatus,
    pub has_more: bool,
    pub loading_older: bool,
    pub composer: TextEdit,
    pub pending_attachments: Vec<PendingAttachment>,
    pub form_drafts: BTreeMap<String, FormDraft>,
    pub setting_claims: BTreeMap<(String, u64), SettingClaimStatus>,
    pub owned_turns: BTreeSet<String>,
    pub page_token: String,
    pub activities: Vec<ActivityPill>,
    pub expanded_activities: BTreeSet<String>,
    pub quick_chat_open: bool,
    pub quick_chat_unread: bool,
    pub starter_prompts: Vec<String>,
    pub mobile_sidebar_open: bool,
    pub desktop_sidebar_collapsed: bool,
    pub custom_avatar_is_photo: bool,
    pub custom_avatar_image: Option<Image>,
    pub attachment_thumbnails: BTreeMap<String, Image>,
    pub error_banner: Option<String>,
    pub pending_actions: Vec<ChatAction>,
    pub(crate) empty_edit: TextEdit,
}

impl Default for ChatViewState {
    fn default() -> Self {
        Self::new()
    }
}

impl ChatViewState {
    pub fn new() -> Self {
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
            has_more: false,
            loading_older: false,
            composer: TextEdit::new(""),
            pending_attachments: Vec::new(),
            form_drafts: BTreeMap::new(),
            setting_claims: BTreeMap::new(),
            owned_turns: BTreeSet::new(),
            page_token: "gm-page-local".to_owned(),
            activities: Vec::new(),
            expanded_activities: BTreeSet::new(),
            quick_chat_open: false,
            quick_chat_unread: false,
            starter_prompts: Vec::new(),
            mobile_sidebar_open: false,
            desktop_sidebar_collapsed: false,
            custom_avatar_is_photo: false,
            custom_avatar_image: None,
            attachment_thumbnails: BTreeMap::new(),
            error_banner: None,
            pending_actions: Vec::new(),
            empty_edit: TextEdit::new(""),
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

    /// Applies a `GET /api/chats` response.
    pub fn apply_list(&mut self, list: ChatListResponse) {
        self.custom_avatar_is_photo = list.avatar == "custom";
        self.list = list;
    }

    /// Applies a `GET /api/chats/<id>` response and seeds defaults for any pending question forms.
    pub fn apply_detail(&mut self, detail: ChatDetailResponse) {
        self.active_chat_id = Some(detail.chat.clone());
        self.has_more = detail.history_limited;
        self.loading_older = false;
        self.turn_status = ChatTurnStatus::from_detail(&detail);
        for form in &detail.forms {
            self.form_drafts
                .entry(form.id.clone())
                .or_default()
                .seed_defaults(form);
        }
        self.detail = Some(detail);
    }

    /// Applies a `POST /api/chats` or `POST /api/chats/<id>/messages` response (including HTTP 202
    /// hosted gateway queued receipts).
    pub fn apply_send_receipt(&mut self, receipt: &ChatRefResponse) {
        if !receipt.chat.is_empty() {
            self.active_chat_id = Some(receipt.chat.clone());
        }
        if receipt.queued {
            self.turn_status = ChatTurnStatus::Queued {
                position: receipt.position.unwrap_or(1),
                depth: receipt.depth.unwrap_or(1),
            };
        } else {
            self.turn_status = ChatTurnStatus::Running { label: None };
        }
    }

    /// Applies a completed `POST /api/chat-uploads/<id>` response into `pending_attachments`.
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

    /// Resets the active conversation to a fresh empty thread (preserving the chat list).
    pub fn reset_to_new_chat(&mut self) {
        self.active_chat_id = None;
        self.detail = None;
        self.turn_status = ChatTurnStatus::Idle;
        self.has_more = false;
        self.loading_older = false;
        self.activities.clear();
        self.error_banner = None;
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

    /// Returns true if the composer currently has text or uploaded attachments and is allowed to send.
    pub fn can_send(&self) -> bool {
        if !self.list.connected || self.turn_status.is_running() || self.has_pending_permission() {
            return false;
        }
        if self
            .pending_attachments
            .iter()
            .any(PendingAttachment::is_uploading)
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

    /// Submits the current composer draft and staged attachments, clearing the draft on success.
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
        self.composer = TextEdit::new("");
        self.pending_attachments.retain(|a| !a.is_uploaded());
        self.error_banner = None;
        Some(ChatAction::SendMessage {
            chat_id: self.active_chat_id.clone(),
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
                "Switch theme style".to_owned(),
            ],
            Locale::Zh => vec![
                "帮我规划今天".to_owned(),
                "记一条待办".to_owned(),
                "看看明天的日程".to_owned(),
                "切换主题样式".to_owned(),
            ],
        }
    }

    /// Returns the earliest message ID in the loaded transcript for pagination (`before` cursor).
    pub fn earliest_message_id(&self) -> Option<String> {
        self.detail
            .as_ref()
            .and_then(|d| d.messages.first())
            .map(|m| m.id.clone())
    }

    /// Returns the `TextEdit` reference for a form field's custom input (never panics).
    pub fn form_text_edit(&self, request_id: &str, field_key: &str) -> &TextEdit {
        self.form_drafts
            .get(request_id)
            .and_then(|d| d.custom_text.get(field_key))
            .unwrap_or(&self.empty_edit)
    }

    /// Returns the resolved [`SettingClaimStatus`] for a setting action receipt.
    pub fn setting_claim_status(
        &self,
        chat_id: &str,
        seq: u64,
        wire_state: Option<&str>,
    ) -> SettingClaimStatus {
        if let Some(status) = self.setting_claims.get(&(chat_id.to_owned(), seq)) {
            return status.clone();
        }
        match wire_state {
            Some("saved") => SettingClaimStatus::Claimed("Done.".to_owned()),
            Some("used") => SettingClaimStatus::Claimed("Claimed".to_owned()),
            Some("applying") => SettingClaimStatus::Claiming,
            Some("stale") => SettingClaimStatus::Error("Expired".to_owned()),
            _ => SettingClaimStatus::Pending,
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
}

#[cfg(test)]
mod tests {
    use super::*;
    use gm_core::chat::{QuestionCondition, QuestionOption};

    #[test]
    fn single_and_multiselect_form_validation_and_conditions() {
        let form = QuestionForm {
            id: "frm_1".into(),
            title: Some("Evening check-in".into()),
            fields: vec![
                QuestionField {
                    key: "progress".into(),
                    field_type: Some("multiselect".into()),
                    title: Some("Completed today".into()),
                    description: None,
                    placeholder: None,
                    format: None,
                    required: true,
                    hidden: false,
                    custom: true,
                    custom_first: false,
                    tidy: true,
                    default: None,
                    min_items: Some(1),
                    max_items: Some(2),
                    min_length: None,
                    max_length: None,
                    minimum: None,
                    maximum: None,
                    options: Some(vec![
                        QuestionOption {
                            value: "walk".into(),
                            label: "Evening walk".into(),
                            description: None,
                            group: None,
                            rest: false,
                        },
                        QuestionOption {
                            value: "gym".into(),
                            label: "Gym".into(),
                            description: None,
                            group: None,
                            rest: true,
                        },
                    ]),
                    when: Vec::new(),
                },
                QuestionField {
                    key: "followup".into(),
                    field_type: Some("string".into()),
                    title: Some("Notes".into()),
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
                    when: vec![QuestionCondition {
                        key: "progress".into(),
                        op: "eq".into(),
                        value: Value::Array(vec![Value::String("walk".into())]),
                    }],
                },
            ],
            setup: None,
            checkin: true,
            metadata: None,
        };

        let mut draft = FormDraft::default();
        draft.seed_defaults(&form);
        assert!(draft.validate_and_build(&form, Locale::En).is_err());

        draft.toggle_option(&form.fields[0], "walk");
        assert!(draft.is_field_visible(&form, &form.fields[1]));
        let built = draft.validate_and_build(&form, Locale::En).unwrap();
        assert_eq!(
            built.get("progress"),
            Some(&Value::Array(vec![Value::String("walk".into())]))
        );
    }

    #[test]
    fn queued_202_receipt_updates_turn_status() {
        let mut st = ChatViewState::new();
        st.apply_send_receipt(&ChatRefResponse {
            chat: "abcdef0123456789abcdef0123456789".into(),
            queued: true,
            position: Some(1),
            depth: Some(2),
        });
        assert_eq!(
            st.turn_status,
            ChatTurnStatus::Queued {
                position: 1,
                depth: 2
            }
        );
        assert_eq!(
            st.active_chat_id.as_deref(),
            Some("abcdef0123456789abcdef0123456789")
        );
    }
}
