//! What a song samples, what samples it and its covers, from Spotify, and
//! the people behind it, from MusicBrainz. Never audio.
//!
//! A lookup happens only for a view the listener opened. Spotify's lists show
//! as soon as they are read; the contributors, which Spotify does not list
//! with them, fill in behind.
use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::sync::Arc;
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use tokio::sync::{Mutex, Semaphore};
use tokio::time::Instant;

use crate::api::models::Track;
use crate::http::Http;
use crate::model::{Action, Loadable};

pub mod images;
pub mod spotify;

const ROOT: &str = "https://musicbrainz.org/ws/2/";
/// A search for a song on many compilations lists every one of them, about
/// 10 KB for each result.
const MAX_BODY: usize = 4 * 1024 * 1024;
/// The most MusicBrainz answers with at once.
const PAGE: usize = 100;
const CACHE_LIFETIME: Duration = Duration::from_secs(3600);
/// MusicBrainz allows one request a second.
const SPACING: Duration = Duration::from_millis(1100);
/// MusicBrainz turns away about a request in four when it is busy and asks
/// for another try a second later, often several times running, so a refusal
/// is no failure until it has gone on for a while.
const TRIES: usize = 6;
const LONGEST_RETRY: Duration = Duration::from_secs(3);
/// How long a request is tried again for. Under load MusicBrainz can take
/// most of a minute to refuse a few, and the view must not load that long.
const PATIENCE: Duration = Duration::from_secs(20);

/// The song a view is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub uri: String,
    pub title: String,
    /// Every credited artist, as the song shows them.
    pub artist: String,
    /// The first credited artist, which is what a search can match: a
    /// joined "A, B" is rarely how MusicBrainz credits a collaboration.
    first_artist: String,
    duration_ms: u32,
    isrc: Option<String>,
    pub cover: Option<String>,
}

impl Query {
    pub fn from_track(track: &Track) -> Option<Self> {
        if track.is_local || !track.uri.starts_with("spotify:track:") {
            return None;
        }
        Some(Self {
            uri: track.uri.clone(),
            title: track.name.clone(),
            artist: track.artist_names(),
            first_artist: track
                .artists
                .first()
                .map(|artist| artist.name.clone())
                .unwrap_or_default(),
            duration_ms: track.duration_ms,
            isrc: track.external_ids.isrc.clone(),
            cover: track
                .album
                .as_ref()
                .and_then(|album| crate::api::models::pick_image(&album.images, 300))
                .map(str::to_owned),
        })
    }

    /// Whether both ask about the same song, whatever is known of its cover.
    pub fn is(&self, other: &Self) -> bool {
        self.uri == other.uri
    }
}

/// A song in one of the lists, or a sampled recording Spotify may not have.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Related {
    /// Its URI in the list.
    pub id: String,
    pub title: String,
    pub artist: String,
    pub cover: Option<String>,
    pub year: Option<String>,
    /// The Spotify song it is, whose own samples can be explored.
    pub song: Option<Query>,
    /// Whether the account may play that song.
    pub playable: bool,
    /// Played or sung again, rather than taken from the recording.
    pub interpolation: bool,
    /// The part used, such as the hook or the drums, as Spotify names it.
    pub part: Option<String>,
    /// Where the sample starts, in seconds.
    pub starts: Option<u32>,
}

impl Related {
    pub fn spotify_query(&self) -> String {
        format!(
            "track:\"{}\" artist:\"{}\"",
            self.title.replace('"', " "),
            self.artist.replace('"', " ")
        )
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct List {
    pub rows: Vec<Related>,
    /// How many Spotify lists, of which `rows` may be only the first.
    pub total: usize,
    /// Some of it could not be read, but may be another time.
    pub unread: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Connections {
    pub links: spotify::Links,
    pub credits: Loadable<Credits>,
}

impl Connections {
    pub fn has_links(&self) -> bool {
        self.links.lists().iter().any(|list| !list.rows.is_empty())
    }

    /// Whether everything was read, so the answer can be kept.
    pub fn is_whole(&self) -> bool {
        !self.links.incomplete() && matches!(self.credits, Loadable::Loaded(_))
    }
}

/// The people behind a song.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Credits {
    /// The MusicBrainz recording they are listed on, or `None` when it has
    /// no recording with the song's title and artist.
    pub recording: Option<String>,
    pub contributors: Vec<Contributor>,
}

impl Credits {
    pub fn source_url(&self) -> Option<String> {
        self.recording
            .as_ref()
            .map(|id| format!("https://musicbrainz.org/recording/{id}"))
    }
}

/// A MusicBrainz recording that may be the song.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Recording {
    id: String,
    title: String,
    artist: String,
    disambiguation: String,
    duration_ms: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Contributor {
    pub id: String,
    pub name: String,
    pub roles: Vec<String>,
}

impl Contributor {
    pub fn source_url(&self) -> String {
        format!("https://musicbrainz.org/artist/{}", self.id)
    }
}

#[derive(Clone, Debug)]
pub struct View {
    pub request: u64,
    pub query: Query,
    /// The songs explored before this one, most recent last.
    pub history: Vec<Query>,
    pub result: Loadable<Connections>,
    /// Portraits by contributor: absent until visible, then pending or
    /// unavailable, or an attributed image.
    pub pictures: HashMap<String, Option<images::Picture>>,
    /// The contributor whose Spotify page is being looked up.
    pub opening: Option<String>,
    /// Lists that could not all be read are being asked for again.
    pub rereading: bool,
    /// Whether the lists still need the playback session.
    pub session: SessionNeed,
}

/// Where a view stands with the playback session its lists come over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionNeed {
    /// It was there when the lists were asked for, or is not needed.
    #[default]
    None,
    /// The lists were asked for without one, to be asked for again once there
    /// is one.
    Missing,
    /// It is connecting, and the lists are asked for when it has.
    Awaited,
}

impl View {
    pub fn request_picture(&mut self, request: u64, artist: &str) -> bool {
        if request != self.request
            || self.pictures.contains_key(artist)
            || self.contributor(artist).is_none()
        {
            return false;
        }
        self.pictures.insert(artist.to_owned(), None);
        true
    }

    pub fn receive_picture(
        &mut self,
        request: u64,
        artist: &str,
        picture: Option<images::Picture>,
    ) {
        if request == self.request
            && let Some(entry) = self.pictures.get_mut(artist)
            && entry.is_none()
        {
            *entry = picture;
        }
    }

    /// A stage of the answer. It cannot reopen a dismissed dialog or replace
    /// a newer song, and a failure never takes away what the view shows.
    pub fn receive(&mut self, request: u64, result: Result<Connections, String>) {
        if self.request != request {
            return;
        }
        self.rereading = false;
        match (&mut self.result, result) {
            (Loadable::Loaded(shown), Err(error)) => {
                if shown.credits.is_loading() {
                    shown.credits = Loadable::Failed(error);
                }
            }
            (shown, result) => *shown = Loadable::from_result(result),
        }
    }

