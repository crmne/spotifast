//! What a song samples, what samples it, its covers and the people behind it,
//! all from Spotify over the playback session. Never audio.
//!
//! A lookup happens only for a view the listener opened.
use std::collections::VecDeque;
use std::future::Future;
use std::time::Duration;

use anyhow::Result;

use crate::api::models::Track;
use crate::model::Loadable;

pub mod credits;
pub mod spotify;

pub use credits::Contributor;

/// The song a view is about.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Query {
    pub uri: String,
    pub title: String,
    /// Every credited artist, as the song shows them.
    pub artist: String,
    pub cover: Option<String>,
    pub explicit: bool,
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
            cover: track
                .album
                .as_ref()
                .and_then(|album| crate::api::models::pick_image(&album.images, 300))
                .map(str::to_owned),
            explicit: track.explicit,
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
    pub plays: Option<u64>,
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
    pub credits: Loadable<Vec<Contributor>>,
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

/// A song's connections, from what reads Spotify's lists and what reads its
/// credits. Either failing leaves the other; both failing is an error. Only
/// what `shown`, an earlier answer, lacks is asked for, and nothing it has is
/// lost.
pub async fn fetch(
    shown: Option<Connections>,
    links: impl Future<Output = Result<spotify::Links>>,
    credits: impl Future<Output = Result<Vec<Contributor>>>,
) -> Result<Connections> {
    let (shown_links, shown_credits) = match shown {
        Some(shown) => (Some(shown.links), shown.credits.get().cloned()),
        None => (None, None),
    };
    let links = async {
        match shown_links {
            Some(shown) if !shown.incomplete() => Ok(shown),
            Some(shown) => Ok(match links.await {
                Ok(links) => links.over(shown),
                Err(error) => {
                    log::debug!("sample connections: still unread: {error:#}");
                    shown
                }
            }),
            None => links.await,
        }
    };
    let credits = async {
        match shown_credits {
            Some(credits) => Ok(credits),
            None => credits.await,
        }
    };
    let (links, credits) = tokio::join!(links, credits);
    let links = match links {
        Ok(links) => links,
        Err(error) if credits.is_err() => return Err(error),
        Err(error) => {
            log::debug!("sample connections: lists unread: {error:#}");
            spotify::Links::unread()
        }
    };
    let credits = credits.map_err(|error| {
        log::debug!("sample connections: credits unread: {error:#}");
        format!("{error:#}")
    });
    Ok(Connections {
        links,
        credits: Loadable::from_result(credits),
    })
}

#[derive(Clone, Debug)]
pub struct View {
    pub request: u64,
    pub query: Query,
    /// The songs explored before this one, most recent last.
    pub history: Vec<Query>,
    pub result: Loadable<Connections>,
    /// Lists that could not all be read are being asked for again.
    pub rereading: bool,
    /// Whether the answer still needs the playback session.
    pub session: SessionNeed,
}

/// Where a view stands with the playback session its answer comes over.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionNeed {
    /// It was there when the song was asked about, or is not needed.
    #[default]
    None,
    /// The song was asked about without one, to be asked about again once
    /// there is one.
    Missing,
    /// It is connecting, and the song is asked about when it has.
    Awaited,
}

impl View {
    /// An answer. It cannot reopen a dismissed dialog or replace a newer
    /// song, and a failure never takes away what the view shows.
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

    /// Whether any of the answer is still being asked for.
    pub fn is_pending(&self) -> bool {
        self.rereading
            || self.result.is_loading()
            || self
                .result
                .get()
                .is_some_and(|shown| shown.credits.is_loading())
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
}

/// How long the app keeps an answer for the next look.
const KEEP: Duration = Duration::from_secs(3600);
const KEEP_FOUND: usize = 32;

/// Answers kept on the app side, so a view seen before opens filled in. Only
/// whole answers are kept, never failures, which the next look asks for
/// again.
#[derive(Default)]
pub struct Cache {
    found: VecDeque<(std::time::Instant, Query, Connections)>,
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

