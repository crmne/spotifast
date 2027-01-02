//! Library reads over the playback session, which needs no Client ID: the
//! listener's collection, and albums and artists by URI.

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use futures_util::{StreamExt, stream};
use librespot_core::{Session, SpotifyUri};
use librespot_metadata::{
    Album as SessionAlbum, Artist as SessionArtist, Metadata, artist::AlbumGroups, image::Images,
};
use librespot_protocol::collection2v2::CollectionItem;

use crate::api::models::{Album, Artist, ArtistRef, Image, PlayableItem, Queue, Track, TrackCount};
use crate::items::{self, Item};
use crate::session_reads;

/// Liked songs and saved albums share Spotify's `collection` set; followed
/// artists have one of their own.
const SAVED: &str = "collection";
const FOLLOWED: &str = "artist";
const AT_ONCE: usize = 6;
const KEPT: usize = 600;

static CARDS: LazyLock<Mutex<HashMap<String, Item>>> = LazyLock::new(Mutex::default);

fn set_of(uri: &str) -> &'static str {
    if uri.starts_with("spotify:artist:") {
        FOLLOWED
    } else {
        SAVED
    }
}

/// The URIs of one kind in the listener's library, newest first.
pub async fn saved(session: &Session, kind: &str) -> Result<Vec<String>> {
    let prefix = format!("spotify:{kind}:");
    let mut found: Vec<(i64, String)> = Vec::new();
    let mut token = String::new();
    // Ten thousand songs; the limit only stops a list that never ends.
    for _ in 0..40 {
        let page = session
            .spclient()
            .get_collection_page(set_of(&prefix), &token, 500)
            .await?;
        found.extend(
            page.items
                .iter()
                .filter(|item| !item.is_removed && item.uri.starts_with(&prefix))
                .map(|item| (item.added_at, item.uri.clone())),
        );
        if page.next_page_token.is_empty() || page.next_page_token == token {
            break;
        }
        token = page.next_page_token;
    }
    found.sort_by_key(|(added, _)| std::cmp::Reverse(*added));
    Ok(found.into_iter().map(|(_, uri)| uri).collect())
}

pub async fn set_saved(session: &Session, uri: &str, saved: bool) -> Result<()> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH)?.as_secs();
    let item = CollectionItem {
        uri: uri.to_owned(),
        added_at: if saved { i64::try_from(now)? } else { 0 },
        is_removed: !saved,
        ..Default::default()
    };
    session
        .spclient()
        .write_collection(set_of(uri), vec![item])
        .await?;
    Ok(())
}

/// Names, covers and lengths for song and episode URIs, in one read per
/// hundred. What Spotify no longer has is left out.
pub async fn songs(session: &Session, uris: &[String]) -> Vec<Item> {
    let mut rows = Vec::with_capacity(uris.len());
    for uris in uris.chunks(100) {
        let bare = uris.iter().map(|uri| {
            PlayableItem::Track(Track {
                uri: uri.clone(),
                ..Track::default()
            })
        });
        let mut queue = Queue {
            currently_playing: None,
            queue: bare.collect(),
        };
        session_reads::fill_details(session, &mut queue).await;
        rows.extend(
            queue
                .queue
                .iter()
                .filter(|item| !item.name().is_empty())
                .map(items::playable),
        );
    }
    rows
}

/// Cards for album and artist URIs, a few reads at a time, in order.
pub async fn cards(session: &Session, uris: &[String]) -> Vec<Item> {
    stream::iter(uris.iter().cloned())
        .map(|uri| {
            let session = session.clone();
            async move {
                if let Some(card) = lock().get(&uri) {
                    return Some(card.clone());
                }
                let card = match read_card(&session, &uri).await {
                    Ok(card) => card,
                    Err(error) => {
                        log::debug!("no card for {uri}: {error}");
                        return None;
                    }
                };
                let mut cards = lock();
                if cards.len() >= KEPT {
                    cards.clear();
                }
                cards.insert(uri, card.clone());
                Some(card)
            }
        })
        .buffered(AT_ONCE)
        .filter_map(|card| async { card })
        .collect()
        .await
}

fn lock() -> std::sync::MutexGuard<'static, HashMap<String, Item>> {
    CARDS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