    /// What a second try at this song starts from: all that was read, with
    /// the contributors asked for again if they were not.
    pub fn retried(&self) -> Option<Connections> {
        let mut retried = self.result.get()?.clone();
        if !matches!(retried.credits, Loadable::Loaded(_)) {
            retried.credits = Loadable::Loading;
        }
        Some(retried)
    }

    /// The name of the contributor whose Spotify page is being opened, for
    /// this view's request only.
    pub fn opening_artist(&self, request: u64, id: &str) -> Option<String> {
        if request != self.request || self.opening.as_deref() != Some(id) {
            return None;
        }
        self.contributor(id).map(|artist| artist.name.clone())
    }

    fn contributor(&self, id: &str) -> Option<&Contributor> {
        self.result
            .get()?
            .credits
            .get()?
            .contributors
            .iter()
            .find(|artist| artist.id == id)
    }

    /// Opens a contributor's Spotify page, or without one their page on
    /// MusicBrainz.
    pub fn receive_spotify(&mut self, request: u64, id: &str, uri: Option<String>) -> Vec<Action> {
        if request != self.request || self.opening.as_deref() != Some(id) {
            return Vec::new();
        }
        self.opening = None;
        match (uri, self.contributor(id)) {
            (Some(uri), Some(_)) => vec![Action::CloseDialog, Action::OpenLink(uri)],
            (None, Some(artist)) => vec![Action::OpenUrl(artist.source_url())],
            (_, None) => Vec::new(),
        }
    }

    /// The name to find a contributor's photo by while their portrait has
    /// none, for this view's request.
    pub fn unpictured_artist(&self, request: u64, id: &str) -> Option<String> {
        if request != self.request || !matches!(self.pictures.get(id), Some(None)) {
            return None;
        }
        self.contributor(id).map(|artist| artist.name.clone())
    }

    /// A contributor found on Spotify by name. Their photo fills a portrait
    /// that has none, and a click opens their page.
    pub fn receive_spotify_artist(
        &mut self,
        request: u64,
        id: &str,
        open: bool,
        artist: Option<crate::api::models::Artist>,
    ) -> Vec<Action> {
        if request != self.request {
            return Vec::new();
        }
        if let Some(artist) = &artist
            // Spotify's 160 pixel photo covers a portrait at twice its size.
            && let Some(url) = crate::api::models::pick_image(&artist.images, 160)
        {
            let photo = images::Picture {
                url: url.to_owned(),
                source: format!("https://open.spotify.com/artist/{}", artist.id),
                credit: "Spotify".into(),
            };
            self.receive_picture(request, id, Some(photo));
        }
        if !open {
            return Vec::new();
        }
        self.receive_spotify(request, id, artist.map(|artist| artist.uri))
    }
}

/// How long the app keeps an answer for the next look.
const KEEP: Duration = Duration::from_secs(3600);
const KEEP_FOUND: usize = 32;
const KEEP_PICTURES: usize = 512;

/// Answers kept on the app side, so a view seen before opens filled in. Only
/// whole answers are kept, never failures, which the next look asks for
/// again.
#[derive(Default)]
pub struct Cache {
    found: VecDeque<(std::time::Instant, Query, Connections)>,
    pictures: HashMap<String, (std::time::Instant, images::Picture)>,
}

impl Cache {
    pub fn found(&self, query: &Query) -> Option<&Connections> {
        self.found
            .iter()
            .find(|(at, kept, _)| kept.is(query) && at.elapsed() < KEEP)
            .map(|(_, _, found)| found)
    }

    pub fn keep_found(&mut self, query: Query, found: Connections) {
        self.found
            .retain(|(at, kept, _)| !kept.is(&query) && at.elapsed() < KEEP);
        if self.found.len() == KEEP_FOUND {
            self.found.pop_front();
        }
        self.found
            .push_back((std::time::Instant::now(), query, found));
    }

    pub fn keep_picture(&mut self, artist: String, picture: images::Picture) {
        if self.pictures.len() >= KEEP_PICTURES {
            self.pictures.retain(|_, (at, _)| at.elapsed() < KEEP);
        }
        if self.pictures.len() >= KEEP_PICTURES
            && let Some(oldest) = self
                .pictures
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(artist, _)| artist.clone())
        {
            self.pictures.remove(&oldest);
        }
        self.pictures
            .insert(artist, (std::time::Instant::now(), picture));
    }

    /// Every picture still fresh, for a new view.
    pub fn pictures(&self) -> HashMap<String, Option<images::Picture>> {
        self.pictures
            .iter()
            .filter(|(_, (at, _))| at.elapsed() < KEEP)
            .map(|(artist, (_, picture))| (artist.clone(), Some(picture.clone())))
            .collect()
    }

    pub fn clear(&mut self) {
        self.found.clear();
        self.pictures.clear();
    }
}

struct Cached {
    key: String,
    at: Instant,
    value: Value,
}

/// One provider per backend. MusicBrainz asks for one request a second, so
/// its requests start at least 1.1 seconds apart, and the spacing survives a
/// cancelled view or a new song. Only the start is spaced: a slow answer
/// does not hold up the next request. Image hosts have no such limit and
/// take at most two requests at a time.
pub struct Provider {
    http: Http,
    /// When the next MusicBrainz request may start.
    next_request: Mutex<Instant>,
    others: Semaphore,
    /// One fetch per URL at a time: a second asker waits and reads the cache.
    in_flight: std::sync::Mutex<HashMap<String, Arc<Mutex<()>>>>,
    cache: std::sync::Mutex<VecDeque<Cached>>,
    patience: Duration,
    root: String,
}

impl Provider {
    pub fn new(http: Http) -> Self {
        Self {
            http,
            next_request: Mutex::new(Instant::now()),
            others: Semaphore::new(2),
            in_flight: std::sync::Mutex::new(HashMap::new()),
            cache: std::sync::Mutex::new(VecDeque::new()),
            patience: PATIENCE,
            root: ROOT.into(),
        }
    }

    async fn get(&self, id: &str, query: &[(&str, String)]) -> Result<Value> {
        let mut url = reqwest::Url::parse(&format!("{}{id}", self.root))?;
        url.query_pairs_mut().extend_pairs(query);
        self.get_url(url).await
    }

    fn cached(&self, key: &str) -> Option<Value> {
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        cache.retain(|entry| entry.at.elapsed() < CACHE_LIFETIME);
        cache
            .iter()
            .find(|entry| entry.key == key)
            .map(|entry| entry.value.clone())
    }

