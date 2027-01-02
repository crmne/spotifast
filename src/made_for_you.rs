//! Spotify's personalized Home shelves, Made for you and Your top mixes, read
//! with the existing playback session.
//!
//! The private Pathfinder contract follows Psst's homeSection integration
//! (jpochyla/psst#745). It can change independently of the public Web API.
//! This reader never retries a refusal through a different grant. The backend
//! may separately try a shared-search fallback for Made for you; Your top
//! mixes has none.

use std::collections::HashSet;
use std::future::Future;
use std::time::{Duration, Instant};

use librespot_core::Session;
use serde::Deserialize;
use tokio::sync::Mutex;

use crate::api::ApiError;
use crate::api::models::{Image, Owner, Playlist};
use crate::http::Http;
use crate::i18n::Locale;

const ENDPOINT: &str = "https://api-partner.spotify.com/pathfinder/v2/query";
const MADE_FOR_YOU: &str = "spotify:section:0JQ5DAUnp4wcj0bCb3wh3S";
const TOP_MIXES: &str = "spotify:section:0JQ5DAnM3wGh0gz1MXnu89";
const QUERY_HASH: &str = "eb3fba2d388cf4fc4d696b1757a58584e9538a3b515ea742e9cc9465807340be";
// Spotify DJ is a special context that librespot cannot play as a playlist.
pub(crate) const UNSUPPORTED_DJ_URI: &str = "spotify:playlist:37i9dQZF1EYkqdzj48dyYq";
const CACHE_AGE: Duration = Duration::from_secs(600);
const LOAD_TIMEOUT: Duration = Duration::from_secs(60);
const PAGE_SIZE: usize = 20;
const MAX_PAGES: usize = 10;

/// One account's in-memory shelves and service cooldown. Holding the lock
/// across a read also combines concurrent refreshes into one cached result.
pub struct MadeForYou {
    state: Mutex<State>,
    http: Http,
}

/// The account's personalized Home shelves from one read.
#[derive(Clone, Debug)]
pub struct Shelves {
    pub made_for_you: Vec<Playlist>,
    pub top_mixes: Result<Vec<Playlist>, ApiError>,
}

#[derive(Default)]
struct State {
    account: String,
    locale: Locale,
    cached: Option<(Instant, Shelves)>,
    cooldown: Option<(Instant, Duration)>,
}

impl State {
    /// Returns fresh shelves only for the same account and language and a
    /// nonforced read.
    fn cached(&self, account: &str, locale: Locale, force: bool) -> Option<Shelves> {
        self.cached.as_ref().and_then(|(at, shelves)| {
            (self.account == account && self.locale == locale && !force && at.elapsed() < CACHE_AGE)
                .then(|| shelves.clone())
        })
    }

    /// Reports whether Spotify's last Retry-After interval is still active.
    fn cooling_down(&self) -> bool {
        self.cooldown
            .is_some_and(|(at, duration)| at.elapsed() < duration)
    }
}

#[derive(Debug)]
enum SectionError {
    RateLimited(Duration),
    Failed(ApiError),
}

impl From<ApiError> for SectionError {
    fn from(error: ApiError) -> Self {
        Self::Failed(error)
    }
}

impl SectionError {
    fn wait(&self) -> Option<Duration> {
        match self {
            Self::RateLimited(wait) => Some(*wait),
            Self::Failed(_) => None,
        }
    }

    fn into_api(self) -> ApiError {
        match self {
            Self::RateLimited(_) => ApiError::RateLimited,
            Self::Failed(error) => error,
        }
    }
}

struct Request<'a> {
    client: &'a reqwest::Client,
    token: &'a str,
    client_token: &'a str,
    country: &'a str,
    timezone: &'a str,
    context_token: &'a str,
    /// Spotify writes the shelves' titles and descriptions in this language.
    locale: Locale,
}

impl MadeForYou {
    /// Creates an empty per-account Home shelf cache using the app's HTTP client.
    pub fn new(http: Http) -> Self {
        Self {
            state: Mutex::new(State::default()),
            http,
        }
    }

