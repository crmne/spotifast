//! Recording sample relationships from MusicBrainz, never audio.
//!
//! An answer comes in stages, so the samples show before the rest is known:
//! the song's ISRC names its recording and sample links in one request, then
//! the writers' credits and every related recording's cover follow together.

use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use serde_json::Value;
use tokio::sync::{Mutex, Notify, Semaphore};
use tokio::time::Instant;

use crate::api::models::Track;
use crate::http::Http;
use crate::model::{Action, Loadable};

pub mod images;

const SAMPLES: &str = "9efd9ce9-e702-448b-8e76-641515e8fe62";
const ROOT: &str = "https://musicbrainz.org/ws/2/";
/// ListenBrainz serves MusicBrainz's data in bulk: one request answers for
/// every related recording, where MusicBrainz takes one or two for each.
const DETAILS: &str = "https://api.listenbrainz.org/1/metadata/recording/";
const DETAILS_AT_ONCE: usize = 100;
const MAX_BODY: usize = 2 * 1024 * 1024;
const CACHE_LIFETIME: Duration = Duration::from_secs(3600);
/// MusicBrainz allows one request a second.
const SPACING: Duration = Duration::from_millis(1100);
/// MusicBrainz turns away about a request in four when it is busy and asks
/// for another try a second later, often several times running, so a refusal
/// is no failure until it has gone on for a while.
const TRIES: usize = 6;
const LONGEST_RETRY: Duration = Duration::from_secs(3);

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Recording {
    pub id: String,
    pub title: String,
    pub artist: String,
    pub disambiguation: String,
    pub duration_ms: Option<u32>,
    /// The year it first came out, its cover, and its `spotify:track:` URI,
    /// where the bulk lookup knows them.
    pub year: Option<String>,
    pub cover: Option<images::Picture>,
    pub spotify: Option<String>,
}

impl Recording {
    pub fn source_url(&self) -> String {
        format!("https://musicbrainz.org/recording/{}", self.id)
    }

