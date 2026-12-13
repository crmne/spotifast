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
    /// Milliseconds actually listened to, once known. Plays counted before
    /// this was kept have 0, and count as the whole song.
    #[serde(default)]
    pub heard: u32,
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

/// How long one bar of the activity chart stands for.
#[derive(Clone, Copy, PartialEq)]
enum Step {
    Day,
    Week,
    Month,
}

/// One bar of the activity chart: a stretch of time and its plays.
#[derive(Clone, Debug, PartialEq)]
pub struct Bucket {
    /// The stretch in full, for the tooltip.
    pub label: String,
    /// Where it starts, for the axis.
    pub short: String,
    pub plays: u32,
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
    /// Plays over the period, oldest bar first: by day for a week or month,
    /// by week for a year, by month for all time.
    pub activity: Vec<Bucket>,
    /// Artists and songs first heard in the period, or `None` when the log
    /// is not older than the period and cannot tell new from old.
    pub discoveries: Option<(usize, usize)>,
    /// The most days in a row with a play, and the run that reaches today
    /// (or yesterday, while today has no play yet), within the period.
    pub longest_streak: u32,
    pub current_streak: u32,
}

/// The plays counted here, oldest first.
#[derive(Default)]
pub struct Stats {
    listens: Vec<Listen>,
    /// The URIs of every song in the log, to tell heard from unheard.
    heard: std::collections::HashSet<String>,
    /// Set when the in-memory list differs from the file.
    dirty: bool,
    /// Set when the last play's listened time changed since the last save.
    heard_pending: bool,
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
        let heard = listens
            .iter()
            .filter(|listen| !listen.uri.is_empty())
            .map(|listen| listen.uri.clone())
            .collect();
        Self {
            listens,
            heard,
            ..Self::default()
        }
    }

    /// Whether a song of this URI has a play in the log.
    pub fn has_heard(&self, uri: &str) -> bool {
        self.heard.contains(uri)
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

    /// Adds the plays in `history`, Spotify's list of what was played lately,
    /// that the log does not have: those heard elsewhere, such as on a phone,
    /// or while this app was closed. A play is the log's own when it has the
    /// same song at about the same time, so what this app wrote down itself
    /// is not counted twice. Returns how many were added.
    pub fn absorb_recent(&mut self, history: &[crate::api::models::PlayHistory]) -> usize {
        let mut added = 0;
        for item in history {
            let Some(at) = item
                .played_at
                .as_deref()
                .and_then(|text| text.parse::<jiff::Timestamp>().ok())
                .map(|at| at.as_second())
            else {
                continue;
            };
            if item.track.uri.is_empty() {
                continue;
            }
            // Spotify stamps the end of a play and this app its 30th second.
            let slack = i64::from(item.track.duration_ms / 1000) + 90;
            let known = self
                .listens
                .iter()
                .rev()
                .take_while(|listen| listen.at >= at - slack)
                .any(|listen| listen.uri == item.track.uri && (listen.at - at).abs() <= slack);
            if known {
                continue;
            }
            let place = self.listens.partition_point(|listen| listen.at <= at);
            self.listens.insert(place, listen_of(&item.track, at));
            self.heard.insert(item.track.uri.clone());
            added += 1;
        }
        if added > 0 {
            if self.listens.len() > KEPT {
                let extra = self.listens.len() - KEPT;
                self.listens.drain(..extra);
            }
            self.dirty = true;
        }
        added
    }

    /// Writes down that `track` was played at `at`.
    pub fn record(&mut self, track: &crate::api::models::Track, at: jiff::Timestamp) {
        if !track.uri.is_empty() {
            self.heard.insert(track.uri.clone());
        }
        self.listens.push(listen_of(track, at.as_second()));
        if self.listens.len() > KEPT {
            let extra = self.listens.len() - KEPT;
            self.listens.drain(..extra);
        }
        self.dirty = true;
    }

    /// Records how long of the last play, if it is of `uri`, was listened to.
    /// It changes with every pass while the song plays, so the file is not
    /// written for it until [`Stats::settle`].
    pub fn set_heard(&mut self, uri: &str, ms: u64) {
        if let Some(last) = self.listens.last_mut().filter(|last| last.uri == uri) {
            let ms = u32::try_from(ms).unwrap_or(u32::MAX).min(last.ms.max(1));
            if last.heard != ms {
                last.heard = ms;
                self.heard_pending = true;
            }
        }
    }

    /// Makes a listened time set since the last save count as a change to save.
    pub fn settle(&mut self) {
        if std::mem::take(&mut self.heard_pending) {
            self.dirty = true;
        }
    }

    pub fn clear(&mut self) {
        if self.listens.is_empty() {
            return;
        }
        self.listens.clear();
        self.heard.clear();
        self.dirty = true;
    }

    /// `songs` in an order that puts what was played longest ago first, and
    /// what was never played (here) before that, with enough chance in it that
    /// two calls differ. A song's place is its rank by last play, spread over
    /// the list, plus a random push of up to a third of the list's length.
    pub fn fair_order(&self, songs: Vec<String>) -> Vec<String> {
        let mut last: HashMap<&str, i64> = HashMap::new();
        for listen in &self.listens {
            last.insert(listen.uri.as_str(), listen.at);
        }
        let mut seen = std::collections::HashSet::new();
        let mut songs: Vec<String> = songs
            .into_iter()
            .filter(|uri| seen.insert(uri.clone()))
            .collect();
        let mut keyed: Vec<(i64, u32, String)> = songs
            .drain(..)
            .map(|uri| {
                (
                    last.get(uri.as_str()).copied().unwrap_or(i64::MIN),
                    rand::random::<u32>(),
                    uri,
                )
            })
            .collect();
        // Never-played songs tie, and the random number orders them.
        keyed.sort_by_key(|(at, tie, _)| (*at, *tie));
        let count = keyed.len().max(1) as f32;
        let mut placed: Vec<(f32, String)> = keyed
            .into_iter()
            .enumerate()
            .map(|(rank, (_, _, uri))| (rank as f32 / count + rand::random_range(0.0..0.3), uri))
            .collect();
        placed.sort_by(|a, b| a.0.total_cmp(&b.0));
        placed.into_iter().map(|(_, uri)| uri).collect()
    }

    /// What `period` ending at `now` (Unix seconds) held.
    pub fn summary(&self, period: Period, now: i64) -> Summary {
        let since = period.seconds().map(|seconds| now - seconds);
        let mut summary = Summary::default();
        let zone = jiff::tz::TimeZone::system();
        let (step, wanted) = match period {
            Period::Week => (Step::Day, 7),
            Period::Month => (Step::Day, 30),
            Period::Year => (Step::Week, 52),
            Period::All => (Step::Month, 120),
        };
        let today = jiff::Timestamp::from_second(now)
            .unwrap_or(jiff::Timestamp::UNIX_EPOCH)
            .to_zoned(zone.clone());
        let today_number = day_number(&zone, today.timestamp());
        let today_month = month_number(&today);
        let mut ages: HashMap<i64, u32> = HashMap::new();
        // What was played before the period, to tell what is new in it. Only
        // known when the log reaches back before the period began.
        let mut before = since
            .filter(|since| self.listens.first().is_some_and(|first| first.at < *since))
            .map(|since| {
                let mut artists = std::collections::HashSet::new();
                let mut songs = std::collections::HashSet::new();
                for listen in self.listens.iter().take_while(|listen| listen.at < since) {
                    artists.extend(listen.artists.iter().cloned());
                    songs.insert(song_key(listen));
                }
                (artists, songs)
            });
        let mut found = (0, 0);
        let mut days: Vec<i64> = Vec::new();
        let mut artists: HashMap<String, Ranked> = HashMap::new();
        let mut songs: HashMap<String, Ranked> = HashMap::new();
        let mut albums: HashMap<String, Ranked> = HashMap::new();
        for listen in self
            .listens
            .iter()
            .filter(|listen| since.is_none_or(|since| listen.at >= since))
        {
            summary.plays += 1;
            summary.listened_ms += u64::from(if listen.heard > 0 {
                listen.heard
            } else {
                listen.ms
            });
            if let Ok(at) = jiff::Timestamp::from_second(listen.at) {
                let local = at.to_zoned(zone.clone());
                days.push(day_number(&zone, at));
                let age = match step {
                    Step::Day => today_number - day_number(&zone, at),
                    Step::Week => (today_number - day_number(&zone, at)) / 7,
                    Step::Month => today_month - month_number(&local),
                };
                if (0..wanted).contains(&age) {
                    *ages.entry(age).or_default() += 1;
                }
                summary.hours[local.hour() as usize % 24] += 1;
                let day = local.weekday().to_monday_zero_offset() as usize;
                summary.weekdays[day % 7] += 1;
            }
            let by = listen.artists.join(", ");
            if let Some((seen_artists, seen_songs)) = before.as_mut() {
                for artist in &listen.artists {
                    if seen_artists.insert(artist.clone()) {
                        found.0 += 1;
                    }
                }
                if seen_songs.insert(song_key(listen)) {
                    found.1 += 1;
                }
            }
            for (index, artist) in listen.artists.iter().enumerate() {
                let id = listen.artist_ids.get(index).map_or("", String::as_str);
                count(&mut artists, artist.clone(), artist, "", &listen.art, id);
            }
            if !listen.title.is_empty() {
                let key = song_key(listen);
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
        // Months of all time run back to the first play, not the full count.
        let bars = match step {
            Step::Month => ages.keys().max().map_or(1, |oldest| oldest + 1),
            _ => wanted,
        };
        summary.activity = (0..bars)
            .rev()
            .map(|age| bucket(&today, step, age, ages.get(&age).copied().unwrap_or(0)))
            .collect();
        days.sort_unstable();
        days.dedup();
        let mut run = 0u32;
        let mut previous = None;
        for day in &days {
            run = if previous == Some(day - 1) {
                run + 1
            } else {
                1
            };
            previous = Some(*day);
            summary.longest_streak = summary.longest_streak.max(run);
            if *day >= today_number - 1 {
                summary.current_streak = run;
            }
        }
        summary.discoveries = before.map(|_| found);
        summary.artists = ranked(artists);
        summary.songs = ranked(songs);
        summary.albums = ranked(albums);
        summary
    }
}

/// What tells one song from another: its URI, or its title and artists for a
/// play that kept none.
fn song_key(listen: &Listen) -> String {
    if listen.uri.is_empty() {
        format!("{}\u{0}{}", listen.title, listen.artists.join(", "))
    } else {
        listen.uri.clone()
    }
}

/// The local day a moment falls on, counted from the Unix epoch.
fn day_number(zone: &jiff::tz::TimeZone, at: jiff::Timestamp) -> i64 {
    let local = at.as_second() + i64::from(zone.to_offset(at).seconds());
    local.div_euclid(DAY)
}

fn month_number(local: &jiff::Zoned) -> i64 {
    i64::from(local.year()) * 12 + i64::from(local.month()) - 1
}

/// The bar `age` steps before today's, with `plays` in it.
fn bucket(today: &jiff::Zoned, step: Step, age: i64, plays: u32) -> Bucket {
    let date = today.date();
    let day = |date: Option<jiff::civil::Date>| {
        date.map(|date| date.strftime("%d.%m").to_string())
            .unwrap_or_default()
    };
    let (label, short) = match step {
        Step::Day => {
            let shown = day(date.checked_sub(jiff::Span::new().days(age)).ok());
            (shown.clone(), shown)
        }
        Step::Week => {
            let last = day(date.checked_sub(jiff::Span::new().days(age * 7)).ok());
            let first = day(date.checked_sub(jiff::Span::new().days(age * 7 + 6)).ok());
            (format!("{first}\u{2013}{last}"), first)
        }
        Step::Month => {
            let shown = date
                .first_of_month()
                .checked_sub(jiff::Span::new().months(age))
                .map(|date| date.strftime("%m.%Y").to_string())
                .unwrap_or_default();
            (shown.clone(), shown)
        }
    };
    Bucket {
        label,
        short,
        plays,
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

/// The log's entry for `track` played at `at`, in seconds since the epoch.
fn listen_of(track: &crate::api::models::Track, at: i64) -> Listen {
    let named: Vec<_> = track
        .artists
        .iter()
        .filter(|artist| !artist.name.is_empty())
        .collect();
    Listen {
        at,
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
        heard: 0,
        ms: track.duration_ms,
        art: track
            .album
            .as_ref()
            .and_then(|album| album.images.first())
            .map(|image| image.url.clone())
            .unwrap_or_default(),
    }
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
    fn plays_heard_elsewhere_are_added_once_and_the_log_stays_in_order() {
        use crate::api::models::PlayHistory;
        let played = |uri: &str, seconds: i64| PlayHistory {
            track: track(uri, uri, &["X"], "Album"),
            played_at: Some(at(seconds).to_string()),
            context: None,
        };
        let mut stats = Stats::default();
        let start = 100 * DAY;
        stats.record(&track("a", "a", &["X"], "Album"), at(start + 30));
        // The same play as Spotify stamps it, its end; one from before; and
        // the same song played again much later.
        let added = stats.absorb_recent(&[
            played("a", start + 180),
            played("b", start - 1_000),
            played("a", start + 5_000),
        ]);
        assert_eq!(added, 2);
        let times: Vec<i64> = stats.listens.iter().map(|listen| listen.at).collect();
        assert_eq!(times, [start - 1_000, start + 30, start + 5_000]);
        // Asking again changes nothing.
        let again = stats.absorb_recent(&[played("b", start - 1_000), played("a", start + 5_000)]);
        assert_eq!(again, 0);
        assert!(stats.has_heard("b"));
    }

    #[test]
    fn a_fair_order_puts_the_longest_unplayed_first() {
        let mut stats = Stats::default();
        let now = 100 * DAY;
        stats.record(&track("a", "One", &["X"], "Album"), at(now - DAY));
        stats.record(&track("b", "Two", &["Y"], "Other"), at(now - 30 * DAY));
        let order = stats.fair_order(vec!["a".into(), "b".into(), "c".into(), "a".into()]);
        assert_eq!(order, ["c", "b", "a"]);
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