    /// Returns the account's cached shelves or coalesces one bounded refresh.
    pub async fn load<F, Fut>(
        &self,
        session: &Session,
        locale: Locale,
        force: bool,
        context_token: F,
    ) -> Result<Shelves, ApiError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<String, ApiError>>,
    {
        let mut state = self.state.lock().await;
        let account = session.username();
        if let Some(cached) = state.cached(&account, locale, force) {
            return Ok(cached);
        }
        if state.account != account {
            state.account = account;
            state.cached = None;
            state.cooldown = None;
        }
        if state.cooling_down() {
            return Err(ApiError::RateLimited);
        }

        // Keep the lock across the entire read so concurrent refreshes share
        // one answer, but do not let slow token resolution or ten slow pages
        // block later requests indefinitely.
        tokio::time::timeout(
            LOAD_TIMEOUT,
            self.fetch(session, locale, context_token, &mut state),
        )
        .await
        .map_err(|_| ApiError::Network("Made for you took too long to load. Try again.".into()))?
    }

    /// Resolves both tokens and reads both sections under the caller's lock.
    async fn fetch<F, Fut>(
        &self,
        session: &Session,
        locale: Locale,
        context_token: F,
        state: &mut State,
    ) -> Result<Shelves, ApiError>
    where
        F: FnOnce() -> Fut,
        Fut: Future<Output = Result<String, ApiError>>,
    {
        let context_token = context_token().await?;
        let client = self.http.client().map_err(ApiError::Network)?;
        let token = session
            .login5()
            .auth_token()
            .await
            .map_err(|_| session_error())?;
        let client_token = session
            .spclient()
            .client_token()
            .await
            .map_err(|_| session_error())?;
        let timezone = jiff::tz::TimeZone::system();
        let country = session.country();
        let request = Request {
            client: &client,
            token: &token.access_token,
            client_token: &client_token,
            country: &country,
            timezone: timezone.iana_name().unwrap_or("UTC"),
            context_token: &context_token,
            locale,
        };
        let (made_for_you, top_mixes) = tokio::join!(
            read_section(&request, MADE_FOR_YOU),
            read_section(&request, TOP_MIXES)
        );
        if let Some(wait) = longest_wait([&made_for_you, &top_mixes]) {
            state.cooldown = Some((Instant::now(), wait));
            log::warn!(
                "Spotify rate limit source=session-home wait={}s",
                wait.as_secs()
            );
        }
        let shelves = Shelves {
            made_for_you: made_for_you.map_err(SectionError::into_api)?,
            top_mixes: top_mixes.map_err(SectionError::into_api),
        };
        state.locale = locale;
        state.cached = Some((Instant::now(), shelves.clone()));
        log::debug!("Spotify route operation=MadeForYou source=session");
        Ok(shelves)
    }
}

/// The longest wait Spotify asked of either section. Both come from one
/// service, so it pauses both.
fn longest_wait(results: [&Result<Vec<Playlist>, SectionError>; 2]) -> Option<Duration> {
    results
        .into_iter()
        .filter_map(|result| result.as_ref().err().and_then(SectionError::wait))
        .max()
}

/// Reads every page of one Home section, in Spotify's order.
async fn read_section(request: &Request<'_>, section: &str) -> Result<Vec<Playlist>, SectionError> {
    let mut playlists = Vec::new();
    let mut seen = HashSet::new();
    for page in 0..MAX_PAGES {
        let offset = page * PAGE_SIZE;
        let response = page_request(request, section, offset)
            .send()
            .await
            .map_err(|error| ApiError::Network(error.without_url().to_string()))?;
        let status = response.status();
        if status == reqwest::StatusCode::TOO_MANY_REQUESTS {
            return Err(SectionError::RateLimited(
                librespot_core::http_client::HttpClient::get_retry_after(response.headers())
                    .unwrap_or(Duration::from_secs(30)),
            ));
        }
        if !status.is_success() {
            return Err(ApiError::Status {
                status: status.as_u16(),
                message: "Spotify couldn't load Made for you through the playback session. Try again later.".into(),
            }
            .into());
        }
        let body = response
            .json::<serde_json::Value>()
            .await
            .map_err(|_| response_error())?;
        let page = parse_page(body)?;
        let more = page.more(offset);
        let page_has_playlists = !page.playlists.is_empty();
        let added = page.playlists.into_iter().fold(0, |count, playlist| {
            if seen.insert(playlist.id.clone()) {
                playlists.push(playlist);
                count + 1
            } else {
                count
            }
        });
        if !more {
            return Ok(playlists);
        }
        // A repeated or malformed page must not silently replace a
        // complete shelf with a prefix, or spin forever.
        if added == 0 && page_has_playlists {
            return Err(response_error().into());
        }
    }
    Err(response_error().into())
}

