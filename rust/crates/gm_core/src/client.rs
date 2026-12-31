//! Transport-agnostic async HTTP client and error classification for GoodMorning APIs.

use crate::appearance::{Appearance, EditionKind, Locale};
use crate::bootstrap::BootstrapResponse;
use crate::briefing::{
    BriefingGenerateRequest, BriefingJob, BriefingJobTriggerResponse, BriefingRecoverRequest,
    BriefingRegenerateRequest, EditionResponse, OfflineSnapshotResponse, PreviewResponse,
};
use crate::chat::{
    AppChatResponse, ChatDetailResponse, ChatListResponse, ChatRefResponse, ChatSeenResponse,
    ChatSendRequest, ChatSettingClaimRequest, ChatSettingClaimResponse, ChatStartRequest,
    ChatStatusResponse, ChatUploadResponse, ChatUploadsCheckResponse, DEFAULT_CHAT_LIMIT,
    FormReplyRequest, MAX_CHAT_LIMIT, PermissionDecision, PermissionReplyRequest, ReplyResponse,
};
use crate::format::{
    encode_query_pairs, percent_encode_component, validate_hex32_id, validate_iso_date,
    validate_same_origin_api_path, validate_upload_filename, validate_upload_id,
};
use crate::schedule::{ScheduleResponse, ScheduleTickRequest, ScheduleTickResponse};
use crate::secondary::{
    AboutMePatchRequest, AboutMePatchResponse, AboutMeResponse, ActivityResponse, ActivitySnapshot,
    AppLinksResponse, AvatarSelectRequest, AvatarSelectResponse, AvatarSettingsResponse,
    AvatarUploadVariant, IdeaCloseRequest, IdeaCloseResponse, IdeasStateResponse, LanguagePayload,
    LinkPhoneRequest, LinkPhoneResponse, LocationSaveRequest, LocationSaveResponse,
    LocationSearchResponse, LocationSettings, MAX_AVATAR_UPLOAD_BYTES, PushNotificationSettings,
    PushOverviewResponse, PushSettingsSaveRequest, PushSettingsSaveResponse, PushTarget,
    PushUnsubscribeRequest, PushUnsubscribeResponse, QueueStatusResponse, ReleaseInfoResponse,
    ReleaseSeenRequest, ReleaseSeenResponse, UnlinkPhoneRequest, WidgetTheme,
    WidgetThemeSaveRequest, WidgetThemeSaveResponse,
};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::fmt;
use std::future::Future;

/// Structured client error covering authentication, conflicts, maintenance pauses, HTTP status
/// codes, transport failures, JSON decode errors, and client-side input validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// HTTP 401 — session expired or login required.
    Unauthorized,
    /// HTTP 403 with `"Password change required"` — temporary password must be replaced first.
    PasswordChangeRequired,
    /// HTTP 409 — optimistic concurrency conflict (e.g. task/idea/preflight changed on server).
    Conflict { body: String },
    /// HTTP 503 — maintenance pause or backend temporarily unavailable.
    Maintenance {
        retry_after: Option<u64>,
        message: Option<String>,
    },
    /// Any other non-2xx HTTP status.
    HttpStatus { status: u16, message: String },
    /// Network or browser fetch error before a valid HTTP response was received.
    Network(String),
    /// Non-JSON response body or serde deserialization failure.
    Decode(String),
    /// Invalid caller input (non-same-origin path, malformed 32-hex ID, missing CSRF, etc.).
    InvalidInput(String),
}

impl fmt::Display for ApiError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ApiError::Unauthorized => f.write_str("Unauthorized (HTTP 401)"),
            ApiError::PasswordChangeRequired => f.write_str("Password change required (HTTP 403)"),
            ApiError::Conflict { body } => write!(f, "Conflict (HTTP 409): {body}"),
            ApiError::Maintenance {
                retry_after,
                message,
            } => match (retry_after, message) {
                (Some(sec), Some(msg)) => {
                    write!(
                        f,
                        "Service unavailable (HTTP 503, retry after {sec}s): {msg}"
                    )
                }
                (Some(sec), None) => {
                    write!(f, "Service unavailable (HTTP 503, retry after {sec}s)")
                }
                (None, Some(msg)) => write!(f, "Service unavailable (HTTP 503): {msg}"),
                (None, None) => f.write_str("Service unavailable (HTTP 503)"),
            },
            ApiError::HttpStatus { status, message } => write!(f, "HTTP {status}: {message}"),
            ApiError::Network(msg) => write!(f, "Network error: {msg}"),
            ApiError::Decode(msg) => write!(f, "Decode error: {msg}"),
            ApiError::InvalidInput(msg) => write!(f, "Invalid input: {msg}"),
        }
    }
}

impl ApiError {
    /// Returns `true` when this error represents an HTTP 404 Not Found response.
    pub fn is_not_found(&self) -> bool {
        matches!(self, ApiError::HttpStatus { status: 404, .. })
    }
}

impl std::error::Error for ApiError {}

/// HTTP methods used by GoodMorning's JSON & binary upload APIs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HttpMethod {
    Get,
    Post,
}

impl HttpMethod {
    pub const fn as_str(self) -> &'static str {
        match self {
            HttpMethod::Get => "GET",
            HttpMethod::Post => "POST",
        }
    }

    pub const fn is_mutating(self) -> bool {
        !matches!(self, HttpMethod::Get)
    }
}

/// Request payload body.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HttpBody {
    Empty,
    Json(String),
    OctetStream(Vec<u8>),
}

/// Transport-agnostic HTTP request targeting a validated root-relative same-origin API path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: HttpMethod,
    pub path: String,
    pub csrf: Option<String>,
    pub accept_json: bool,
    pub body: HttpBody,
}

/// Raw HTTP response returned by an [`HttpTransport`] implementation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub content_type: Option<String>,
    pub retry_after: Option<u64>,
    pub body: String,
}

/// Minimal async HTTP transport trait (standard Rust futures, no runtime lock-in).
pub trait HttpTransport {
    fn execute(&self, request: HttpRequest)
    -> impl Future<Output = Result<HttpResponse, ApiError>>;
}

fn extract_error_message(body: &str) -> String {
    serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| v.get("error").and_then(|e| e.as_str()).map(str::to_string))
        .unwrap_or_else(|| body.trim().to_string())
}