    pub fn spotify_query(&self) -> String {
        format!(
            "track:\"{}\" artist:\"{}\"",
            self.title.replace('"', " "),
            self.artist.replace('"', " ")
        )
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Query {
    Song {
        title: String,
        /// Every credited artist, as the song shows them.
        artist: String,
        /// The first credited artist, which is what a search can match: a
        /// joined "A, B" is rarely how MusicBrainz credits a collaboration.
        first_artist: String,
        duration_ms: u32,
        isrc: Option<String>,
        cover: Option<String>,
    },
    Recording(Recording),
}

impl Query {
    pub fn from_track(track: &Track) -> Option<Self> {
        if track.is_local || !track.uri.starts_with("spotify:track:") {
            return None;
        }
        Some(Self::Song {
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

    pub fn title(&self) -> &str {
        match self {
            Self::Song { title, .. } => title,
            Self::Recording(recording) => &recording.title,
        }
    }

    pub fn artist(&self) -> &str {
        match self {
            Self::Song { artist, .. } => artist,
            Self::Recording(recording) => &recording.artist,
        }
    }

    /// Whether both ask about the same song, whatever is known of its cover.
    pub fn is(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Recording(a), Self::Recording(b)) => a.id == b.id,
            (
                Self::Song {
                    title,
                    artist,
                    duration_ms,
                    isrc,
                    ..
                },
                Self::Song {
                    title: other_title,
                    artist: other_artist,
                    duration_ms: other_duration,
                    isrc: other_isrc,
                    ..
                },
            ) => {
                title == other_title
                    && artist == other_artist
                    && duration_ms == other_duration
                    && isrc == other_isrc
            }
            _ => false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Connections {
    pub recording: Recording,
    pub contributors: Vec<Contributor>,
    pub samples_from: Vec<Recording>,
    pub sampled_by: Vec<Recording>,
    /// This copy of the song has no sample links, and another is being
    /// looked for that might.
    pub searching: bool,
    /// The bulk lookup has answered, so a missing cover is worth asking for
    /// on its own.
    pub detailed: bool,
}

impl Connections {
    pub fn has_samples(&self) -> bool {
        !self.samples_from.is_empty() || !self.sampled_by.is_empty()
    }

    fn related(&self) -> impl Iterator<Item = &Recording> {
        self.samples_from.iter().chain(&self.sampled_by)
    }

    pub fn related_recording(&self, id: &str) -> Option<&Recording> {
        self.related().find(|recording| recording.id == id)
    }

    /// The covers a view shows before any scrolling, to download ahead of
    /// time.
    pub fn first_covers(&self) -> impl Iterator<Item = &str> {
        self.samples_from
            .iter()
            .take(6)
            .chain(self.sampled_by.iter().take(6))
            .filter_map(|recording| Some(recording.cover.as_ref()?.url.as_str()))
    }

    fn add_details(&mut self, details: &HashMap<String, Detail>) {
        for recording in std::iter::once(&mut self.recording)
            .chain(&mut self.samples_from)
            .chain(&mut self.sampled_by)
        {
            if let Some(detail) = details.get(&recording.id) {
                recording.year.clone_from(&detail.year);
                recording.cover.clone_from(&detail.cover);
                recording.spotify.clone_from(&detail.spotify);
            }
        }
    }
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Found {
    Connections(Box<Connections>),
    /// No MusicBrainz recording has the song's title and artist.
    Missing,
}

#[derive(Clone, Debug)]
pub struct View {
    pub request: u64,
    pub query: Query,
    /// The recordings explored before this one, most recent last.
    pub history: Vec<Query>,
    pub result: Loadable<Found>,
    /// Absent until visible, then pending or unavailable, or an attributed
    /// image: portraits, and covers the bulk lookup did not have.
    pub pictures: HashMap<images::Target, Option<images::Picture>>,
    /// The contributor whose Spotify page is being looked up.
    pub opening: Option<String>,
}

impl View {
    fn connections(&self) -> Option<&Connections> {
        match &self.result {
            Loadable::Loaded(Found::Connections(connections)) => Some(connections),
            _ => None,
        }
    }

    pub fn request_picture(&mut self, request: u64, target: &images::Target) -> bool {
        if request != self.request || self.pictures.contains_key(target) {
            return false;
        }
        let belongs = self.connections().is_some_and(|c| match target {
            images::Target::Artist(id) => c.contributors.iter().any(|artist| artist.id == *id),
            images::Target::Recording(id) => {
                c.detailed
                    && std::iter::once(&c.recording)
                        .chain(c.related())
                        .any(|r| r.id == *id && r.cover.is_none())
            }
        });
        if belongs {
            self.pictures.insert(target.clone(), None);
        }
        belongs
    }

    pub fn receive_picture(
        &mut self,
        request: u64,
        target: images::Target,
        picture: Option<images::Picture>,
    ) {
        if request == self.request
            && let Some(entry) = self.pictures.get_mut(&target)
            && entry.is_none()
        {
            *entry = picture;
        }
    }

    /// A stage of the answer. It cannot reopen a dismissed dialog or replace
    /// a newer song, and a failure never takes away what the view shows.
    pub fn receive(&mut self, request: u64, result: Result<Found, String>) {
        if self.request == request
            && !(result.is_err() && matches!(self.result, Loadable::Loaded(_)))
        {
            self.result = Loadable::from_result(result);
        }
    }

    /// The Spotify track a related recording is, where one is linked.
    pub fn spotify_track(&self, id: &str) -> Option<String> {
        self.connections()?.related_recording(id)?.spotify.clone()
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
        self.connections()?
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
        let target = images::Target::Artist(id.to_owned());
        if request != self.request || !matches!(self.pictures.get(&target), Some(None)) {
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
            self.receive_picture(request, images::Target::Artist(id.to_owned()), Some(photo));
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

/// Answers kept on the app side, so a view opens filled in: one looked up
/// ahead of time for the playing song, or one seen before. Only whole answers
/// are kept, never failures, which the next look asks for again.
#[derive(Default)]
pub struct Cache {
    found: VecDeque<(std::time::Instant, Query, Found)>,
    pictures: HashMap<images::Target, (std::time::Instant, images::Picture)>,
}

impl Cache {
    pub fn found(&self, query: &Query) -> Option<&Found> {
        self.found
            .iter()
            .find(|(at, kept, _)| kept.is(query) && at.elapsed() < KEEP)
            .map(|(_, _, found)| found)
    }

    pub fn keep_found(&mut self, query: Query, found: Found) {
        self.found
            .retain(|(at, kept, _)| !kept.is(&query) && at.elapsed() < KEEP);
        if self.found.len() == KEEP_FOUND {
            self.found.pop_front();
        }
        self.found
            .push_back((std::time::Instant::now(), query, found));
    }

    pub fn keep_picture(&mut self, target: images::Target, picture: images::Picture) {
        if self.pictures.len() >= KEEP_PICTURES {
            self.pictures.retain(|_, (at, _)| at.elapsed() < KEEP);
        }
        if self.pictures.len() >= KEEP_PICTURES
            && let Some(oldest) = self
                .pictures
                .iter()
                .min_by_key(|(_, (at, _))| *at)
                .map(|(target, _)| target.clone())
        {
            self.pictures.remove(&oldest);
        }
        self.pictures
            .insert(target, (std::time::Instant::now(), picture));
    }

    /// Every picture still fresh, for a new view.
    pub fn pictures(&self) -> HashMap<images::Target, Option<images::Picture>> {
        self.pictures
            .iter()
            .filter(|(_, (at, _))| at.elapsed() < KEEP)
            .map(|(target, (_, picture))| (target.clone(), Some(picture.clone())))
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

/// Who is waiting for an answer. A view the listener has open goes first;
/// a lookup made ahead of time waits for every open view's request.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Priority {
    Now,
    Later,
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
    /// Requests for an open view waiting for their MusicBrainz turn.
    urgent: AtomicUsize,
    turn_taken: Notify,
    /// Only one lookup made ahead of time queues for a turn at once, so an
    /// open view's request is never behind more than one of them.
    later: Mutex<()>,
    others: Semaphore,
    /// One fetch per URL at a time: a second asker waits and reads the cache.
    in_flight: std::sync::Mutex<HashMap<String, Arc<Mutex<()>>>>,
    cache: std::sync::Mutex<VecDeque<Cached>>,
    root: String,
    details_root: String,
}

/// An open view's request in line for its turn. It counts itself out even
/// when the view closes first and its task is cancelled; left counted, it
/// would hold back every lookup made ahead of time from then on.
struct Waiting<'a>(&'a Provider);

impl<'a> Waiting<'a> {
    fn new(provider: &'a Provider) -> Self {
        provider.urgent.fetch_add(1, Ordering::SeqCst);
        Self(provider)
    }
}

impl Drop for Waiting<'_> {
    fn drop(&mut self) {
        self.0.urgent.fetch_sub(1, Ordering::SeqCst);
        self.0.turn_taken.notify_waiters();
    }
}

impl Provider {
    pub fn new(http: Http) -> Self {
        Self {
            http,
            next_request: Mutex::new(Instant::now()),
            urgent: AtomicUsize::new(0),
            turn_taken: Notify::new(),
            later: Mutex::new(()),
            others: Semaphore::new(2),
            in_flight: std::sync::Mutex::new(HashMap::new()),
            cache: std::sync::Mutex::new(VecDeque::new()),
            root: ROOT.into(),
            details_root: DETAILS.into(),
        }
    }

    async fn get(&self, id: &str, query: &[(&str, String)], priority: Priority) -> Result<Value> {
        let mut url = reqwest::Url::parse(&format!("{}{id}", self.root))?;
        url.query_pairs_mut().extend_pairs(query);
        self.get_url(url, priority).await
    }

    fn cached(&self, key: &str) -> Option<Value> {
        let mut cache = self.cache.lock().unwrap_or_else(|p| p.into_inner());
        cache.retain(|entry| entry.at.elapsed() < CACHE_LIFETIME);
        cache
            .iter()
            .find(|entry| entry.key == key)
            .map(|entry| entry.value.clone())
    }

    async fn get_url(&self, url: reqwest::Url, priority: Priority) -> Result<Value> {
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
                None => self.fetch_url(url, &key, priority).await,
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

    /// Waits for the next MusicBrainz turn and claims it. A request made
    /// ahead of time never holds the turn while it waits, so a request for
    /// an open view arriving meanwhile goes first.
    async fn musicbrainz_turn(&self, priority: Priority) -> Result<()> {
        let busy = || anyhow::anyhow!("MusicBrainz is busy. Please try again later.");
        let mut next = match priority {
            Priority::Now => {
                let waiting = Waiting::new(self);
                let next = self.next_request.lock().await;
                drop(waiting);
                let wait = next.saturating_duration_since(Instant::now());
                if wait > Duration::from_secs(5) {
                    return Err(busy());
                }
                tokio::time::sleep(wait).await;
                next
            }
            Priority::Later => loop {
                let taken = self.turn_taken.notified();
                if self.urgent.load(Ordering::SeqCst) > 0 {
                    taken.await;
                    continue;
                }
                let next = self.next_request.lock().await;
                let wait = next.saturating_duration_since(Instant::now());
                if wait.is_zero() && self.urgent.load(Ordering::SeqCst) == 0 {
                    break next;
                }
                if wait > Duration::from_secs(5) {
                    return Err(busy());
                }
                drop(next);
                tokio::select! {
                    () = tokio::time::sleep(wait) => {}
                    () = taken => {}
                }
            },
        };
        *next = Instant::now() + SPACING;
        Ok(())
    }

    async fn fetch_url(&self, url: reqwest::Url, key: &str, priority: Priority) -> Result<Value> {
        let musicbrainz = key.starts_with(&self.root);
        let mut tries = 1;
        let mut response = loop {
            let later = match priority {
                Priority::Later => Some(self.later.lock().await),
                Priority::Now => None,
            };
            let _permit = if musicbrainz {
                self.musicbrainz_turn(priority).await?;
                None
            } else {
                Some(self.others.acquire().await?)
            };
            drop(later);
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
            if tries == TRIES || cooldown > LONGEST_RETRY {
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

    /// A song's connections, from the MusicBrainz recording that best matches
    /// it, never asking the listener to choose one. `update` gets each stage
    /// of the answer as it comes; the last one is returned.
    pub async fn fetch(
        &self,
        query: &Query,
        priority: Priority,
        mut update: impl FnMut(&Connections),
    ) -> Result<Found> {
        let found = match query {
            Query::Recording(recording) => Some(Candidate {
                connections: self.connections(&recording.id, priority).await?,
                credited: true,
            }),
            Query::Song { .. } => self.song(query, priority, &mut update).await?,
        };
        let Some(Candidate {
            mut connections,
            mut credited,
        }) = found
        else {
            return Ok(Found::Missing);
        };
        connections.searching = false;
        update(&connections);
        let id = connections.recording.id.clone();
        let ids: Vec<_> = std::iter::once(&connections.recording)
            .chain(connections.related())
            .map(|recording| recording.id.clone())
            .collect();
        // The writers' credits and the covers come from two services, so
        // neither waits for the other, and neither failing loses the samples.
        let credits = self.connections(&id, priority);
        let details = self.details(&ids, priority);
        tokio::pin!(credits, details);
        while !(credited && connections.detailed) {
            tokio::select! {
                full = &mut credits, if !credited => {
                    credited = true;
                    if let Ok(full) = full {
                        connections.contributors = full.contributors;
                    }
                }
                details = &mut details, if !connections.detailed => {
                    connections.detailed = true;
                    if let Ok(details) = details {
                        connections.add_details(&details);
                    }
                }
            }
            update(&connections);
        }
        Ok(Found::Connections(Box::new(connections)))
    }

    async fn song(
        &self,
        query: &Query,
        priority: Priority,
        update: &mut impl FnMut(&Connections),
    ) -> Result<Option<Candidate>> {
        let Query::Song {
            title,
            artist,
            first_artist,
            duration_ms,
            isrc,
            ..
        } = query
        else {
            return Ok(None);
        };
        let search_artist = if first_artist.is_empty() {
            artist
        } else {
            first_artist
        };
        let mut best: Option<Candidate> = None;
        // The song's own ISRC names its recording and brings its samples
        // along. Some are reused for several edits, so the length still
        // picks among them.
        if let Some(isrc) = isrc.as_deref().filter(|s| valid_isrc(s)) {
            let mut copies = self.by_isrc(isrc, priority).await?;
            let recordings: Vec<_> = copies.iter().map(|c| c.recording.clone()).collect();
            let ranked = best_matches(&recordings, title, artist, search_artist, *duration_ms);
            let has_samples = |id: &str| {
                copies
                    .iter()
                    .any(|c| c.recording.id == id && c.has_samples())
            };
            let chosen = ranked
                .iter()
                .find(|r| has_samples(&r.id))
                .or(ranked.first())
                .and_then(|r| copies.iter().position(|c| c.recording.id == r.id));
            if let Some(index) = chosen {
                let mut connections = copies.swap_remove(index);
                if connections.has_samples() {
                    return Ok(Some(Candidate {
                        connections,
                        credited: false,
                    }));
                }
                connections.searching = true;
                update(&connections);
                best = Some(Candidate {
                    connections,
                    credited: false,
                });
            }
        }
        // Then by name: a song's sample links are often entered on one of its
        // copies only, so a copy without any gives way to the next best.
        let found = match self.by_name(title, search_artist, priority).await {
            Ok(found) => found,
            Err(error) => return best.map(Some).ok_or(error),
        };
        let seen = best
            .as_ref()
            .map(|copy| copy.connections.recording.id.clone());
        let others = if best.is_some() { 1 } else { 2 };
        for recording in best_matches(&found, title, artist, search_artist, *duration_ms)
            .into_iter()
            .filter(|recording| Some(&recording.id) != seen.as_ref())
            .take(others)
        {
            let mut connections = match self.connections(&recording.id, priority).await {
                Ok(connections) => connections,
                Err(error) => return best.map(Some).ok_or(error),
            };
            if connections.has_samples() {
                return Ok(Some(Candidate {
                    connections,
                    credited: true,
                }));
            }
            if best.is_none() {
                connections.searching = true;
                update(&connections);
                best = Some(Candidate {
                    connections,
                    credited: true,
                });
            }
        }
        Ok(best)
    }

    async fn connections(&self, id: &str, priority: Priority) -> Result<Connections> {
        if !valid_id(id) {
            bail!("Invalid MusicBrainz recording ID");
        }
        let value = self
            .get(
                &format!("recording/{id}"),
                &[
                    (
                        "inc",
                        "recording-rels+artist-credits+artist-rels+work-rels+work-level-rels"
                            .into(),
                    ),
                    ("fmt", "json".into()),
                ],
                priority,
            )
            .await?;
        let connections = parse_connections(&value)?;
        if connections.recording.id != id {
            bail!("MusicBrainz returned a different recording");
        }
        Ok(connections)
    }

    /// Every recording with this ISRC, sample links and all. Only the
    /// writers are missing: MusicBrainz keeps them on the work, which this
    /// request cannot reach.
    async fn by_isrc(&self, isrc: &str, priority: Priority) -> Result<Vec<Connections>> {
        let value = self
            .get(
                &format!("isrc/{isrc}"),
                &[
                    ("inc", "artist-credits+recording-rels+artist-rels".into()),
                    ("fmt", "json".into()),
                ],
                priority,
            )
            .await?;
        if value.is_null() {
            return Ok(Vec::new());
        }
        Ok(value
            .get("recordings")
            .and_then(Value::as_array)
            .context("Missing MusicBrainz recordings")?
            .iter()
            .filter_map(|recording| parse_connections(recording).ok())
            .collect())
    }

    /// Recordings of this title and artist, or without any, of the title
    /// less what Spotify appends to it, such as " - Remastered 2011", which
    /// MusicBrainz leaves out.
    async fn by_name(
        &self,
        title: &str,
        artist: &str,
        priority: Priority,
    ) -> Result<Vec<Recording>> {
        let cleaned = crate::lyrics::clean_title(title);
        let titles = [Some(title), (cleaned != title).then_some(&*cleaned)];
        for title in titles.into_iter().flatten() {
            let found = self
                .search(
                    &format!(
                        "recording:\"{}\" AND artist:\"{}\"",
                        escape_search(title),
                        escape_search(artist)
                    ),
                    priority,
                )
                .await?;
            if !found.is_empty() {
                return Ok(found);
            }
        }
        Ok(Vec::new())
    }

    /// The year, cover and Spotify track of many recordings at once.
    async fn details(&self, ids: &[String], priority: Priority) -> Result<HashMap<String, Detail>> {
        let mut details = HashMap::new();
        for ids in ids.chunks(DETAILS_AT_ONCE) {
            let mut url = reqwest::Url::parse(&self.details_root)?;
            url.query_pairs_mut()
                .append_pair("recording_mbids", &ids.join(","))
                .append_pair("inc", "release");
            let value = match self.get_url(url, priority).await {
                Ok(value) => value,
                Err(error) if details.is_empty() => return Err(error),
                Err(_) => break,
            };
            if let Some(found) = value.as_object() {
                details.extend(
                    found
                        .iter()
                        .map(|(id, value)| (id.clone(), parse_detail(value))),
                );
            }
        }
        Ok(details)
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
                Priority::Now,
            )
            .await?;
        if value.get("id").and_then(Value::as_str) != Some(id) {
            return Ok(None);
        }
        Ok(images::spotify_artist_page(&value).and_then(|url| crate::link::parse(&url)))
    }

    async fn search(&self, query: &str, priority: Priority) -> Result<Vec<Recording>> {
        let value = self
            .get(
                "recording/",
                &[
                    ("query", query.into()),
                    ("limit", "25".into()),
                    ("fmt", "json".into()),
                ],
                priority,
            )
            .await?;
        let results = value
            .get("recordings")
            .and_then(Value::as_array)
            .context("Missing MusicBrainz recordings")?;
        let mut recordings = Vec::new();
        for value in results {
            if let Some(recording) = parse_recording(value)
                && !recordings.iter().any(|r: &Recording| r.id == recording.id)
            {
                recordings.push(recording);
            }
        }
        Ok(recordings)
    }
}

/// A recording of the song, and whether its writers are among its credits yet.
struct Candidate {
    connections: Connections,
    credited: bool,
}

#[derive(Default)]
struct Detail {
    year: Option<String>,
    cover: Option<images::Picture>,
    spotify: Option<String>,
}

fn parse_detail(value: &Value) -> Detail {
    Detail {
        year: value
            .pointer("/recording/first_release_date")
            .and_then(Value::as_str)
            .and_then(|date| date.get(..4))
            .filter(|year| year.bytes().all(|b| b.is_ascii_digit()))
            .map(str::to_owned),
        cover: images::release_cover(value.get("release")),
        spotify: value
            .pointer("/recording/url_rels")
            .and_then(Value::as_array)
            .and_then(|links| {
                links
                    .iter()
                    .find_map(|link| images::spotify_page(link.get("url")?.as_str()?, "track"))
            })
            .and_then(|url| crate::link::parse(&url)),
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

/// Whether a credit such as "A feat. B" or "A & B" starts with `artist`.
fn credit_starts_with(credit: &str, artist: &str) -> bool {
    let artist = normalized(artist);
    !artist.is_empty() && normalized(credit).starts_with(&artist)
}

/// The recordings of this song, best first: a plain copy before a noted
/// version such as a Dolby Atmos mix, then the closest length. Remixes,
/// live and sped-up versions carry another title and never match.
fn best_matches<'a>(
    candidates: &'a [Recording],
    title: &str,
    artist: &str,
    first_artist: &str,
    duration_ms: u32,
) -> Vec<&'a Recording> {
    let cleaned = crate::lyrics::clean_title(title);
    let mut matches: Vec<_> = candidates
        .iter()
        .enumerate()
        .filter(|(_, r)| {
            (same_name(&r.title, title) || same_name(&r.title, &cleaned))
                && (same_name(&r.artist, artist) || credit_starts_with(&r.artist, first_artist))
        })
        .collect();
    matches.sort_by_key(|(index, r)| {
        // "explicit" and "clean" only tell a song's edits apart.
        let noted = !matches!(
            r.disambiguation.to_lowercase().as_str(),
            "" | "explicit" | "clean" | "album version"
        );
        let distance = match r.duration_ms {
            Some(length) if duration_ms > 0 => length.abs_diff(duration_ms),
            _ => u32::MAX,
        };
        (noted, distance > 3000, distance, *index)
    });
    matches.into_iter().map(|(_, r)| r).collect()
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
        year: None,
        cover: None,
        spotify: None,
    })
}

pub fn parse_connections(value: &Value) -> Result<Connections> {
    let recording = parse_recording(value).context("Missing MusicBrainz recording")?;
    // Missing relations is a broken lookup, not evidence of no sample data.
    let relations = value
        .get("relations")
        .and_then(Value::as_array)
        .context("Missing MusicBrainz relationships")?;
    let mut connections = Connections {
        recording,
        contributors: contributors(value),
        samples_from: Vec::new(),
        sampled_by: Vec::new(),
        searching: false,
        detailed: false,
    };
    for relation in relations {
        if relation.get("type-id").and_then(Value::as_str) != Some(SAMPLES)
            || relation.get("target-type").and_then(Value::as_str) != Some("recording")
        {
            continue;
        }
        let Some(recording) = relation.get("recording").and_then(parse_recording) else {
            continue;
        };
        let list = match relation.get("direction").and_then(Value::as_str) {
            Some("forward") => &mut connections.samples_from,
            Some("backward") => &mut connections.sampled_by,
            _ => continue,
        };
        if recording.id != connections.recording.id && !list.iter().any(|r| r.id == recording.id) {
            list.push(recording);
        }
    }
    for list in [&mut connections.samples_from, &mut connections.sampled_by] {
        list.sort_by_key(|r| {
            (
                r.artist.to_lowercase(),
                r.title.to_lowercase(),
                r.id.clone(),
            )
        });
    }
    Ok(connections)
}

fn contributors(value: &Value) -> Vec<Contributor> {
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
    fn live_examples_preserve_both_sample_directions_and_exclude_remixes() {
        let rockafeller = parse_connections(&rockafeller()).unwrap();
        assert_eq!(rockafeller.samples_from.len(), 2);
        assert_eq!(rockafeller.sampled_by.len(), 4);
        assert!(
            rockafeller
                .samples_from
                .iter()
                .any(|r| r.title == "Sliced Tomatoes" && r.artist == "Just Brothers")
        );
        assert!(
            !rockafeller
                .samples_from
                .iter()
                .chain(&rockafeller.sampled_by)
                .any(|r| r.disambiguation.contains("remix"))
        );
        let tomatoes = parse_connections(
            &serde_json::from_str(include_str!("testdata/samples/tomatoes.json")).unwrap(),
        )
        .unwrap();
        assert!(
            rockafeller.sampled_by.iter().any(|r| r.artist.is_empty()),
            "[unknown] is not shown as an artist"
        );
        assert!(tomatoes.samples_from.is_empty());
        assert_eq!(tomatoes.sampled_by.len(), 2);
        assert!(
            tomatoes
                .sampled_by
                .iter()
                .any(|r| r.id == rockafeller.recording.id)
        );
    }

    #[test]
    fn recording_and_work_credits_merge_roles_by_artist_identity() {
        let connections = parse_connections(&rockafeller()).unwrap();
        let fatboy = connections
            .contributors
            .iter()
            .find(|c| c.name == "Fatboy Slim")
            .unwrap();
        assert_eq!(fatboy.roles, ["main artist", "producer", "writer"]);
        let simon = connections
            .contributors
            .iter()
            .find(|c| c.name == "Simon Thornton")
            .unwrap();
        assert_eq!(simon.roles, ["engineer", "mix"]);
        assert!(
            connections
                .contributors
                .iter()
                .any(|c| c.name == "John Barry" && c.roles == ["writer"])
        );
        assert!(
            connections
                .contributors
                .iter()
                .any(|c| c.name == "Winifred Terry" && c.roles == ["writer"])
        );
        assert_eq!(connections.contributors.len(), 4);
    }

    #[test]
    fn malformed_or_duplicate_relations_cannot_create_false_links() {
        let mut value = rockafeller();
        let relations = value["relations"].as_array_mut().unwrap();
        let sample = relations
            .iter()
            .find(|r| r["type-id"] == SAMPLES)
            .unwrap()
            .clone();
        relations.push(sample.clone());
        let mut malformed = sample.clone();
        malformed["recording"]["id"] = json!("../../artist/private");
        relations.push(malformed);
        let mut wrong_direction = sample;
        wrong_direction["direction"] = json!("unknown");
        relations.push(wrong_direction);
        let connections = parse_connections(&value).unwrap();
        assert_eq!(connections.samples_from.len(), 2);
        assert_eq!(connections.sampled_by.len(), 4);
        value.as_object_mut().unwrap().remove("relations");
        assert!(parse_connections(&value).is_err());
    }

    fn view(request: u64, result: Loadable<Found>) -> View {
        View {
            request,
            query: Query::Recording(parse_connections(&rockafeller()).unwrap().recording),
            history: Vec::new(),
            result,
            pictures: HashMap::new(),
            opening: None,
        }
    }

    fn loaded(request: u64) -> View {
        let mut connections = parse_connections(&rockafeller()).unwrap();
        connections.detailed = true;
        view(
            request,
            Loadable::Loaded(Found::Connections(Box::new(connections))),
        )
    }

    #[test]
    fn closed_and_reopened_views_ignore_old_results_and_keep_what_they_show() {
        let mut view = view(2, Loadable::Loading);
        view.receive(1, Ok(Found::Missing));
        assert!(view.result.is_loading());
        view.receive(2, Err("offline".into()));
        assert_eq!(view.result, Loadable::Failed("offline".into()));
        let mut view = loaded(2);
        view.receive(2, Err("offline".into()));
        assert!(matches!(view.result, Loadable::Loaded(_)));
    }

    #[test]
    fn pictures_are_requested_once_and_stale_or_unrequested_images_are_ignored() {
        let mut view = loaded(7);
        let Loadable::Loaded(Found::Connections(connections)) = &mut view.result else {
            unreachable!()
        };
        let target = images::Target::Recording(connections.samples_from[0].id.clone());
        let covered = images::Target::Recording(connections.samples_from[1].id.clone());
        let other = images::Target::Artist("661e20c8-3d82-4da2-94a2-97d9e11691c0".into());
        let photo = images::Picture {
            url: "https://coverartarchive.org/image".into(),
            source: "https://musicbrainz.org/release/source".into(),
            credit: "Cover Art Archive".into(),
        };
        connections.samples_from[1].cover = Some(photo.clone());
        connections.detailed = false;
        // The bulk lookup may still bring this cover.
        assert!(!view.request_picture(7, &target));
        let Loadable::Loaded(Found::Connections(connections)) = &mut view.result else {
            unreachable!()
        };
        connections.detailed = true;
        assert!(!view.request_picture(7, &covered));
        assert!(!view.request_picture(6, &target));
        assert!(!view.request_picture(7, &images::Target::Recording("unrelated".into())));
        assert!(view.request_picture(7, &target));
        assert!(!view.request_picture(7, &target));
        view.receive_picture(6, target.clone(), Some(photo.clone()));
        assert!(view.pictures[&target].is_none());
        view.receive_picture(7, other.clone(), Some(photo.clone()));
        assert!(!view.pictures.contains_key(&other));
        view.receive_picture(7, target.clone(), Some(photo.clone()));
        assert_eq!(view.pictures[&target], Some(photo));
        // A missing portrait is a completed lookup, not a request every frame.
        assert!(view.request_picture(7, &other));
        view.receive_picture(7, other.clone(), None);
        assert!(!view.request_picture(7, &other));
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
        let target = images::Target::Artist(fatboy.into());
        let mut view = loaded(3);
        view.opening = Some(fatboy.into());
        // Spotify is asked once the portrait is shown, and a miss leaves it
        // to MusicBrainz.
        assert_eq!(view.unpictured_artist(3, fatboy), None);
        assert!(view.request_picture(3, &target));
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
        let photo = view.pictures[&target].clone().unwrap();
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
        assert_eq!(view.pictures[&target], Some(photo));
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
    /// and 404 without one. Requests to both services are kept in order.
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
        provider.details_root = format!("http://{address}/bulk/");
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

    /// The paths asked for, without the query or headers.
    fn paths(seen: &Seen) -> Vec<String> {
        seen.lock()
            .unwrap()
            .iter()
            .map(|(request, _)| {
                let target = request.split(' ').nth(1).unwrap();
                target.split('?').next().unwrap().to_owned()
            })
            .collect()
    }

    async fn fetch(provider: &Provider, query: &Query) -> Result<Found> {
        provider.fetch(query, Priority::Now, |_| {}).await
    }

    fn song() -> Query {
        Query::Song {
            title: "The Rockafeller Skank".into(),
            artist: "Fatboy Slim".into(),
            first_artist: "Fatboy Slim".into(),
            duration_ms: 413_880,
            isrc: Some("GBBMQ9800025".into()),
            cover: None,
        }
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

    fn by_name() -> Query {
        let Query::Song {
            title,
            artist,
            first_artist,
            duration_ms,
            cover,
            ..
        } = song()
        else {
            unreachable!()
        };
        Query::Song {
            title,
            artist,
            first_artist,
            duration_ms,
            isrc: None,
            cover,
        }
    }

    fn opened(found: &Found) -> &str {
        match found {
            Found::Connections(c) => &c.recording.id,
            Found::Missing => "missing",
        }
    }

    /// What MusicBrainz lists of a recording under its ISRC: no writers.
    fn listed(mut recording: Value) -> Value {
        recording["relations"]
            .as_array_mut()
            .unwrap()
            .retain(|relation| relation["target-type"] != "work");
        recording
    }

    /// The song's ISRC answers with its samples in one request, which show
    /// at once. The writers and every cover then come together.
    #[tokio::test]
    async fn the_isrc_brings_the_samples_then_credits_and_covers_fill_in() {
        let album = rockafeller();
        let mut edit = copy(1, Some(238_640), "");
        edit["relations"] = json!([]);
        let (provider, seen) = server(vec![
            (
                "/ws/isrc/GBBMQ9800025",
                ok(json!({"recordings": [listed(edit), listed(album.clone())]})),
            ),
            ("/ws/recording/4e5f16e7", ok(album)),
            (
                "/bulk/",
                ok(json!({"7da4bc62-6876-4f21-9f01-1c79967df855": {
                    "recording": {
                        "first_release_date": "1972-05",
                        "url_rels": [
                            {"type": "streaming", "url": "https://tidal.com/track/1"},
                            {"type": "free streaming", "url": "https://open.spotify.com/track/2gZUPNdnz5Y45eiGxpHGSc"}
                        ]
                    },
                    "release": {"caa_id": 28665744679_u64, "caa_release_mbid": "5d617966-5ef7-46ea-96c7-1e43ee7b5d5b"}
                }})),
            ),
        ])
        .await;
        let mut stages = Vec::new();
        let found = provider
            .fetch(&song(), Priority::Now, |c| stages.push(c.clone()))
            .await
            .unwrap();
        assert_eq!(stages.len(), 3);
        assert_eq!(stages[0].sampled_by.len(), 4);
        assert_eq!(stages[0].samples_from.len(), 2);
        assert!(!stages[0].searching && !stages[0].detailed);
        assert!(
            !stages[0]
                .contributors
                .iter()
                .any(|c| c.name == "John Barry")
        );
        let Found::Connections(whole) = &found else {
            panic!("found by its ISRC");
        };
        assert_eq!(**whole, *stages.last().unwrap());
        assert!(whole.contributors.iter().any(|c| c.name == "John Barry"));
        let tomatoes = whole
            .related_recording("7da4bc62-6876-4f21-9f01-1c79967df855")
            .unwrap();
        assert_eq!(tomatoes.year.as_deref(), Some("1972"));
        assert_eq!(
            tomatoes.spotify.as_deref(),
            Some("spotify:track:2gZUPNdnz5Y45eiGxpHGSc")
        );
        assert_eq!(
            tomatoes.cover.as_ref().unwrap().url,
            "https://coverartarchive.org/release/5d617966-5ef7-46ea-96c7-1e43ee7b5d5b/28665744679-250.jpg"
        );
        assert_eq!(whole.first_covers().count(), 1);

        // Everything is cached: asking again sends nothing.
        assert_eq!(fetch(&provider, &song()).await.unwrap(), found);
        let requests = seen.lock().unwrap();
        assert_eq!(requests.len(), 3, "one request for all the covers");
        assert!(requests[0].0.contains("Spotifast/"));
        let turns: Vec<_> = requests
            .iter()
            .filter(|(request, _)| request.starts_with("GET /ws/"))
            .collect();
        assert!(turns[1].0.contains("work-level-rels"));
        assert!(turns[1].1.duration_since(turns[0].1) >= Duration::from_secs(1));
        for (request, _) in requests.iter() {
            assert!(!request.to_lowercase().contains("authorization:"));
        }
    }

    #[tokio::test]
    async fn samples_survive_when_the_credits_and_covers_fail() {
        let (provider, _) = server(vec![(
            "/ws/isrc/",
            ok(json!({"recordings": [listed(rockafeller())]})),
        )])
        .await;
        let Found::Connections(found) = fetch(&provider, &song()).await.unwrap() else {
            panic!("found by its ISRC");
        };
        assert_eq!(found.sampled_by.len(), 4);
        assert!(found.detailed && !found.searching);
    }

    #[tokio::test]
    async fn searches_name_the_first_artist_then_drop_spotify_title_suffixes() {
        let empty = || ok(json!({"recordings": []}));
        let (provider, seen) = server(vec![
            ("/ws/recording/", empty()),
            ("/ws/recording/", empty()),
        ])
        .await;
        let query = Query::Song {
            title: "The Rockafeller Skank - Remastered 2015".into(),
            artist: "Fatboy Slim, Guest".into(),
            first_artist: "Fatboy Slim".into(),
            duration_ms: 413_880,
            isrc: None,
            cover: None,
        };
        assert_eq!(fetch(&provider, &query).await.unwrap(), Found::Missing);
        let requests = seen.lock().unwrap();
        assert_eq!(
            search_query(&requests[0].0),
            "recording:\"The Rockafeller Skank \\- Remastered 2015\" AND artist:\"Fatboy Slim\""
        );
        assert_eq!(
            search_query(&requests[1].0),
            "recording:\"The Rockafeller Skank\" AND artist:\"Fatboy Slim\""
        );
    }

    #[tokio::test]
    async fn the_best_copy_opens_without_asking_which_recording_is_the_song() {
        let mut remix = copy(4, Some(413_880), "");
        remix["title"] = json!("The Rockafeller Skank (remix)");
        let found = json!({"recordings": [
            copy(1, Some(413_880), "Dolby Atmos mix"),
            copy(2, Some(433_880), ""),
            copy(5, None, ""),
            remix,
            copy(3, Some(412_000), "explicit"),
        ]});
        let (provider, _) = server(vec![
            ("/ws/recording/?", ok(found)),
            ("000000000003?", ok(copy(3, Some(412_000), "explicit"))),
        ])
        .await;
        assert_eq!(
            opened(&fetch(&provider, &by_name()).await.unwrap()),
            "00000000-0000-4000-8000-000000000003"
        );
    }

    fn bare(n: u8, length: u32) -> Value {
        let mut recording = copy(n, Some(length), "");
        recording["relations"] = json!([]);
        recording
    }

    /// The song's own recording shows its credits while a copy that has the
    /// sample links is looked for, and gives way to it.
    #[tokio::test]
    async fn a_copy_without_sample_links_gives_way_to_the_next_best() {
        let listing =
            || json!({"recordings": [copy(1, Some(413_880), ""), copy(2, Some(414_000), "")]});
        let (provider, seen) = server(vec![
            ("/ws/isrc/", ok(json!({"recordings": [bare(1, 413_880)]}))),
            ("/ws/recording/?", ok(listing())),
            ("000000000002?", ok(copy(2, Some(414_000), ""))),
        ])
        .await;
        let mut stages = Vec::new();
        let found = provider
            .fetch(&song(), Priority::Now, |c| {
                stages.push((c.recording.id.clone(), c.searching));
            })
            .await
            .unwrap();
        assert_eq!(opened(&found), "00000000-0000-4000-8000-000000000002");
        assert_eq!(
            stages[..2],
            [
                ("00000000-0000-4000-8000-000000000001".into(), true),
                ("00000000-0000-4000-8000-000000000002".into(), false)
            ]
        );
        assert_eq!(
            paths(&seen)[..3],
            [
                "/ws/isrc/GBBMQ9800025",
                "/ws/recording/",
                "/ws/recording/00000000-0000-4000-8000-000000000002"
            ]
        );

        // When no copy has any, the best one still shows its contributors.
        let (provider, _) = server(vec![
            ("/ws/recording/?", ok(listing())),
            ("000000000001?", ok(bare(1, 413_880))),
            ("000000000002?", ok(bare(2, 414_000))),
        ])
        .await;
        let found = fetch(&provider, &by_name()).await.unwrap();
        assert_eq!(opened(&found), "00000000-0000-4000-8000-000000000001");
        assert!(matches!(found, Found::Connections(c) if !c.searching));
    }

    #[tokio::test]
    async fn an_unknown_isrc_or_one_of_another_title_falls_back_to_the_name_search() {
        let mut other = copy(1, Some(413_880), "");
        other["title"] = json!("Praise You");
        for isrc in [ok(json!({"recordings": [other]})), not_found()] {
            let (provider, seen) = server(vec![
                ("/ws/isrc/", isrc),
                (
                    "/ws/recording/?",
                    ok(json!({"recordings": [copy(2, Some(413_880), "explicit")]})),
                ),
                ("000000000002?", ok(copy(2, Some(413_880), "explicit"))),
            ])
            .await;
            assert_eq!(
                opened(&fetch(&provider, &song()).await.unwrap()),
                "00000000-0000-4000-8000-000000000002"
            );
            assert_eq!(
                search_query(&seen.lock().unwrap()[1].0),
                "recording:\"The Rockafeller Skank\" AND artist:\"Fatboy Slim\""
            );
        }
    }

    /// MusicBrainz turns requests away when busy and asks for another try a
    /// second later. That is not a failure to show.
    #[tokio::test]
    async fn a_short_refusal_is_tried_again_and_a_long_one_keeps_its_cooldown() {
        let (provider, seen) = server(vec![
            ("/ws/isrc/", busy("1")),
            (
                "/ws/isrc/",
                ok(json!({"recordings": [listed(rockafeller())]})),
            ),
        ])
        .await;
        assert!(matches!(
            fetch(&provider, &song()).await.unwrap(),
            Found::Connections(_)
        ));
        {
            let requests = seen.lock().unwrap();
            assert!(requests[1].1.duration_since(requests[0].1) >= Duration::from_secs(1));
        }

        let (provider, seen) = server(vec![("/ws/isrc/", busy("120"))]).await;
        assert!(fetch(&provider, &song()).await.is_err());
        assert_eq!(seen.lock().unwrap().len(), 1);
        let next = *provider.next_request.lock().await;
        assert!(next.duration_since(Instant::now()) > Duration::from_secs(115));
        assert!(provider.cache.lock().unwrap().is_empty());
    }

    #[tokio::test]
    async fn oversized_and_invalid_json_are_errors_not_empty_results() {
        for body in ["a".repeat(MAX_BODY + 1), "not json".into()] {
            let (provider, _) = server(vec![("/ws/isrc/", answer("200 OK", &body))]).await;
            assert!(fetch(&provider, &song()).await.is_err());
        }
    }

    #[tokio::test]
    async fn a_cover_the_bulk_lookup_lacks_comes_from_a_release_of_that_recording() {
        let id = "5d617966-5ef7-46ea-96c7-1e43ee7b5d5b";
        let recording = "7da4bc62-6876-4f21-9f01-1c79967df855";
        let (provider, seen) = server(vec![(
            "/ws/release?",
            ok(json!({"releases":[{
                "id":id, "status":"Official", "cover-art-archive":{"front":true}
            }]})),
        )])
        .await;
        let target = images::Target::Recording(recording.into());
        let first = provider.picture(&target, None).await.unwrap().unwrap();
        assert!(first.url.ends_with(&format!("{id}/front-250")));
        assert_eq!(provider.picture(&target, None).await.unwrap(), Some(first));
        {
            let requests = seen.lock().unwrap();
            assert_eq!(requests.len(), 1);
            assert!(requests[0].0.contains(&format!("recording={recording}&")));
        }
        let provider = Provider::new(Http::unavailable("must not connect".into()));
        assert!(
            provider
                .picture(&images::Target::Artist("../../other".into()), None)
                .await
                .unwrap()
                .is_none()
        );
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

    /// An open view's request goes before a lookup made ahead of time that
    /// was waiting longer, and the turns stay spaced.
    #[tokio::test]
    async fn open_views_go_before_lookups_made_ahead_of_time() {
        let (provider, seen) = server(vec![
            ("/ws/first", ok(json!({}))),
            ("/ws/later", ok(json!({}))),
            ("/ws/now", ok(json!({}))),
        ])
        .await;
        let provider = Arc::new(provider);
        provider.get("first", &[], Priority::Now).await.unwrap();
        let later = tokio::spawn({
            let provider = Arc::clone(&provider);
            async move { provider.get("later", &[], Priority::Later).await }
        });
        tokio::time::sleep(Duration::from_millis(100)).await;
        provider.get("now", &[], Priority::Now).await.unwrap();
        later.await.unwrap().unwrap();
        assert_eq!(paths(&seen), ["/ws/first", "/ws/now", "/ws/later"]);
        for pair in seen.lock().unwrap().windows(2) {
            assert!(pair[1].1.duration_since(pair[0].1) >= Duration::from_secs(1));
        }
    }

    /// Closing a view cancels its request, wherever that is in the line.
    #[tokio::test]
    async fn a_view_closed_while_waiting_does_not_hold_back_later_lookups() {
        let (provider, _) = server(vec![("/ws/later", ok(json!({})))]).await;
        let turn = provider.next_request.lock().await;
        let closed = provider.get("closed", &[], Priority::Now);
        assert!(
            tokio::time::timeout(Duration::from_millis(50), closed)
                .await
                .is_err()
        );
        drop(turn);
        tokio::time::timeout(
            Duration::from_secs(5),
            provider.get("later", &[], Priority::Later),
        )
        .await
        .expect("no request is waiting any more")
        .unwrap();
    }

    /// A view opened while the same lookup is on its way ahead of time
    /// waits for that answer instead of asking again.
    #[tokio::test]
    async fn the_same_request_is_sent_once_however_many_ask() {
        let (provider, seen) = server(vec![("/ws/same", ok(json!({"n": 1})))]).await;
        let (a, b) = tokio::join!(
            provider.get("same", &[], Priority::Later),
            provider.get("same", &[], Priority::Now)
        );
        assert_eq!(a.unwrap(), b.unwrap());
        assert_eq!(seen.lock().unwrap().len(), 1);
        assert!(provider.in_flight.lock().unwrap().is_empty());
    }

    #[test]
    fn the_app_keeps_answers_whatever_is_known_of_the_songs_cover() {
        let connections = parse_connections(&rockafeller()).unwrap();
        let mut cache = Cache::default();
        assert!(cache.found(&song()).is_none());
        cache.keep_found(song(), Found::Missing);
        cache.keep_found(song(), Found::Connections(Box::new(connections)));
        let mut with_cover = song();
        if let Query::Song { cover, .. } = &mut with_cover {
            *cover = Some("https://i.scdn.co/image/cover".into());
        }
        assert!(matches!(
            cache.found(&with_cover),
            Some(Found::Connections(_))
        ));
        assert!(cache.found(&by_name()).is_none());
        cache.clear();
        assert!(cache.found(&song()).is_none());
    }

    /// Times the real services. Not part of the ordinary suite: run it with
    /// `cargo test --lib samples_from_the_real_services -- --ignored --nocapture`.
    #[tokio::test]
    #[ignore = "asks MusicBrainz and ListenBrainz"]
    async fn samples_from_the_real_services() {
        for (title, artist, isrc, duration_ms) in [
            ("Stronger", "Kanye West", Some("USUM70741299"), 311_866),
            (
                "The Rockafeller Skank",
                "Fatboy Slim",
                Some("GBBMQ9800025"),
                413_880,
            ),
            ("Amen, Brother", "The Winstons", None, 155_000),
        ] {
            let provider = Provider::new(Http::new(crate::http::plain_client()));
            let query = Query::Song {
                title: title.into(),
                artist: artist.into(),
                first_artist: artist.into(),
                duration_ms,
                isrc: isrc.map(str::to_owned),
                cover: None,
            };
            let start = Instant::now();
            let found = provider
                .fetch(&query, Priority::Now, |c| {
                    println!(
                        "{title}: {:>5} ms, {} used, {} by, {} credits, {} covers, {} linked{}",
                        start.elapsed().as_millis(),
                        c.samples_from.len(),
                        c.sampled_by.len(),
                        c.contributors.len(),
                        c.related().filter(|r| r.cover.is_some()).count(),
                        c.related().filter(|r| r.spotify.is_some()).count(),
                        if c.searching { ", searching" } else { "" }
                    );
                })
                .await;
            assert!(matches!(found, Ok(Found::Connections(_))), "{found:?}");
        }
    }
}