/// One page's request. The query carries no language, so the header names the
/// one Spotify should write titles and descriptions in.
fn page_request(request: &Request<'_>, section: &str, offset: usize) -> reqwest::RequestBuilder {
    request
        .client
        .post(ENDPOINT)
        .bearer_auth(request.token)
        .header("client-token", request.client_token)
        .header(reqwest::header::ACCEPT_LANGUAGE, request.locale.tag())
        .json(&query(
            section,
            request.country,
            request.timezone,
            request.context_token,
            offset,
        ))
}

/// Hides playback authentication details from the user-facing failure.
fn session_error() -> ApiError {
    ApiError::Network("Couldn't authorize the playback session for Made for you. Try again.".into())
}

/// Reports a missing or incompatible private Home response.
fn response_error() -> ApiError {
    ApiError::Decode("Made for you is unavailable in Spotify's response. Try again later.".into())
}

/// Builds one page of Spotify's persisted Home section query.
fn query(
    section: &str,
    country: &str,
    timezone: &str,
    context_token: &str,
    offset: usize,
) -> serde_json::Value {
    serde_json::json!({
        "operationName": "homeSection",
        "variables": {
            "uri": section,
            "country": country,
            "timeZone": timezone,
            "sp_t": context_token,
            "sectionItemsLimit": PAGE_SIZE,
            "sectionItemsOffset": offset
        },
        "extensions": {"persistedQuery": {"version": 1, "sha256Hash": QUERY_HASH}}
    })
}

struct ShelfPage {
    playlists: Vec<Playlist>,
    count: usize,
    total: Option<usize>,
}