    pub fn clear(&mut self) {
        self.found.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use anyhow::bail;

    fn song() -> Query {
        Query::from_track(&crate::demo::rockafeller_skank().0).unwrap()
    }

    fn whole() -> Connections {
        crate::demo::rockafeller_skank().1
    }

    fn people() -> Vec<Contributor> {
        whole().credits.get().unwrap().clone()
    }

    fn view(request: u64, result: Loadable<Connections>) -> View {
        View {
            request,
            query: song(),
            history: Vec::new(),
            result,
            rereading: false,
            session: SessionNeed::None,
        }
    }

    #[test]
    fn closed_and_reopened_views_ignore_old_results_and_keep_what_they_show() {
        let mut opened = view(2, Loadable::Loading);
        opened.receive(1, Ok(Connections::default()));
        assert!(opened.result.is_loading() && opened.is_pending());
        opened.receive(2, Err("offline".into()));
        assert_eq!(opened.result, Loadable::Failed("offline".into()));
        assert!(!opened.is_pending());
        assert_eq!(opened.retried(), None, "nothing is shown to keep");
        // That nothing is listed is worth keeping too, as are contributors.
        for credits in [Loadable::Failed("busy".into()), Loadable::Loaded(people())] {
            opened.result = Loadable::Loaded(Connections {
                links: spotify::Links::default(),
                credits: credits.clone(),
            });
            let retried = opened.retried().expect("the answer is kept");
            assert_eq!(retried.credits.is_loading(), credits.get().is_none());
        }
        let mut opened = view(2, Loadable::Loaded(whole()));
        opened.receive(2, Err("offline".into()));
        assert_eq!(opened.result, Loadable::Loaded(whole()));
    }

    #[test]
    fn local_files_have_no_connections() {
        let local = Track {
            uri: "spotify:local:a:b:c:1".into(),
            ..Default::default()
        };
        assert!(Query::from_track(&local).is_none());
    }

    /// The lists and the contributors stand on their own, and only neither
    /// coming is an error.
    #[tokio::test]
    async fn the_lists_and_the_contributors_do_without_each_other() {
        let links = || async { Ok(whole().links) };
        let credits = || async { Ok(people()) };
        let found = fetch(None, links(), credits()).await.unwrap();
        assert_eq!(found, whole());
        assert!(found.is_whole());

        let found = fetch(None, links(), async { bail!("busy") }).await.unwrap();
        assert_eq!(found.links, whole().links);
        assert!(matches!(found.credits, Loadable::Failed(_)) && !found.is_whole());

        let found = fetch(None, async { bail!("busy") }, credits())
            .await
            .unwrap();
        assert_eq!(found.credits, whole().credits);
        assert!(!found.has_links() && !found.is_whole());
        assert!(found.links.lists().iter().all(|list| list.unread));

        let nothing = fetch(None, async { bail!("busy") }, async { bail!("busy") });
        assert!(nothing.await.is_err());
    }

    /// Trying again asks only for what is missing.
    #[tokio::test]
    async fn trying_again_asks_only_for_what_is_missing_and_loses_nothing() {
        let uncredited = Connections {
            credits: Loadable::Loading,
            ..whole()
        };
        let unasked = async { panic!("the lists were whole") };
        let found = fetch(Some(uncredited), unasked, async { Ok(people()) }).await;
        assert_eq!(found.unwrap(), whole());

        let mut partial = whole();
        partial.links.covers = spotify::Links::unread().covers;
        let mut newer = whole().links;
        newer.samples = partial.links.covers.clone();
        let unasked = || async { panic!("the contributors were known") };
        let merged = fetch(Some(partial.clone()), async { Ok(newer) }, unasked()).await;
        assert_eq!(merged.unwrap(), whole());
        let failed = fetch(Some(partial.clone()), async { bail!("offline") }, unasked()).await;
        assert_eq!(failed.unwrap(), partial);
    }
}