    async fn get_url(&self, url: reqwest::Url) -> Result<Value> {
        let key = url.to_string();
        if let Some(value) = self.cached(&key) {
            return Ok(value);
        }
        let lock = Arc::clone(
            self.in_flight
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .entry(key.clone())
                .or_default(),
        );
        let result = {
            let _fetching = lock.lock().await;
            match self.cached(&key) {
                Some(value) => Ok(value),
                None => self.fetch_url(url, &key).await,
            }
        };
        let mut in_flight = self.in_flight.lock().unwrap_or_else(|p| p.into_inner());
        if in_flight
            .get(&key)
            .is_some_and(|held| Arc::ptr_eq(held, &lock))
            && Arc::strong_count(&lock) == 2
        {
            in_flight.remove(&key);
        }
        result
    }

    /// Waits for the next MusicBrainz turn and claims it.
    async fn musicbrainz_turn(&self) -> Result<()> {
        let mut next = self.next_request.lock().await;
        let wait = next.saturating_duration_since(Instant::now());
        if wait > Duration::from_secs(5) {
            bail!("MusicBrainz is busy. Please try again later.");
        }
        tokio::time::sleep(wait).await;
        *next = Instant::now() + SPACING;
        Ok(())
    }

    async fn fetch_url(&self, url: reqwest::Url, key: &str) -> Result<Value> {
        let musicbrainz = key.starts_with(&self.root);
        let mut tries = 1;
        let started = Instant::now();
        let mut response = loop {
            let _permit = if musicbrainz {
                self.musicbrainz_turn().await?;
                None
            } else {
                Some(self.others.acquire().await?)
            };
            // Resolve the client after waiting, so proxy changes apply immediately.
            let client = self.http.client().map_err(anyhow::Error::msg)?;
            let response = client
                .get(url.clone())
                .header(
                    reqwest::header::USER_AGENT,
                    concat!(
                        "Spotifast/",
                        env!("CARGO_PKG_VERSION"),
                        " (https://github.com/crmne/spotifast)"
                    ),
                )
                .timeout(Duration::from_secs(20))
                .send()
                .await
                .map_err(|error| error.without_url())?;
            if !matches!(response.status().as_u16(), 429 | 503) {
                break response;
            }
            if !musicbrainz {
                bail!("The service is busy. Please try again later.");
            }
            let cooldown = retry_after(response.headers()).max(SPACING);
            // An unrepresentable delay must not overflow or cause a retry storm.
            let next = Instant::now()
                .checked_add(cooldown)
                .unwrap_or_else(|| Instant::now() + Duration::from_secs(86400 * 365));
            {
                let mut turn = self.next_request.lock().await;
                *turn = next.max(*turn);
            }
            if tries == TRIES || cooldown > LONGEST_RETRY || started.elapsed() >= self.patience {
                bail!("MusicBrainz is busy. Please try again later.");
            }
            tries += 1;
        };
        let value = if musicbrainz && response.status() == reqwest::StatusCode::NOT_FOUND {
            // An ISRC MusicBrainz does not have is an answer, not a failure.
            Value::Null
        } else {
            response
                .error_for_status_ref()
                .map_err(|error| error.without_url())?;
            let mut body = Vec::new();
            while let Some(chunk) = response.chunk().await? {
                if body.len().saturating_add(chunk.len()) > MAX_BODY {
                    bail!("The metadata response is too large");
                }
                body.extend_from_slice(&chunk);
            }
            serde_json::from_slice(&body).context("Invalid metadata response")?
        };
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        if cache.len() == 32 {
            cache.pop_front();
        }
        cache.push_back(Cached {
            key: key.to_owned(),
            at: Instant::now(),
            value: value.clone(),
        });
        Ok(value)
    }

    /// A song's connections. `links` reads Spotify's lists, which `update`
    /// gets at once; the answer returned adds the contributors. Their lookup
    /// failing never loses the lists. Only what `shown`, an earlier answer,
    /// lacks is asked for, and nothing it has is lost.
    pub async fn fetch(
        &self,
        query: &Query,
        shown: Option<Connections>,
        links: impl Future<Output = Result<spotify::Links>>,
        update: impl FnOnce(&Connections),
    ) -> Result<Connections> {
        let mut connections = match shown {
            Some(shown) if !shown.links.incomplete() => shown,
            shown => {
                let connections = match (links.await, shown) {
                    (Ok(links), None) => Connections {
                        links,
                        credits: Loadable::Loading,
                    },
                    (Ok(links), Some(shown)) => Connections {
                        links: links.over(shown.links),
                        ..shown
                    },
                    (Err(error), None) => return Err(error),
                    (Err(error), Some(shown)) => {
                        log::debug!("sample connections: still unread: {error:#}");
                        shown
                    }
                };
                update(&connections);
                connections
            }
        };
        if matches!(connections.credits, Loadable::Loaded(_)) {
            return Ok(connections);
        }
        // A row may leave out the ISRC that the song's own details have.
        let own = connections
            .links
            .own
            .as_ref()
            .and_then(|own| own.song.as_ref());
        let isrc = query
            .isrc
            .as_ref()
            .or(own.and_then(|own| own.isrc.as_ref()));
        let credits = self.credits(query, isrc.map(String::as_str)).await;
        connections.credits = Loadable::from_result(credits.map_err(|error| format!("{error:#}")));
        Ok(connections)
    }

    /// The people behind the MusicBrainz recording that best matches a song,
    /// never asking the listener to choose one.
    async fn credits(&self, query: &Query, isrc: Option<&str>) -> Result<Credits> {
        let song = Song::from(query);
        // An ISRC is sometimes reused for several edits, or for another song
        // by mistake, so the name and length still pick among its recordings.
        let mut best = match isrc.filter(|isrc| valid_isrc(isrc)) {
            Some(isrc) => best_match(self.by_isrc(isrc).await?, &song),
            None => None,
        };
        if best.is_none() {
            best = best_match(self.by_name(&song).await?, &song);
        }
        let Some(best) = best else {
            return Ok(Credits::default());
        };
        let value = self
            .get(
                &format!("recording/{}", best.id),
                &[
                    (
                        "inc",
                        "artist-credits+artist-rels+work-rels+work-level-rels".into(),
                    ),
                    ("fmt", "json".into()),
                ],
            )
            .await?;
        if value.get("id").and_then(Value::as_str) != Some(&best.id) {
            bail!("MusicBrainz returned a different recording");
        }
        Ok(Credits {
            contributors: contributors(&value),
            recording: Some(best.id),
        })
    }

