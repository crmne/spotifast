//! Local listening statistics.
//!
//! [`crate::history`] keeps the last few hundred plays, which is too short to
//! say what a year held. This log keeps every counted play in a compact form
//! and answers "what did I listen to most this week, month or year" from it.
//! It is written beside the play history and never leaves the computer.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

/// Most plays kept, about twenty years of heavy listening.
const KEPT: usize = 200_000;

/// How many names a ranking lists before it is asked to list them all.
pub const TOP: usize = 10;

const DAY: i64 = 24 * 60 * 60;

/// One counted play.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Listen {
    /// When it counted, in Unix seconds.
    pub at: i64,
    #[serde(default)]
    pub uri: String,
    #[serde(default)]
    pub title: String,
    #[serde(default)]
    pub artists: Vec<String>,
    #[serde(default)]
    pub album: String,
    /// The song's length, which stands for the time it was listened to.
    #[serde(default)]
    pub ms: u32,
    /// The cover to show beside it. Plays counted before covers were kept
    /// have none.
    #[serde(default)]
    pub art: String,
    /// Spotify's ids, to open the artists and the album from the page.
    /// Plays counted before they were kept have none.
    #[serde(default)]
    pub artist_ids: Vec<String>,
    #[serde(default)]
    pub album_id: String,
}

/// The stretch of time a summary covers, counted back from now.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Period {
    Week,
    Month,
    Year,
    All,
}

impl Period {
    fn seconds(self) -> Option<i64> {
        match self {
            Period::Week => Some(7 * DAY),
            Period::Month => Some(30 * DAY),
            Period::Year => Some(365 * DAY),
            Period::All => None,
        }
    }
}

/// A name and how often it was played.
#[derive(Clone, Debug, PartialEq)]
pub struct Ranked {
    pub name: String,
    /// What goes beside the name: a song's artists, an album's artist.
    pub detail: String,
    /// A cover for it, from one of its plays, if any kept one.
    pub art: String,
    /// What opens or plays it: an artist's or album's id, a song's URI.
    /// Empty when no play of it kept one.
    pub id: String,
    pub plays: usize,
}

/// What a period held.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Summary {
    pub plays: usize,
    pub listened_ms: u64,
    pub artists: Vec<Ranked>,
    pub songs: Vec<Ranked>,
    pub albums: Vec<Ranked>,
    /// Plays by the hour of the day, in local time, from midnight.
    pub hours: [u32; 24],
    /// Plays by the day of the week, Monday first, in local time.
    pub weekdays: [u32; 7],
}

/// The plays counted here, oldest first.
#[derive(Default)]
pub struct Stats {
    listens: Vec<Listen>,
    /// Set when the in-memory list differs from the file.
    dirty: bool,
    /// Set by the file writer when a handed-over write failed.
    failed: Arc<AtomicBool>,
}

impl Stats {
    /// Reads the log, or returns an empty one if the file is unreadable.
    pub fn load(path: &Path) -> Self {
        let listens = std::fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Vec<Listen>>(&text).ok())
            .unwrap_or_default();
        Self {
            listens,
            ..Self::default()
        }
    }

    pub fn len(&self) -> usize {
        self.listens.len()
    }

    pub fn is_empty(&self) -> bool {
        self.listens.is_empty()
    }

    /// Hands the log to `files` if it changed since the last save. A write
    /// that fails leaves it to be written by the next save.
    pub fn save(&mut self, files: &fastframe_file::Writer, path: &Path) {
        let failed = self.failed.swap(false, Ordering::SeqCst);
        if !std::mem::take(&mut self.dirty) && !failed {
            return;
        }
        match serde_json::to_string(&self.listens) {
            Ok(text) => {
                // Written whole and private, as the play history is.
                let failed = self.failed.clone();
                files.write_or(path, text, fastframe_file::Access::Private, move || {
                    failed.store(true, Ordering::SeqCst)
                });
            }
            Err(error) => {
                self.dirty = true;
                log::warn!("could not write the listening statistics: {error}");
            }
        }
    }

    /// Writes down that `track` was played at `at`.
    pub fn record(&mut self, track: &crate::api::models::Track, at: jiff::Timestamp) {
        let named: Vec<_> = track
            .artists
            .iter()
            .filter(|artist| !artist.name.is_empty())
            .collect();
        self.listens.push(Listen {
            at: at.as_second(),
            uri: track.uri.clone(),
            title: track.name.clone(),
            artists: named.iter().map(|artist| artist.name.clone()).collect(),
            artist_ids: named
                .iter()
                .map(|artist| artist.id.clone().unwrap_or_default())
                .collect(),
            album_id: track
                .album
                .as_ref()
                .map(|album| album.id.clone())
                .unwrap_or_default(),
            album: track
                .album
                .as_ref()
                .map(|album| album.name.clone())
                .unwrap_or_default(),
            ms: track.duration_ms,
            art: track
                .album
                .as_ref()
                .and_then(|album| album.images.first())
                .map(|image| image.url.clone())
                .unwrap_or_default(),
        });
        if self.listens.len() > KEPT {
            let extra = self.listens.len() - KEPT;
            self.listens.drain(..extra);
        }
        self.dirty = true;
    }

    pub fn clear(&mut self) {
        if self.listens.is_empty() {
            return;
        }
        self.listens.clear();
        self.dirty = true;
    }

    /// What `period` ending at `now` (Unix seconds) held.
    pub fn summary(&self, period: Period, now: i64) -> Summary {
        let since = period.seconds().map(|seconds| now - seconds);
        let mut summary = Summary::default();
        let zone = jiff::tz::TimeZone::system();
        let mut artists: HashMap<String, Ranked> = HashMap::new();
        let mut songs: HashMap<String, Ranked> = HashMap::new();
        let mut albums: HashMap<String, Ranked> = HashMap::new();
        for listen in self
            .listens
            .iter()
            .filter(|listen| since.is_none_or(|since| listen.at >= since))
        {
            summary.plays += 1;
            summary.listened_ms += u64::from(listen.ms);
            if let Ok(at) = jiff::Timestamp::from_second(listen.at) {
                let local = at.to_zoned(zone.clone());
                summary.hours[local.hour() as usize % 24] += 1;
                let day = local.weekday().to_monday_zero_offset() as usize;
                summary.weekdays[day % 7] += 1;
            }
            let by = listen.artists.join(", ");
            for (index, artist) in listen.artists.iter().enumerate() {
                let id = listen.artist_ids.get(index).map_or("", String::as_str);
                count(&mut artists, artist.clone(), artist, "", &listen.art, id);
            }
            if !listen.title.is_empty() {
                let key = if listen.uri.is_empty() {
                    format!("{}\u{0}{by}", listen.title)
                } else {
                    listen.uri.clone()
                };
                count(
                    &mut songs,
                    key,
                    &listen.title,
                    &by,
                    &listen.art,
                    &listen.uri,
                );
            }
            if !listen.album.is_empty() {
                let first = listen.artists.first().map(String::as_str).unwrap_or("");
                let key = format!("{}\u{0}{first}", listen.album);
                count(
                    &mut albums,
                    key,
                    &listen.album,
                    first,
                    &listen.art,
                    &listen.album_id,
                );
            }
        }
        summary.artists = ranked(artists);
        summary.songs = ranked(songs);
        summary.albums = ranked(albums);
        summary
    }
}