async fn read_card(session: &Session, uri: &str) -> Result<Item> {
    let parsed = SpotifyUri::from_uri(uri)?;
    Ok(match parsed {
        SpotifyUri::Album { .. } => {
            items::album(&album_of(&SessionAlbum::get(session, &parsed).await?))
        }
        SpotifyUri::Artist { .. } => {
            items::artist(&artist_of(&SessionArtist::get(session, &parsed).await?))
        }
        _ => anyhow::bail!("not an album or artist"),
    })
}

/// An album with its songs.
pub async fn album(session: &Session, uri: &str) -> Result<(Item, Vec<Item>)> {
    let album = album_of(&SessionAlbum::get(session, &SpotifyUri::from_uri(uri)?).await?);
    let tracks = session_reads::album_tracks(session, std::slice::from_ref(&album))
        .await
        .map_err(failure)?;
    Ok((
        items::album(&album),
        tracks.iter().map(items::track).collect(),
    ))
}

pub struct ArtistPage {
    pub artist: Item,
    pub top: Vec<Item>,
    pub albums: Vec<Item>,
    pub singles: Vec<Item>,
    pub related: Vec<Item>,
}

pub async fn artist(session: &Session, uri: &str) -> Result<ArtistPage> {
    let id = crate::util::uri_id(uri).context("no artist id")?;
    let read = SessionArtist::get(session, &SpotifyUri::from_uri(uri)?).await?;
    let albums = newest(&read.albums, 24);
    let singles = newest(&read.singles, 24);
    let related: Vec<String> = read
        .related
        .iter()
        .take(12)
        .map(|a| a.id.to_uri())
        .collect();
    let (top, albums, singles, related) = tokio::join!(
        session_reads::artist_top_tracks(session, id),
        cards(session, &albums),
        cards(session, &singles),
        cards(session, &related),
    );
    Ok(ArtistPage {
        artist: items::artist(&artist_of(&read)),
        top: top
            .inspect_err(|error| log::debug!("no popular songs: {error:?}"))
            .map(|tracks| tracks.iter().map(items::track).collect())
            .unwrap_or_default(),
        albums,
        singles,
        related,
    })
}

/// The first release of each group: Spotify lists regional twins together.
fn newest(groups: &AlbumGroups, count: usize) -> Vec<String> {
    groups
        .iter()
        .filter_map(|group| group.first())
        .take(count)
        .map(SpotifyUri::to_uri)
        .collect()
}

pub fn failure(failure: session_reads::Failure) -> anyhow::Error {
    match failure {
        session_reads::Failure::Definitive(error) => error.into(),
        session_reads::Failure::Retry(error) => error,
    }
}

fn images(images: &Images) -> Vec<Image> {
    images
        .iter()
        .map(|image| Image {
            url: format!("https://i.scdn.co/image/{}", image.id),
            width: u32::try_from(image.width).ok().filter(|width| *width > 0),
            height: u32::try_from(image.height)
                .ok()
                .filter(|height| *height > 0),
        })
        .collect()
}

fn album_of(album: &SessionAlbum) -> Album {
    let covers = if album.covers.is_empty() {
        &album.cover_group
    } else {
        &album.covers
    };
    Album {
        id: album.id.to_id(),
        uri: album.id.to_uri(),
        name: album.name.clone(),
        images: images(covers),
        artists: album
            .artists
            .iter()
            .map(|artist| ArtistRef {
                id: Some(artist.id.to_id()),
                name: artist.name.clone(),
                uri: Some(artist.id.to_uri()),
            })
            .collect(),
        release_date: Some(album.date.as_timestamp_ms())
            .filter(|ms| *ms != 0)
            .and_then(|ms| jiff::Timestamp::from_millisecond(ms).ok())
            .map(|date| date.to_string()),
        total_tracks: u32::try_from(album.tracks().count()).ok(),
        ..Album::default()
    }
}

fn artist_of(artist: &SessionArtist) -> Artist {
    let portraits = if artist.portraits.is_empty() {
        &artist.portrait_group
    } else {
        &artist.portraits
    };
    Artist {
        id: artist.id.to_id(),
        uri: artist.id.to_uri(),
        name: artist.name.clone(),
        images: images(portraits),
        ..Artist::default()
    }
}