    async fn by_isrc(&self, isrc: &str) -> Result<Vec<Recording>> {
        let value = self
            .get(
                &format!("isrc/{isrc}"),
                &[("inc", "artist-credits".into()), ("fmt", "json".into())],
            )
            .await?;
        // MusicBrainz does not have this one.
        if value.is_null() {
            return Ok(Vec::new());
        }
        parse_recordings(&value)
    }

    /// The song's recordings by name, without what Spotify appends to a
    /// title, such as " - Remastered 2011", which MusicBrainz leaves out.
    async fn by_name(&self, song: &Song<'_>) -> Result<Vec<Recording>> {
        if song.first_artist.is_empty() {
            return Ok(Vec::new());
        }
        let query = format!(
            "recording:\"{}\" AND artist:\"{}\"",
            escape_search(&song.cleaned),
            escape_search(song.first_artist)
        );
        let value = self
            .get(
                "recording/",
                &[
                    ("query", query),
                    ("limit", PAGE.to_string()),
                    ("fmt", "json".into()),
                ],
            )
            .await?;
        parse_recordings(&value)
    }

    /// The Spotify URI MusicBrainz links to this artist.
    pub async fn spotify_artist(&self, id: &str) -> Result<Option<String>> {
        if !valid_id(id) {
            return Ok(None);
        }
        let value = self
            .get(
                &format!("artist/{id}"),
                &[("inc", "url-rels".into()), ("fmt", "json".into())],
            )
            .await?;
        if value.get("id").and_then(Value::as_str) != Some(id) {
            return Ok(None);
        }
        Ok(images::spotify_artist_page(&value).and_then(|url| crate::link::parse(&url)))
    }
}

/// What tells a song's recordings apart from other ones.
struct Song<'a> {
    title: &'a str,
    /// The title less what Spotify appends to it.
    cleaned: String,
    artist: &'a str,
    first_artist: &'a str,
    duration_ms: u32,
}

impl<'a> From<&'a Query> for Song<'a> {
    fn from(query: &'a Query) -> Self {
        Self {
            title: &query.title,
            cleaned: crate::lyrics::clean_title(&query.title),
            artist: &query.artist,
            first_artist: &query.first_artist,
            duration_ms: query.duration_ms,
        }
    }
}

impl Song<'_> {
    fn is_by(&self, credit: &str) -> bool {
        same_name(credit, self.artist) || credit_starts_with(credit, self.first_artist)
    }
}

fn valid_id(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(index, byte)| {
            if [8, 13, 18, 23].contains(&index) {
                byte == b'-'
            } else {
                byte.is_ascii_hexdigit()
            }
        })
}