/// Returns `true` when `content_type`'s media type (before any `;` parameters) is strictly
/// `application/json` or `application/<subtype>+json` (rejecting e.g. `application/jsonp`).
pub fn is_json_content_type(content_type: &str) -> bool {
    let media = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    media == "application/json"
        || (media.starts_with("application/")
            && media.ends_with("+json")
            && media.len() > "application/+json".len())
}

/// Validates CSRF presence on browser-originated mutating requests.
pub fn validate_browser_csrf(method: HttpMethod, csrf: Option<&str>) -> Result<(), ApiError> {
    if method.is_mutating() && csrf.is_none_or(|s| s.trim().is_empty()) {
        return Err(ApiError::InvalidInput(
            "X-Briefing-CSRF token is required for browser mutations".to_string(),
        ));
    }
    Ok(())
}

/// Builds and validates the same-origin chat upload endpoint path for `upload_id` and `filename`.
pub fn chat_upload_path(upload_id: &str, filename: &str) -> Result<String, ApiError> {
    validate_upload_id(upload_id).map_err(|e| ApiError::InvalidInput(e.0))?;
    validate_upload_filename(filename).map_err(|e| ApiError::InvalidInput(e.0))?;
    let path = format!(
        "/api/chat-uploads/{upload_id}?name={}",
        percent_encode_component(filename)
    );
    validate_same_origin_api_path(&path).map_err(|e| ApiError::InvalidInput(e.0))?;
    Ok(path)
}

/// Decodes a chat attachment upload response using the standard API error classifier.
pub fn parse_chat_upload_response(resp: HttpResponse) -> Result<ChatUploadResponse, ApiError> {
    parse_json_response(resp)
}

/// Classifies an [`HttpResponse`] and decodes its JSON body into `R`.
pub fn parse_json_response<R: DeserializeOwned>(resp: HttpResponse) -> Result<R, ApiError> {
    match resp.status {
        200..=299 => {
            if let Some(ct) = &resp.content_type
                && !is_json_content_type(ct)
            {
                return Err(ApiError::Decode(format!(
                    "Expected application/json response, got '{ct}'"
                )));
            }
            serde_json::from_str::<R>(&resp.body)
                .map_err(|err| ApiError::Decode(format!("Invalid JSON response: {err}")))
        }
        401 => Err(ApiError::Unauthorized),
        403 => {
            let msg = extract_error_message(&resp.body);
            if msg
                .to_ascii_lowercase()
                .contains("password change required")
            {
                Err(ApiError::PasswordChangeRequired)
            } else {
                Err(ApiError::HttpStatus {
                    status: 403,
                    message: msg,
                })
            }
        }
        409 => Err(ApiError::Conflict { body: resp.body }),
        503 => {
            let msg = extract_error_message(&resp.body);
            Err(ApiError::Maintenance {
                retry_after: resp.retry_after,
                message: (!msg.is_empty()).then_some(msg),
            })
        }
        status => Err(ApiError::HttpStatus {
            status,
            message: extract_error_message(&resp.body),
        }),
    }
}

fn validate_reply_request_id(request_id: &str) -> Result<&str, ApiError> {
    if request_id.is_empty()
        || !request_id
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_')
    {
        return Err(ApiError::InvalidInput(format!(
            "Invalid reply request id: {request_id}"
        )));
    }
    Ok(request_id)
}

/// High-level typed GoodMorning API client parameterized over any [`HttpTransport`].
#[derive(Debug, Clone)]
pub struct GoodMorningClient<T> {
    transport: T,
    csrf: Option<String>,
}

impl<T> GoodMorningClient<T> {
    pub fn new(transport: T) -> Self {
        Self {
            transport,
            csrf: None,
        }
    }

    pub fn with_csrf(transport: T, csrf: impl Into<String>) -> Self {
        let token = csrf.into();
        let csrf = (!token.trim().is_empty()).then_some(token);
        Self { transport, csrf }
    }

    pub fn csrf(&self) -> Option<&str> {
        self.csrf.as_deref()
    }

    pub fn set_csrf(&mut self, csrf: Option<String>) {
        self.csrf = csrf.filter(|s| !s.trim().is_empty());
    }

    pub fn transport(&self) -> &T {
        &self.transport
    }

    pub fn into_transport(self) -> T {
        self.transport
    }
}

impl<T: HttpTransport> GoodMorningClient<T> {
    async fn get_json<R: DeserializeOwned>(&self, path: &str) -> Result<R, ApiError> {
        validate_same_origin_api_path(path).map_err(|e| ApiError::InvalidInput(e.0))?;
        let resp = self
            .transport
            .execute(HttpRequest {
                method: HttpMethod::Get,
                path: path.to_string(),
                csrf: None,
                accept_json: true,
                body: HttpBody::Empty,
            })
            .await?;
        parse_json_response(resp)
    }

    async fn post_json<B: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<R, ApiError> {
        validate_same_origin_api_path(path).map_err(|e| ApiError::InvalidInput(e.0))?;
        let serialized = serde_json::to_string(body).map_err(|e| {
            ApiError::InvalidInput(format!("Failed to serialize request body: {e}"))
        })?;
        let resp = self
            .transport
            .execute(HttpRequest {
                method: HttpMethod::Post,
                path: path.to_string(),
                csrf: self.csrf.clone(),
                accept_json: true,
                body: HttpBody::Json(serialized),
            })
            .await?;
        parse_json_response(resp)
    }

    // --- Bootstrap ---

    pub async fn bootstrap(&self, page: Option<&str>) -> Result<BootstrapResponse, ApiError> {
        let path = match page {
            Some(p) => format!("/api/ui/bootstrap?{}", encode_query_pairs(&[("page", p)])),
            None => "/api/ui/bootstrap".to_string(),
        };
        self.get_json(&path).await
    }

    // --- Briefings, Previews, Jobs, Offline ---

    pub async fn edition(
        &self,
        date: &str,
        kind: EditionKind,
    ) -> Result<EditionResponse, ApiError> {
        validate_iso_date(date).map_err(|e| ApiError::InvalidInput(e.0))?;
        let path = format!("/api/edition/{date}/{}?format=json", kind.as_str());
        self.get_json(&path).await
    }

    pub async fn preview(&self, job_id: &str, after: i32) -> Result<PreviewResponse, ApiError> {
        validate_hex32_id(job_id, "job_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        if after < -1 {
            return Err(ApiError::InvalidInput(
                "preview offset must be >= -1".to_string(),
            ));
        }
        let path = format!("/api/jobs/{job_id}/preview?format=json&after={after}");
        self.get_json(&path).await
    }