impl ShelfPage {
    /// Uses raw card counts so skipped card types do not truncate paging.
    fn more(&self, offset: usize) -> bool {
        self.count > 0
            && self.total.map_or(self.count == PAGE_SIZE, |total| {
                offset.saturating_add(self.count) < total
            })
    }
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct SectionItems {
    items: Vec<serde_json::Value>,
    total_count: Option<usize>,
}

/// Preserve Spotify's order and localized titles. Unknown card types are
/// skipped; duplicate IDs are removed, never duplicate display names.
fn parse_page(body: serde_json::Value) -> Result<ShelfPage, ApiError> {
    if body.get("errors").is_some_and(|errors| {
        !errors.is_null() && errors.as_array().is_none_or(|errors| !errors.is_empty())
    }) {
        return Err(response_error());
    }
    let sections = body
        .pointer("/data/homeSections/sections")
        .and_then(|sections| sections.as_array())
        .ok_or_else(response_error)?;
    if sections.is_empty() {
        return Err(response_error());
    }
    let mut playlists = Vec::new();
    let mut count = 0;
    let mut total = Some(0usize);
    for section in sections {
        let items: SectionItems = serde_json::from_value(
            section
                .get("sectionItems")
                .cloned()
                .ok_or_else(response_error)?,
        )
        .map_err(|_| response_error())?;
        count += items.items.len();
        total = total.and_then(|sum| items.total_count.map(|section_count| sum + section_count));
        for item in &items.items {
            let Some(data) = item.pointer("/content/data") else {
                continue;
            };
            if data.get("__typename").and_then(|value| value.as_str()) != Some("Playlist") {
                continue;
            }
            let Some(uri) = data.get("uri").and_then(|value| value.as_str()) else {
                continue;
            };
            if uri == UNSUPPORTED_DJ_URI {
                continue;
            }
            let Some(id) = uri
                .strip_prefix("spotify:playlist:")
                .filter(|id| id.len() == 22 && id.bytes().all(|byte| byte.is_ascii_alphanumeric()))
            else {
                continue;
            };
            let Some(name) = data.get("name").and_then(|value| value.as_str()) else {
                continue;
            };
            let images = data
                .pointer("/images/items")
                .and_then(|items| items.as_array())
                .into_iter()
                .flatten()
                .filter_map(|image| image.get("sources").and_then(|sources| sources.as_array()))
                .flatten()
                .filter_map(|source| serde_json::from_value::<Image>(source.clone()).ok())
                .filter(|image| image.url.starts_with("https://"))
                .collect();
            let owner = data.pointer("/ownerV2/data");
            let owner_uri = owner
                .and_then(|owner| owner.get("uri"))
                .and_then(|uri| uri.as_str());
            playlists.push(Playlist {
                id: id.into(),
                uri: uri.into(),
                name: name.into(),
                description: data
                    .get("description")
                    .and_then(|value| value.as_str())
                    .map(str::to_owned),
                images,
                owner: Owner {
                    id: owner_uri
                        .and_then(|uri| uri.strip_prefix("spotify:user:"))
                        .map(str::to_owned),
                    uri: owner_uri.map(str::to_owned),
                    display_name: owner
                        .and_then(|owner| owner.get("name"))
                        .and_then(|name| name.as_str())
                        .map(str::to_owned),
                },
                ..Default::default()
            });
        }
    }
    Ok(ShelfPage {
        playlists,
        count,
        total,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// Wraps card data in the minimal Home response used by parser tests.
    fn shelf(items: serde_json::Value) -> serde_json::Value {
        json!({"data":{"homeSections":{"sections":[{"sectionItems":{"items":items}}]}}})
    }

    /// Keeps localized and account-specific cards without English name filters.
    #[test]
    fn reads_personalized_cards_without_english_name_or_owner_filters() {
        let result = parse_page(shelf(json!([
            {"content":{"data":{"__typename":"Playlist","uri":"spotify:playlist:1234567890123456789012","name":"Découvertes de la semaine","ownerV2":{"data":{"uri":"spotify:user:spotify","name":"Spotify"}},"images":{"items":[{"sources":[{"url":"https://i.scdn.co/image/a","width":300}]}]}}}},
            {"content":{"data":{"__typename":"Playlist","uri":"spotify:playlist:2234567890123456789012","name":"Your evening mix"}}},
            {"content":{"data":{"__typename":"NotFound"}}},
            {"content":null}
        ]))).unwrap();
        assert_eq!(result.playlists.len(), 2);
        assert_eq!(result.playlists[0].name, "Découvertes de la semaine");
        assert_eq!(result.playlists[0].images[0].width, Some(300));
        assert_eq!(result.playlists[0].owner.id.as_deref(), Some("spotify"));
        assert_eq!(result.playlists[1].name, "Your evening mix");
        assert_eq!(result.count, 4);
    }

    /// Distinguishes a refused or absent Home section from an empty shelf.
    #[test]
    fn graphql_errors_and_missing_sections_are_not_empty_successes() {
        assert!(parse_page(json!({"errors":[{"message":"refused"}]})).is_err());
        assert!(parse_page(json!({"data":null})).is_err());
        assert!(parse_page(json!({"data":{"homeSections":{"sections":[]}}})).is_err());
        assert!(parse_page(shelf(json!([]))).unwrap().playlists.is_empty());
    }

    /// Keeps the order Spotify supplies when a response contains several sections.
    #[test]
    fn preserves_playlist_order_across_home_sections() {
        let result = parse_page(json!({"data":{"homeSections":{"sections":[
            {"sectionItems":{"items":[{"content":{"data":{"__typename":"Playlist","uri":"spotify:playlist:1234567890123456789012","name":"First"}}}]}},
            {"sectionItems":{"items":[{"content":{"data":{"__typename":"Playlist","uri":"spotify:playlist:2234567890123456789012","name":"Second"}}}]}}
        ]}}})).unwrap();
        assert_eq!(result.count, 2);
        assert_eq!(
            result
                .playlists
                .iter()
                .map(|playlist| playlist.name.as_str())
                .collect::<Vec<_>>(),
            ["First", "Second"]
        );
    }

    /// Rejects unplayable identifiers and card variants the parser does not know.
    #[test]
    fn invalid_playlist_uris_and_unknown_cards_are_skipped() {
        let result = parse_page(shelf(json!([
            {"content":{"data":{"__typename":"Playlist","uri":"https://example.com","name":"wrong"}}},
            {"content":{"data":{"__typename":"Playlist","uri":"spotify:playlist:bad","name":"wrong"}}},
            {"content":{"data":{"__typename":"FutureCard","uri":"spotify:playlist:1234567890123456789012","name":"unknown"}}}
        ]))).unwrap();
        assert!(result.playlists.is_empty());
    }

    /// Excludes the DJ context by URI while retaining ordinary DJ-named lists.
    #[test]
    fn unsupported_dj_context_is_omitted_without_hiding_dj_named_playlists() {
        let result = parse_page(shelf(json!([
            {"content":{"data":{"__typename":"Playlist","uri":UNSUPPORTED_DJ_URI,"name":"DJ"}}},
            {"content":{"data":{"__typename":"Playlist","uri":"spotify:playlist:1234567890123456789012","name":"DJ Mix"}}}
        ]))).unwrap();
        assert_eq!(result.count, 2);
        assert_eq!(result.playlists.len(), 1);
        assert_eq!(result.playlists[0].name, "DJ Mix");
    }

    /// Stops paging according to the response's raw item count and total.
    #[test]
    fn paging_uses_raw_card_counts_and_stops_on_empty_pages() {
        let mut page = ShelfPage {
            playlists: vec![],
            count: 20,
            total: None,
        };
        assert!(page.more(0));
        page.total = Some(20);
        assert!(!page.more(0));
        page.total = Some(30);
        assert!(page.more(0));
        page.count = 10;
        assert!(!page.more(20));
        page.count = 0;
        assert!(!page.more(0));
    }

    /// Prevents one account or a manual refresh from reusing stale cached cards.
    #[test]
    fn cache_is_scoped_to_account_and_manual_refresh_respects_cooldown() {
        let state = State {
            account: "alice".into(),
            locale: Locale::Spanish,
            cached: Some((
                Instant::now(),
                Shelves {
                    made_for_you: vec![],
                    top_mixes: Ok(vec![]),
                },
            )),
            cooldown: Some((Instant::now(), Duration::from_secs(120))),
        };
        assert!(state.cached("alice", Locale::Spanish, false).is_some());
        assert!(state.cached("alice", Locale::English, false).is_none());
        assert!(state.cached("bob", Locale::Spanish, false).is_none());
        assert!(state.cached("alice", Locale::Spanish, true).is_none());
        assert!(state.cooling_down());
    }

    /// Sends the verified Web API context token in the Home query variables.
    #[test]
    fn query_uses_the_verified_grant_for_spotify_home_context() {
        let query = query(MADE_FOR_YOU, "CA", "America/Toronto", "personal-grant", 20);
        assert_eq!(query["variables"]["sectionItemsOffset"], 20);
        assert_eq!(query["variables"]["uri"], MADE_FOR_YOU);
        assert_eq!(query["variables"]["sp_t"], "personal-grant");
    }

    /// Asks Spotify to write the shelves in the app's language.
    #[test]
    fn request_names_the_app_language() {
        let request = Request {
            client: &Http::default().client().unwrap(),
            token: "token",
            client_token: "client",
            country: "ES",
            timezone: "Europe/Madrid",
            context_token: "grant",
            locale: Locale::Spanish,
        };
        let built = page_request(&request, TOP_MIXES, 0).build().unwrap();
        assert_eq!(built.headers()["accept-language"], "es");
    }

    /// Asks for Your top mixes with the same persisted query as Made for you.
    #[test]
    fn top_mixes_differ_from_made_for_you_only_by_section() {
        let made_for_you = query(MADE_FOR_YOU, "NL", "Europe/Amsterdam", "grant", 0);
        let mut top_mixes = query(TOP_MIXES, "NL", "Europe/Amsterdam", "grant", 0);
        assert_eq!(top_mixes["variables"]["uri"], TOP_MIXES);
        top_mixes["variables"]["uri"] = MADE_FOR_YOU.into();
        assert_eq!(top_mixes, made_for_you);
    }

    /// A wait Spotify asks of either section pauses both, for the longer time.
    #[test]
    fn a_rate_limit_on_either_section_pauses_both() {
        let read = Ok(vec![]);
        let short = Err(SectionError::RateLimited(Duration::from_secs(5)));
        let long = Err(SectionError::RateLimited(Duration::from_secs(40)));
        let failed = Err(SectionError::Failed(response_error()));
        assert_eq!(longest_wait([&read, &failed]), None);
        assert_eq!(longest_wait([&read, &short]), Some(Duration::from_secs(5)));
        assert_eq!(longest_wait([&long, &short]), Some(Duration::from_secs(40)));
        assert!(matches!(
            SectionError::RateLimited(Duration::ZERO).into_api(),
            ApiError::RateLimited
        ));
    }
}