fn valid_isrc(isrc: &str) -> bool {
    isrc.len() == 12 && isrc.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

fn escape_search(text: &str) -> String {
    text.chars()
        .flat_map(|ch| {
            if "+-!():^[]\"{}~*?|&\\/".contains(ch) {
                vec!['\\', ch]
            } else {
                vec![ch]
            }
        })
        .collect()
}

fn normalized(text: &str) -> String {
    text.chars()
        .filter(|ch| ch.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

pub(crate) fn same_name(a: &str, b: &str) -> bool {
    !a.is_empty() && normalized(a) == normalized(b)
}

/// Whether a credit such as "A feat. B" or "A & B" starts with `artist`,
/// whichever of the two writes "The" before it.
fn credit_starts_with(credit: &str, artist: &str) -> bool {
    fn plain(name: &str) -> String {
        let rest = name
            .get(..4)
            .filter(|the| the.eq_ignore_ascii_case("the "))
            .map_or(name, |_| &name[4..]);
        normalized(rest)
    }
    let artist = plain(artist);
    !artist.is_empty() && plain(credit).starts_with(&artist)
}

/// Whether MusicBrainz's note on a recording says it is not the song as
/// released.
fn other_version(note: &str) -> bool {
    note.split(|ch: char| !ch.is_alphanumeric()).any(|word| {
        ["live", "remix", "club", "dub", "karaoke", "mashup"]
            .iter()
            .any(|other| word.eq_ignore_ascii_case(other))
    })
}

/// The recording that is this song: the song as released before a concert or
/// remix, then its own length, then a plain copy before a noted version such
/// as a Dolby Atmos mix. Remixes and sped-up versions mostly carry another
/// title and never match.
fn best_match(candidates: Vec<Recording>, song: &Song<'_>) -> Option<Recording> {
    candidates
        .into_iter()
        .filter(|r| {
            (same_name(&r.title, song.title) || same_name(&r.title, &song.cleaned))
                && song.is_by(&r.artist)
        })
        .min_by_key(|r| {
            // "explicit" and "clean" only tell a song's edits apart.
            let noted = !matches!(
                r.disambiguation.to_lowercase().as_str(),
                "" | "explicit" | "clean" | "album version"
            );
            let distance = match r.duration_ms {
                Some(length) if song.duration_ms > 0 => length.abs_diff(song.duration_ms),
                _ => u32::MAX,
            };
            (
                other_version(&r.disambiguation),
                distance > 3000,
                noted,
                distance,
            )
        })
}

fn stand_in(artist: &str) -> bool {
    matches!(
        artist,
        "[unknown]" | "[no artist]" | "[anonymous]" | "[data]" | "[traditional]"
    )
}

fn parse_recording(value: &Value) -> Option<Recording> {
    let id = value.get("id")?.as_str()?.to_owned();
    let title = value.get("title")?.as_str()?.to_owned();
    if !valid_id(&id) || title.is_empty() {
        return None;
    }
    let artist = value
        .get("artist-credit")
        .and_then(Value::as_array)
        .map(|credits| {
            credits
                .iter()
                .map(|credit| {
                    let name = credit
                        .get("name")
                        .or_else(|| credit.get("artist")?.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    let join = credit
                        .get("joinphrase")
                        .and_then(Value::as_str)
                        .unwrap_or_default();
                    format!("{name}{join}")
                })
                .collect()
        })
        // MusicBrainz's stand-ins for a missing credit are no one's name.
        .filter(|artist: &String| !stand_in(artist))
        .unwrap_or_default();
    Some(Recording {
        id,
        title,
        artist,
        disambiguation: value
            .get("disambiguation")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .into(),
        duration_ms: value
            .get("length")
            .and_then(Value::as_u64)
            .and_then(|n| u32::try_from(n).ok()),
    })
}

fn parse_recordings(value: &Value) -> Result<Vec<Recording>> {
    Ok(value
        .get("recordings")
        .and_then(Value::as_array)
        .context("Missing MusicBrainz recordings")?
        .iter()
        .filter_map(parse_recording)
        .collect())
}

pub(crate) fn contributors(value: &Value) -> Vec<Contributor> {
    fn add(credits: &mut Vec<Contributor>, artist: &Value, role: &str) {
        let Some(id) = artist
            .get("id")
            .and_then(Value::as_str)
            .filter(|id| valid_id(id))
        else {
            return;
        };
        let Some(name) = artist
            .get("name")
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty() && !stand_in(name))
        else {
            return;
        };
        if let Some(credit) = credits.iter_mut().find(|credit| credit.id == id) {
            if !credit.roles.iter().any(|existing| existing == role) {
                credit.roles.push(role.into());
            }
        } else {
            credits.push(Contributor {
                id: id.into(),
                name: name.into(),
                roles: vec![role.into()],
            });
        }
    }
    fn artist_relations(credits: &mut Vec<Contributor>, relations: &[Value]) {
        for relation in relations {
            if relation.get("target-type").and_then(Value::as_str) != Some("artist") {
                continue;
            }
            let Some(role) = relation.get("type").and_then(Value::as_str) else {
                continue;
            };
            // Exclude non-credit relationships, such as dedication or naming.
            if ![
                "producer",
                "engineer",
                "mix",
                "mastering",
                "recording",
                "programming",
                "instrument",
                "vocal",
                "performer",
                "arranger",
                "orchestra",
                "chorus",
                "conductor",
                "DJ-mix",
                "editing",
                "composer",
                "lyricist",
                "writer",
            ]
            .contains(&role)
            {
                continue;
            }
            if let Some(artist) = relation.get("artist") {
                add(credits, artist, role);
            }
        }
    }
    let mut credits = Vec::new();
    if let Some(artists) = value.get("artist-credit").and_then(Value::as_array) {
        for credit in artists {
            if let Some(artist) = credit.get("artist") {
                add(&mut credits, artist, "main artist");
            }
        }
    }
    if let Some(relations) = value.get("relations").and_then(Value::as_array) {
        artist_relations(&mut credits, relations);
        for relation in relations {
            if relation.get("target-type").and_then(Value::as_str) == Some("work")
                && relation.get("type").and_then(Value::as_str) == Some("performance")
                && let Some(relations) = relation
                    .get("work")
                    .and_then(|work| work.get("relations"))
                    .and_then(Value::as_array)
            {
                artist_relations(&mut credits, relations);
            }
        }
    }
    credits
}

fn retry_after(headers: &reqwest::header::HeaderMap) -> Duration {
    let Some(value) = headers
        .get(reqwest::header::RETRY_AFTER)
        .and_then(|h| h.to_str().ok())
    else {
        return SPACING;
    };
    if let Ok(seconds) = value.parse::<u64>() {
        return Duration::from_secs(seconds);
    }
    jiff::fmt::rfc2822::DateTimeParser::new()
        .parse_timestamp(value)
        .ok()
        .map(|date| {
            Duration::from_secs(
                date.as_second()
                    .saturating_sub(jiff::Timestamp::now().as_second())
                    .max(0) as u64,
            )
        })
        .unwrap_or(Duration::from_secs(60))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    fn rockafeller() -> Value {
        serde_json::from_str(include_str!("testdata/samples/rockafeller.json")).unwrap()
    }

    #[test]
    fn recording_and_work_credits_merge_roles_by_artist_identity() {
        let credits = contributors(&rockafeller());
        let fatboy = credits.iter().find(|c| c.name == "Fatboy Slim").unwrap();
        assert_eq!(fatboy.roles, ["main artist", "producer", "writer"]);
        let simon = credits.iter().find(|c| c.name == "Simon Thornton").unwrap();
        assert_eq!(simon.roles, ["engineer", "mix"]);
        assert!(
            credits
                .iter()
                .any(|c| c.name == "John Barry" && c.roles == ["writer"])
        );
        assert!(
            credits
                .iter()
                .any(|c| c.name == "Winifred Terry" && c.roles == ["writer"])
        );
        assert_eq!(credits.len(), 4);
    }

    /// The song, less what the tests of a lookup do not need.
    fn song() -> Query {
        Query {
            uri: "spotify:track:2gZUPNdnz5Y45eiGxpHGSc".into(),
            title: "The Rockafeller Skank".into(),
            artist: "Fatboy Slim".into(),
            first_artist: "Fatboy Slim".into(),
            duration_ms: 413_880,
            isrc: Some("GBBMQ9800025".into()),
            cover: None,
        }
    }

    fn links() -> spotify::Links {
        crate::demo::rockafeller_skank().1.links
    }

    fn view(request: u64, result: Loadable<Connections>) -> View {
        View {
            request,
            query: song(),
            history: Vec::new(),
            result,
            pictures: HashMap::new(),
            opening: None,
            rereading: false,
            session: SessionNeed::None,
        }
    }

    fn loaded(request: u64) -> View {
        view(
            request,
            Loadable::Loaded(crate::demo::rockafeller_skank().1),
        )
    }

    #[test]
    fn closed_and_reopened_views_ignore_old_results_and_keep_what_they_show() {
        let mut view = view(2, Loadable::Loading);
        view.receive(1, Ok(Connections::default()));
        assert!(view.result.is_loading());
        view.receive(2, Err("offline".into()));
        assert_eq!(view.result, Loadable::Failed("offline".into()));
        assert_eq!(view.retried(), None, "nothing is shown to keep");
        // That nothing is listed is worth keeping too, as are contributors.
        let people = loaded(2).result.get().unwrap().credits.clone();
        for credits in [Loadable::Failed("busy".into()), people] {
            view.result = Loadable::Loaded(Connections {
                links: spotify::Links::default(),
                credits: credits.clone(),
            });
            let retried = view.retried().expect("the answer is kept");
            assert_eq!(retried.credits.is_loading(), credits.get().is_none());
        }
        let mut view = loaded(2);
        view.receive(2, Err("offline".into()));
        assert_eq!(view.result, loaded(2).result);
    }

    #[test]
    fn portraits_are_requested_once_and_stale_or_unrequested_ones_are_ignored() {
        let mut view = loaded(7);
        let artist = "661e20c8-3d82-4da2-94a2-97d9e11691c0";
        let other = "34c63966-445c-4613-afe1-4f0e1e53ae9a";
        let photo = images::Picture {
            url: "https://upload.wikimedia.org/photo".into(),
            source: "https://commons.wikimedia.org/photo".into(),
            credit: "Someone".into(),
        };
        assert!(!view.request_picture(6, artist));
        assert!(!view.request_picture(7, "unrelated"));
        assert!(view.request_picture(7, artist));
        assert!(!view.request_picture(7, artist));
        view.receive_picture(6, artist, Some(photo.clone()));
        assert!(view.pictures[artist].is_none());
        view.receive_picture(7, other, Some(photo.clone()));
        assert!(!view.pictures.contains_key(other));
        view.receive_picture(7, artist, Some(photo.clone()));
        assert_eq!(view.pictures[artist], Some(photo));
        // A missing portrait is a completed lookup, not a request every frame.
        assert!(view.request_picture(7, other));
        view.receive_picture(7, other, None);
        assert!(!view.request_picture(7, other));
    }

    #[test]
    fn a_contributors_page_opens_or_falls_back_and_stale_answers_do_nothing() {
        let fatboy = "34c63966-445c-4613-afe1-4f0e1e53ae9a";
        let mut view = loaded(3);
        view.opening = Some(fatboy.into());
        assert_eq!(
            view.opening_artist(3, fatboy).as_deref(),
            Some("Fatboy Slim")
        );
        assert_eq!(view.opening_artist(2, fatboy), None);
        let uri = Some("spotify:artist:4Y7tXHSEejGu1vQ9bwDdXW".to_string());
        // An older view's answer, or one for a page not being opened.
        assert!(view.receive_spotify(2, fatboy, uri.clone()).is_empty());
        assert!(view.receive_spotify(3, "other", uri.clone()).is_empty());
        assert_eq!(view.opening.as_deref(), Some(fatboy));
        assert!(matches!(
            view.receive_spotify(3, fatboy, uri).as_slice(),
            [Action::CloseDialog, Action::OpenLink(link)] if link == "spotify:artist:4Y7tXHSEejGu1vQ9bwDdXW"
        ));
        assert_eq!(view.opening, None);
        view.opening = Some(fatboy.into());
        assert!(matches!(
            view.receive_spotify(3, fatboy, None).as_slice(),
            [Action::OpenUrl(url)] if url == "https://musicbrainz.org/artist/34c63966-445c-4613-afe1-4f0e1e53ae9a"
        ));
    }

    #[test]
    fn a_portrait_takes_the_spotify_artists_photo_until_it_has_one() {
        let fatboy = "34c63966-445c-4613-afe1-4f0e1e53ae9a";
        let mut view = loaded(3);
        view.opening = Some(fatboy.into());
        // Spotify is asked once the portrait is shown, and a miss leaves it
        // to MusicBrainz.
        assert_eq!(view.unpictured_artist(3, fatboy), None);
        assert!(view.request_picture(3, fatboy));
        assert_eq!(view.unpictured_artist(2, fatboy), None);
        assert!(
            view.receive_spotify_artist(3, fatboy, false, None)
                .is_empty()
        );
        assert_eq!(
            view.unpictured_artist(3, fatboy).as_deref(),
            Some("Fatboy Slim")
        );
        let found: crate::api::models::Artist = serde_json::from_value(json!({
            "id": "4Y7tXHSEejGu1vQ9bwDdXW",
            "name": "Fatboy Slim",
            "uri": "spotify:artist:4Y7tXHSEejGu1vQ9bwDdXW",
            "images": [
                {"url": "https://i.scdn.co/image/640", "width": 640},
                {"url": "https://i.scdn.co/image/160", "width": 160},
                {"url": "https://i.scdn.co/image/64", "width": 64}
            ]
        }))
        .unwrap();
        // The portrait's own answer fills it and leaves a pending click alone.
        assert!(
            view.receive_spotify_artist(3, fatboy, false, Some(found.clone()))
                .is_empty()
        );
        let photo = view.pictures[fatboy].clone().unwrap();
        assert_eq!(photo.url, "https://i.scdn.co/image/160");
        assert_eq!(
            photo.source,
            "https://open.spotify.com/artist/4Y7tXHSEejGu1vQ9bwDdXW"
        );
        assert_eq!(view.opening.as_deref(), Some(fatboy));
        assert_eq!(view.unpictured_artist(3, fatboy), None);
        // A photo already shown is kept, and the click's answer opens the page.
        let mut other = found;
        other.images[1].url = "https://i.scdn.co/image/other".into();
        assert!(matches!(
            view.receive_spotify_artist(3, fatboy, true, Some(other)).as_slice(),
            [Action::CloseDialog, Action::OpenLink(link)] if link == "spotify:artist:4Y7tXHSEejGu1vQ9bwDdXW"
        ));
        assert_eq!(view.pictures[fatboy], Some(photo));
    }

    #[test]
    fn source_ids_queries_and_local_files_are_checked() {
        assert!(!valid_id("https://example.com/recording"));
        assert_eq!(
            escape_search("Song (live) \"yes\""),
            "Song \\(live\\) \\\"yes\\\""
        );
        assert!(!valid_isrc("GBBMQ9800025 OR *"));
        assert!(valid_isrc("GBBMQ9800025"));
        assert!(
            Query::from_track(&Track {
                uri: "spotify:local:a:b:c:1".into(),
                ..Default::default()
            })
            .is_none()
        );
    }

    /// Answers each request with the first route left whose text is in it,
    /// and 404 without one. Requests are kept in order.
    type Seen = Arc<std::sync::Mutex<Vec<(String, Instant)>>>;

    async fn server(mut routes: Vec<(&'static str, String)>) -> (Provider, Seen) {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap();
        let seen = Seen::default();
        let requests = Arc::clone(&seen);
        tokio::spawn(async move {
            while let Ok((mut socket, _)) = listener.accept().await {
                let mut bytes = [0u8; 8192];
                let count = socket.read(&mut bytes).await.unwrap();
                let request = String::from_utf8_lossy(&bytes[..count]).into_owned();
                let line = request.lines().next().unwrap_or_default().to_owned();
                let answer = routes
                    .iter()
                    .position(|(route, _)| line.contains(route))
                    .map_or_else(not_found, |index| routes.remove(index).1);
                requests.lock().unwrap().push((request, Instant::now()));
                let _ = socket.write_all(answer.as_bytes()).await;
            }
        });
        let client = reqwest::Client::builder().no_proxy().build().unwrap();
        let mut provider = Provider::new(Http::new(client));
        provider.root = format!("http://{address}/ws/");
        (provider, seen)
    }

    fn answer(status: &str, body: &str) -> String {
        format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
    }

    fn ok(body: Value) -> String {
        answer("200 OK", &body.to_string())
    }

    fn not_found() -> String {
        answer("404 Not Found", "{}")
    }

    fn busy(seconds: &str) -> String {
        format!(
            "HTTP/1.1 503 Busy\r\nRetry-After: {seconds}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
    }

    /// The credits of a song whose lists Spotify answered.
    async fn credits(provider: &Provider, query: &Query) -> Loadable<Credits> {
        provider
            .fetch(query, None, async { Ok(links()) }, |_| {})
            .await
            .unwrap()
            .credits
    }

    fn search_query(request: &str) -> String {
        let target = request.split(' ').nth(1).unwrap();
        reqwest::Url::parse(&format!("http://localhost{target}"))
            .unwrap()
            .query_pairs()
            .find(|(key, _)| key == "query")
            .unwrap()
            .1
            .into_owned()
    }

    /// A copy of the fixture recording under another ID, length and note.
    fn copy(n: u8, length: Option<u32>, note: &str) -> Value {
        let mut recording = rockafeller();
        recording["id"] = json!(format!("00000000-0000-4000-8000-0000000000{n:02}"));
        recording["length"] = json!(length);
        recording["disambiguation"] = json!(note);
        recording
    }

    fn opened(credits: &Loadable<Credits>) -> &str {
        credits
            .get()
            .expect("the lookup worked")
            .recording
            .as_deref()
            .unwrap_or("missing")
    }

    fn copy_id(n: u8) -> String {
        format!("00000000-0000-4000-8000-0000000000{n:02}")
    }

    /// Spotify's lists show before MusicBrainz is asked anything, and the
    /// contributors then join them.
    #[tokio::test]
    async fn the_samples_show_first_and_the_contributors_fill_in_behind() {
        let edit = copy(1, Some(238_640), "");
        let (provider, seen) = server(vec![
            (
                "/ws/isrc/GBBMQ9800025",
                ok(json!({"recordings": [edit, rockafeller()]})),
            ),
            ("/ws/recording/4e5f16e7", ok(rockafeller())),
        ])
        .await;
        let mut first = None;
        let found = provider
            .fetch(&song(), None, async { Ok(links()) }, |c| {
                assert!(seen.lock().unwrap().is_empty());
                first = Some(c.clone());
            })
            .await
            .unwrap();
        let first = first.expect("the lists were shown");
        assert_eq!(first.links, links());
        assert!(first.credits.is_loading() && !first.is_whole());
        assert_eq!(found.links, first.links);
        assert!(found.is_whole());
        let Loadable::Loaded(people) = &found.credits else {
            panic!("{:?}", found.credits)
        };
        assert!(people.contributors.iter().any(|c| c.name == "John Barry"));
        assert!(
            people
                .source_url()
                .unwrap()
                .ends_with("4e5f16e7-330e-4459-aa30-71a7aabac392")
        );

        // Everything is cached: asking again sends nothing.
        assert_eq!(credits(&provider, &song()).await, found.credits);
        let requests = seen.lock().unwrap();
        assert_eq!(requests.len(), 2);
        assert!(requests[0].0.contains("Spotifast/"));
        assert!(requests[1].0.contains("work-level-rels"));
        assert!(requests[1].1.duration_since(requests[0].1) >= Duration::from_secs(1));
        for (request, _) in requests.iter() {
            assert!(!request.to_lowercase().contains("authorization:"));
        }
    }

    /// Without Spotify's lists the view has failed, and MusicBrainz, which
    /// would only add to them, is left alone.
    #[tokio::test]
    async fn unread_lists_are_an_error_and_unread_contributors_are_not() {
        let (provider, seen) = server(vec![("/ws/isrc/", busy("120"))]).await;
        let failed = provider
            .fetch(&song(), None, async { bail!("offline") }, |_| {
                panic!("no lists")
            })
            .await;
        assert!(failed.is_err());
        assert!(seen.lock().unwrap().is_empty());
        let found = provider
            .fetch(&song(), None, async { Ok(links()) }, |_| {})
            .await
            .unwrap();
        assert_eq!(found.links, links());
        assert!(matches!(found.credits, Loadable::Failed(_)));
        assert!(!found.is_whole());
    }

    /// Trying again asks only for what is missing: MusicBrainz alone when
    /// the lists are whole, and Spotify alone when the contributors are.
    #[tokio::test]
    async fn trying_again_asks_only_for_what_is_missing_and_loses_nothing() {
        let (provider, seen) = server(vec![
            (
                "/ws/isrc/GBBMQ9800025",
                ok(json!({"recordings": [rockafeller()]})),
            ),
            ("/ws/recording/4e5f16e7", ok(rockafeller())),
        ])
        .await;
        let uncredited = Connections {
            links: links(),
            credits: Loadable::Loading,
        };
        let unasked = async { panic!("the lists were whole") };
        let found = provider
            .fetch(&song(), Some(uncredited), unasked, |_| {})
            .await
            .unwrap();
        assert!(found.is_whole());
        assert_eq!(seen.lock().unwrap().len(), 2);

        let mut partial = found.clone();
        partial.links.covers = List {
            unread: true,
            ..Default::default()
        };
        let mut newer = links();
        newer.samples = partial.links.covers.clone();
        let mut updates = 0;
        let merged = provider
            .fetch(&song(), Some(partial.clone()), async { Ok(newer) }, |_| {
                updates += 1;
            })
            .await
            .unwrap();
        assert_eq!((merged, updates), (found, 1));
        let failed = provider
            .fetch(
                &song(),
                Some(partial.clone()),
                async { bail!("offline") },
                |_| {},
            )
            .await
            .unwrap();
        assert_eq!(failed, partial);
        assert_eq!(seen.lock().unwrap().len(), 2, "the contributors were known");
    }

    /// A row may come without the ISRC that the song's own details have.
    #[tokio::test]
    async fn the_isrc_comes_from_the_songs_details_when_its_row_has_none() {
        let (provider, _) = server(vec![
            (
                "/ws/isrc/GBBMQ9800025",
                ok(json!({"recordings": [rockafeller()]})),
            ),
            ("/ws/recording/4e5f16e7", ok(rockafeller())),
        ])
        .await;
        let mut lists = links();
        let own = lists.own.as_mut().unwrap().song.as_mut().unwrap();
        own.isrc = song().isrc;
        let query = Query {
            isrc: None,
            ..song()
        };
        let found = provider
            .fetch(&query, None, async { Ok(lists) }, |_| {})
            .await
            .unwrap();
        assert_eq!(
            opened(&found.credits),
            "4e5f16e7-330e-4459-aa30-71a7aabac392"
        );
    }

    #[tokio::test]
    async fn the_best_recording_is_used_without_asking_which_is_the_song() {
        let mut remix = copy(4, Some(413_880), "");
        remix["title"] = json!("The Rockafeller Skank (remix)");
        let mut cover = copy(6, Some(413_880), "");
        cover["artist-credit"] = json!([{"name": "Cover Band", "joinphrase": ""}]);
        let found = json!({"recordings": [
            copy(1, Some(413_880), "Dolby Atmos mix"),
            copy(2, Some(433_880), ""),
            copy(5, None, ""),
            copy(7, Some(413_880), "live, 2001: Brighton"),
            remix,
            cover,
            copy(3, Some(412_000), "explicit"),
        ]});
        let (provider, seen) = server(vec![
            ("/ws/recording/?", ok(found)),
            ("000000000003?", ok(copy(3, Some(412_000), "explicit"))),
        ])
        .await;
        let query = Query {
            title: "The Rockafeller Skank - Remastered 2015".into(),
            artist: "Fatboy Slim, Guest".into(),
            isrc: None,
            ..song()
        };
        assert_eq!(opened(&credits(&provider, &query).await), copy_id(3));
        assert_eq!(
            search_query(&seen.lock().unwrap()[0].0),
            "recording:\"The Rockafeller Skank\" AND artist:\"Fatboy Slim\""
        );
    }

    #[tokio::test]
    async fn an_unknown_isrc_or_one_of_another_title_falls_back_to_the_name_search() {
        let mut other = copy(1, Some(413_880), "");
        other["title"] = json!("Praise You");
        for isrc in [ok(json!({"recordings": [other]})), not_found()] {
            let (provider, _) = server(vec![
                ("/ws/isrc/", isrc),
                (
                    "/ws/recording/?",
                    ok(json!({"recordings": [copy(2, Some(413_880), "explicit")]})),
                ),
                ("000000000002?", ok(copy(2, Some(413_880), "explicit"))),
            ])
            .await;
            assert_eq!(opened(&credits(&provider, &song()).await), copy_id(2));
        }
        // No match at all is an answer: nobody is known.
        let (provider, _) = server(vec![("/ws/recording/?", ok(json!({"recordings": []})))]).await;
        assert_eq!(opened(&credits(&provider, &song()).await), "missing");
    }

    /// MusicBrainz turns requests away when busy and asks for another try a
    /// second later. That is not a failure to show.
    #[tokio::test]
    async fn a_short_refusal_is_tried_again_and_a_long_one_keeps_its_cooldown() {
        let (provider, seen) = server(vec![
            ("/ws/isrc/", busy("1")),
            ("/ws/isrc/", ok(json!({"recordings": [rockafeller()]}))),
            ("/ws/recording/4e5f16e7", ok(rockafeller())),
        ])
        .await;
        assert!(credits(&provider, &song()).await.get().is_some());
        {
            let requests = seen.lock().unwrap();
            assert!(requests[1].1.duration_since(requests[0].1) >= Duration::from_secs(1));
        }

        let (provider, seen) = server(vec![("/ws/isrc/", busy("120"))]).await;
        assert!(matches!(
            credits(&provider, &song()).await,
            Loadable::Failed(_)
        ));
        assert_eq!(seen.lock().unwrap().len(), 1);
        let next = *provider.next_request.lock().await;
        assert!(next.duration_since(Instant::now()) > Duration::from_secs(115));
        assert!(provider.cache.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn short_refusals_that_go_on_too_long_are_an_error() {
        let (mut provider, seen) = server(vec![("/ws/isrc/", busy("1"))]).await;
        provider.patience = Duration::ZERO;
        assert!(matches!(
            credits(&provider, &song()).await,
            Loadable::Failed(_)
        ));
        assert_eq!(seen.lock().unwrap().len(), 1);
    }

    #[tokio::test]
    async fn oversized_and_invalid_json_are_errors_not_empty_results() {
        for body in ["a".repeat(MAX_BODY + 1), "not json".into()] {
            let (provider, _) = server(vec![("/ws/isrc/", answer("200 OK", &body))]).await;
            assert!(matches!(
                credits(&provider, &song()).await,
                Loadable::Failed(_)
            ));
        }
    }

    #[tokio::test]
    async fn an_id_that_is_not_musicbrainzs_is_never_asked_about() {
        let provider = Provider::new(Http::unavailable("must not connect".into()));
        assert_eq!(provider.portrait("../../other").await.unwrap(), None);
        assert_eq!(provider.spotify_artist("../../other").await.unwrap(), None);
    }

    #[test]
    fn retry_after_accepts_dates_and_extreme_seconds_without_overflow() {
        let mut headers = reqwest::header::HeaderMap::new();
        headers.insert(
            reqwest::header::RETRY_AFTER,
            "Thu, 01 Jan 2099 00:00:00 GMT".parse().unwrap(),
        );
        assert!(retry_after(&headers) > Duration::from_secs(86400));
        headers.insert(
            reqwest::header::RETRY_AFTER,
            u64::MAX.to_string().parse().unwrap(),
        );
        assert_eq!(retry_after(&headers), Duration::from_secs(u64::MAX));
    }

    #[tokio::test]
    async fn musicbrainz_requests_start_a_second_apart() {
        let (provider, seen) = server(vec![
            ("/ws/first", ok(json!({}))),
            ("/ws/next", ok(json!({}))),
        ])
        .await;
        provider.get("first", &[]).await.unwrap();
        provider.get("next", &[]).await.unwrap();
        let seen = seen.lock().unwrap();
        assert!(seen[1].1.duration_since(seen[0].1) >= Duration::from_secs(1));
    }

    /// Closing a view cancels its request, wherever that is in the line.
    #[tokio::test]
    async fn a_view_closed_while_waiting_does_not_hold_back_the_next_one() {
        let (provider, _) = server(vec![("/ws/next", ok(json!({})))]).await;
        *provider.next_request.lock().await = Instant::now() + Duration::from_millis(500);
        let closed = provider.get("closed", &[]);
        assert!(
            tokio::time::timeout(Duration::from_millis(50), closed)
                .await
                .is_err()
        );
        tokio::time::timeout(Duration::from_secs(5), provider.get("next", &[]))
            .await
            .expect("no request is waiting any more")
            .unwrap();
    }
    /// A contributor's portrait and page are both read from one address, and
    /// the second to ask waits for the first's answer.
    #[tokio::test]
    async fn the_same_request_is_sent_once_however_many_ask() {
        let (provider, seen) = server(vec![("/ws/same", ok(json!({"n": 1})))]).await;
        let (a, b) = tokio::join!(provider.get("same", &[]), provider.get("same", &[]));
        assert_eq!(a.unwrap(), b.unwrap());
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert!(provider.in_flight.lock().unwrap().is_empty());
    }

    #[test]
    fn the_app_keeps_answers_whatever_is_known_of_the_songs_cover() {
        let connections = crate::demo::rockafeller_skank().1;
        let mut cache = Cache::default();
        assert!(cache.found(&song()).is_none());
        cache.keep_found(song(), Connections::default());
        cache.keep_found(song(), connections.clone());
        let with_cover = Query {
            cover: Some("https://i.scdn.co/image/cover".into()),
            ..song()
        };
        assert_eq!(cache.found(&with_cover), Some(&connections));
        let other = Query {
            uri: "spotify:track:other".into(),
            ..song()
        };
        assert!(cache.found(&other).is_none());
        cache.clear();
        assert!(cache.found(&song()).is_none());
    }
}
