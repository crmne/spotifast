//! An authenticated, rate-limited transport for the Spotify Web API.
//!
//! Typed calls share one `request` helper that adds the bearer token, limits
//! concurrency, honors `Retry-After`, and formats API errors. The gateway
//! handles capability differences before dispatch.

use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use thiserror::Error;
use tokio::sync::Semaphore;

use super::ApiSource;
use super::models::*;
use crate::http::Http;

const BASE_URL: &str = "https://api.spotify.com/v1";

/// A playlist read for its cover only; Spotify gives `null` for none.
#[derive(serde::Deserialize)]
struct PlaylistImages {
    #[serde(default)]
    images: Option<Vec<Image>>,
}
const MAX_IN_FLIGHT: usize = 6;
const MAX_BACKGROUND_IN_FLIGHT: usize = 4;
const RATE_LIMIT_RETRIES: u32 = 3;
/// How many items one library change may name.
const LIBRARY_BATCH: usize = 40;
const MAX_RETRY_AFTER: Duration = Duration::from_secs(30);

#[derive(Clone, Debug, Error)]
pub enum ApiError {
    #[error("not signed in")]
    NotSignedIn,
    #[error("{message}")]
    Status { status: u16, message: String },
    #[error("Spotify is rate limiting requests; try again in a moment")]
    RateLimited,
    #[error("Spotify's Development Mode quota is exhausted; try again after the quota resets")]
    QuotaExhausted,
    #[error("your Spotify sign-in expired; please sign in again")]
    SignInExpired { api_source: ApiSource },
    #[error("network error: {0}")]
    Network(String),
    #[error("unexpected response from Spotify: {0}")]
    Decode(String),
}

impl ApiError {
    pub fn status(&self) -> Option<u16> {
        match self {
            Self::Status { status, .. } => Some(*status),
            _ => None,
        }
    }

    pub fn is_network(&self) -> bool {
        matches!(self, Self::Network(_))
    }
}

impl From<reqwest::Error> for ApiError {
    fn from(error: reqwest::Error) -> Self {
        if error.is_decode() {
            Self::Decode(error.to_string())
        } else {
            Self::Network(error.to_string())
        }
    }
}

pub type Result<T> = std::result::Result<T, ApiError>;

fn is_quota_exhausted(body: &str) -> bool {
    serde_json::from_str::<ApiErrorBody>(body)
        .ok()
        .and_then(|body| body.error.reason)
        .is_some_and(|reason| reason == "QUOTA_EXCEEDED")
}

/// The endpoint a request asked for, without the host or query: enough to
/// tell which endpoint spends which app's quota.
fn logged_path(path: &str) -> &str {
    let path = path.strip_prefix(BASE_URL).unwrap_or(path);
    path.split('?').next().unwrap_or_default()
}

/// Where bearer tokens come from.
///
/// The Web API is driven by a registered application's PKCE grant, refreshed
/// on demand and persisted so the browser is needed once per machine. Tokens
/// minted for Spotify's own desktop client are throttled on the Web API, so
/// they are never used here. `Fixed` exists only for tests.
#[derive(Clone)]
pub enum TokenProvider {
    Web(std::sync::Arc<WebTokens>),
}

impl TokenProvider {
    async fn access_token(&self) -> Result<String> {
        match self {
            Self::Web(tokens) => tokens.access_token(None).await,
        }
    }

    async fn invalidate(&self, rejected: &str) {
        let Self::Web(tokens) = self;
        let _ = tokens.access_token(Some(rejected)).await;
    }

    async fn wait_to_refresh(&self) {
        let Self::Web(tokens) = self;
        let until = *tokens.refresh_after.lock().await;
        tokio::time::sleep_until(until.into()).await;
    }
}

/// The Web API grant, refreshed and persisted as it ages.
pub struct WebTokens {
    http: Http,
    token: tokio::sync::Mutex<crate::auth::StoredToken>,
    /// Spotify asked for no refresh before this.
    refresh_after: tokio::sync::Mutex<Instant>,
    lease: crate::credentials::Lease,
    remember: std::sync::atomic::AtomicBool,
    storage_error: std::sync::Arc<dyn Fn(crate::credentials::Error) + Send + Sync>,
    source: ApiSource,
}

impl WebTokens {
    pub fn new(
        http: impl Into<Http>,
        token: crate::auth::StoredToken,
        lease: crate::credentials::Lease,
        source: ApiSource,
        storage_error: std::sync::Arc<dyn Fn(crate::credentials::Error) + Send + Sync>,
    ) -> std::sync::Arc<Self> {
        std::sync::Arc::new(Self {
            http: http.into(),
            token: tokio::sync::Mutex::new(token),
            refresh_after: tokio::sync::Mutex::new(Instant::now()),
            lease,
            remember: std::sync::atomic::AtomicBool::new(false),
            storage_error,
            source,
        })
    }

    /// Start persistence only after the Web API has verified the account.
    pub async fn remember(&self) -> std::result::Result<(), crate::credentials::Error> {
        let token = self.token.lock().await;
        self.remember
            .store(true, std::sync::atomic::Ordering::Relaxed);
        let pending = self
            .lease
            .save(crate::credentials::Grant::Web(token.clone()));
        drop(token);
        pending.await
    }

    /// Whether the token has expired and Spotify asked to wait before the next
    /// refresh.
    async fn waiting_to_refresh(&self) -> bool {
        let token = self.token.lock().await;
        token.expired() && *self.refresh_after.lock().await > Instant::now()
    }

    /// A valid access token, refreshing first when it is close to expiry or
    /// when `rejected`, the token a 401 refused, is still the current one. A
    /// request that finds the token already replaced reuses the new one.
    async fn access_token(&self, rejected: Option<&str>) -> Result<String> {
        let mut guard = self.token.lock().await;
        if !self.lease.current() {
            return Err(ApiError::SignInExpired {
                api_source: self.source,
            });
        }
        if rejected.is_some_and(|token| token == guard.access_token) {
            // Refused is as good as expired: it must not be sent again.
            guard.expires_at = 0;
        }
        if guard.needs_refresh() {
            let mut refresh_after = self.refresh_after.lock().await;
            if *refresh_after > Instant::now() {
                if guard.expired() {
                    return Err(ApiError::RateLimited);
                }
                return Ok(guard.access_token.clone());
            }
            let client_id = guard.client_id.clone();
            let refresh_token = guard.refresh_token.clone();
            match crate::auth::refresh(
                &self.http.client().map_err(ApiError::Network)?,
                &client_id,
                &refresh_token,
            )
            .await
            {
                Ok(response) => match crate::auth::StoredToken::from_response(
                    &client_id,
                    response,
                    Some(&refresh_token),
                ) {
                    Ok(updated) => {
                        if !self.lease.current() {
                            return Err(ApiError::SignInExpired {
                                api_source: self.source,
                            });
                        }
                        if self.remember.load(std::sync::atomic::Ordering::Relaxed) {
                            let pending = self
                                .lease
                                .save(crate::credentials::Grant::Web(updated.clone()));
                            let notice = self.storage_error.clone();
                            let lease = self.lease.clone();
                            tokio::spawn(async move {
                                if let Err(error) = pending.await
                                    && lease.current()
                                {
                                    notice(error);
                                }
                            });
                        }
                        *guard = updated;
                    }
                    Err(error) => {
                        log::warn!("token refresh returned an unusable response: {error}")
                    }
                },
                Err(crate::auth::TokenEndpointError::Rejected { .. }) => {
                    return Err(ApiError::SignInExpired {
                        api_source: self.source,
                    });
                }
                Err(crate::auth::TokenEndpointError::RateLimited(wait)) => {
                    let wait = wait.min(MAX_RETRY_AFTER);
                    *refresh_after = Instant::now() + wait;
                    log::warn!("token refresh rate limited, waiting {wait:?}");
                    if guard.expired() {
                        return Err(ApiError::RateLimited);
                    }
                }
                Err(crate::auth::TokenEndpointError::Unreachable(detail)) => {
                    if guard.expired() {
                        return Err(ApiError::Network(detail));
                    }
                    log::warn!("token refresh failed, using the current token: {detail}");
                }
            }
        }
        Ok(guard.access_token.clone())
    }
}

/// What to start playing.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayRequest {
    pub context_uri: Option<String>,
    pub uris: Vec<String>,
    pub offset_uri: Option<String>,
    pub offset_position: Option<u32>,
    pub position_ms: u32,
}

impl PlayRequest {
    pub fn context(uri: impl Into<String>) -> Self {
        Self {
            context_uri: Some(uri.into()),
            ..Self::default()
        }
    }

    pub fn tracks(uris: Vec<String>) -> Self {
        Self {
            uris,
            ..Self::default()
        }
    }

    pub fn starting_at_uri(mut self, uri: impl Into<String>) -> Self {
        self.offset_uri = Some(uri.into());
        self
    }

    pub fn starting_at_index(mut self, index: u32) -> Self {
        self.offset_position = Some(index);
        self
    }

    // The Web API plays a lone track or episode only as `uris`; as a
    // `context_uri` it answers 400 "Non supported context uri". (librespot
    // takes a track as a context, so local playback keeps that form.)
    fn single_item(&self) -> Option<&str> {
        self.context_uri
            .as_deref()
            .filter(|uri| matches!(crate::util::uri_kind(uri), Some("track" | "episode")))
            // A resume can name a later song than the context's (autoplay moved
            // on): the named song is the one to play.
            .map(|context| self.offset_uri.as_deref().unwrap_or(context))
    }

    /// Whether Spotify's `play` body sends a `uris` list rather than a
    /// context. Starting one creates a new `spotify:webapi` context and can
    /// reset shuffle to off.
    fn starts_with_uris(&self) -> bool {
        self.single_item().is_some() || (self.context_uri.is_none() && !self.uris.is_empty())
    }

    fn body(&self) -> Value {
        let mut body = serde_json::Map::new();
        let single_item = self.single_item();
        if let Some(item) = single_item {
            body.insert("uris".into(), json!([item]));
        } else if let Some(context) = &self.context_uri {
            body.insert("context_uri".into(), json!(context));
        } else if !self.uris.is_empty() {
            body.insert("uris".into(), json!(self.uris));
        }
        // A single item is the start: an offset naming it adds nothing.
        let offset = single_item.is_none();
        if let Some(uri) = self.offset_uri.as_ref().filter(|_| offset) {
            body.insert("offset".into(), json!({ "uri": uri }));
        } else if let Some(position) = self.offset_position.filter(|_| offset) {
            body.insert("offset".into(), json!({ "position": position }));
        }
        if self.position_ms > 0 {
            body.insert("position_ms".into(), json!(self.position_ms));
        }
        Value::Object(body)
    }
}