/// Adds one play to `name`'s tally under `key`.
fn count(
    tally: &mut HashMap<String, Ranked>,
    key: String,
    name: &str,
    detail: &str,
    art: &str,
    id: &str,
) {
    tally
        .entry(key)
        .and_modify(|ranked| {
            ranked.plays += 1;
            if ranked.art.is_empty() {
                ranked.art = art.to_string();
            }
            if ranked.id.is_empty() {
                ranked.id = id.to_string();
            }
        })
        .or_insert_with(|| Ranked {
            name: name.to_string(),
            detail: detail.to_string(),
            art: art.to_string(),
            id: id.to_string(),
            plays: 1,
        });
}

/// The most played first, then by name.
fn ranked(tally: HashMap<String, Ranked>) -> Vec<Ranked> {
    let mut list: Vec<Ranked> = tally.into_values().collect();
    list.sort_by(|a, b| b.plays.cmp(&a.plays).then_with(|| a.name.cmp(&b.name)));
    list
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::api::models::{Album, ArtistRef, Track};

    fn track(uri: &str, name: &str, artists: &[&str], album: &str) -> Track {
        Track {
            uri: uri.into(),
            name: name.into(),
            duration_ms: 180_000,
            artists: artists
                .iter()
                .map(|name| ArtistRef {
                    name: (*name).into(),
                    ..Default::default()
                })
                .collect(),
            album: Some(Album {
                name: album.into(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    fn at(seconds: i64) -> jiff::Timestamp {
        jiff::Timestamp::from_second(seconds).unwrap()
    }

    #[test]
    fn a_period_counts_only_its_own_plays_and_ranks_the_most_played_first() {
        let mut stats = Stats::default();
        let now = 100 * DAY;
        stats.record(&track("a", "One", &["X"], "Album"), at(now - DAY));
        stats.record(&track("a", "One", &["X"], "Album"), at(now - 2 * DAY));
        stats.record(&track("b", "Two", &["Y", "X"], "Other"), at(now - 3 * DAY));
        stats.record(&track("c", "Old", &["Z"], "Gone"), at(now - 40 * DAY));

        let week = stats.summary(Period::Week, now);
        assert_eq!(week.plays, 3);
        assert_eq!(week.listened_ms, 3 * 180_000);
        assert_eq!(week.songs[0].name, "One");
        assert_eq!(week.songs[0].plays, 2);
        assert_eq!(week.artists[0].name, "X");
        assert_eq!(week.artists[0].plays, 3);
        assert_eq!(week.artists[1].name, "Y");
        assert!(week.artists.iter().all(|artist| artist.name != "Z"));

        assert_eq!(stats.summary(Period::Month, now).plays, 3);
        assert_eq!(stats.summary(Period::Year, now).plays, 4);
        assert_eq!(stats.summary(Period::All, now).plays, 4);
    }
}