    pub async fn job_status(&self, job_id: &str) -> Result<BriefingJob, ApiError> {
        validate_hex32_id(job_id, "job_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        let path = format!("/api/jobs/{job_id}");
        self.get_json(&path).await
    }

    pub async fn generate_briefing(
        &self,
        date: &str,
        kind: EditionKind,
    ) -> Result<BriefingJobTriggerResponse, ApiError> {
        validate_iso_date(date).map_err(|e| ApiError::InvalidInput(e.0))?;
        let req = BriefingGenerateRequest {
            date: date.to_string(),
            kind,
        };
        self.post_json("/api/generate", &req).await
    }

    pub async fn regenerate_briefing(
        &self,
        req: &BriefingRegenerateRequest,
    ) -> Result<BriefingJobTriggerResponse, ApiError> {
        validate_iso_date(&req.date).map_err(|e| ApiError::InvalidInput(e.0))?;
        validate_hex32_id(&req.id, "id").map_err(|e| ApiError::InvalidInput(e.0))?;
        self.post_json("/api/regenerate", req).await
    }

    pub async fn recover_job(
        &self,
        job_id: &str,
        request_id: &str,
    ) -> Result<BriefingJobTriggerResponse, ApiError> {
        validate_hex32_id(job_id, "job_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        validate_hex32_id(request_id, "request_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        let path = format!("/api/jobs/{job_id}/recover");
        self.post_json(
            &path,
            &BriefingRecoverRequest {
                id: request_id.to_string(),
            },
        )
        .await
    }

    pub async fn reply_job_form(
        &self,
        job_id: &str,
        request_id: &str,
        req: &FormReplyRequest,
    ) -> Result<ReplyResponse, ApiError> {
        validate_hex32_id(job_id, "job_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        validate_reply_request_id(request_id)?;
        let path = format!("/api/jobs/{job_id}/form/{request_id}/reply");
        self.post_json(&path, req).await
    }

    pub async fn reply_job_permission(
        &self,
        job_id: &str,
        request_id: &str,
        decision: PermissionDecision,
    ) -> Result<ReplyResponse, ApiError> {
        validate_hex32_id(job_id, "job_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        validate_reply_request_id(request_id)?;
        let path = format!("/api/jobs/{job_id}/permission/{request_id}/reply");
        self.post_json(&path, &PermissionReplyRequest { decision })
            .await
    }

    pub async fn offline_snapshot(
        &self,
        kind: EditionKind,
    ) -> Result<OfflineSnapshotResponse, ApiError> {
        let path = format!("/api/offline/{}", kind.as_str());
        self.get_json(&path).await
    }

    // --- Schedule ---

    pub async fn schedule_week(&self, week_offset: i32) -> Result<ScheduleResponse, ApiError> {
        if !(-3..=3).contains(&week_offset) {
            return Err(ApiError::InvalidInput(
                "week_offset must be within -3..=3".to_string(),
            ));
        }
        let path = format!("/api/schedule?format=json&week={week_offset}");
        self.get_json(&path).await
    }

    pub async fn schedule_day(&self, day_offset: i32) -> Result<ScheduleResponse, ApiError> {
        if !(-21..=21).contains(&day_offset) {
            return Err(ApiError::InvalidInput(
                "day_offset must be within -21..=21".to_string(),
            ));
        }
        let path = format!("/api/schedule?format=json&view=day&day={day_offset}");
        self.get_json(&path).await
    }

    pub async fn tick_schedule(
        &self,
        req: &ScheduleTickRequest,
    ) -> Result<ScheduleTickResponse, ApiError> {
        validate_iso_date(&req.date).map_err(|e| ApiError::InvalidInput(e.0))?;
        self.post_json("/api/schedule/tick", req).await
    }

    // --- Letters, About Me, Activity ---

    pub async fn letters(
        &self,
        week: Option<&str>,
    ) -> Result<crate::secondary::LettersResponse, ApiError> {
        let path = match week {
            Some(w) => {
                validate_iso_date(w).map_err(|e| ApiError::InvalidInput(e.0))?;
                format!("/api/letters/{w}")
            }
            None => "/api/letters".to_string(),
        };
        self.get_json(&path).await
    }

    pub async fn about_me(&self) -> Result<AboutMeResponse, ApiError> {
        self.get_json("/api/about-me").await
    }

    pub async fn patch_about_me(
        &self,
        req: &AboutMePatchRequest,
    ) -> Result<AboutMePatchResponse, ApiError> {
        self.post_json("/api/about-me", req).await
    }

    pub async fn activity(&self) -> Result<ActivityResponse, ApiError> {
        self.get_json("/api/activity").await
    }

    pub async fn get_queue(&self) -> Result<QueueStatusResponse, ApiError> {
        self.get_json("/api/queue").await
    }

    pub async fn activity_snapshot(
        &self,
        kind: &str,
        id: &str,
    ) -> Result<ActivitySnapshot, ApiError> {
        if kind != "chat" && kind != "job" {
            return Err(ApiError::InvalidInput(
                "activity kind must be 'chat' or 'job'".to_string(),
            ));
        }
        validate_hex32_id(id, "id").map_err(|e| ApiError::InvalidInput(e.0))?;
        let path = format!("/api/activity/{kind}/{id}");
        self.get_json(&path).await
    }

    // --- Chat & Quick Chat ---

    pub async fn list_chats(&self) -> Result<ChatListResponse, ApiError> {
        self.get_json("/api/chats").await
    }

    pub async fn app_chat(&self) -> Result<AppChatResponse, ApiError> {
        self.get_json("/api/app-chat").await
    }

    pub async fn start_chat(&self, req: &ChatStartRequest) -> Result<ChatRefResponse, ApiError> {
        validate_hex32_id(&req.id, "chat_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        for att in &req.attachments {
            validate_upload_id(att).map_err(|e| ApiError::InvalidInput(e.0))?;
        }
        self.post_json("/api/chats", req).await
    }

    pub async fn get_chat(
        &self,
        chat_id: &str,
        limit: Option<u32>,
    ) -> Result<ChatDetailResponse, ApiError> {
        validate_hex32_id(chat_id, "chat_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        let limit = limit.unwrap_or(DEFAULT_CHAT_LIMIT);
        if !(DEFAULT_CHAT_LIMIT..=MAX_CHAT_LIMIT).contains(&limit) {
            return Err(ApiError::InvalidInput(format!(
                "chat limit must be within {DEFAULT_CHAT_LIMIT}..={MAX_CHAT_LIMIT}"
            )));
        }
        let path = format!("/api/chats/{chat_id}?limit={limit}");
        self.get_json(&path).await
    }

    pub async fn get_chat_status(&self, chat_id: &str) -> Result<ChatStatusResponse, ApiError> {
        validate_hex32_id(chat_id, "chat_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        let path = format!("/api/chats/{chat_id}/status");
        self.get_json(&path).await
    }

    pub async fn send_chat_message(
        &self,
        chat_id: &str,
        req: &ChatSendRequest,
    ) -> Result<ChatRefResponse, ApiError> {
        validate_hex32_id(chat_id, "chat_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        validate_hex32_id(&req.id, "message_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        for att in &req.attachments {
            validate_upload_id(att).map_err(|e| ApiError::InvalidInput(e.0))?;
        }
        let path = format!("/api/chats/{chat_id}/messages");
        self.post_json(&path, req).await
    }

    pub async fn mark_chat_seen(&self, chat_id: &str) -> Result<ChatSeenResponse, ApiError> {
        validate_hex32_id(chat_id, "chat_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        let path = format!("/api/chats/{chat_id}/seen");
        self.post_json(&path, &serde_json::json!({})).await
    }

    pub async fn claim_chat_setting(
        &self,
        chat_id: &str,
        seq: u64,
        req: &ChatSettingClaimRequest,
    ) -> Result<ChatSettingClaimResponse, ApiError> {
        validate_hex32_id(chat_id, "chat_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        if seq > 999_999_999 {
            return Err(ApiError::InvalidInput(
                "settings sequence number must fit in 1..=9 digits".to_string(),
            ));
        }
        let path = format!("/api/chats/{chat_id}/settings/{seq}/claim");
        self.post_json(&path, req).await
    }

    pub async fn reply_chat_form(
        &self,
        chat_id: &str,
        request_id: &str,
        req: &FormReplyRequest,
    ) -> Result<ReplyResponse, ApiError> {
        validate_hex32_id(chat_id, "chat_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        validate_reply_request_id(request_id)?;
        let path = format!("/api/chats/{chat_id}/form/{request_id}/reply");
        self.post_json(&path, req).await
    }

    pub async fn reply_chat_permission(
        &self,
        chat_id: &str,
        request_id: &str,
        decision: PermissionDecision,
    ) -> Result<ReplyResponse, ApiError> {
        validate_hex32_id(chat_id, "chat_id").map_err(|e| ApiError::InvalidInput(e.0))?;
        validate_reply_request_id(request_id)?;
        let path = format!("/api/chats/{chat_id}/permission/{request_id}/reply");
        self.post_json(&path, &PermissionReplyRequest { decision })
            .await
    }

    /// Raw binary attachment upload matching GoodMorning's contract:
    /// `POST /api/chat-uploads/<32-hex>?name=<urlencoded-filename>` with
    /// `Content-Type: application/octet-stream` and `X-Briefing-CSRF`.
    pub async fn upload_chat_attachment(
        &self,
        upload_id: &str,
        filename: &str,
        bytes: Vec<u8>,
    ) -> Result<ChatUploadResponse, ApiError> {
        validate_upload_id(upload_id).map_err(|e| ApiError::InvalidInput(e.0))?;
        validate_upload_filename(filename).map_err(|e| ApiError::InvalidInput(e.0))?;
        let csrf = self
            .csrf
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                ApiError::InvalidInput("X-Briefing-CSRF token is required for uploads".to_string())
            })?;
        let path = chat_upload_path(upload_id, filename)?;
        let resp = self
            .transport
            .execute(HttpRequest {
                method: HttpMethod::Post,
                path,
                csrf: Some(csrf.to_string()),
                accept_json: true,
                body: HttpBody::OctetStream(bytes),
            })
            .await?;
        parse_chat_upload_response(resp)
    }

    pub async fn check_chat_uploads(
        &self,
        ids: &[&str],
    ) -> Result<ChatUploadsCheckResponse, ApiError> {
        if ids.is_empty() {
            return Ok(ChatUploadsCheckResponse {
                missing: vec![],
                files: vec![],
            });
        }
        for id in ids {
            validate_upload_id(id).map_err(|e| ApiError::InvalidInput(e.0))?;
        }
        let joined = ids.join(",");
        let path = format!(
            "/api/chat-uploads-check?{}",
            encode_query_pairs(&[("ids", &joined)])
        );
        self.get_json(&path).await
    }

    // --- Preferences: Language, Appearance, Location, Ideas, Release ---

    pub async fn get_language(&self) -> Result<LanguagePayload, ApiError> {
        self.get_json("/api/language").await
    }

    pub async fn set_language(&self, language: Locale) -> Result<LanguagePayload, ApiError> {
        self.post_json("/api/language", &LanguagePayload { language })
            .await
    }

    pub async fn get_color_schemes(&self) -> Result<Appearance, ApiError> {
        self.get_json("/api/color-schemes").await
    }

    pub async fn set_color_schemes(&self, appearance: &Appearance) -> Result<Appearance, ApiError> {
        self.post_json("/api/color-schemes", appearance).await
    }

    pub async fn get_location(&self) -> Result<LocationSettings, ApiError> {
        self.get_json("/api/location").await
    }

    pub async fn search_locations(&self, query: &str) -> Result<LocationSearchResponse, ApiError> {
        let path = format!(
            "/api/location/search?{}",
            encode_query_pairs(&[("q", query)])
        );
        self.get_json(&path).await
    }

    pub async fn set_location(
        &self,
        req: &LocationSaveRequest,
    ) -> Result<LocationSaveResponse, ApiError> {
        self.post_json("/api/location", req).await
    }

    pub async fn get_ideas(&self, ids: &[&str]) -> Result<IdeasStateResponse, ApiError> {
        let joined = ids.join(",");
        let path = format!("/api/ideas?{}", encode_query_pairs(&[("ids", &joined)]));
        self.get_json(&path).await
    }

    pub async fn close_idea(&self, req: &IdeaCloseRequest) -> Result<IdeaCloseResponse, ApiError> {
        self.post_json("/api/ideas/close", req).await
    }

    pub async fn release_info(&self) -> Result<ReleaseInfoResponse, ApiError> {
        self.get_json("/api/release").await
    }

    pub async fn get_release_seen(&self) -> Result<ReleaseSeenResponse, ApiError> {
        self.get_json("/api/release/seen").await
    }

    pub async fn acknowledge_release(
        &self,
        version: &str,
    ) -> Result<ReleaseSeenResponse, ApiError> {
        self.post_json(
            "/api/release/seen",
            &ReleaseSeenRequest {
                version: version.to_string(),
            },
        )
        .await
    }

    // --- Secretary Avatar (`/api/avatar`, `/api/avatar/upload/{day|night|profile}`) ---

    pub async fn get_avatar_settings(&self) -> Result<AvatarSettingsResponse, ApiError> {
        self.get_json("/api/avatar").await
    }

    pub async fn select_avatar(&self, avatar: &str) -> Result<AvatarSelectResponse, ApiError> {
        let trimmed = avatar.trim();
        if trimmed.is_empty()
            || !trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
        {
            return Err(ApiError::InvalidInput(
                "Choose a secretary avatar".to_string(),
            ));
        }
        self.post_json(
            "/api/avatar",
            &AvatarSelectRequest {
                avatar: trimmed.to_string(),
            },
        )
        .await
    }

    /// Raw binary avatar upload matching `briefing_server.py` (`AVATAR_UPLOAD_ROUTE`):
    /// `POST /api/avatar/upload/{day|night|profile}` with `Content-Type: application/octet-stream`
    /// and `X-Briefing-CSRF`.
    pub async fn upload_avatar(
        &self,
        variant: AvatarUploadVariant,
        bytes: Vec<u8>,
    ) -> Result<AvatarSettingsResponse, ApiError> {
        if bytes.is_empty() || bytes.len() > MAX_AVATAR_UPLOAD_BYTES {
            return Err(ApiError::InvalidInput(
                "Avatar images must be 5 MB or smaller.".to_string(),
            ));
        }
        let csrf = self
            .csrf
            .as_deref()
            .filter(|s| !s.trim().is_empty())
            .ok_or_else(|| {
                ApiError::InvalidInput(
                    "X-Briefing-CSRF token is required for avatar uploads".to_string(),
                )
            })?;
        let path = format!("/api/avatar/upload/{}", variant.as_str());
        validate_same_origin_api_path(&path).map_err(|e| ApiError::InvalidInput(e.0))?;
        let resp = self
            .transport
            .execute(HttpRequest {
                method: HttpMethod::Post,
                path,
                csrf: Some(csrf.to_string()),
                accept_json: true,
                body: HttpBody::OctetStream(bytes),
            })
            .await?;
        parse_json_response(resp)
    }

    // --- Notifications & Push Devices (`/api/push`, `/api/push/settings`, `/api/push/unsubscribe`) ---

    pub async fn get_push_overview(&self) -> Result<PushOverviewResponse, ApiError> {
        self.get_json("/api/push").await
    }

    pub async fn save_push_settings(
        &self,
        target: &PushTarget,
        settings: &PushNotificationSettings,
    ) -> Result<PushSettingsSaveResponse, ApiError> {
        settings.validate().map_err(ApiError::InvalidInput)?;
        let id = target.id().trim();
        if id.is_empty() {
            return Err(ApiError::InvalidInput(
                "Invalid notification target".to_string(),
            ));
        }
        let req = match target {
            PushTarget::Device(_) => PushSettingsSaveRequest::Device {
                device: id.to_string(),
                settings: settings.clone(),
            },
            PushTarget::Link(_) => PushSettingsSaveRequest::Link {
                link: id.to_string(),
                settings: settings.clone(),
            },
        };
        self.post_json("/api/push/settings", &req).await
    }

    pub async fn remove_push_device(
        &self,
        device_id: &str,
    ) -> Result<PushUnsubscribeResponse, ApiError> {
        let trimmed = device_id.trim();
        if trimmed.is_empty() {
            return Err(ApiError::InvalidInput("Invalid device id".to_string()));
        }
        self.post_json(
            "/api/push/unsubscribe",
            &PushUnsubscribeRequest::Device {
                device: trimmed.to_string(),
            },
        )
        .await
    }

    pub async fn unsubscribe_push_endpoint(
        &self,
        endpoint: &str,
    ) -> Result<PushUnsubscribeResponse, ApiError> {
        let trimmed = endpoint.trim();
        if trimmed.is_empty() {
            return Err(ApiError::InvalidInput(
                "Invalid push subscription endpoint".to_string(),
            ));
        }
        self.post_json(
            "/api/push/unsubscribe",
            &PushUnsubscribeRequest::Endpoint {
                endpoint: trimmed.to_string(),
            },
        )
        .await
    }

    // --- Linked Phones & Android Widget Theme (`/api/app/links`, `/api/app/link`, `/api/app/unlink`, `/api/app/widgets`) ---

    pub async fn get_app_links(&self) -> Result<AppLinksResponse, ApiError> {
        self.get_json("/api/app/links").await
    }

    pub async fn link_phone(&self, code: &str) -> Result<LinkPhoneResponse, ApiError> {
        let trimmed = code.trim();
        if trimmed.is_empty() {
            return Err(ApiError::InvalidInput(
                "Enter the code shown in the GoodMorning app.".to_string(),
            ));
        }
        self.post_json(
            "/api/app/link",
            &LinkPhoneRequest {
                code: trimmed.to_string(),
            },
        )
        .await
    }

    pub async fn unlink_phone(&self, link_id: &str) -> Result<AppLinksResponse, ApiError> {
        let trimmed = link_id.trim();
        if trimmed.is_empty() {
            return Err(ApiError::InvalidInput("Invalid phone".to_string()));
        }
        self.post_json(
            "/api/app/unlink",
            &UnlinkPhoneRequest {
                id: trimmed.to_string(),
            },
        )
        .await
    }

    pub async fn save_widget_theme(
        &self,
        link_id: &str,
        theme: WidgetTheme,
    ) -> Result<WidgetThemeSaveResponse, ApiError> {
        let trimmed = link_id.trim();
        if trimmed.is_empty() {
            return Err(ApiError::InvalidInput("Invalid phone".to_string()));
        }
        self.post_json(
            "/api/app/widgets",
            &WidgetThemeSaveRequest {
                link: trimmed.to_string(),
                theme,
            },
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::pin::pin;
    use std::task::{Context, Poll, RawWaker, RawWakerVTable, Waker};

    fn block_on<F: Future>(future: F) -> F::Output {
        fn clone(_: *const ()) -> RawWaker {
            RawWaker::new(std::ptr::null(), &VTABLE)
        }
        fn noop(_: *const ()) {}
        static VTABLE: RawWakerVTable = RawWakerVTable::new(clone, noop, noop, noop);
        let waker = unsafe { Waker::from_raw(RawWaker::new(std::ptr::null(), &VTABLE)) };
        let mut cx = Context::from_waker(&waker);
        let mut fut = pin!(future);
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(out) => out,
            Poll::Pending => panic!("MockTransport futures must resolve immediately"),
        }
    }

    struct MockTransport {
        last_request: RefCell<Option<HttpRequest>>,
        response: RefCell<Result<HttpResponse, ApiError>>,
    }

    impl MockTransport {
        fn returning(response: Result<HttpResponse, ApiError>) -> Self {
            Self {
                last_request: RefCell::new(None),
                response: RefCell::new(response),
            }
        }
    }

    impl HttpTransport for MockTransport {
        fn execute(
            &self,
            request: HttpRequest,
        ) -> impl Future<Output = Result<HttpResponse, ApiError>> {
            *self.last_request.borrow_mut() = Some(request);
            let out = self.response.borrow().clone();
            std::future::ready(out)
        }
    }

    #[test]
    fn error_classification_handles_401_403_409_503_and_html_redirect() {
        let r401 = parse_json_response::<LanguagePayload>(HttpResponse {
            status: 401,
            content_type: Some("application/json".into()),
            retry_after: None,
            body: r#"{"error":"Login required"}"#.into(),
        });
        assert_eq!(r401, Err(ApiError::Unauthorized));

        let r403_pw = parse_json_response::<LanguagePayload>(HttpResponse {
            status: 403,
            content_type: Some("application/json".into()),
            retry_after: None,
            body: r#"{"error":"Password change required"}"#.into(),
        });
        assert_eq!(r403_pw, Err(ApiError::PasswordChangeRequired));

        let r409 = parse_json_response::<ScheduleTickResponse>(HttpResponse {
            status: 409,
            content_type: Some("application/json".into()),
            retry_after: None,
            body: r#"{"error":"conflict"}"#.into(),
        });
        assert_eq!(
            r409,
            Err(ApiError::Conflict {
                body: r#"{"error":"conflict"}"#.into()
            })
        );

        let r503 = parse_json_response::<LanguagePayload>(HttpResponse {
            status: 503,
            content_type: Some("application/json".into()),
            retry_after: Some(15),
            body: r#"{"error":"Location search is temporarily unavailable. Try again."}"#.into(),
        });
        assert_eq!(
            r503,
            Err(ApiError::Maintenance {
                retry_after: Some(15),
                message: Some("Location search is temporarily unavailable. Try again.".into()),
            })
        );

        let r503_empty = parse_json_response::<LanguagePayload>(HttpResponse {
            status: 503,
            content_type: None,
            retry_after: None,
            body: String::new(),
        });
        assert_eq!(
            r503_empty,
            Err(ApiError::Maintenance {
                retry_after: None,
                message: None,
            })
        );

        let r_html = parse_json_response::<LanguagePayload>(HttpResponse {
            status: 200,
            content_type: Some("text/html; charset=utf-8".into()),
            retry_after: None,
            body: "<!doctype html><form>Sign in</form>".into(),
        });
        assert!(matches!(r_html, Err(ApiError::Decode(_))));

        let r_jsonp = parse_json_response::<LanguagePayload>(HttpResponse {
            status: 200,
            content_type: Some("application/jsonp; charset=utf-8".into()),
            retry_after: None,
            body: r#"{"language":"en"}"#.into(),
        });
        assert!(matches!(r_jsonp, Err(ApiError::Decode(_))));

        assert!(is_json_content_type("application/json"));
        assert!(is_json_content_type("application/json; charset=utf-8"));
        assert!(is_json_content_type("application/vnd.goodmorning+json"));
        assert!(!is_json_content_type("application/jsonp"));
        assert!(!is_json_content_type("application/+json"));
        assert!(!is_json_content_type("text/plain"));
    }

    #[test]
    fn browser_csrf_check_requires_token_on_mutations() {
        assert!(validate_browser_csrf(HttpMethod::Get, None).is_ok());
        assert!(validate_browser_csrf(HttpMethod::Post, Some("abc123")).is_ok());
        assert!(matches!(
            validate_browser_csrf(HttpMethod::Post, None),
            Err(ApiError::InvalidInput(_))
        ));
        assert!(matches!(
            validate_browser_csrf(HttpMethod::Post, Some("   ")),
            Err(ApiError::InvalidInput(_))
        ));
    }

    #[test]
    fn queue_and_chat_setting_claim_endpoints() {
        let mock = MockTransport::returning(Ok(HttpResponse {
            status: 200,
            content_type: Some("application/json; charset=utf-8".into()),
            retry_after: None,
            body: r#"{"queue":[{"work":"generate","position":1,"date":"2026-10-10","edition":"gm"}],"depth":1,"active":true}"#.into(),
        }));
        let client = GoodMorningClient::with_csrf(mock, "csrf-1");
        let q = block_on(client.get_queue()).unwrap();
        assert_eq!(q.depth, 1);
        assert_eq!(q.active, Some(true));
        assert_eq!(q.queue[0].edition, Some(EditionKind::Gm));
        assert_eq!(
            client
                .transport()
                .last_request
                .borrow()
                .as_ref()
                .unwrap()
                .path,
            "/api/queue"
        );

        let claim_mock = MockTransport::returning(Ok(HttpResponse {
            status: 200,
            content_type: Some("application/json".into()),
            retry_after: None,
            body: r#"{"claimed":true,"seq":7,"setting":"style","value":"pixel"}"#.into(),
        }));
        let claim_client = GoodMorningClient::with_csrf(claim_mock, "csrf-1");
        let claimed = block_on(claim_client.claim_chat_setting(
            "0123456789abcdef0123456789abcdef",
            7,
            &ChatSettingClaimRequest {
                setting: "style".into(),
                page: "abcdef0123456789abcdef0123456789".into(),
                tap: false,
            },
        ))
        .unwrap();
        assert!(claimed.claimed);
        assert_eq!(claimed.seq, Some(7));
        assert_eq!(
            claim_client
                .transport()
                .last_request
                .borrow()
                .as_ref()
                .unwrap()
                .path,
            "/api/chats/0123456789abcdef0123456789abcdef/settings/7/claim"
        );
    }

    #[test]
    fn upload_attachment_enforces_binary_contract_and_csrf() {
        let mock = MockTransport::returning(Ok(HttpResponse {
            status: 201,
            content_type: Some("application/json".into()),
            retry_after: None,
            body: r#"{"id":"0123456789abcdef0123456789abcdef","name":"hello world.png","size":4,"mime":"image/png"}"#.into(),
        }));
        let client = GoodMorningClient::with_csrf(mock, "csrf-token-123");
        let uploaded = block_on(client.upload_chat_attachment(
            "0123456789abcdef0123456789abcdef",
            "hello world.png",
            vec![1, 2, 3, 4],
        ))
        .unwrap();

        assert_eq!(uploaded.size, 4);
        assert!(uploaded.is_image());
        let req = client.transport().last_request.borrow().clone().unwrap();
        assert_eq!(req.method, HttpMethod::Post);
        assert_eq!(
            req.path,
            "/api/chat-uploads/0123456789abcdef0123456789abcdef?name=hello%20world.png"
        );
        assert_eq!(req.csrf.as_deref(), Some("csrf-token-123"));
        assert_eq!(req.body, HttpBody::OctetStream(vec![1, 2, 3, 4]));
    }

    #[test]
    fn client_validates_inputs_before_calling_transport() {
        let mock = MockTransport::returning(Err(ApiError::Network("should not be called".into())));
        let client = GoodMorningClient::new(mock);

        assert!(matches!(
            block_on(client.upload_chat_attachment("bad-id", "a.png", vec![1])),
            Err(ApiError::InvalidInput(_))
        ));
        assert!(matches!(
            block_on(client.schedule_week(5)),
            Err(ApiError::InvalidInput(_))
        ));
        assert!(matches!(
            block_on(client.edition("not-a-date", EditionKind::Gm)),
            Err(ApiError::InvalidInput(_))
        ));
        assert!(client.transport().last_request.borrow().is_none());
    }

    #[test]
    fn avatar_settings_select_and_binary_upload_match_python_contract() {
        let get_mock = MockTransport::returning(Ok(HttpResponse {
            status: 200,
            content_type: Some("application/json".into()),
            retry_after: None,
            body: r#"{"avatar":"f2","avatars":[{"id":"f1","day":"/desk-secretary-day.png","night":"/desk-secretary.png","profile":"/desk-secretary-profile.png"},{"id":"custom","day":"/api/avatar/image/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png","night":"/api/avatar/image/aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa.png","profile":null}]}"#.into(),
        }));
        let client = GoodMorningClient::with_csrf(get_mock, "csrf-av");
        let got = block_on(client.get_avatar_settings()).unwrap();
        assert_eq!(got.avatar, "f2");
        assert_eq!(got.avatars.len(), 2);
        assert_eq!(got.avatars[1].id, "custom");
        assert_eq!(
            client
                .transport()
                .last_request
                .borrow()
                .as_ref()
                .unwrap()
                .path,
            "/api/avatar"
        );

        let sel_mock = MockTransport::returning(Ok(HttpResponse {
            status: 200,
            content_type: Some("application/json".into()),
            retry_after: None,
            body: r#"{"avatar":"m1"}"#.into(),
        }));
        let sel_client = GoodMorningClient::with_csrf(sel_mock, "csrf-av");
        let selected = block_on(sel_client.select_avatar("m1")).unwrap();
        assert_eq!(selected.avatar, "m1");
        let req = sel_client
            .transport()
            .last_request
            .borrow()
            .clone()
            .unwrap();
        assert_eq!(req.method, HttpMethod::Post);
        assert_eq!(req.path, "/api/avatar");
        assert_eq!(req.csrf.as_deref(), Some("csrf-av"));
        assert_eq!(req.body, HttpBody::Json(r#"{"avatar":"m1"}"#.into()));

        let up_mock = MockTransport::returning(Ok(HttpResponse {
            status: 201,
            content_type: Some("application/json".into()),
            retry_after: None,
            body: r#"{"avatar":"custom","avatars":[{"id":"custom","day":"/api/avatar/image/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.png","night":"/api/avatar/image/bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb.png","profile":null}]}"#.into(),
        }));
        let up_client = GoodMorningClient::with_csrf(up_mock, "csrf-av");
        let uploaded =
            block_on(up_client.upload_avatar(AvatarUploadVariant::Profile, vec![0x89, b'P']))
                .unwrap();
        assert_eq!(uploaded.avatar, "custom");
        let up_req = up_client.transport().last_request.borrow().clone().unwrap();
        assert_eq!(up_req.method, HttpMethod::Post);
        assert_eq!(up_req.path, "/api/avatar/upload/profile");
        assert_eq!(up_req.csrf.as_deref(), Some("csrf-av"));
        assert_eq!(up_req.body, HttpBody::OctetStream(vec![0x89, b'P']));
    }

    #[test]
    fn push_overview_settings_and_unsubscribe_match_gateway_contract() {
        let overview_json = r#"{
            "publicKey": "BPubKey123",
            "devices": [{
                "id": "0123456789abcdef",
                "label": "Chrome on Linux",
                "created": 1728518400.0,
                "linked": false,
                "settings": {
                    "briefing": true, "waiting": true, "chat": false, "events": true,
                    "lead": 10, "gm": true, "gm_time": "08:00", "gn": false, "gn_time": "21:30"
                }
            }],
            "links": [{
                "id": "fedcba9876543210",
                "label": "Pixel 9",
                "created": 1728518500.0,
                "used": 1728522000.0,
                "notifies": true,
                "settings": {
                    "briefing": true, "waiting": true, "chat": true, "events": true,
                    "lead": 15, "gm": true, "gm_time": "07:00", "gn": true, "gn_time": "21:00"
                },
                "appearance": null,
                "widgets": "phone"
            }]
        }"#;
        let get_mock = MockTransport::returning(Ok(HttpResponse {
            status: 200,
            content_type: Some("application/json".into()),
            retry_after: None,
            body: overview_json.into(),
        }));
        let client = GoodMorningClient::with_csrf(get_mock, "csrf-push");
        let overview = block_on(client.get_push_overview()).unwrap();
        assert_eq!(overview.public_key, "BPubKey123");
        assert_eq!(overview.devices.len(), 1);
        assert_eq!(overview.devices[0].settings.lead, 10);
        assert_eq!(overview.devices[0].settings.gm_time, "08:00");
        assert_eq!(overview.links.len(), 1);
        assert_eq!(overview.links[0].widgets, WidgetTheme::Phone);

        let save_mock = MockTransport::returning(Ok(HttpResponse {
            status: 200,
            content_type: Some("application/json".into()),
            retry_after: None,
            body: r#"{"settings":{"briefing":true,"waiting":false,"chat":true,"events":true,"lead":30,"gm":true,"gm_time":"07:30","gn":true,"gn_time":"21:00"}}"#.into(),
        }));
        let save_client = GoodMorningClient::with_csrf(save_mock, "csrf-push");
        let next = PushNotificationSettings {
            briefing: true,
            waiting: false,
            chat: true,
            events: true,
            lead: 30,
            gm: true,
            gm_time: "07:30".into(),
            gn: true,
            gn_time: "21:00".into(),
        };
        let saved = block_on(
            save_client.save_push_settings(&PushTarget::Link("fedcba9876543210".into()), &next),
        )
        .unwrap();
        assert_eq!(saved.settings.lead, 30);
        let req = save_client
            .transport()
            .last_request
            .borrow()
            .clone()
            .unwrap();
        assert_eq!(req.path, "/api/push/settings");
        let HttpBody::Json(raw_body) = req.body else {
            panic!("expected json body");
        };
        let val: serde_json::Value = serde_json::from_str(&raw_body).unwrap();
        assert_eq!(val["link"], "fedcba9876543210");
        assert!(val.get("device").is_none());
        assert_eq!(val["settings"]["lead"], 30);
        assert_eq!(val["settings"]["gm_time"], "07:30");

        let unsub_mock = MockTransport::returning(Ok(HttpResponse {
            status: 200,
            content_type: Some("application/json".into()),
            retry_after: None,
            body: r#"{"devices":[]}"#.into(),
        }));
        let unsub_client = GoodMorningClient::with_csrf(unsub_mock, "csrf-push");
        let unsub = block_on(unsub_client.remove_push_device("0123456789abcdef")).unwrap();
        assert!(unsub.devices.is_empty());
        let unsub_req = unsub_client
            .transport()
            .last_request
            .borrow()
            .clone()
            .unwrap();
        assert_eq!(unsub_req.path, "/api/push/unsubscribe");
        assert_eq!(
            unsub_req.body,
            HttpBody::Json(r#"{"device":"0123456789abcdef"}"#.into())
        );
    }

    #[test]
    fn linked_phones_and_widget_theme_match_gateway_contract() {
        let link_mock = MockTransport::returning(Ok(HttpResponse {
            status: 200,
            content_type: Some("application/json".into()),
            retry_after: None,
            body: r#"{"label":"Pixel 9","links":[]}"#.into(),
        }));
        let link_client = GoodMorningClient::with_csrf(link_mock, "csrf-ph");
        let linked = block_on(link_client.link_phone("ABCD-2345")).unwrap();
        assert_eq!(linked.label, "Pixel 9");
        let req = link_client
            .transport()
            .last_request
            .borrow()
            .clone()
            .unwrap();
        assert_eq!(req.path, "/api/app/link");
        assert_eq!(req.body, HttpBody::Json(r#"{"code":"ABCD-2345"}"#.into()));

        let unlink_mock = MockTransport::returning(Ok(HttpResponse {
            status: 200,
            content_type: Some("application/json".into()),
            retry_after: None,
            body: r#"{"links":[]}"#.into(),
        }));
        let unlink_client = GoodMorningClient::with_csrf(unlink_mock, "csrf-ph");
        let unlinked = block_on(unlink_client.unlink_phone("fedcba9876543210")).unwrap();
        assert!(unlinked.links.is_empty());
        let ureq = unlink_client
            .transport()
            .last_request
            .borrow()
            .clone()
            .unwrap();
        assert_eq!(ureq.path, "/api/app/unlink");
        assert_eq!(
            ureq.body,
            HttpBody::Json(r#"{"id":"fedcba9876543210"}"#.into())
        );

        let widget_mock = MockTransport::returning(Ok(HttpResponse {
            status: 200,
            content_type: Some("application/json".into()),
            retry_after: None,
            body: r#"{"theme":"night"}"#.into(),
        }));
        let widget_client = GoodMorningClient::with_csrf(widget_mock, "csrf-ph");
        let saved_theme =
            block_on(widget_client.save_widget_theme("fedcba9876543210", WidgetTheme::Night))
                .unwrap();
        assert_eq!(saved_theme.theme, WidgetTheme::Night);
        let wreq = widget_client
            .transport()
            .last_request
            .borrow()
            .clone()
            .unwrap();
        assert_eq!(wreq.path, "/api/app/widgets");
        assert_eq!(
            wreq.body,
            HttpBody::Json(r#"{"link":"fedcba9876543210","theme":"night"}"#.into())
        );
    }

    #[test]
    fn api_error_is_not_found_and_queue_chat_entry_helpers() {
        use crate::secondary::QueueItem;

        assert!(
            ApiError::HttpStatus {
                status: 404,
                message: "Edition or request unavailable".into(),
            }
            .is_not_found()
        );
        assert!(
            !ApiError::HttpStatus {
                status: 500,
                message: "boom".into(),
            }
            .is_not_found()
        );
        assert!(!ApiError::Unauthorized.is_not_found());

        let q = QueueStatusResponse {
            queue: vec![
                QueueItem {
                    work: "generate".into(),
                    position: 1,
                    chat: None,
                    job: None,
                    date: Some("2026-12-31".into()),
                    edition: Some(EditionKind::Gm),
                    previous: None,
                },
                QueueItem {
                    work: "chat".into(),
                    position: 2,
                    chat: Some("c1".into()),
                    job: None,
                    date: None,
                    edition: None,
                    previous: None,
                },
                QueueItem {
                    work: "reply".into(),
                    position: 3,
                    chat: Some("c2".into()),
                    job: None,
                    date: None,
                    edition: None,
                    previous: None,
                },
            ],
            depth: 3,
            active: Some(true),
        };
        assert_eq!(q.find_chat_entry("c1").map(|i| i.position), Some(2));
        assert_eq!(q.find_chat_entry("c2").map(|i| i.position), Some(3));
        assert!(q.find_chat_entry("c3").is_none());
        assert!(q.find_chat_reply_entry("c1").is_none());
        assert_eq!(q.find_chat_reply_entry("c2").map(|i| i.position), Some(3));
        assert_eq!(q.normalized_depth(2), 3);
        assert_eq!(q.normalized_depth(5), 5);
    }
}