/// Live view of the client's traffic, shared with the interface so it can
/// show that the app is talking to Spotify rather than being slow itself.
pub struct NetActivity {
    started_at: Instant,
    in_flight: AtomicUsize,
    /// Milliseconds since `started_at` when the oldest current burst began.
    busy_since_ms: AtomicU64,
    /// How many times Spotify answered the shared app with "too many
    /// requests", so the interface can suggest a personal app.
    shared_rate_limits: AtomicU64,
}

impl Default for NetActivity {
    fn default() -> Self {
        Self {
            started_at: Instant::now(),
            in_flight: AtomicUsize::new(0),
            busy_since_ms: AtomicU64::new(0),
            shared_rate_limits: AtomicU64::new(0),
        }
    }
}

impl NetActivity {
    fn now_ms(&self) -> u64 {
        self.started_at.elapsed().as_millis() as u64
    }

    fn begin(&self) {
        if self.in_flight.fetch_add(1, Ordering::SeqCst) == 0 {
            self.busy_since_ms.store(self.now_ms(), Ordering::SeqCst);
        }
    }

    fn end(&self) {
        self.in_flight.fetch_sub(1, Ordering::SeqCst);
    }

    /// How many "too many requests" answers the shared app has had. It only
    /// grows: compare it with an earlier reading to see a new one.
    pub fn shared_rate_limits(&self) -> u64 {
        self.shared_rate_limits.load(Ordering::SeqCst)
    }

    fn note_rate_limit(&self, source: ApiSource) {
        if source == ApiSource::Shared {
            self.shared_rate_limits.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Requests have been in flight continuously for at least `for_at_least`.
    pub fn busy(&self, for_at_least: Duration) -> bool {
        self.in_flight.load(Ordering::SeqCst) > 0
            && self
                .now_ms()
                .saturating_sub(self.busy_since_ms.load(Ordering::SeqCst))
                >= for_at_least.as_millis() as u64
    }
}

tokio::task_local! {
    static UNSEEN: ();
}

/// Runs requests nothing on screen waits for without showing them as
/// activity. Checking a grant in the background retries through rate
/// limits for as long as Spotify keeps refusing, and would otherwise hold
/// the "Waiting for Spotify" spinner up over an app that is ready to use.
pub async fn unseen<F: std::future::Future>(future: F) -> F::Output {
    UNSEEN.scope((), future).await
}

/// Decrements the in-flight count even if the request future is dropped.
struct ActivityGuard<'a>(&'a NetActivity);

impl<'a> ActivityGuard<'a> {
    /// Counts a request as activity, unless it runs [`unseen`].
    fn begin(activity: &'a NetActivity) -> Option<Self> {
        if UNSEEN.try_with(|_| ()).is_ok() {
            return None;
        }
        activity.begin();
        Some(Self(activity))
    }
}

impl Drop for ActivityGuard<'_> {
    fn drop(&mut self) {
        self.0.end();
    }
}

pub struct ApiClient {
    #[cfg(test)]
    base_url: Option<String>,
    http: Http,
    tokens: Mutex<Option<TokenProvider>>,
    limiter: Semaphore,
    background_limiter: Semaphore,
    queue_writes: tokio::sync::Mutex<()>,
    cooldown_until: tokio::sync::Mutex<Instant>,
    partner_cooldown_until: tokio::sync::Mutex<Instant>,
    search_limit: u32,
    artist_albums_limit: u32,
    source: ApiSource,
    activity: Arc<NetActivity>,
}

impl ApiClient {
    /// Give one authorized source independent foreground and background request budgets.
    pub fn new(
        http: impl Into<Http>,
        activity: Arc<NetActivity>,
        search_limit: u32,
        artist_albums_limit: u32,
        source: ApiSource,
    ) -> Self {
        Self {
            #[cfg(test)]
            base_url: None,
            http: http.into(),
            tokens: Mutex::new(None),
            limiter: Semaphore::new(MAX_IN_FLIGHT),
            background_limiter: Semaphore::new(MAX_BACKGROUND_IN_FLIGHT),
            queue_writes: tokio::sync::Mutex::new(()),
            cooldown_until: tokio::sync::Mutex::new(Instant::now()),
            partner_cooldown_until: tokio::sync::Mutex::new(Instant::now()),
            search_limit,
            artist_albums_limit,
            source,
            activity,
        }
    }

    pub fn set_token_provider(&self, provider: Option<TokenProvider>) {
        *self.tokens.lock().unwrap_or_else(|p| p.into_inner()) = provider;
    }

    /// A throttled shared app must not occupy the personal app's background slots.
    pub(crate) async fn background_permit(&self) -> Option<tokio::sync::SemaphorePermit<'_>> {
        self.background_limiter.acquire().await.ok()
    }

    /// The Home section's `sp_t` field, from an already verified Web API
    /// grant. This is never sent to the Web API under the playback identity.
    pub(crate) async fn home_context_token(&self) -> Result<String> {
        self.provider()?.access_token().await
    }

    /// A new authorization gets its own provider and request cooldown. An old
    /// request must never pick up a replacement account's credentials.
    pub fn for_authorization(&self, provider: TokenProvider) -> Self {
        let client = Self::new(
            self.http.clone(),
            self.activity.clone(),
            self.search_limit,
            self.artist_albums_limit,
            self.source,
        );
        client.set_token_provider(Some(provider));
        client
    }

    fn provider(&self) -> Result<TokenProvider> {
        self.tokens
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
            .ok_or(ApiError::NotSignedIn)
    }

    fn http_client(&self) -> Result<reqwest::Client> {
        self.http.client().map_err(ApiError::Network)
    }

    /// Pathfinder has a separate cooldown: a shared Web API throttle must not
    /// block it, and a prerelease refresh must not erase its own Retry-After.
    pub(crate) async fn partner_request(
        &self,
        bearer: &str,
        client_token: &str,
        query: &serde_json::Value,
    ) -> Result<serde_json::Value> {
        if *self.partner_cooldown_until.lock().await > Instant::now() {
            return Err(ApiError::RateLimited);
        }
        let endpoint = "https://api-partner.spotify.com/pathfinder/v2/query".to_string();
        #[cfg(test)]
        let endpoint = self
            .base_url
            .as_ref()
            .map(|base| format!("{base}/partner"))
            .unwrap_or(endpoint);
        let response = self
            .http_client()?
            .post(endpoint)
            .bearer_auth(bearer)
            .header("client-token", client_token)
            .json(query)
            .send()
            .await?;
        let status = response.status();
        if status == StatusCode::TOO_MANY_REQUESTS {
            let seconds = response
                .headers()
                .get(reqwest::header::RETRY_AFTER)
                .and_then(|value| value.to_str().ok())
                .and_then(|value| value.parse::<u64>().ok())
                .unwrap_or(1);
            let wait = Duration::from_secs(seconds).min(MAX_RETRY_AFTER);
            let mut cooldown = self.partner_cooldown_until.lock().await;
            *cooldown = (*cooldown).max(Instant::now() + wait);
            return Err(ApiError::RateLimited);
        }
        if !status.is_success() {
            return Err(ApiError::Status {
                status: status.as_u16(),
                message: "Spotify upcoming-album request failed".into(),
            });
        }
        response.json().await.map_err(ApiError::from)
    }

    /// Whether requests are waiting out a `Retry-After` from Spotify, their own
    /// or that of the token they need.
    pub async fn cooling_down(&self) -> bool {
        if *self.cooldown_until.lock().await > Instant::now() {
            return true;
        }
        match self.provider() {
            Ok(TokenProvider::Web(tokens)) => tokens.waiting_to_refresh().await,
            Err(_) => false,
        }
    }

    async fn wait_for_cooldown(&self) {
        loop {
            let until = *self.cooldown_until.lock().await;
            let Some(wait) = until.checked_duration_since(Instant::now()) else {
                return;
            };
            tokio::time::sleep(wait).await;
        }
    }

    pub(super) async fn extend_cooldown(&self, wait: Duration) {
        let mut until = self.cooldown_until.lock().await;
        *until = (*until).max(Instant::now() + wait);
    }

    // ---- transport -------------------------------------------------------

    async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<String> {
        self.send_body(method, path, query, body, None).await
    }

    async fn send_body(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&Value>,
        jpeg: Option<&str>,
    ) -> Result<String> {
        let url = if path.starts_with("http") {
            path.to_string()
        } else {
            #[cfg(test)]
            let base = self.base_url.as_deref().unwrap_or(BASE_URL);
            #[cfg(not(test))]
            let base = BASE_URL;
            format!("{base}{path}")
        };
        let provider = self.provider()?;
        let started = Instant::now();
        // This is one logical request even when it waits for another request
        // or for a Retry-After cooldown. Keep the interface's activity signal
        // alive for that whole wait, not only while bytes are on the wire.
        let _activity = ActivityGuard::begin(&self.activity);

        let mut attempt = 0;
        let mut token_waits = 0;
        let queue_write = method == Method::POST && path == "/me/player/queue";
        loop {
            let permit = self
                .limiter
                .acquire()
                .await
                .map_err(|_| ApiError::NotSignedIn)?;
            // After the permit: a 429 answered while this request queued has
            // extended the cooldown, and sending now would only earn another.
            self.wait_for_cooldown().await;
            let token = match provider.access_token().await {
                // The same policy as for a 429 to the request itself, but not
                // an attempt: nothing has been sent.
                Err(ApiError::RateLimited) if queue_write || token_waits < RATE_LIMIT_RETRIES => {
                    token_waits = u32::saturating_add(token_waits, 1);
                    drop(permit);
                    provider.wait_to_refresh().await;
                    continue;
                }
                token => token?,
            };
            attempt = u32::saturating_add(attempt, 1);
            let mut request = self
                .http
                .client()
                .map_err(ApiError::Network)?
                .request(method.clone(), &url)
                .bearer_auth(&token)
                .query(query);
            if let Some(jpeg) = jpeg {
                request = request
                    .header(reqwest::header::CONTENT_TYPE, "image/jpeg")
                    .body(jpeg.to_owned());
            } else if let Some(body) = body {
                request = request.json(body);
            } else if matches!(method, Method::PUT | Method::POST | Method::DELETE) {
                request = request.header(reqwest::header::CONTENT_LENGTH, "0");
            }
            let response = request.send().await?;
            let status = response.status();

            if status == StatusCode::UNAUTHORIZED && attempt == 1 {
                drop(permit);
                provider.invalidate(&token).await;
                continue;
            }
            if status == StatusCode::TOO_MANY_REQUESTS {
                let wait = response
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|value| value.to_str().ok())
                    .and_then(|value| value.parse::<u64>().ok())
                    .map_or(Duration::from_secs(1), Duration::from_secs);
                let text = response.text().await.unwrap_or_default();
                if is_quota_exhausted(&text) {
                    return Err(ApiError::QuotaExhausted);
                }
                // A rejected queue append is safe to retry. Keep its place
                // in the write lock and honor the full server-requested wait.
                // Other requests retain their existing bounded retry policy.
                let wait = if queue_write {
                    wait
                } else {
                    wait.min(MAX_RETRY_AFTER)
                };
                log::warn!("Spotify rate limit source={} wait={wait:?}", self.source);
                self.activity.note_rate_limit(self.source);
                log::info!(
                    "Spotify cooldown source={} duration_ms={}",
                    self.source,
                    wait.as_millis()
                );
                drop(permit);
                self.extend_cooldown(wait).await;
                if !queue_write && attempt > RATE_LIMIT_RETRIES {
                    return Err(ApiError::RateLimited);
                }
                continue;
            }
            if status.is_server_error() && method == Method::GET && attempt == 1 {
                drop(permit);
                tokio::time::sleep(Duration::from_millis(800)).await;
                continue;
            }
            let text = response.text().await?;
            log::debug!(
                "Spotify request source={} method={} path={} status={} duration_ms={}",
                self.source,
                method,
                logged_path(path),
                status.as_u16(),
                started.elapsed().as_millis()
            );
            if status.is_success() {
                return Ok(text);
            }
            let message = serde_json::from_str::<ApiErrorBody>(&text)
                .ok()
                .map(|body| body.error.message)
                .filter(|message| !message.is_empty())
                .unwrap_or_else(|| {
                    status
                        .canonical_reason()
                        .unwrap_or("request failed")
                        .to_string()
                });
            return Err(ApiError::Status {
                status: status.as_u16(),
                message,
            });
        }
    }

    async fn get<T: DeserializeOwned>(&self, path: &str, query: &[(&str, String)]) -> Result<T> {
        let text = self.send(Method::GET, path, query, None).await?;
        if text.trim().is_empty() {
            return serde_json::from_value(Value::Null)
                .map_err(|error| ApiError::Decode(error.to_string()));
        }
        serde_json::from_str(&text).map_err(|error| ApiError::Decode(error.to_string()))
    }

    async fn get_optional<T: DeserializeOwned>(
        &self,
        path: &str,
        query: &[(&str, String)],
    ) -> Result<Option<T>> {
        // Spotify answers 204 with no body when nothing is playing.
        let text = self.send(Method::GET, path, query, None).await?;
        if text.trim().is_empty() || text.trim() == "null" {
            return Ok(None);
        }
        serde_json::from_str(&text)
            .map(Some)
            .map_err(|error| ApiError::Decode(error.to_string()))
    }

    /// Performs a change. The status decides success; the body is only
    /// consulted where a caller needs something from it, because Spotify's
    /// replies to player commands are not reliably JSON and contain nothing
    /// this client uses. Treating an unparseable body as failure told people
    /// their music had not started while it was already playing.
    async fn write(
        &self,
        method: Method,
        path: &str,
        query: &[(&str, String)],
        body: Option<&Value>,
    ) -> Result<Option<Value>> {
        let text = self.send(method, path, query, body).await?;
        if text.trim().is_empty() {
            return Ok(None);
        }
        match serde_json::from_str(&text) {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                log::debug!(
                    "Spotify write source={} returned a non-JSON success body: {error}",
                    self.source
                );
                Ok(None)
            }
        }
    }

    // ---- identity and player ---------------------------------------------

    pub async fn me(&self) -> Result<User> {
        self.get("/me", &[]).await
    }

    pub async fn devices(&self) -> Result<Vec<Device>> {
        let list: DeviceList = self.get("/me/player/devices", &[]).await?;
        Ok(list.devices)
    }

    pub async fn playback_state(&self) -> Result<Option<PlaybackState>> {
        self.get_optional(
            "/me/player",
            &[("additional_types", "track,episode".to_string())],
        )
        .await
    }

    pub async fn queue(&self) -> Result<Queue> {
        self.get("/me/player/queue", &[]).await
    }

    pub async fn recently_played(
        &self,
        limit: u32,
        after: Option<&str>,
        before: Option<&str>,
    ) -> Result<CursorPage<PlayHistory>> {
        let mut query = vec![("limit", limit.to_string())];
        if let Some(after) = after {
            query.push(("after", after.to_string()));
        }
        if let Some(before) = before {
            query.push(("before", before.to_string()));
        }
        self.get("/me/player/recently-played", &query).await
    }

    fn device_query(device_id: Option<&str>) -> Vec<(&'static str, String)> {
        device_id
            .map(|id| vec![("device_id", id.to_string())])
            .unwrap_or_default()
    }

    pub async fn play(&self, device_id: Option<&str>, request: Option<&PlayRequest>) -> Result<()> {
        let body = request.map(PlayRequest::body);
        self.write(
            Method::PUT,
            "/me/player/play",
            &Self::device_query(device_id),
            body.as_ref(),
        )
        .await?;
        Ok(())
    }

    pub async fn pause(&self, device_id: Option<&str>) -> Result<()> {
        self.write(
            Method::PUT,
            "/me/player/pause",
            &Self::device_query(device_id),
            None,
        )
        .await?;
        Ok(())
    }

    pub async fn next(&self, device_id: Option<&str>) -> Result<()> {
        self.write(
            Method::POST,
            "/me/player/next",
            &Self::device_query(device_id),
            None,
        )
        .await?;
        Ok(())
    }

    pub async fn previous(&self, device_id: Option<&str>) -> Result<()> {
        self.write(
            Method::POST,
            "/me/player/previous",
            &Self::device_query(device_id),
            None,
        )
        .await?;
        Ok(())
    }

    pub async fn seek(&self, position_ms: u32, device_id: Option<&str>) -> Result<()> {
        let mut query = Self::device_query(device_id);
        query.push(("position_ms", position_ms.to_string()));
        self.write(Method::PUT, "/me/player/seek", &query, None)
            .await?;
        Ok(())
    }

    pub async fn set_volume(&self, percent: u8, device_id: Option<&str>) -> Result<()> {
        let mut query = Self::device_query(device_id);
        query.push(("volume_percent", percent.min(100).to_string()));
        self.write(Method::PUT, "/me/player/volume", &query, None)
            .await?;
        Ok(())
    }

    pub async fn set_shuffle(&self, state: bool, device_id: Option<&str>) -> Result<()> {
        let mut query = Self::device_query(device_id);
        query.push(("state", state.to_string()));
        self.write(Method::PUT, "/me/player/shuffle", &query, None)
            .await?;
        Ok(())
    }

    /// Turns shuffle on, then starts `request`. Shuffle applies to what is
    /// playing now, and a context that forbids it, as autoplay's does, gets
    /// a 403 "Restriction violated" until something replaces it (#1307,
    /// #1346): then the start goes first, and shuffle follows on the new one.
    /// A request Spotify plays as a URI list is also started first: doing so
    /// creates a new `spotify:webapi` context and resets shuffle to off.
    pub async fn shuffle_play(&self, device_id: Option<&str>, request: &PlayRequest) -> Result<()> {
        if request.starts_with_uris() {
            self.play(device_id, Some(request)).await?;
            // Playing is what was asked; an unshuffled start beats none.
            if let Err(error) = self.set_shuffle(true, device_id).await {
                log::warn!("Shuffle after starting failed: {error}");
            }
            return Ok(());
        }
        match self.set_shuffle(true, device_id).await {
            Err(ApiError::Status {
                status: 403,
                message,
            }) if message
                .to_ascii_lowercase()
                .contains("restriction violated") =>
            {
                self.play(device_id, Some(request)).await?;
                // Playing is what was asked; an unshuffled start beats none.
                if let Err(error) = self.set_shuffle(true, device_id).await {
                    log::warn!("Shuffle after starting failed: {error}");
                }
                Ok(())
            }
            shuffled => {
                shuffled?;
                self.play(device_id, Some(request)).await
            }
        }
    }

    /// `state` is `off`, `context`, or `track`.
    pub async fn set_repeat(&self, state: &str, device_id: Option<&str>) -> Result<()> {
        let mut query = Self::device_query(device_id);
        query.push(("state", state.to_string()));
        self.write(Method::PUT, "/me/player/repeat", &query, None)
            .await?;
        Ok(())
    }

    pub async fn transfer(&self, device_id: &str, play: bool) -> Result<()> {
        let body = json!({ "device_ids": [device_id], "play": play });
        self.write(Method::PUT, "/me/player", &[], Some(&body))
            .await?;
        Ok(())
    }

    pub async fn add_to_queue(&self, uri: &str, device_id: Option<&str>) -> Result<()> {
        let _write = self.queue_writes.lock().await;
        self.append_to_queue(uri, device_id).await
    }

    async fn append_to_queue(&self, uri: &str, device_id: Option<&str>) -> Result<()> {
        let mut query = Self::device_query(device_id);
        query.push(("uri", uri.to_string()));
        self.write(Method::POST, "/me/player/queue", &query, None)
            .await?;
        Ok(())
    }

    /// Spotify appends one song per request. Await each write to keep an
    /// album's order, including repeated tracks, and stop on the first error.
    pub async fn add_many_to_queue(
        &self,
        uris: &[String],
        device_id: Option<&str>,
    ) -> (usize, Result<()>) {
        let _write = self.queue_writes.lock().await;
        for (added, uri) in uris.iter().enumerate() {
            if let Err(error) = self.append_to_queue(uri, device_id).await {
                return (added, Err(error));
            }
        }
        (uris.len(), Ok(()))
    }

    // ---- playlists ---------------------------------------------------------

    pub async fn my_playlists(&self, offset: u32, limit: u32) -> Result<Page<Playlist>> {
        self.get(
            "/me/playlists",
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
    }

    pub async fn playlist(&self, id: &str) -> Result<Playlist> {
        self.get(&format!("/playlists/{id}"), &[]).await
    }

    /// A playlist's cover alone. The Web API composes the mosaic of a
    /// playlist without a cover of its own, which the session does not.
    pub async fn playlist_images(&self, id: &str) -> Result<Vec<Image>> {
        self.get::<PlaylistImages>(&format!("/playlists/{id}"), &[("fields", "images".into())])
            .await
            .map(|read| read.images.unwrap_or_default())
    }

    pub async fn playlist_items(
        &self,
        id: &str,
        offset: u32,
        limit: u32,
    ) -> Result<Page<PlaylistItem>> {
        self.get::<PositionedPage<PlaylistItem>>(
            &format!("/playlists/{id}/items"),
            &[
                ("limit", limit.to_string()),
                ("offset", offset.to_string()),
                ("additional_types", "track,episode".to_string()),
            ],
        )
        .await
        .map(Into::into)
    }

    /// Requested songs already present in a playlist.
    ///
    /// Spotify has no membership endpoint for playlists, so walk its pages
    /// until every requested URI has been found or the playlist ends.
    pub async fn playlist_duplicates(&self, id: &str, uris: &[String]) -> Result<Vec<String>> {
        let wanted: HashSet<&str> = uris.iter().map(String::as_str).collect();
        if wanted.is_empty() {
            return Ok(Vec::new());
        }
        let mut found = HashSet::new();
        let mut offset = 0;
        loop {
            let page = self.playlist_items(id, offset, 50).await?;
            for uri in page
                .items
                .iter()
                .filter_map(PlaylistItem::playable)
                .map(PlayableItem::uri)
            {
                if wanted.contains(uri) {
                    found.insert(uri.to_string());
                }
            }
            if found.len() == wanted.len() {
                break;
            }
            let Some(next) = page.next_offset() else {
                break;
            };
            offset = next;
        }
        Ok(uris
            .iter()
            .filter(|uri| found.contains(uri.as_str()))
            .cloned()
            .collect())
    }

    pub async fn create_playlist(
        &self,
        name: &str,
        public: bool,
        description: &str,
    ) -> Result<Playlist> {
        let body = json!({ "name": name, "public": public, "description": description });
        let value = self
            .write(Method::POST, "/me/playlists", &[], Some(&body))
            .await?
            .unwrap_or(Value::Null);
        serde_json::from_value(value).map_err(|error| ApiError::Decode(error.to_string()))
    }

    pub async fn upload_playlist_cover(&self, id: &str, encoded: &str) -> Result<()> {
        if encoded.is_empty() || encoded.len() > crate::playlist_cover::MAX_PAYLOAD {
            return Err(ApiError::Status {
                status: 413,
                message: "Choose a smaller image.".into(),
            });
        }
        self.send_body(
            Method::PUT,
            &format!("/playlists/{id}/images"),
            &[],
            None,
            Some(encoded),
        )
        .await?;
        Ok(())
    }

    pub async fn update_playlist(
        &self,
        id: &str,
        name: Option<&str>,
        description: Option<&str>,
        public: Option<bool>,
    ) -> Result<()> {
        let mut body = serde_json::Map::new();
        if let Some(name) = name {
            body.insert("name".into(), json!(name));
        }
        if let Some(description) = description {
            body.insert("description".into(), json!(description));
        }
        if let Some(public) = public {
            body.insert("public".into(), json!(public));
        }
        self.write(
            Method::PUT,
            &format!("/playlists/{id}"),
            &[],
            Some(&Value::Object(body)),
        )
        .await?;
        Ok(())
    }

    pub async fn add_playlist_items(
        &self,
        id: &str,
        uris: &[String],
        position: Option<u32>,
    ) -> Result<Option<String>> {
        let mut snapshot = None;
        let mut next_position = position;
        for items in uris.chunks(100) {
            let mut body = json!({ "uris": items });
            if let Some(position) = next_position {
                body["position"] = json!(position);
            }
            let value = self
                .write(
                    Method::POST,
                    &format!("/playlists/{id}/items"),
                    &[],
                    Some(&body),
                )
                .await?;
            snapshot = Self::snapshot(value);
            next_position =
                next_position.map(|position| position.saturating_add(items.len() as u32));
        }
        Ok(snapshot)
    }

    pub async fn remove_playlist_items(
        &self,
        id: &str,
        uris: &[String],
        snapshot_id: Option<&str>,
    ) -> Result<Option<String>> {
        let entries: Vec<Value> = uris.iter().map(|uri| json!({ "uri": uri })).collect();
        let mut body = json!({ "items": entries });
        if let Some(snapshot) = snapshot_id {
            body["snapshot_id"] = json!(snapshot);
        }
        let value = self
            .write(
                Method::DELETE,
                &format!("/playlists/{id}/items"),
                &[],
                Some(&body),
            )
            .await?;
        Ok(Self::snapshot(value))
    }

    /// Makes `moves` one after another, each on the snapshot the one before
    /// made, since its positions count the list as that one left it. The
    /// first refusal stops the rest; the moves before it stay made.
    pub async fn reorder_playlist(
        &self,
        id: &str,
        moves: &[RangeMove],
        snapshot_id: Option<&str>,
    ) -> Result<Option<String>> {
        let mut snapshot = snapshot_id.map(str::to_string);
        for moved in moves {
            let mut body = json!({
                "range_start": moved.start,
                "insert_before": moved.before,
                "range_length": moved.length,
            });
            if let Some(snapshot) = &snapshot {
                body["snapshot_id"] = json!(snapshot);
            }
            let value = self
                .write(
                    Method::PUT,
                    &format!("/playlists/{id}/items"),
                    &[],
                    Some(&body),
                )
                .await?;
            snapshot = Self::snapshot(value);
        }
        Ok(snapshot)
    }

    fn snapshot(value: Option<Value>) -> Option<String> {
        value
            .and_then(|value| serde_json::from_value::<SnapshotId>(value).ok())
            .and_then(|snapshot| snapshot.snapshot_id)
    }

    pub async fn follow_playlist(&self, id: &str) -> Result<()> {
        self.write(
            Method::PUT,
            "/me/library",
            &[("uris", format!("spotify:playlist:{id}"))],
            None,
        )
        .await?;
        Ok(())
    }

    pub async fn unfollow_playlist(&self, id: &str) -> Result<()> {
        self.write(
            Method::DELETE,
            "/me/library",
            &[("uris", format!("spotify:playlist:{id}"))],
            None,
        )
        .await?;
        Ok(())
    }

    // ---- library -----------------------------------------------------------

    pub async fn saved_tracks(&self, offset: u32, limit: u32) -> Result<Page<SavedTrack>> {
        self.get(
            "/me/tracks",
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
    }

    pub async fn saved_albums(&self, offset: u32, limit: u32) -> Result<Page<SavedAlbum>> {
        self.get(
            "/me/albums",
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
    }

    pub async fn followed_artists(
        &self,
        after: Option<&str>,
        limit: u32,
    ) -> Result<CursorPage<Artist>> {
        let mut query = vec![("type", "artist".to_string()), ("limit", limit.to_string())];
        if let Some(after) = after {
            query.push(("after", after.to_string()));
        }
        let followed: FollowedArtists = self.get("/me/following", &query).await?;
        Ok(followed.artists)
    }

    pub async fn saved_shows(&self, offset: u32, limit: u32) -> Result<Page<SavedShow>> {
        self.get(
            "/me/shows",
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
    }

    pub async fn saved_episodes(&self, offset: u32, limit: u32) -> Result<Page<SavedEpisode>> {
        self.get(
            "/me/episodes",
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
    }

    pub async fn top_tracks(
        &self,
        time_range: &str,
        limit: u32,
        offset: u32,
    ) -> Result<Page<Track>> {
        self.get(
            "/me/top/tracks",
            &[
                ("limit", limit.to_string()),
                ("offset", offset.to_string()),
                ("time_range", time_range.to_string()),
            ],
        )
        .await
    }

    pub async fn top_artists(&self, time_range: &str, limit: u32) -> Result<Page<Artist>> {
        self.get(
            "/me/top/artists",
            &[
                ("limit", limit.to_string()),
                ("time_range", time_range.to_string()),
            ],
        )
        .await
    }

    async fn library_write(&self, method: Method, uris: &[String], done: &mut usize) -> Result<()> {
        for batch in uris.chunks(LIBRARY_BATCH) {
            self.write(
                method.clone(),
                "/me/library",
                &[("uris", batch.join(","))],
                None,
            )
            .await?;
            *done += batch.len();
        }
        Ok(())
    }

    /// Saves tracks, albums, artists, shows, episodes, or playlists, in
    /// order. `done` counts the ones Spotify took, should a later batch fail.
    pub async fn save(&self, uris: &[String], done: &mut usize) -> Result<()> {
        self.library_write(Method::PUT, uris, done).await
    }

    pub async fn unsave(&self, uris: &[String], done: &mut usize) -> Result<()> {
        self.library_write(Method::DELETE, uris, done).await
    }

    /// Whether each URI is in the library, in the same order as `uris`.
    pub async fn contains(&self, uris: &[String]) -> Result<Vec<bool>> {
        self.get("/me/library/contains", &[("uris", uris.join(","))])
            .await
    }

    // ---- catalog -----------------------------------------------------------

    pub async fn search(&self, query: &str, types: &[&str]) -> Result<SearchResults> {
        self.search_page(query, types, 0).await
    }

    /// One page of search results. A personal app gets at most ten of each
    /// type per request; later ones come from `offset`.
    pub async fn search_page(
        &self,
        query: &str,
        types: &[&str],
        offset: u32,
    ) -> Result<SearchResults> {
        let mut params = vec![
            ("q", query.to_string()),
            ("type", types.join(",")),
            ("limit", self.search_limit.to_string()),
        ];
        if offset > 0 {
            params.push(("offset", offset.to_string()));
        }
        self.get("/search", &params).await
    }

    pub async fn artist(&self, id: &str) -> Result<Artist> {
        self.get(&format!("/artists/{id}"), &[]).await
    }

    pub async fn artist_top_tracks(&self, id: &str) -> Result<Vec<Track>> {
        self.get::<TopTracks>(&format!("/artists/{id}/top-tracks"), &[])
            .await
            .map(|top| top.tracks)
    }

    pub async fn artist_albums(
        &self,
        id: &str,
        include_groups: &str,
        offset: u32,
        limit: u32,
    ) -> Result<Page<Album>> {
        let limit = limit.min(self.artist_albums_limit);
        self.get(
            &format!("/artists/{id}/albums"),
            &[
                ("include_groups", include_groups.to_string()),
                ("limit", limit.to_string()),
                ("offset", offset.to_string()),
            ],
        )
        .await
    }

    pub async fn related_artists(&self, id: &str) -> Result<Vec<Artist>> {
        let related: RelatedArtists = self
            .get(&format!("/artists/{id}/related-artists"), &[])
            .await?;
        Ok(related.artists)
    }

    pub async fn album(&self, id: &str) -> Result<Album> {
        self.get(&format!("/albums/{id}"), &[]).await
    }

    pub async fn album_tracks(&self, id: &str, offset: u32, limit: u32) -> Result<Page<Track>> {
        self.get::<PositionedPage<Track>>(
            &format!("/albums/{id}/tracks"),
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
        .map(Into::into)
    }

    pub async fn show(&self, id: &str) -> Result<Show> {
        self.get(&format!("/shows/{id}"), &[]).await
    }

    pub async fn show_episodes(&self, id: &str, offset: u32, limit: u32) -> Result<Page<Episode>> {
        self.get(
            &format!("/shows/{id}/episodes"),
            &[("limit", limit.to_string()), ("offset", offset.to_string())],
        )
        .await
    }

    pub async fn track(&self, id: &str) -> Result<Track> {
        self.get(&format!("/tracks/{id}"), &[]).await
    }

    pub async fn episode(&self, id: &str) -> Result<Episode> {
        self.get(&format!("/episodes/{id}"), &[]).await
    }

    pub async fn recommendations(
        &self,
        seed_tracks: &[String],
        seed_artists: &[String],
        limit: u32,
    ) -> Result<Vec<Track>> {
        let mut query = vec![("limit", limit.to_string())];
        if !seed_tracks.is_empty() {
            query.push(("seed_tracks", seed_tracks.join(",")));
        }
        if !seed_artists.is_empty() {
            query.push(("seed_artists", seed_artists.join(",")));
        }
        let recommendations: Recommendations = self.get("/recommendations", &query).await?;
        Ok(recommendations.tracks)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An unrelated Pathfinder request can finish while another reply is slow.
    #[tokio::test]
    async fn partner_slow_request_does_not_hold_other_callers() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (arrived, observed) = tokio::sync::oneshot::channel();
        let (release, held) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (mut first, _) = listener.accept().await.unwrap();
            let mut bytes = [0u8; 4096];
            assert!(first.read(&mut bytes).await.unwrap() > 0);
            arrived.send(()).unwrap();
            let delayed = tokio::spawn(async move {
                held.await.unwrap();
                first.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}").await.unwrap();
            });
            let (mut second, _) = listener.accept().await.unwrap();
            assert!(second.read(&mut bytes).await.unwrap() > 0);
            second.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}").await.unwrap();
            delayed.await.unwrap();
        });
        let mut client = ApiClient::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
            20,
            50,
            ApiSource::Personal,
        );
        client.base_url = Some(format!("http://{address}"));
        let client = Arc::new(client);
        let first_client = Arc::clone(&client);
        let first = tokio::spawn(async move {
            first_client
                .partner_request("dummy", "dummy", &serde_json::json!({}))
                .await
        });
        observed.await.unwrap();
        let second = tokio::time::timeout(
            Duration::from_secs(1),
            client.partner_request("dummy", "dummy", &serde_json::json!({})),
        )
        .await;
        release.send(()).unwrap();
        assert!(first.await.unwrap().is_ok());
        if second.is_err() {
            server.abort();
        } else {
            server.await.unwrap();
        }
        assert!(
            second.is_ok(),
            "a slow network reply must not block another caller"
        );
        assert_eq!(second.unwrap().unwrap()["ok"], true);
    }

    /// Only the shared app's "too many requests" counts towards suggesting a
    /// personal app; the personal app's own limit says nothing about it.
    #[tokio::test]
    async fn only_the_shared_apps_rate_limits_are_counted() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for source in [ApiSource::Shared, ApiSource::Personal] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                for reply in [
                    "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 0\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    "HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}",
                ] {
                    let (mut socket, _) = listener.accept().await.unwrap();
                    let mut bytes = [0u8; 4096];
                    assert!(socket.read(&mut bytes).await.unwrap() > 0);
                    socket.write_all(reply.as_bytes()).await.unwrap();
                }
            });
            let http = crate::http::plain_builder().no_proxy().build().unwrap();
            let activity = Arc::new(NetActivity::default());
            let mut client = ApiClient::new(http.clone(), activity.clone(), 20, 50, source);
            client.base_url = Some(format!("http://{address}"));
            client.set_token_provider(Some(TokenProvider::Web(WebTokens::new(
                http,
                crate::auth::StoredToken {
                    access_token: "test-only".into(),
                    expires_at: u64::MAX,
                    ..Default::default()
                },
                crate::credentials::Store::in_memory(crate::paths::AppDirs {
                    config: std::env::temp_dir().join("unused-rate-limit-token/config"),
                    state: std::env::temp_dir().join("unused-rate-limit-token/state"),
                    cache: std::env::temp_dir().join("unused-rate-limit-token/cache"),
                })
                .lease(crate::credentials::Slot::Shared),
                source,
                Arc::new(|_| {}),
            ))));
            assert_eq!(activity.shared_rate_limits(), 0);
            client.me().await.unwrap();
            server.await.unwrap();
            assert_eq!(
                activity.shared_rate_limits(),
                u64::from(source == ApiSource::Shared),
                "{source}"
            );
        }
    }

    /// An extreme server header cannot turn a short recovery into a day-long wait.
    #[tokio::test]
    async fn partner_extreme_retry_after_is_bounded() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = [0u8; 4096];
            assert!(socket.read(&mut bytes).await.unwrap() > 0);
            socket.write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 86400\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
        });
        let mut client = ApiClient::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
            20,
            50,
            ApiSource::Personal,
        );
        client.base_url = Some(format!("http://{address}"));
        assert!(matches!(
            client
                .partner_request("dummy", "dummy", &serde_json::json!({}))
                .await,
            Err(ApiError::RateLimited)
        ));
        server.await.unwrap();
        let remaining = client
            .partner_cooldown_until
            .lock()
            .await
            .saturating_duration_since(Instant::now());
        assert!(
            remaining <= Duration::from_secs(30),
            "a header cannot exceed the 30-second recovery bound"
        );
        assert!(
            !remaining.is_zero(),
            "a bounded cooldown must still respect rate limiting"
        );
    }

    /// A reply from an older in-flight request cannot erase a longer wait.
    #[tokio::test]
    async fn partner_older_reply_keeps_a_later_cooldown() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let (arrived, observed) = tokio::sync::oneshot::channel();
        let (release, held) = tokio::sync::oneshot::channel();
        let server = tokio::spawn(async move {
            let (mut first, _) = listener.accept().await.unwrap();
            let mut bytes = [0u8; 4096];
            assert!(first.read(&mut bytes).await.unwrap() > 0);
            arrived.send(()).unwrap();
            let delayed = tokio::spawn(async move {
                held.await.unwrap();
                first.write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
            });
            let (mut second, _) = listener.accept().await.unwrap();
            assert!(second.read(&mut bytes).await.unwrap() > 0);
            second.write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 3\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
            delayed.await.unwrap();
        });
        let mut client = ApiClient::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
            20,
            50,
            ApiSource::Personal,
        );
        client.base_url = Some(format!("http://{address}"));
        let client = Arc::new(client);
        let first_client = Arc::clone(&client);
        let first = tokio::spawn(async move {
            first_client
                .partner_request("dummy", "dummy", &serde_json::json!({}))
                .await
        });
        observed.await.unwrap();
        let newer = tokio::time::timeout(
            Duration::from_secs(1),
            client.partner_request("dummy", "dummy", &serde_json::json!({})),
        )
        .await;
        release.send(()).unwrap();
        assert!(matches!(first.await.unwrap(), Err(ApiError::RateLimited)));
        if newer.is_err() {
            server.abort();
        } else {
            server.await.unwrap();
        }
        assert!(matches!(newer.unwrap(), Err(ApiError::RateLimited)));
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert!(
            matches!(
                client
                    .partner_request("dummy", "dummy", &serde_json::json!({}))
                    .await,
                Err(ApiError::RateLimited)
            ),
            "older reply must not shorten the newer three-second wait"
        );
    }

    #[tokio::test]
    async fn partner_retry_after_survives_refresh_and_is_separate_from_shared_cooldown() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut bytes = [0u8; 4096];
            let received = socket.read(&mut bytes).await.unwrap();
            assert!(received > 0);
            socket.write_all(b"HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await.unwrap();
            assert!(
                tokio::time::timeout(Duration::from_millis(150), listener.accept())
                    .await
                    .is_err(),
                "refresh must not send a request during the cooldown"
            );
            let (mut socket, _) = listener.accept().await.unwrap();
            let received = socket.read(&mut bytes).await.unwrap();
            assert!(received > 0);
            socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}").await.unwrap();
        });
        let mut client = ApiClient::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
            20,
            50,
            ApiSource::Personal,
        );
        client.base_url = Some(format!("http://{address}"));
        client.extend_cooldown(Duration::from_secs(60)).await;
        let query = serde_json::json!({});
        assert!(matches!(
            client.partner_request("dummy", "dummy", &query).await,
            Err(ApiError::RateLimited)
        ));
        assert!(matches!(
            client.partner_request("dummy", "dummy", &query).await,
            Err(ApiError::RateLimited)
        ));
        tokio::time::sleep(Duration::from_millis(1100)).await;
        assert_eq!(
            client
                .partner_request("dummy", "dummy", &query)
                .await
                .unwrap()["ok"],
            true
        );
        server.await.unwrap();
    }

    /// Exhausting Shared background slots leaves Personal and foreground capacity usable.
    #[tokio::test]
    async fn shared_background_work_cannot_starve_personal_or_foreground_work() {
        let shared = ApiClient::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
            20,
            50,
            ApiSource::Shared,
        );
        let personal = ApiClient::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
            10,
            10,
            ApiSource::Personal,
        );
        let mut held = Vec::new();
        for _ in 0..MAX_BACKGROUND_IN_FLIGHT {
            held.push(shared.background_permit().await.unwrap());
        }
        assert!(shared.background_limiter.try_acquire().is_err());
        assert!(personal.background_limiter.try_acquire().is_ok());
        assert!(
            shared.limiter.try_acquire().is_ok(),
            "foreground transport retains capacity"
        );
        drop(held.pop());
        assert!(
            shared.background_limiter.try_acquire().is_ok(),
            "cancelled work releases its slot"
        );
    }

    #[tokio::test]
    async fn revoked_provider_cannot_return_or_persist_its_token() {
        let root =
            std::env::temp_dir().join(format!("spotifast-revoked-provider-{}", std::process::id()));
        let store = crate::credentials::Store::in_memory(crate::paths::AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        });
        let slot = crate::credentials::Slot::Shared;
        let tokens = WebTokens::new(
            crate::http::plain_client(),
            crate::auth::StoredToken {
                client_id: "dummy-shared-client".into(),
                access_token: "dummy-access".into(),
                refresh_token: "dummy-refresh".into(),
                expires_at: u64::MAX,
                scope: String::new(),
            },
            store.lease(slot),
            ApiSource::Shared,
            std::sync::Arc::new(|_| {}),
        );
        // Verification can use a token in memory without persisting it yet.
        assert_eq!(tokens.access_token(None).await.unwrap(), "dummy-access");
        assert!(store.lease(slot).load().await.unwrap().grant.is_none());
        tokens.remember().await.unwrap();
        assert!(store.lease(slot).load().await.unwrap().grant.is_some());
        store.revoke_spotify().unwrap();
        store.lease(slot).delete().await.unwrap();
        assert!(matches!(
            tokens.access_token(None).await,
            Err(ApiError::SignInExpired { .. })
        ));
        assert_eq!(
            tokens.remember().await,
            Err(crate::credentials::Error::Stale)
        );
        assert!(store.lease(slot).load().await.unwrap().grant.is_none());
        let _ = std::fs::remove_dir_all(root);
    }

    /// A context that forbids shuffle refuses turning it on as a violated
    /// restriction (#1346), so Shuffle Play starts first and shuffles after.
    /// Any other refusal still stops it before it starts.
    #[tokio::test]
    async fn shuffle_play_starts_first_when_the_playing_context_forbids_shuffle() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        const OK: &str = "204 No Content";
        const VIOLATED: &str = "Player command failed: Restriction violated";
        const PREMIUM: &str = "Player command failed: Premium required";
        let cases: [(&'static [&'static str], &[&str], bool); 4] = [
            (&[OK, OK], &["shuffle", "play"], true),
            (&[VIOLATED, OK, OK], &["shuffle", "play", "shuffle"], true),
            // Shuffle refused again after the start: an unshuffled start beats none.
            (
                &[VIOLATED, OK, VIOLATED],
                &["shuffle", "play", "shuffle"],
                true,
            ),
            (&[PREMIUM], &["shuffle"], false),
        ];
        for (replies, expected, started) in cases {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let mut paths = Vec::new();
                for reply in replies {
                    let (mut socket, _) =
                        tokio::time::timeout(Duration::from_secs(5), listener.accept())
                            .await
                            .unwrap()
                            .unwrap();
                    let mut head = Vec::new();
                    while !head.ends_with(b"\r\n\r\n") {
                        head.push(socket.read_u8().await.unwrap());
                    }
                    let head = String::from_utf8(head).unwrap();
                    let length = head
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|length| length.trim().parse().ok())
                        })
                        .unwrap_or(0);
                    socket.read_exact(&mut vec![0; length]).await.unwrap();
                    let path = head.split(' ').nth(1).unwrap().split('?').next().unwrap();
                    paths.push(path.trim_start_matches("/me/player/").to_string());
                    let response = if *reply == OK {
                        format!("HTTP/1.1 {OK}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    } else {
                        let body = format!(r#"{{"error":{{"status":403,"message":"{reply}"}}}}"#);
                        format!(
                            "HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    };
                    socket.write_all(response.as_bytes()).await.unwrap();
                }
                paths
            });
            let client = client_with_token(Some(format!("http://{address}")), "test-only");
            let result = client
                .shuffle_play(
                    Some("soloist"),
                    &PlayRequest::context("spotify:playlist:p1"),
                )
                .await;
            assert_eq!(result.is_ok(), started, "{replies:?}: {result:?}");
            assert_eq!(server.await.unwrap(), expected, "{replies:?}");
        }
    }

    /// Requests Spotify plays as a URI list, whether a plain list or a lone
    /// track or episode context, create a new `spotify:webapi` context and
    /// reset shuffle to off. They must play first and then enable shuffle.
    /// Context plays still enable shuffle before they start.
    #[tokio::test]
    async fn shuffle_play_starts_uri_lists_before_enabling_shuffle() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        const OK: &str = "204 No Content";
        const FAILED: &str = "Player command failed: Premium required";
        let cases = [
            // Plain list, keeping its chosen starting song.
            (
                PlayRequest::tracks(vec!["spotify:track:a".into(), "spotify:track:b".into()])
                    .starting_at_index(1),
                &["play", "shuffle"][..],
                &[true, true][..],
                &[
                    r#""uris":["spotify:track:a","spotify:track:b"]"#,
                    r#""offset":{"position":1}"#,
                ][..],
                true,
            ),
            // A lone track or episode context is sent as a URI list too.
            (
                PlayRequest::context("spotify:track:a"),
                &["play", "shuffle"][..],
                &[true, true][..],
                &[r#""uris":["spotify:track:a"]"#][..],
                true,
            ),
            (
                PlayRequest::context("spotify:episode:e"),
                &["play", "shuffle"][..],
                &[true, true][..],
                &[r#""uris":["spotify:episode:e"]"#][..],
                true,
            ),
            // Context plays keep shuffle before play.
            (
                PlayRequest::context("spotify:playlist:p1"),
                &["shuffle", "play"][..],
                &[true, true][..],
                &[r#""context_uri":"spotify:playlist:p1""#][..],
                true,
            ),
            // A failed play propagates and does not try to shuffle.
            (
                PlayRequest::tracks(vec!["spotify:track:a".into()]),
                &["play"][..],
                &[false][..],
                &[r#""uris":["spotify:track:a"]"#][..],
                false,
            ),
            // Playing is what was asked; a failed shuffle after starting it
            // leaves the list playing in order.
            (
                PlayRequest::tracks(vec!["spotify:track:a".into()]),
                &["play", "shuffle"][..],
                &[true, false][..],
                &[r#""uris":["spotify:track:a"]"#][..],
                true,
            ),
        ];
        for (request, expected, replies, body_parts, succeeds) in cases {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let server = tokio::spawn(async move {
                let mut paths = Vec::new();
                let mut targets = Vec::new();
                let mut play_body = String::new();
                for &ok in replies {
                    let (mut socket, _) =
                        tokio::time::timeout(Duration::from_secs(5), listener.accept())
                            .await
                            .unwrap()
                            .unwrap();
                    let mut head = Vec::new();
                    while !head.ends_with(b"\r\n\r\n") {
                        head.push(socket.read_u8().await.unwrap());
                    }
                    let head = String::from_utf8(head).unwrap();
                    let length = head
                        .lines()
                        .find_map(|line| {
                            line.to_ascii_lowercase()
                                .strip_prefix("content-length:")
                                .and_then(|length| length.trim().parse().ok())
                        })
                        .unwrap_or(0);
                    let mut body = vec![0; length];
                    socket.read_exact(&mut body).await.unwrap();
                    let target = head.split(' ').nth(1).unwrap().to_string();
                    let path = target
                        .split('?')
                        .next()
                        .unwrap()
                        .trim_start_matches("/me/player/")
                        .to_string();
                    if path == "play" {
                        play_body = String::from_utf8(body).unwrap();
                    }
                    paths.push(path);
                    targets.push(target);
                    let response = if ok {
                        format!("HTTP/1.1 {OK}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                    } else {
                        let body = format!(r#"{{"error":{{"status":403,"message":"{FAILED}"}}}}"#);
                        format!(
                            "HTTP/1.1 403 Forbidden\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                            body.len()
                        )
                    };
                    socket.write_all(response.as_bytes()).await.unwrap();
                }
                assert!(
                    tokio::time::timeout(Duration::from_millis(50), listener.accept())
                        .await
                        .is_err(),
                    "unexpected extra request"
                );
                (paths, targets, play_body)
            });
            let client = client_with_token(Some(format!("http://{address}")), "test-only");
            let result = client.shuffle_play(Some("soloist"), &request).await;
            assert_eq!(result.is_ok(), succeeds, "{request:?}: {result:?}");
            if !succeeds {
                assert!(
                    matches!(&result, Err(ApiError::Status { status: 403, .. })),
                    "{result:?}"
                );
            }
            let (paths, targets, play_body) = server.await.unwrap();
            assert_eq!(paths, expected, "{request:?}");
            for part in body_parts {
                assert!(play_body.contains(part), "{play_body}");
            }
            for target in &targets {
                assert!(target.contains("device_id=soloist"), "{target}");
            }
            for target in targets
                .iter()
                .filter(|target| target.starts_with("/me/player/shuffle"))
            {
                assert!(target.contains("state=true"), "{target}");
            }
        }
    }

    fn client_with_token(base_url: Option<String>, access_token: &str) -> ApiClient {
        let http = crate::http::plain_builder().no_proxy().build().unwrap();
        let mut client = ApiClient::new(
            http.clone(),
            Arc::new(NetActivity::default()),
            20,
            50,
            ApiSource::Shared,
        );
        client.base_url = base_url;
        client.set_token_provider(Some(TokenProvider::Web(WebTokens::new(
            http,
            crate::auth::StoredToken {
                access_token: access_token.into(),
                expires_at: u64::MAX,
                ..Default::default()
            },
            crate::credentials::Store::in_memory(crate::paths::AppDirs {
                config: std::env::temp_dir().join("unused-client-token/config"),
                state: std::env::temp_dir().join("unused-client-token/state"),
                cache: std::env::temp_dir().join("unused-client-token/cache"),
            })
            .lease(crate::credentials::Slot::Shared),
            ApiSource::Shared,
            Arc::new(|_| {}),
        ))));
        client
    }

    #[tokio::test]
    async fn playlist_add_splits_large_batches_without_changing_track_order() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(async move {
            for (batch, expected_count, expected_position) in [(0, 100, 10), (1, 1, 110)] {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut received = Vec::new();
                let mut buffer = [0; 4096];
                let body_start = loop {
                    let count = socket.read(&mut buffer).await.unwrap();
                    assert!(count > 0);
                    received.extend_from_slice(&buffer[..count]);
                    if let Some(end) = received.windows(4).position(|part| part == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&received[..end]).to_lowercase();
                        let length: usize = headers
                            .lines()
                            .find_map(|line| line.strip_prefix("content-length: "))
                            .unwrap()
                            .parse()
                            .unwrap();
                        if received.len() >= end + 4 + length {
                            break end + 4;
                        }
                    }
                };
                let headers_end = body_start - 4;
                let headers = String::from_utf8_lossy(&received[..headers_end]);
                assert!(headers.starts_with("POST /playlists/playlist/items "));
                let body: serde_json::Value =
                    serde_json::from_slice(&received[body_start..]).unwrap();
                let uris = body["uris"].as_array().unwrap();
                assert_eq!(body["position"].as_u64(), Some(expected_position));
                let expected_uris: Vec<_> = (batch * 100..batch * 100 + expected_count)
                    .map(|index| serde_json::Value::String(format!("spotify:track:{index}")))
                    .collect();
                assert_eq!(uris, &expected_uris);
                let response = format!("{{\"snapshot_id\":\"snapshot-{batch}\"}}");
                socket
                    .write_all(
                        format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                            response.len(),
                            response
                        )
                        .as_bytes(),
                    )
                    .await
                    .unwrap();
            }
        });
        let client = client_with_token(Some(format!("http://{address}")), "test-only");
        let uris: Vec<_> = (0..101)
            .map(|index| format!("spotify:track:{index}"))
            .collect();

        assert_eq!(
            client
                .add_playlist_items("playlist", &uris, Some(10))
                .await
                .unwrap(),
            Some("snapshot-1".into())
        );
        server.await.unwrap();
    }

    /// Answers one request with each of `statuses`, in turn, and returns
    /// the request lines it got.
    async fn answer_with(
        listener: tokio::net::TcpListener,
        statuses: &'static [&'static str],
    ) -> Vec<String> {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        let mut lines = Vec::new();
        for status in statuses {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut received = Vec::new();
            let mut buffer = [0; 4096];
            loop {
                let count = socket.read(&mut buffer).await.unwrap();
                assert!(count > 0);
                received.extend_from_slice(&buffer[..count]);
                let Some(end) = received.windows(4).position(|part| part == b"\r\n\r\n") else {
                    continue;
                };
                let headers = String::from_utf8_lossy(&received[..end]).to_lowercase();
                let length: usize = headers
                    .lines()
                    .find_map(|line| line.strip_prefix("content-length: "))
                    .map_or(0, |length| length.parse().unwrap());
                if received.len() >= end + 4 + length {
                    break;
                }
            }
            let text = String::from_utf8_lossy(&received);
            lines.push(text.lines().next().unwrap().to_string());
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 {status}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
        }
        lines
    }

    /// Spotify takes a limited number of songs in one library change, so a
    /// large album is saved in several, in order. One that fails part way
    /// says so and tells how many songs are in.
    #[tokio::test]
    async fn a_large_save_goes_in_batches_and_tells_how_far_it_got() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(answer_with(listener, &["200 OK", "400 Bad Request"]));
        let client = client_with_token(Some(format!("http://{address}")), "test-only");
        let uris: Vec<_> = (0..90)
            .map(|index| format!("spotify:track:{index}"))
            .collect();

        let mut done = 0;
        assert!(client.save(&uris, &mut done).await.is_err());
        assert_eq!(done, 40);

        let lines = server.await.unwrap();
        for (line, batch) in lines.iter().zip(uris.chunks(40)) {
            assert!(line.starts_with("PUT /me/library?uris="), "{line}");
            let line = line.replace("%3A", ":").replace("%2C", ",");
            assert!(line.contains(&format!("={} ", batch.join(","))), "{line}");
        }
    }

    /// A large album added to a playlist goes in several requests too, and a
    /// later one that fails is not taken for success.
    #[tokio::test]
    async fn a_playlist_add_that_fails_part_way_is_an_error() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let server = tokio::spawn(answer_with(listener, &["200 OK", "400 Bad Request"]));
        let client = client_with_token(Some(format!("http://{address}")), "test-only");
        let uris: Vec<_> = (0..101)
            .map(|index| format!("spotify:track:{index}"))
            .collect();

        assert!(
            client
                .add_playlist_items("playlist", &uris, None)
                .await
                .is_err()
        );
        assert_eq!(server.await.unwrap().len(), 2);
    }

    #[tokio::test]
    async fn a_request_queued_for_a_permit_waits_out_a_cooldown_set_meanwhile() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = Arc::new(client_with_token(
            Some(format!("http://{}", listener.local_addr().unwrap())),
            "test-only",
        ));
        let permits = client
            .limiter
            .acquire_many(MAX_IN_FLIGHT as u32)
            .await
            .unwrap();
        let queued = tokio::spawn({
            let client = Arc::clone(&client);
            async move { client.send(Method::GET, "/ping", &[], None).await }
        });
        tokio::time::sleep(Duration::from_millis(50)).await;
        client.extend_cooldown(Duration::from_millis(400)).await;
        let cooldown_started = Instant::now();
        drop(permits);
        let (mut socket, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
            .await
            .unwrap()
            .unwrap();
        assert!(cooldown_started.elapsed() >= Duration::from_millis(350));
        let mut request = Vec::new();
        while !request.ends_with(b"\r\n\r\n") {
            request.push(socket.read_u8().await.unwrap());
        }
        socket
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{}")
            .await
            .unwrap();
        assert_eq!(queued.await.unwrap().unwrap(), "{}");
    }

    #[tokio::test]
    async fn a_rejection_of_a_token_already_replaced_reuses_the_new_one() {
        let client = client_with_token(None, "dummy-access");
        let TokenProvider::Web(tokens) = client.provider().unwrap();
        // A refresh would fail here: the grant is a placeholder.
        assert_eq!(
            tokens.access_token(Some("dummy-stale")).await.unwrap(),
            "dummy-access"
        );
    }

    /// A grant whose refresh ends in a network error, without leaving the test.
    fn unrefreshable(expires_at: u64) -> Arc<WebTokens> {
        WebTokens::new(
            crate::http::Http::unavailable("tried to refresh".into()),
            crate::auth::StoredToken {
                access_token: "dummy-access".into(),
                expires_at,
                ..Default::default()
            },
            crate::credentials::Store::in_memory(crate::paths::AppDirs {
                config: std::env::temp_dir().join("unused-refresh-wait/config"),
                state: std::env::temp_dir().join("unused-refresh-wait/state"),
                cache: std::env::temp_dir().join("unused-refresh-wait/cache"),
            })
            .lease(crate::credentials::Slot::Shared),
            ApiSource::Shared,
            Arc::new(|_| {}),
        )
    }

    /// Every request asks for a token, so without the wait each one would send
    /// another refresh while Spotify is asking for fewer.
    #[tokio::test]
    async fn a_rate_limited_refresh_waits_before_it_is_tried_again() {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let (closing, expired) = (unrefreshable(now + 60), unrefreshable(now - 1));
        for tokens in [&closing, &expired] {
            assert!(matches!(
                tokens.access_token(None).await,
                Err(ApiError::Network(_))
            ));
            *tokens.refresh_after.lock().await = Instant::now() + Duration::from_secs(60);
        }
        // The playlist list goes to the playback session while this is true.
        let client = client_with_token(None, "unused");
        client.set_token_provider(Some(TokenProvider::Web(closing.clone())));
        assert!(!client.cooling_down().await);
        client.set_token_provider(Some(TokenProvider::Web(expired.clone())));
        assert!(client.cooling_down().await);

        // The current token serves until it runs out or is refused.
        assert_eq!(closing.access_token(None).await.unwrap(), "dummy-access");
        for (tokens, rejected) in [(&closing, Some("dummy-access")), (&expired, None)] {
            assert!(matches!(
                tokens.access_token(rejected).await,
                Err(ApiError::RateLimited)
            ));
        }
        *expired.refresh_after.lock().await = Instant::now();
        assert!(!client.cooling_down().await);
        assert!(matches!(
            expired.access_token(None).await,
            Err(ApiError::Network(_))
        ));
    }

    /// A song added to the queue then waits for the token instead of being
    /// dropped, and the refused token is not sent again.
    #[tokio::test]
    async fn a_queued_song_waits_out_a_rate_limited_refresh() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        async fn answer(listener: &tokio::net::TcpListener, status: &str) -> String {
            let (mut socket, _) = tokio::time::timeout(Duration::from_secs(5), listener.accept())
                .await
                .unwrap()
                .unwrap();
            let mut request = Vec::new();
            while !request.ends_with(b"\r\n\r\n") {
                request.push(socket.read_u8().await.unwrap());
            }
            socket
                .write_all(
                    format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
                        .as_bytes(),
                )
                .await
                .unwrap();
            String::from_utf8(request).unwrap()
        }

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let client = client_with_token(Some(format!("http://{address}")), "unused");
        let tokens = unrefreshable(0);
        client.set_token_provider(Some(TokenProvider::Web(tokens.clone())));
        *tokens.refresh_after.lock().await = Instant::now() + Duration::from_secs(1);
        let queued =
            tokio::spawn(
                async move { client.add_to_queue("spotify:track:a", Some("phone")).await },
            );
        // It waits first for an expired token, then for a refused one.
        for (token, status) in [
            ("dummy-refused", "401 Unauthorized"),
            ("dummy-fresh", "204 No Content"),
        ] {
            assert!(
                tokio::time::timeout(Duration::from_millis(300), listener.accept())
                    .await
                    .is_err(),
                "nothing is sent while the refresh waits"
            );
            // Stands in for the refresh, which would go to Spotify.
            {
                let mut stored = tokens.token.lock().await;
                stored.access_token = token.into();
                stored.expires_at = u64::MAX;
            }
            *tokens.refresh_after.lock().await = Instant::now() + Duration::from_secs(2);
            let request = answer(&listener, status).await;
            assert!(request.contains(&format!("Bearer {token}")), "{request}");
        }
        queued.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn queue_batch_preserves_order_and_duplicates_and_stops_on_failure() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        for (fail, rate_limit) in [(false, false), (true, false), (false, true)] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let first_request = Arc::new(tokio::sync::Notify::new());
            let notify = Arc::clone(&first_request);
            let server = tokio::spawn(async move {
                let mut paths = Vec::new();
                let mut cooldown_started: Option<Instant> = None;
                for index in 0..if fail {
                    2
                } else if rate_limit {
                    8
                } else {
                    4
                } {
                    let (mut socket, _) =
                        tokio::time::timeout(Duration::from_secs(5), listener.accept())
                            .await
                            .unwrap()
                            .unwrap();
                    if index == 2 && rate_limit {
                        assert!(cooldown_started.unwrap().elapsed() >= Duration::from_secs(1));
                    }
                    let mut request = Vec::new();
                    while !request.ends_with(b"\r\n\r\n") {
                        request.push(socket.read_u8().await.unwrap());
                        assert!(request.len() < 8192);
                    }
                    paths.push(
                        String::from_utf8(request)
                            .unwrap()
                            .lines()
                            .next()
                            .unwrap()
                            .to_string(),
                    );
                    if index == 0 {
                        notify.notify_one();
                    }
                    assert!(
                        tokio::time::timeout(Duration::from_millis(10), listener.accept())
                            .await
                            .is_err(),
                        "the next append must wait for this response"
                    );
                    let limited = rate_limit && (1..=4).contains(&index);
                    let status = if limited {
                        "429 Too Many Requests"
                    } else if fail && index == 1 {
                        "403 Forbidden"
                    } else {
                        "204 No Content"
                    };
                    let retry_after = if limited && index == 1 { 1 } else { 0 };
                    cooldown_started = Some(Instant::now());
                    socket.write_all(format!("HTTP/1.1 {status}\r\nRetry-After: {retry_after}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").as_bytes()).await.unwrap();
                }
                paths
            });
            let http = crate::http::plain_builder().no_proxy().build().unwrap();
            let mut client = ApiClient::new(
                http.clone(),
                Arc::new(NetActivity::default()),
                20,
                50,
                ApiSource::Shared,
            );
            client.base_url = Some(format!("http://{address}"));
            client.set_token_provider(Some(TokenProvider::Web(WebTokens::new(
                http,
                crate::auth::StoredToken {
                    access_token: "test-only".into(),
                    expires_at: u64::MAX,
                    ..Default::default()
                },
                crate::credentials::Store::in_memory(crate::paths::AppDirs {
                    config: std::env::temp_dir().join("unused-queue-token/config"),
                    state: std::env::temp_dir().join("unused-queue-token/state"),
                    cache: std::env::temp_dir().join("unused-queue-token/cache"),
                })
                .lease(crate::credentials::Slot::Shared),
                ApiSource::Shared,
                Arc::new(|_| {}),
            ))));
            let mut uris = vec![
                "spotify:track:a".into(),
                "spotify:track:b".into(),
                "spotify:track:a".into(),
            ];
            let (added, result) = if fail {
                client.add_many_to_queue(&uris, Some("phone")).await
            } else {
                let (album, later_song) =
                    tokio::join!(client.add_many_to_queue(&uris, Some("phone")), async {
                        first_request.notified().await;
                        client
                            .add_to_queue("spotify:track:later", Some("phone"))
                            .await
                    });
                later_song.unwrap();
                uris.push("spotify:track:later".into());
                album
            };
            assert_eq!(result.is_err(), fail);
            assert_eq!(added, if fail { 1 } else { 3 });
            if fail {
                assert_eq!(result.unwrap_err().status(), Some(403));
            }
            let paths = server.await.unwrap();
            if rate_limit {
                // Only the rejected song is retried, even beyond the normal
                // request retry budget. The later single still follows the album.
                uris.splice(1..1, std::iter::repeat_n("spotify:track:b".into(), 4));
            }
            assert_eq!(paths.len(), if fail { 2 } else { uris.len() });
            for (path, expected) in paths.iter().zip(uris) {
                assert!(path.starts_with("POST /me/player/queue?"));
                let url = reqwest::Url::parse(&format!(
                    "http://test{}",
                    path.split_whitespace().nth(1).unwrap()
                ))
                .unwrap();
                let query: std::collections::HashMap<_, _> = url.query_pairs().collect();
                assert_eq!(query["uri"], expected);
                assert_eq!(query["device_id"], "phone");
            }
        }
    }

    #[tokio::test]
    async fn cover_upload_sends_raw_base64_jpeg_and_reports_spotify_errors() {
        use std::io::{Read, Write};
        for status in [202, 403, 413] {
            let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
            let address = listener.local_addr().unwrap();
            let server = std::thread::spawn(move || {
                let (mut socket, _) = listener.accept().unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(5)))
                    .unwrap();
                let mut received = Vec::new();
                let mut buffer = [0; 1024];
                loop {
                    let count = socket.read(&mut buffer).unwrap();
                    assert!(count > 0);
                    received.extend_from_slice(&buffer[..count]);
                    if let Some(end) = received.windows(4).position(|part| part == b"\r\n\r\n") {
                        let headers = String::from_utf8_lossy(&received[..end]).to_lowercase();
                        let length: usize = headers
                            .lines()
                            .find_map(|line| line.strip_prefix("content-length: "))
                            .unwrap()
                            .parse()
                            .unwrap();
                        if received.len() >= end + 4 + length {
                            break;
                        }
                    }
                }
                write!(
                    socket,
                    "HTTP/1.1 {status} Test\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                )
                .unwrap();
                received
            });
            let http = crate::http::plain_client();
            let mut client = ApiClient::new(
                http.clone(),
                Arc::new(NetActivity::default()),
                20,
                50,
                ApiSource::Shared,
            );
            client.base_url = Some(format!("http://{address}"));
            client.set_token_provider(Some(TokenProvider::Web(WebTokens::new(
                http,
                crate::auth::StoredToken {
                    access_token: "test-only".into(),
                    expires_at: u64::MAX,
                    ..Default::default()
                },
                crate::credentials::Store::in_memory(crate::paths::AppDirs {
                    config: std::env::temp_dir().join("unused-cover-token/config"),
                    state: std::env::temp_dir().join("unused-cover-token/state"),
                    cache: std::env::temp_dir().join("unused-cover-token/cache"),
                })
                .lease(crate::credentials::Slot::Shared),
                ApiSource::Shared,
                Arc::new(|_| {}),
            ))));
            let result = client
                .upload_playlist_cover("test-playlist", "/9j/test")
                .await;
            if status == 202 {
                assert!(result.is_ok());
            } else {
                assert_eq!(result.unwrap_err().status(), Some(status));
            }
            let received = String::from_utf8(server.join().unwrap()).unwrap();
            assert!(received.starts_with("PUT /playlists/test-playlist/images HTTP/1.1"));
            assert!(received.to_lowercase().contains("content-type: image/jpeg"));
            assert_eq!(received.split("\r\n\r\n").nth(1), Some("/9j/test"));
        }
    }

    #[test]
    fn a_playlist_cover_read_takes_a_missing_cover_as_none() {
        let read = |json: &str| {
            serde_json::from_str::<PlaylistImages>(json)
                .unwrap()
                .images
                .unwrap_or_default()
        };
        assert!(read(r#"{"images":null}"#).is_empty());
        assert!(read("{}").is_empty());
        let images =
            read(r#"{"images":[{"url":"https://mosaic.scdn.co/640/x","width":640,"height":640}]}"#);
        assert_eq!(images[0].url, "https://mosaic.scdn.co/640/x");
    }

    #[tokio::test]
    async fn oversized_cover_is_rejected_before_authentication_or_network() {
        let client = ApiClient::new(
            crate::http::plain_client(),
            Arc::new(NetActivity::default()),
            20,
            50,
            ApiSource::Shared,
        );
        let result = client
            .upload_playlist_cover("test", &"x".repeat(crate::playlist_cover::MAX_PAYLOAD + 1))
            .await;
        assert_eq!(result.unwrap_err().status(), Some(413));
    }

    #[test]
    fn play_request_body_shapes() {
        let context = PlayRequest::context("spotify:album:x").starting_at_uri("spotify:track:y");
        assert_eq!(
            context.body(),
            json!({ "context_uri": "spotify:album:x", "offset": { "uri": "spotify:track:y" } })
        );
        let tracks = PlayRequest::tracks(vec!["spotify:track:a".into()]).starting_at_index(0);
        assert_eq!(
            tracks.body(),
            json!({ "uris": ["spotify:track:a"], "offset": { "position": 0 } })
        );
        // A lone track or episode as a context is sent as the only uri.
        let mut song = PlayRequest::context("spotify:track:t").starting_at_uri("spotify:track:t");
        song.position_ms = 5_000;
        assert_eq!(
            song.body(),
            json!({ "uris": ["spotify:track:t"], "position_ms": 5_000 })
        );
        assert_eq!(
            PlayRequest::context("spotify:episode:e").body(),
            json!({ "uris": ["spotify:episode:e"] })
        );
        // A resume whose song moved past the one-song context plays that song.
        let mut resumed =
            PlayRequest::context("spotify:track:a").starting_at_uri("spotify:track:b");
        resumed.position_ms = 42_000;
        assert_eq!(
            resumed.body(),
            json!({ "uris": ["spotify:track:b"], "position_ms": 42_000 })
        );
    }

    #[test]
    fn quota_exhaustion_is_distinct_from_an_ordinary_rate_limit() {
        assert!(is_quota_exhausted(
            r#"{"error":{"status":429,"reason":"QUOTA_EXCEEDED"}}"#
        ));
        assert!(!is_quota_exhausted(
            r#"{"error":{"status":429,"message":"Too many requests"}}"#
        ));
    }

    #[test]
    fn logged_path_drops_the_host_and_query() {
        assert_eq!(logged_path("/me/playlists"), "/me/playlists");
        assert_eq!(
            logged_path("https://api.spotify.com/v1/me/playlists?offset=50&limit=50"),
            "/me/playlists"
        );
        assert_eq!(logged_path("/search?q=secret&type=track"), "/search");
    }

    /// A background check of a grant is not activity the interface shows;
    /// any other request is, and stops being once it ends.
    #[tokio::test]
    async fn unseen_requests_are_not_activity() {
        let activity = NetActivity::default();
        let seen = ActivityGuard::begin(&activity);
        assert!(seen.is_some());
        assert!(activity.busy(Duration::ZERO));
        drop(seen);
        assert!(!activity.busy(Duration::ZERO));
        let hidden = unseen(async { ActivityGuard::begin(&activity).is_none() }).await;
        assert!(hidden);
        assert!(!activity.busy(Duration::ZERO));
    }

    #[tokio::test]
    async fn cooldown_state_is_owned_by_one_session() {
        let activity = Arc::new(NetActivity::default());
        let shared = ApiClient::new(
            crate::http::plain_client(),
            activity.clone(),
            20,
            50,
            ApiSource::Shared,
        );
        let personal = ApiClient::new(
            crate::http::plain_client(),
            activity,
            10,
            10,
            ApiSource::Personal,
        );
        shared.extend_cooldown(Duration::from_secs(10)).await;
        assert!(*shared.cooldown_until.lock().await > Instant::now());
        assert!(*personal.cooldown_until.lock().await <= Instant::now());
    }

    /// #646: the range moves of one drag reach Spotify one after another,
    /// each on the snapshot the one before made, and a refusal stops the
    /// rest rather than sending them against a list they no longer fit.
    #[tokio::test]
    async fn range_moves_follow_each_other_on_their_snapshots() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        async fn answer(
            listener: &tokio::net::TcpListener,
            status: &str,
            body: &str,
        ) -> (String, Value) {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                head.push(socket.read_u8().await.unwrap());
            }
            let head = String::from_utf8(head).unwrap();
            let length = head
                .lines()
                .find_map(|line| {
                    let (name, value) = line.split_once(':')?;
                    name.eq_ignore_ascii_case("content-length")
                        .then(|| value.trim().parse::<usize>().unwrap())
                })
                .unwrap();
            let mut request = vec![0; length];
            socket.read_exact(&mut request).await.unwrap();
            socket
                .write_all(
                    format!(
                        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    )
                    .as_bytes(),
                )
                .await
                .unwrap();
            let line = head.lines().next().unwrap().to_string();
            (line, serde_json::from_slice(&request).unwrap())
        }
        let moves = [
            RangeMove {
                start: 3,
                length: 1,
                before: 6,
            },
            RangeMove {
                start: 1,
                length: 2,
                before: 5,
            },
        ];

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = client_with_token(
            Some(format!("http://{}", listener.local_addr().unwrap())),
            "test-only",
        );
        let server = tokio::spawn(async move {
            let first = answer(&listener, "200 OK", r#"{"snapshot_id":"after-first"}"#).await;
            let second = answer(&listener, "200 OK", r#"{"snapshot_id":"after-second"}"#).await;
            (first, second)
        });
        let result = client.reorder_playlist("pl1", &moves, Some("before")).await;
        assert_eq!(result.unwrap().as_deref(), Some("after-second"));
        let ((first_line, first), (second_line, second)) = server.await.unwrap();
        assert!(
            first_line.starts_with("PUT /playlists/pl1/items "),
            "{first_line}"
        );
        assert!(
            second_line.starts_with("PUT /playlists/pl1/items "),
            "{second_line}"
        );
        assert_eq!(
            first,
            json!({ "range_start": 3, "range_length": 1, "insert_before": 6, "snapshot_id": "before" })
        );
        assert_eq!(
            second,
            json!({ "range_start": 1, "range_length": 2, "insert_before": 5, "snapshot_id": "after-first" })
        );

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let client = client_with_token(
            Some(format!("http://{}", listener.local_addr().unwrap())),
            "test-only",
        );
        let server = tokio::spawn(async move {
            answer(
                &listener,
                "403 Forbidden",
                r#"{"error":{"status":403,"message":"Forbidden"}}"#,
            )
            .await;
            // Nothing else may arrive after the refusal.
            tokio::time::timeout(Duration::from_millis(300), listener.accept())
                .await
                .is_err()
        });
        assert!(client.reorder_playlist("pl1", &moves, None).await.is_err());
        assert!(server.await.unwrap(), "a move was sent after a refusal");
    }
}
