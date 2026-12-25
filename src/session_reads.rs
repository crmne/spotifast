//! Catalogue reads over the streaming session, shaped as the Web API answers
//! them. The session speaks the protocol Spotify's own clients use, which has
//! no per-app quota, so a playlist someone else owns opens without waiting on
//! the shared app's rate limit.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

use base64::Engine as _;
use librespot_core::{FileId, Session, SpotifyUri, error::ErrorKind, spotify_id::SpotifyId};
use librespot_metadata::artist::{Artist as SessionArtist, CountryTopTracks};
use librespot_metadata::image::Images;
use librespot_metadata::playlist::attribute::PlaylistAttributes;
use librespot_metadata::playlist::item::PlaylistItem as SessionRow;
use librespot_metadata::{
    Album as SessionAlbum, Episode as SessionEpisode, Playlist as SessionPlaylist,
    Track as SessionTrack,
};
use librespot_protocol::extended_metadata::{
    BatchedEntityRequest, BatchedExtensionResponse, EntityRequest, ExtensionQuery,
};
use librespot_protocol::extension_kind::ExtensionKind;
use librespot_protocol::playlist4_external::{Item, ListItems, MetaItem, SelectedListContent};
use protobuf::{EnumOrUnknown, Message as _};

use crate::api::ApiError;
use crate::api::models::{
    Album, Artist, ArtistRef, BlendMember, Episode, ExternalIds, Image, Owner, Page, PlayableItem,
    Playlist, PlaylistItem, Show, Track, TrackCount, UserRef,
};

const IMAGE_HOST: &str = "https://i.scdn.co/image/";

/// Related artist cards from Spotify's session-backed Pathfinder request.
pub async fn related_artists(
    session: &Session,
    web: &crate::api::ApiClient,
    id: &str,
) -> Result<Vec<Artist>, Failure> {
    let login = session.login5().auth_token().await?;
    let client_token = session.spclient().client_token().await?;
    let query = serde_json::json!({
        "operationName": "queryArtistRelated",
        "variables": {"uri": format!("spotify:artist:{id}")},
        "extensions": {"persistedQuery": {
            "version": 1,
            "sha256Hash": "3d031d6cb22a2aa7c8d203d49b49df731f58b1e2799cc38d9876d58771aa66f3"
        }}
    });
    let body = web
        .partner_request(&login.access_token, &client_token, &query)
        .await
        .map_err(|error| Failure::Retry(error.into()))?;
    related_artist_headers(&body)
}

fn related_artist_headers(body: &serde_json::Value) -> Result<Vec<Artist>, Failure> {
    let entries = body
        .pointer("/data/artistUnion/relatedContent/relatedArtists/items")
        .and_then(serde_json::Value::as_array)
        .ok_or_else(|| {
            Failure::Retry(anyhow::anyhow!("Spotify related artists are unavailable"))
        })?;
    let mut found = Vec::new();
    for data in entries {
        let Some(uri) = data.get("uri").and_then(serde_json::Value::as_str) else {
            continue;
        };
        let Ok(SpotifyUri::Artist { id }) = SpotifyUri::from_uri(uri) else {
            continue;
        };
        let id = id.to_base62();
        let Some(name) = data
            .pointer("/profile/name")
            .and_then(serde_json::Value::as_str)
            .filter(|name| !name.trim().is_empty())
        else {
            continue;
        };
        let images = data
            .pointer("/visuals/avatarImage/sources")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|source| {
                Some(Image {
                    url: source.get("url")?.as_str()?.to_string(),
                    width: source
                        .get("width")
                        .and_then(serde_json::Value::as_u64)
                        .and_then(|size| u32::try_from(size).ok()),
                    height: source
                        .get("height")
                        .and_then(serde_json::Value::as_u64)
                        .and_then(|size| u32::try_from(size).ok()),
                })
            })
            .collect();
        found.push(Artist {
            id,
            uri: uri.to_string(),
            name: name.to_string(),
            images,
            ..Default::default()
        });
    }
    if !entries.is_empty() && found.is_empty() {
        return Err(Failure::Retry(anyhow::anyhow!(
            "Spotify related artist cards could not be decoded"
        )));
    }
    Ok(found)
}

/// Popular tracks in the playback account's market, retaining Spotify's ranking.
pub async fn artist_top_tracks(session: &Session, id: &str) -> Result<Vec<Track>, Failure> {
    use librespot_metadata::Metadata as _;
    let uri = SpotifyUri::Artist {
        id: SpotifyId::from_base62(id)?,
    };
    let artist = SessionArtist::get(session, &uri).await?;
    let uris = artist_top_track_uris(&artist.top_tracks, &session.country()).ok_or_else(|| {
        Failure::Retry(anyhow::anyhow!(
            "artist metadata has no popular tracks for this market"
        ))
    })?;
    let found = metadata(session, uris.iter()).await?;
    resolved_artist_top_tracks(&uris, &found)
}

/// Keep a genuinely empty ranking, but retry another source if no ranked song resolved.
fn resolved_artist_top_tracks(
    uris: &[SpotifyUri],
    found: &HashMap<String, PlayableItem>,
) -> Result<Vec<Track>, Failure> {
    let tracks: Vec<Track> = uris
        .iter()
        .map(SpotifyUri::to_uri)
        .filter_map(|uri| match found.get(&uri) {
            Some(PlayableItem::Track(track)) => Some(track.clone()),
            _ => None,
        })
        .collect();
    if tracks.is_empty() && !uris.is_empty() {
        return Err(Failure::Retry(anyhow::anyhow!(
            "no popular track details were available from the session"
        )));
    }
    Ok(tracks)
}

/// Select the account's market or the worldwide ranking, retaining its first ten URIs.
fn artist_top_track_uris(top_tracks: &CountryTopTracks, country: &str) -> Option<Vec<SpotifyUri>> {
    top_tracks
        .iter()
        .find(|top| top.country == country)
        .or_else(|| top_tracks.iter().find(|top| top.country == "ZZ"))
        .map(|top| top.tracks.iter().take(10).cloned().collect())
}

/// Why the session could not answer a read.
#[derive(Debug)]
pub enum Failure {
    /// Spotify's answer is final and the Web API would give the same, so
    /// show it rather than spend the shared quota asking again.
    Definitive(ApiError),
    /// The session could not be reached or understood; the Web API may do
    /// better.
    Retry(anyhow::Error),
}

/// Any error the session raises is a retry, unless the playlist read
/// itself was refused, which `refused` tells apart.
impl From<librespot_core::Error> for Failure {
    fn from(error: librespot_core::Error) -> Self {
        Self::Retry(error.into())
    }
}

/// How the playlist read failed: Spotify not having the playlist, or not
/// letting this account see it, is final and what the Web API would say
/// too. Only the playlist's own endpoint speaks for the playlist; any
/// other call's refusal is its own.
fn refused(error: librespot_core::Error) -> Failure {
    match error.kind {
        ErrorKind::NotFound => Failure::Definitive(ApiError::Status {
            status: 404,
            message: "Not Found".into(),
        }),
        ErrorKind::PermissionDenied => Failure::Definitive(ApiError::Status {
            status: 403,
            message: "Forbidden".into(),
        }),
        _ => error.into(),
    }
}

/// A future album's own mapping and ordered preview rows, through the same
/// playback session. An unknown row remains a non-playable placeholder.
pub async fn prerelease(
    session: &Session,
    web: &crate::api::ApiClient,
    uri: &str,
) -> anyhow::Result<crate::prerelease::Prerelease> {
    anyhow::ensure!(
        crate::link::parse(uri).as_deref() == Some(uri) && uri.starts_with("spotify:prerelease:"),
        "invalid prerelease URI"
    );
    let mut request = BatchedEntityRequest::new();
    request.entity_request.push(EntityRequest {
        entity_uri: uri.into(),
        query: vec![ExtensionQuery {
            extension_kind: EnumOrUnknown::new(ExtensionKind::PRERELEASE),
            ..Default::default()
        }],
        ..Default::default()
    });
    let response = session.spclient().get_extended_metadata(request).await?;
    let mut page = None;
    for array in &response.extended_metadata {
        if array.extension_kind.enum_value() != Ok(ExtensionKind::PRERELEASE) {
            continue;
        }
        anyhow::ensure!(
            matches!(array.header.provider_error_status, 0 | 200),
            "Spotify could not resolve this prerelease"
        );
        for data in &array.extension_data {
            if data.entity_uri != uri {
                continue;
            }
            anyhow::ensure!(
                matches!(data.header.status_code, 0 | 200),
                "Spotify prerelease answered {}",
                data.header.status_code
            );
            let bytes = &data
                .extension_data
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("empty prerelease response"))?
                .value;
            page = Some(crate::prerelease::Prerelease::decode(bytes, uri)?);
        }
    }
    let mut page = page.ok_or_else(|| anyhow::anyhow!("Spotify did not return this prerelease"))?;
    let login = session.login5().auth_token().await?;
    let client_token = session.spclient().client_token().await?;
    let mut offset = 0;
    loop {
        let query = serde_json::json!({
            "operationName":"getAlbum",
            "variables":{"uri":page.album.uri,"locale":"","offset":offset,"limit":50},
            "extensions":{"persistedQuery":{"version":1,"sha256Hash":GET_ALBUM_HASH}}
        });
        let body = web
            .partner_request(&login.access_token, &client_token, &query)
            .await?;
        let (rows, total) = page.album_preview(&body)?;
        anyhow::ensure!(
            offset == 0 || page.album.total_tracks == Some(total),
            "Spotify changed this track list while loading"
        );
        page.album.total_tracks = Some(total);
        offset += rows.len();
        page.tracks.extend(rows);
        if offset >= total as usize {
            break;
        }
        anyhow::ensure!(
            offset > 0 && offset <= 1000,
            "Spotify returned an incomplete track list"
        );
    }
    match prerelease_saved(session, &page.album.uri).await {
        Ok(saved) => page.saved = Some(saved),
        Err(_) => {
            page.save_error =
                Some("Could not check pre-save state. Open the link again to retry.".into())
        }
    }
    Ok(page)
}

/// The collection set where Spotify's apps keep the songs hidden in a
/// playlist ("Hide in this playlist"), one item per song and playlist.
const HIDDEN_SONGS: &str = "playcontextbans";

/// Every song the account hid in a playlist, as (playlist URI, song URI).
pub async fn hidden_songs(session: &Session) -> anyhow::Result<Vec<(String, String)>> {
    let mut hidden = Vec::new();
    let mut token = String::new();
    // Spotify pages the set; a page that repeats its token would loop.
    for _ in 0..20 {
        let page = session
            .spclient()
            .get_collection_page(HIDDEN_SONGS, &token, 500)
            .await?;
        hidden.extend(hidden_pairs(&page.items));
        if page.next_page_token.is_empty() || page.next_page_token == token {
            return Ok(hidden);
        }
        token = page.next_page_token;
    }
    anyhow::bail!("Spotify kept paging the hidden songs")
}

fn hidden_pairs(
    items: &[librespot_protocol::collection2v2::CollectionItem],
) -> impl Iterator<Item = (String, String)> + '_ {
    items
        .iter()
        .filter(|item| !item.is_removed)
        .filter_map(|item| {
            let context = item.context_uri.as_deref()?;
            (!context.is_empty() && !item.uri.is_empty())
                .then(|| (context.to_owned(), item.uri.clone()))
        })
}

/// Hides a song in a playlist, or shows it again, as Spotify's apps do: one
/// item of the hidden-songs set, written only when the user asks.
pub async fn set_hidden(
    session: &Session,
    playlist_uri: &str,
    track_uri: &str,
    hidden: bool,
    now: i64,
) -> anyhow::Result<()> {
    session
        .spclient()
        .write_collection(
            HIDDEN_SONGS,
            vec![hidden_item(playlist_uri, track_uri, hidden, now)],
        )
        .await?;
    Ok(())
}

fn hidden_item(
    playlist_uri: &str,
    track_uri: &str,
    hidden: bool,
    now: i64,
) -> librespot_protocol::collection2v2::CollectionItem {
    use librespot_protocol::collection2v2::{
        CollectionItem, ItemData, ItemProvider, PlayContextBansItemData, item_data,
    };
    CollectionItem {
        uri: track_uri.to_owned(),
        added_at: if hidden { now } else { 0 },
        is_removed: !hidden,
        context_uri: Some(playlist_uri.to_owned()),
        item_data: protobuf::MessageField::some(ItemData {
            data: Some(item_data::Data::PlayContextBansItemData(
                PlayContextBansItemData {
                    item_provider: ItemProvider::PROVIDER_CONTEXT.into(),
                    ..Default::default()
                },
            )),
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn collection_headers() -> reqwest::header::HeaderMap {
    let mut headers = reqwest::header::HeaderMap::new();
    let value =
        reqwest::header::HeaderValue::from_static("application/vnd.collection-v2.spotify.proto");
    headers.insert(reqwest::header::CONTENT_TYPE, value.clone());
    headers.insert(reqwest::header::ACCEPT, value);
    headers
}

/// Spotify's persisted Pathfinder query for an album page.
const GET_ALBUM_HASH: &str = "b9bfabef66ed756e5e13f68a942deb60bd4125ec1f1be8cc42769dc0259b4b10";
/// Spotify's persisted Pathfinder query for an artist page's overview.
const ARTIST_OVERVIEW_HASH: &str =
    "4bc52527bb77a5f8bbb9afe491e9aa725698d29ab73bff58d49169ee29800167";
/// Songs per album page, as Spotify's own album view asks for them.
const PLAY_COUNT_PAGE: usize = 50;
/// No album runs longer; a page that never ends stops here.
const MAX_PLAY_COUNT_ROWS: usize = 1000;

/// Supplementary album or artist data returned by Spotify's Pathfinder queries.
#[derive(Debug, Default)]
pub struct PageMetadata {
    /// Songs' play counts by track URI, and an artist's monthly listeners
    /// under the artist's own URI.
    pub play_counts: HashMap<String, u64>,
    /// An album's songs that Spotify says this account cannot play, by the
    /// album's own track URI. The Web API's album answer carries no market,
    /// so it never says.
    pub unplayable: HashSet<String>,
    pub upcoming: Option<crate::prerelease::UpcomingRelease>,
}

/// Read song play counts and, for albums, which songs cannot play, and for
/// artists, monthly listeners and the upcoming release. None of them is
/// available through the Web API. Songs without counts are left out.
pub async fn page_metadata(
    session: &Session,
    web: &crate::api::ApiClient,
    uri: &str,
) -> anyhow::Result<PageMetadata> {
    let login = session.login5().auth_token().await?;
    let client_token = session.spclient().client_token().await?;
    let mut counts = HashMap::new();
    let mut unplayable = HashSet::new();
    let mut upcoming = None;
    match crate::util::uri_kind(uri) {
        Some("album") => {
            let mut offset = 0;
            loop {
                let query = serde_json::json!({
                    "operationName": "getAlbum",
                    "variables": {
                        "uri": uri, "locale": "", "offset": offset, "limit": PLAY_COUNT_PAGE
                    },
                    "extensions": {
                        "persistedQuery": {"version": 1, "sha256Hash": GET_ALBUM_HASH}
                    }
                });
                let body = web
                    .partner_request(&login.access_token, &client_token, &query)
                    .await?;
                let page = body
                    .pointer("/data/albumUnion/tracksV2")
                    .ok_or_else(|| anyhow::anyhow!("Spotify answered without the album's songs"))?;
                let rows = play_counts_from(page, &mut counts);
                unplayable_from(page, &mut unplayable);
                let total = page
                    .get("totalCount")
                    .and_then(|total| total.as_u64())
                    .unwrap_or(0);
                offset += rows;
                if rows == 0 || offset as u64 >= total || offset >= MAX_PLAY_COUNT_ROWS {
                    break;
                }
            }
        }
        Some("artist") => {
            let query = serde_json::json!({
                "operationName": "queryArtistOverview",
                "variables": {"uri": uri, "locale": "", "includePrerelease": true},
                "extensions": {
                    "persistedQuery": {"version": 1, "sha256Hash": ARTIST_OVERVIEW_HASH}
                }
            });
            let body = web
                .partner_request(&login.access_token, &client_token, &query)
                .await?;
            anyhow::ensure!(
                body.get("errors").is_none_or(
                    |errors| errors.is_null() || errors.as_array().is_some_and(Vec::is_empty)
                ),
                "Spotify could not return this artist overview"
            );
            upcoming = upcoming_release(
                body.pointer("/data/artistUnion")
                    .ok_or_else(|| anyhow::anyhow!("missing artist overview"))?,
            );
            let top = body
                .pointer("/data/artistUnion/discography/topTracks")
                .ok_or_else(|| anyhow::anyhow!("Spotify answered without the popular songs"))?;
            play_counts_from(top, &mut counts);
            if let Some(listeners) = monthly_listeners(&body) {
                counts.insert(uri.to_string(), listeners);
            }
        }
        _ => anyhow::bail!("Spotify counts plays only for album and artist songs"),
    }
    Ok(PageMetadata {
        play_counts: counts,
        unplayable,
        upcoming,
    })
}

/// An artist's upcoming release. One this app cannot read is logged and left
/// out: the play counts in the same answer still stand.
fn upcoming_release(artist: &serde_json::Value) -> Option<crate::prerelease::UpcomingRelease> {
    crate::prerelease::UpcomingRelease::from_artist(artist).unwrap_or_else(|error| {
        log::warn!("leaving out an unreadable upcoming release: {error}");
        None
    })
}

/// Adds the counts of a Pathfinder list of `{track: {uri, playcount}}`
/// rows, and says how many rows it held. Spotify sends each count as a
/// string of digits.
fn play_counts_from(list: &serde_json::Value, counts: &mut HashMap<String, u64>) -> usize {
    let rows = list
        .get("items")
        .and_then(|items| items.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    for row in rows {
        let Some(track) = row.get("track") else {
            continue;
        };
        let uri = track.get("uri").and_then(|uri| uri.as_str());
        let count = track.get("playcount").and_then(pathfinder_count);
        if let (Some(uri), Some(count)) = (uri, count)
            && uri.starts_with("spotify:track:")
        {
            counts.insert(uri.to_string(), count);
        }
    }
    rows.len()
}

/// Adds the songs of a Pathfinder album page whose `playability` says this
/// account cannot play them. A song Spotify plays through a relinked
/// recording is playable; rows that do not say are left out.
fn unplayable_from(list: &serde_json::Value, unplayable: &mut HashSet<String>) {
    let rows = list
        .get("items")
        .and_then(|items| items.as_array())
        .map(Vec::as_slice)
        .unwrap_or_default();
    for row in rows {
        let Some(track) = row.get("track") else {
            continue;
        };
        let playable = track
            .pointer("/playability/playable")
            .and_then(|playable| playable.as_bool());
        if let Some(uri) = track.get("uri").and_then(|uri| uri.as_str())
            && uri.starts_with("spotify:track:")
            && playable == Some(false)
        {
            unplayable.insert(uri.to_string());
        }
    }
}

/// An artist's monthly listeners in its `queryArtistOverview` answer.
fn monthly_listeners(body: &serde_json::Value) -> Option<u64> {
    body.pointer("/data/artistUnion/stats/monthlyListeners")
        .and_then(pathfinder_count)
}

/// A Pathfinder count, a string of digits or a number.
fn pathfinder_count(count: &serde_json::Value) -> Option<u64> {
    match count {
        serde_json::Value::String(text) => text.parse::<u64>().ok(),
        other => other.as_u64(),
    }
}

/// Whether this account has already pre-saved the album resolved from the countdown page.
pub async fn prerelease_saved(session: &Session, uri: &str) -> anyhow::Result<bool> {
    let body = crate::prerelease::contains_request(&session.username(), uri)?;
    let bytes = session
        .spclient()
        .request(
            &reqwest::Method::POST,
            "/collection/v2/contains",
            Some(collection_headers()),
            Some(&body),
        )
        .await?;
    crate::prerelease::contains_response(&bytes)
}

/// Pre-save or remove only after a user action, then confirm the collection's
/// answer. Opening a page never calls this mutation.
pub async fn set_prerelease_saved(
    session: &Session,
    http: &reqwest::Client,
    uri: &str,
    saved: bool,
) -> anyhow::Result<()> {
    let body = crate::prerelease::write_request(
        &session.username(),
        uri,
        saved,
        jiff::Timestamp::now().as_second(),
    )?;
    let endpoint = format!(
        "{}/collection/v2/write",
        session.spclient().base_url().await?
    );
    let login = session.login5().auth_token().await?;
    let client_token = session.spclient().client_token().await?;
    // SpClient retries failed requests, including writes. Only this transport
    // disables retry and redirect policies; concurrent playback keeps its own.
    write_collection(http, &endpoint, &login.access_token, &client_token, body).await?;
    anyhow::ensure!(
        prerelease_saved(session, uri).await? == saved,
        "Spotify has not confirmed the pre-save change. Open the link again to check."
    );
    Ok(())
}

async fn write_collection(
    http: &reqwest::Client,
    endpoint: &str,
    bearer: &str,
    client_token: &str,
    body: Vec<u8>,
) -> anyhow::Result<()> {
    let response = http
        .post(endpoint)
        .bearer_auth(bearer)
        .header("client-token", client_token)
        .headers(collection_headers())
        .body(body)
        .send()
        .await
        .map_err(reqwest::Error::without_url)?;
    anyhow::ensure!(
        response.status().is_success(),
        "Spotify did not accept pre-save (HTTP {}). Open the link again to check.",
        response.status().as_u16()
    );
    Ok(())
}

/// Stores playback settings, such as the audio quality, for a Connect device,
/// as the device menu in Spotify's apps does (#1630).
pub async fn store_device_settings(
    session: &Session,
    http: &reqwest::Client,
    settings: &serde_json::Value,
) -> anyhow::Result<()> {
    // Not sent by SpClient: this service answers 404 to the query it adds.
    let endpoint = format!(
        "{}/playback-settings/spotify.playbacksettings.PlaybackSettingsService/WriteDeviceValue",
        session.spclient().base_url().await?
    );
    let login = session.login5().auth_token().await?;
    let client_token = session.spclient().client_token().await?;
    write_device_settings(
        http,
        &endpoint,
        &login.access_token,
        &client_token,
        settings,
    )
    .await
}

async fn write_device_settings(
    http: &reqwest::Client,
    endpoint: &str,
    bearer: &str,
    client_token: &str,
    settings: &serde_json::Value,
) -> anyhow::Result<()> {
    let response = http
        .post(endpoint)
        .bearer_auth(bearer)
        .header("client-token", client_token)
        .json(settings)
        .send()
        .await
        .map_err(reqwest::Error::without_url)?;
    anyhow::ensure!(
        response.status().is_success(),
        "HTTP {}",
        response.status().as_u16()
    );
    Ok(())
}

/// One playlist row picked for removal: its song, its position among the
/// rows the app holds when known, and how many copies of the song sit
/// before it there when loaded from the start.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RemovedRow {
    pub uri: String,
    pub position: Option<u32>,
    pub copy: Option<u32>,
}

/// Removes `rows` through Spotify's playlist service instead of the Web API:
/// for one copy of a repeated song (#937), where the Web API would remove
/// every copy, and for `spotify:local:` files (#1535), which the Web API
/// rejects with "Invalid base62 id". The indices come from the list as it
/// stands now, and the change is based on that revision, so a list edited
/// meanwhile refuses it rather than losing another row. Returns the new
/// snapshot when Spotify reports it.
pub async fn remove_playlist_rows(
    session: &Session,
    id: &str,
    rows: &[RemovedRow],
) -> anyhow::Result<Option<String>> {
    const CHANGED: &str = "The playlist changed meanwhile. Check it and try again.";
    let (revision, uris) = playlist_uris(session, id).await?;
    let indices = removal_indices(&uris, rows).ok_or_else(|| anyhow::anyhow!(CHANGED))?;
    let changes = removal_changes(
        &revision,
        &session.username(),
        jiff::Timestamp::now().as_millisecond(),
        &indices,
    );
    // librespot sends a change once: it is not idempotent.
    let bytes = session
        .spclient()
        .post_playlist_changes(&SpotifyId::from_base62(id)?, &changes)
        .await
        .map_err(|error| match error.kind {
            ErrorKind::Aborted => anyhow::anyhow!(CHANGED),
            _ => anyhow::anyhow!("Spotify did not remove the song: {error}"),
        })?;
    Ok(SelectedListContent::parse_from_bytes(&bytes)
        .ok()
        .map(|answer| answer.revision().to_vec())
        .filter(|revision| !revision.is_empty())
        .map(|revision| snapshot(&revision)))
}

/// The requested songs a playlist already holds, in the order asked. The
/// session reads the list's URIs a thousand rows at a time with no song
/// details, where the Web API pages fifty rows with every field.
pub async fn playlist_duplicates(
    session: &Session,
    id: &str,
    uris: &[String],
) -> anyhow::Result<Vec<String>> {
    if uris.is_empty() {
        return Ok(Vec::new());
    }
    let (_, present) = playlist_uris(session, id).await?;
    Ok(duplicates_among(&present, uris))
}

/// The entries of `wanted` found in `present`, in `wanted`'s order.
fn duplicates_among(present: &[String], wanted: &[String]) -> Vec<String> {
    let present: std::collections::HashSet<&str> = present.iter().map(String::as_str).collect();
    wanted
        .iter()
        .filter(|uri| present.contains(uri.as_str()))
        .cloned()
        .collect()
}

/// The list's revision and every row's URI, read page by page from the
/// same revision.
async fn playlist_uris(session: &Session, id: &str) -> anyhow::Result<(Vec<u8>, Vec<String>)> {
    const PAGE: u32 = 1000;
    let failed = |failure: Failure| match failure {
        Failure::Definitive(error) => anyhow::anyhow!("{error}"),
        Failure::Retry(error) => error,
    };
    let mut revision = None;
    let mut uris = Vec::new();
    loop {
        let from = uris.len() as u32;
        let list = window(session, id, from, PAGE).await.map_err(failed)?;
        match &revision {
            None => revision = Some(list.revision.clone()),
            Some(first) => anyhow::ensure!(
                *first == list.revision,
                "The playlist changed meanwhile. Check it and try again."
            ),
        }
        let page = rows(&list, from, PAGE);
        uris.extend(page.iter().map(|row| row.id.to_uri()));
        if scan_done(page.len(), uris.len(), total(&list))? {
            break;
        }
    }
    Ok((revision.unwrap_or_default(), uris))
}

/// Whether two playlist row URIs name the same item. Local files compare by
/// decoded fields as well as literally, because the Web API and playlist
/// service can spell spaces differently (`%20` vs `+`).
pub(crate) fn same_playlist_uri(a: &str, b: &str) -> bool {
    if a == b {
        return true;
    }
    match (local_uri_parts(a), local_uri_parts(b)) {
        (Some(left), Some(right)) => left == right,
        _ => false,
    }
}

#[derive(PartialEq, Eq)]
struct LocalUriParts {
    artist: Vec<u8>,
    album: Vec<u8>,
    track: Vec<u8>,
    duration: std::time::Duration,
}

fn local_uri_parts(uri: &str) -> Option<LocalUriParts> {
    if !uri.starts_with("spotify:local:") {
        return None;
    }
    let SpotifyUri::Local {
        artist,
        album_title,
        track_title,
        duration,
    } = SpotifyUri::from_uri(uri).ok()?
    else {
        return None;
    };
    let decode = |part: &str| {
        let spaced = part.replace('+', " ");
        percent_encoding::percent_decode_str(&spaced).collect::<Vec<u8>>()
    };
    Some(LocalUriParts {
        artist: decode(&artist),
        album: decode(&album_title),
        track: decode(&track_title),
        duration,
    })
}

/// Whether a scan holding `read` rows has the whole list. A window Spotify
/// answers empty short of the end fails the scan: a duplicate check would
/// otherwise call a song in the unread rows absent.
fn scan_done(answered: usize, read: usize, total: u32) -> anyhow::Result<bool> {
    if read as u32 >= total {
        return Ok(true);
    }
    anyhow::ensure!(answered > 0, "window at {read} answered no rows of {total}");
    Ok(false)
}

/// Where each picked row sits in `uris`, the list as Spotify holds it: at
/// its own position when that row holds its song, as when every row before
/// it is one both sources count, or else the same copy of the song counted
/// from the start when that copy number is known. A row without a position
/// matches every copy of its URI. `None` when a row is not there any more,
/// so nothing is removed on a guess. Highest index first, so each removal
/// leaves the indices of the next ones in place.
fn removal_indices(uris: &[String], rows: &[RemovedRow]) -> Option<Vec<(u32, String)>> {
    if rows.is_empty() {
        return None;
    }
    let mut indices = Vec::with_capacity(rows.len());
    for row in rows {
        if let Some(position) = row.position {
            let at = position as usize;
            let index = if uris
                .get(at)
                .is_some_and(|uri| same_playlist_uri(uri, &row.uri))
            {
                at
            } else {
                let copy = row.copy? as usize;
                uris.iter()
                    .enumerate()
                    .filter(|(_, uri)| same_playlist_uri(uri, &row.uri))
                    .nth(copy)?
                    .0
            };
            indices.push((u32::try_from(index).ok()?, uris[index].clone()));
        } else {
            let mut matched = false;
            for (index, uri) in uris.iter().enumerate() {
                if same_playlist_uri(uri, &row.uri) {
                    indices.push((u32::try_from(index).ok()?, uri.clone()));
                    matched = true;
                }
            }
            if !matched {
                return None;
            }
        }
    }
    indices.sort_by_key(|(index, _)| std::cmp::Reverse(*index));
    indices.dedup_by_key(|(index, _)| *index);
    Some(indices)
}

/// One change that removes each `(index, uri)` row on its own, highest
/// index first. Naming the row's song lets Spotify refuse a row that does
/// not hold it; `items_as_key` stays unset, since it would remove every
/// copy of the song instead of the row.
fn removal_changes(
    revision: &[u8],
    user: &str,
    timestamp_ms: i64,
    indices: &[(u32, String)],
) -> librespot_protocol::playlist4_external::ListChanges {
    use librespot_protocol::playlist4_external::{ChangeInfo, Delta, ListChanges, Op, Rem, op};
    let ops = indices
        .iter()
        .map(|(index, uri)| {
            let mut item = Item::new();
            item.set_uri(uri.clone());
            let mut rem = Rem::new();
            rem.set_from_index(*index as i32);
            rem.set_length(1);
            rem.items.push(item);
            let mut op = Op::new();
            op.set_kind(op::Kind::REM);
            op.rem = protobuf::MessageField::some(rem);
            op
        })
        .collect();
    let mut info = ChangeInfo::new();
    info.set_user(user.to_string());
    info.set_timestamp(timestamp_ms);
    let mut delta = Delta::new();
    delta.ops = ops;
    delta.info = protobuf::MessageField::some(info);
    let mut changes = ListChanges::new();
    changes.set_base_revision(revision.to_vec());
    changes.deltas.push(delta);
    changes
}

/// A playlist's header: name, owner, cover, and snapshot.
pub async fn playlist(session: &Session, id: &str) -> Result<Playlist, Failure> {
    let list = window(session, id, 0, 0).await?;
    let mut playlist = header(id, &list);
    // `Playlist::owner_name` reads a missing name as Spotify's for its own
    // lists and as the id for anyone else's, until the app finds the name
    // where the Web API gave it: the account's own, or the library list.
    if let Some(owner) = playlist.owner.id.clone().filter(|owner| owner != "spotify") {
        playlist.owner.display_name = user_profile(session, &owner)
            .await
            .and_then(|profile| profile.name);
    }
    Ok(playlist)
}

/// One page of a playlist's rows, as the Web API pages them.
pub async fn items(
    session: &Session,
    id: &str,
    offset: u32,
    limit: u32,
) -> Result<Page<PlaylistItem>, Failure> {
    rows_page(session, id, offset, limit, true).await
}

/// One page of a playlist's rows with who added them and when, but no
/// song details: what the app samples a long list's tail for.
pub async fn sample(
    session: &Session,
    id: &str,
    offset: u32,
    limit: u32,
) -> Result<Page<PlaylistItem>, Failure> {
    rows_page(session, id, offset, limit, false).await
}

async fn rows_page(
    session: &Session,
    id: &str,
    offset: u32,
    limit: u32,
    details: bool,
) -> Result<Page<PlaylistItem>, Failure> {
    let list = window(session, id, offset, limit).await?;
    let rows = rows(&list, offset, limit);
    let total = total(&list);
    complete(rows.len(), offset, limit, total)?;
    let playables = if details {
        metadata(session, rows.iter().map(|row| &row.id)).await?
    } else {
        HashMap::new()
    };
    let items = rows.iter().map(|row| item(row, &playables)).collect();
    Ok(page(items, total, offset, limit))
}

/// A window Spotify cut short of the rows that remain is refused rather
/// than paged past, since the next page would start after rows nobody was
/// shown.
fn complete(count: usize, offset: u32, limit: u32, total: u32) -> Result<(), Failure> {
    if (count as u32) < limit && offset.saturating_add(count as u32) < total {
        return Err(Failure::Retry(anyhow::anyhow!(
            "window at {offset} answered {count} rows of {total}"
        )));
    }
    Ok(())
}

/// The rows at `offset`, at most `limit` of them; see [`range`].
fn rows(list: &SessionPlaylist, offset: u32, limit: u32) -> &[SessionRow] {
    let contents = &list.contents;
    &contents.items[range(contents.items.len(), contents.position, offset, limit)]
}

/// A page as the Web API shapes one; `next` is only ever tested for
/// presence, and is there while rows remain beyond this page.
fn page(items: Vec<PlaylistItem>, total: u32, offset: u32, limit: u32) -> Page<PlaylistItem> {
    let next = (offset.saturating_add(items.len() as u32) < total).then(String::new);
    Page {
        items,
        total,
        limit,
        offset,
        next,
    }
}

/// The account's rootlist, page by page in Spotify's order: one request per
/// 500 rows, each row decorated with its playlist's name, cover, owner,
/// length, and what the account may do to it.
///
/// librespot's own `get_rootlist` puts the account's name in the path as it
/// is, which Spotify refuses with 400 when the name is not plain ASCII, so
/// the request is made here (#1540).
pub async fn rootlist(session: &Session) -> anyhow::Result<Vec<ListItems>> {
    let mut pages = Vec::new();
    let mut from = 0usize;
    loop {
        let bytes = session
            .spclient()
            .request(
                &reqwest::Method::GET,
                &rootlist_endpoint(&session.username(), from),
                None,
                None,
            )
            .await
            .map_err(|error| anyhow::anyhow!("rootlist: {error}"))?;
        let Some((contents, more)) =
            rootlist_answer_page(SelectedListContent::parse_from_bytes(&bytes)?, from)?
        else {
            break;
        };
        let count = contents.items.len();
        pages.push(contents);
        if !more {
            break;
        }
        from += count;
    }
    Ok(pages)
}

const ROOTLIST_PAGE: usize = 500;

/// Where the page of `username`'s rootlist that starts at `from` is read.
fn rootlist_endpoint(username: &str, from: usize) -> String {
    let user = crate::link::user_id_segment(username);
    format!(
        "/playlist/v2/user/{user}/rootlist?decorate=revision,attributes,length,owner,capabilities,status_code&from={from}&length={ROOTLIST_PAGE}"
    )
}

/// One rootlist answer read at `from`: its page, and whether rows follow
/// it; `None` when the list ends before `from`. An answer that leaves rows
/// out while saying some remain, either with no page where the list's
/// length says rows are or with an empty page marked as cut short, is an
/// error, so the read is retried rather than taken as the whole list.
fn rootlist_answer_page(
    response: SelectedListContent,
    from: usize,
) -> anyhow::Result<Option<(ListItems, bool)>> {
    let length = response
        .has_length()
        .then(|| usize::try_from(response.length()).unwrap_or_default());
    let Some(contents) = response.contents.into_option() else {
        if let Some(length) = length.filter(|length| *length > from) {
            anyhow::bail!("rootlist answered no rows at {from} of {length}");
        }
        return Ok(None);
    };
    let truncated = contents.truncated();
    if truncated && contents.items.is_empty() {
        anyhow::bail!("rootlist answered an empty page at {from} marked as cut short");
    }
    Ok(Some((contents, truncated)))
}

/// The account's playlist library, as the Web API's list of the account's
/// playlists gives it: every playlist it saved or follows, Spotify's own
/// among them, in the order Spotify keeps them, read from the rootlist
/// without the shared app's quota (#698, #816). The rootlist names each
/// owner by id only, so their display names come from their profiles, as
/// for a playlist header read here; a name that does not arrive in time
/// leaves the id showing, as the header read does.
pub async fn library(session: &Session) -> Result<Vec<Playlist>, Failure> {
    let pages = rootlist(session).await.map_err(Failure::Retry)?;
    let mut playlists = library_rows(&pages)?;
    let names = owner_names(session, &playlists).await;
    for playlist in &mut playlists {
        if let Some(name) = playlist.owner.id.as_ref().and_then(|id| names.get(id)) {
            playlist.owner.display_name = Some(name.clone());
        }
    }
    Ok(playlists)
}

/// How long the library waits for its owners' names before showing ids.
const OWNER_NAMES_WAIT: std::time::Duration = std::time::Duration::from_secs(5);
/// Profile reads in flight at once, and owners asked about at most.
const OWNER_NAMES_AT_ONCE: usize = 4;
const OWNER_NAMES_MAX: usize = 100;

/// The display names of the owners of `playlists`, Spotify's own aside,
/// read from their profiles a few at a time within [`OWNER_NAMES_WAIT`].
async fn owner_names(session: &Session, playlists: &[Playlist]) -> HashMap<String, String> {
    let owners: BTreeSet<String> = playlists
        .iter()
        .filter_map(|playlist| playlist.owner.id.clone())
        .filter(|owner| owner != "spotify")
        .take(OWNER_NAMES_MAX)
        .collect();
    let mut names = HashMap::new();
    let slots = std::sync::Arc::new(tokio::sync::Semaphore::new(OWNER_NAMES_AT_ONCE));
    let mut reads = tokio::task::JoinSet::new();
    for owner in owners {
        let session = session.clone();
        let slots = slots.clone();
        reads.spawn(async move {
            let _slot = slots.acquire_owned().await.ok()?;
            let name = user_profile(&session, &owner).await?.name?;
            Some((owner, name))
        });
    }
    let _ = tokio::time::timeout(OWNER_NAMES_WAIT, async {
        while let Some(read) = reads.join_next().await {
            if let Ok(Some((owner, name))) = read {
                names.insert(owner, name);
            }
        }
    })
    .await;
    names
}

/// The playlists among the rootlist's rows. A page whose rows came without
/// the details Spotify decorates them with would list nameless playlists,
/// so it is a retry, for the Web API to answer instead.
fn library_rows(pages: &[ListItems]) -> Result<Vec<Playlist>, Failure> {
    let mut playlists = Vec::new();
    for page in pages {
        if page.meta_items.len() != page.items.len() {
            return Err(Failure::Retry(anyhow::anyhow!(
                "rootlist page answered {} rows with {} details",
                page.items.len(),
                page.meta_items.len()
            )));
        }
        for (item, meta) in page.items.iter().zip(&page.meta_items) {
            if let Some(playlist) = library_row(item, meta) {
                playlists.push(playlist);
            }
        }
    }
    Ok(playlists)
}

/// One playlist row of the rootlist; `None` for a folder marker, and for a
/// playlist Spotify says is gone or hidden from this account, which the
/// Web API leaves out of the list too.
fn library_row(item: &Item, meta: &MetaItem) -> Option<Playlist> {
    let id = item.uri().strip_prefix("spotify:playlist:")?;
    if !matches!(meta.status_code(), 0 | 200) {
        return None;
    }
    let attributes = PlaylistAttributes::try_from(&*meta.attributes).ok()?;
    let owner = non_empty(meta.owner_username());
    Some(Playlist {
        id: id.to_string(),
        uri: item.uri().to_string(),
        description: non_empty(&attributes.description),
        images: playlist_images(&attributes),
        owner: Owner {
            uri: owner.as_ref().map(|owner| format!("spotify:user:{owner}")),
            id: owner,
            display_name: None,
        },
        public: item
            .attributes
            .as_ref()
            .filter(|attributes| attributes.has_public())
            .map(|attributes| attributes.public()),
        collaborative: attributes.is_collaborative,
        snapshot_id: meta.has_revision().then(|| snapshot(meta.revision())),
        items_count: meta.has_length().then(|| TrackCount {
            total: u32::try_from(meta.length()).unwrap_or_default(),
        }),
        name: attributes.name,
        ..Default::default()
    })
}

/// The songs of Spotify's radio `station`, with a song seed first and the
/// rest in Spotify's order, their details from one batched request. Spotify
/// mixes a station afresh each time it is resolved, so the list returned
/// here is the one to play.
pub async fn station(session: &Session, station: &str) -> anyhow::Result<Vec<Track>> {
    let context = session.spclient().get_context(station).await?;
    let uris = station_uris(station, &context)?;
    let tolerated: BTreeSet<String> = track_seed(station)
        .map(|seed| seed.to_uri())
        .into_iter()
        .collect();
    let market = Market::of(session);
    let found = metadata_tolerating(session, market.as_ref(), uris.iter(), &tolerated)
        .await
        .map_err(|failure| match failure {
            Failure::Definitive(error) => anyhow::anyhow!("{error}"),
            Failure::Retry(error) => error,
        })?;
    Ok(resolved_station(
        &uris,
        &found,
        station_songs(&context).len(),
    ))
}

/// The station's songs, with its song seed first, or an error when Spotify
/// resolved no songs at all.
fn station_uris(
    station: &str,
    context: &librespot_protocol::context::Context,
) -> anyhow::Result<Vec<SpotifyUri>> {
    let uris = station_songs(context);
    anyhow::ensure!(!uris.is_empty(), "Spotify has no songs for this radio");
    Ok(seed_first(station, uris))
}

/// A station seeded by a song starts with that song, exactly once, followed
/// by its other songs in Spotify's order. Other kinds of station keep the
/// order Spotify returned.
pub(crate) fn seed_first(station: &str, uris: Vec<SpotifyUri>) -> Vec<SpotifyUri> {
    let Some(seed) = track_seed(station) else {
        return uris;
    };
    let seed_uri = seed.to_uri();
    let mut ordered = Vec::with_capacity(uris.len() + 1);
    ordered.push(seed);
    ordered.extend(uris.into_iter().filter(|uri| uri.to_uri() != seed_uri));
    ordered
}

/// The song a station is seeded by, when the seed is a song Spotify can name.
fn track_seed(station: &str) -> Option<SpotifyUri> {
    let seed = crate::util::station_seed(station)?;
    match SpotifyUri::from_uri(&seed).ok()? {
        seed @ SpotifyUri::Track { .. } => Some(seed),
        _ => None,
    }
}

/// The station's usable songs in resolved order, no more than `length`, the
/// number of songs Spotify's station holds. Spotify's own song radio counts
/// its seed among them, while the songs the station returns leave it out, so
/// a seed put in front takes the last song's place; a station of one other
/// song keeps it after the seed. A song Spotify has no details for, such as
/// a seed which is gone or withheld, is left out.
fn resolved_station(
    uris: &[SpotifyUri],
    found: &HashMap<String, PlayableItem>,
    length: usize,
) -> Vec<Track> {
    uris.iter()
        .map(SpotifyUri::to_uri)
        .filter_map(|uri| match found.get(&uri) {
            Some(PlayableItem::Track(track)) => Some(track.clone()),
            _ => None,
        })
        .take(length.max(2))
        .collect()
}

/// Each song of a resolved station once, named by URI or by raw id.
fn station_songs(context: &librespot_protocol::context::Context) -> Vec<SpotifyUri> {
    let mut seen = BTreeSet::new();
    context
        .pages
        .iter()
        .flat_map(|page| &page.tracks)
        .filter_map(
            |track| match track.uri.as_deref().filter(|uri| !uri.is_empty()) {
                Some(uri) => SpotifyUri::from_uri(uri).ok(),
                None => SpotifyId::from_raw(track.gid.as_deref()?)
                    .ok()
                    .map(|id| SpotifyUri::Track { id }),
            },
        )
        .filter(|uri| matches!(uri, SpotifyUri::Track { .. }))
        .filter(|uri| seen.insert(uri.to_uri()))
        .collect()
}

/// Which of the given show URIs Spotify's metadata marks as audiobooks, in
/// one batched request. librespot cannot play them. A show Spotify does not
/// answer for is treated as a podcast, so it stays visible.
pub async fn audiobook_shows(session: &Session, uris: &[String]) -> anyhow::Result<Vec<String>> {
    let request = show_request(uris);
    if request.entity_request.is_empty() {
        return Ok(Vec::new());
    }
    let response = session.spclient().get_extended_metadata(request).await?;
    Ok(audiobooks_in(&response))
}

fn show_request(uris: &[String]) -> BatchedEntityRequest {
    let mut request = BatchedEntityRequest::new();
    for uri in uris.iter().filter(|uri| uri.starts_with("spotify:show:")) {
        request.entity_request.push(EntityRequest {
            entity_uri: uri.clone(),
            query: vec![ExtensionQuery {
                extension_kind: EnumOrUnknown::new(ExtensionKind::SHOW_V4),
                ..Default::default()
            }],
            ..Default::default()
        });
    }
    request
}

fn audiobooks_in(response: &BatchedExtensionResponse) -> Vec<String> {
    let mut audiobooks = Vec::new();
    for array in &response.extended_metadata {
        if array.extension_kind.enum_value() != Ok(ExtensionKind::SHOW_V4) {
            continue;
        }
        for data in &array.extension_data {
            if !matches!(data.header.status_code, 0 | 200) {
                continue;
            }
            let is_audiobook = data
                .extension_data
                .as_ref()
                .and_then(|any| {
                    librespot_protocol::metadata::Show::parse_from_bytes(&any.value).ok()
                })
                .is_some_and(|show| show.is_audiobook());
            if is_audiobook {
                audiobooks.push(data.entity_uri.clone());
            }
        }
    }
    audiobooks
}

/// Which of the given episode URIs only a podcast's paying subscribers can
/// play, and this account does not subscribe to (#1361). librespot is refused
/// their audio key. Spotify answers only for episodes behind a paywall, so
/// an episode it does not answer for stays playable.
pub async fn subscriber_only_episodes(
    session: &Session,
    uris: &[String],
) -> anyhow::Result<Vec<String>> {
    let request = episode_access_request(uris);
    if request.entity_request.is_empty() {
        return Ok(Vec::new());
    }
    let response = session.spclient().get_extended_metadata(request).await?;
    Ok(subscriber_only_in(&response, uris))
}

fn episode_access_request(uris: &[String]) -> BatchedEntityRequest {
    let mut request = BatchedEntityRequest::new();
    for uri in uris
        .iter()
        .filter(|uri| uri.starts_with("spotify:episode:"))
    {
        request.entity_request.push(EntityRequest {
            entity_uri: uri.clone(),
            query: vec![ExtensionQuery {
                extension_kind: EnumOrUnknown::new(ExtensionKind::EPISODE_ACCESS),
                ..Default::default()
            }],
            ..Default::default()
        });
    }
    request
}

/// The episodes among `asked` that a good answer locks. An answer that failed,
/// is empty, does not parse, or names something else locks nothing.
fn subscriber_only_in(response: &BatchedExtensionResponse, asked: &[String]) -> Vec<String> {
    let mut locked = Vec::new();
    for array in &response.extended_metadata {
        if array.extension_kind.enum_value() != Ok(ExtensionKind::EPISODE_ACCESS)
            || !matches!(array.header.provider_error_status, 0 | 200)
        {
            continue;
        }
        for data in &array.extension_data {
            if !matches!(data.header.status_code, 0 | 200) {
                continue;
            }
            if asked.contains(&data.entity_uri)
                && data
                    .extension_data
                    .as_ref()
                    .is_some_and(|any| locked_by_paywall(&any.value))
            {
                locked.push(data.entity_uri.clone());
            }
        }
    }
    locked
}

/// Reads Spotify's `spotify.podcast_paywalls.PodcastSubscription`, which
/// librespot does not compile: `bool is_paywalled = 1; bool
/// is_user_subscribed = 2;`. A message that does not parse leaves the
/// episode playable.
fn locked_by_paywall(bytes: &[u8]) -> bool {
    use protobuf::rt::WireType;
    let mut input = protobuf::CodedInputStream::from_bytes(bytes);
    let mut paywalled = false;
    let mut subscribed = false;
    loop {
        let tag = match input.read_raw_tag_or_eof() {
            Ok(Some(tag)) => tag,
            Ok(None) => break,
            Err(_) => return false,
        };
        let read = match (tag >> 3, WireType::new(tag & 7)) {
            // Field number zero is not valid protobuf.
            (0, _) => return false,
            (1, Some(WireType::Varint)) => input.read_bool().map(|value| paywalled = value),
            (2, Some(WireType::Varint)) => input.read_bool().map(|value| subscribed = value),
            (_, Some(wire_type)) => input.skip_field(wire_type),
            (_, None) => return false,
        };
        if read.is_err() {
            return false;
        }
    }
    paywalled && !subscribed
}

/// What the profile view says about a user: their display name and avatar,
/// each when Spotify gives it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UserProfile {
    pub name: Option<String>,
    pub image_url: Option<String>,
}

/// The profile behind a user id, from the view Spotify's own clients read;
/// `None` when nothing answers.
pub async fn user_profile(session: &Session, user_id: &str) -> Option<UserProfile> {
    let bytes = session
        .spclient()
        .get_user_profile(&crate::link::user_id_segment(user_id), Some(0), Some(0))
        .await
        .ok()?;
    let json: serde_json::Value = serde_json::from_slice(&bytes).ok()?;
    Some(profile_from_json(&json))
}

/// Reads the name and avatar out of a profile view answer.
fn profile_from_json(json: &serde_json::Value) -> UserProfile {
    let text = |key: &str| {
        json.get(key)
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    UserProfile {
        name: text("name"),
        image_url: text("image_url"),
    }
}

/// A navigable card in Spotify's public profile view.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileEntry {
    pub page: crate::model::Page,
    pub name: String,
    pub image: Option<String>,
}

#[derive(Clone, Debug, Default)]
pub struct ProfileView {
    pub user: UserProfile,
    pub playlist_count: Option<u64>,
    pub followers_count: Option<u64>,
    pub following_count: Option<u64>,
    pub playlists: Option<Vec<ProfileEntry>>,
    pub followers: Vec<ProfileEntry>,
    pub following: Vec<ProfileEntry>,
    /// The followers list was not read: it is missing, not empty.
    pub followers_failed: bool,
    /// The following list was not read: it is missing, not empty.
    pub following_failed: bool,
}

fn profile_entries(json: &serde_json::Value, key: &str, people: bool) -> Option<Vec<ProfileEntry>> {
    use crate::model::Page;
    Some(
        json.get(key)?
            .as_array()?
            .iter()
            .filter_map(|item| {
                let uri = crate::link::canonical_context_uri(item.get("uri")?.as_str()?);
                let page = Page::from_uri(&uri)?;
                match (&page, people) {
                    (Page::Artist(_) | Page::User(_), true) | (Page::Playlist(_), false) => {}
                    _ => return None,
                }
                let name = match item
                    .get("name")
                    .and_then(|v| v.as_str())
                    .filter(|s| !s.is_empty())
                {
                    Some(name) => name.to_owned(),
                    // The account id as people read it, for want of a name.
                    None => match &page {
                        Page::User(id) => crate::link::shown_user_id(id).into_owned(),
                        _ => uri.rsplit(':').next().unwrap_or_default().to_owned(),
                    },
                };
                let image = item
                    .get("image_url")
                    .and_then(|v| v.as_str())
                    .and_then(card_image_url);
                Some(ProfileEntry { page, name, image })
            })
            .collect(),
    )
}

/// Why a profile could not be read.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileError {
    /// What the page says. It never names the person, so it can be logged.
    pub message: String,
    /// Spotify answered that there is nothing to show; asking again cannot
    /// change that.
    pub definitive: bool,
}

impl ProfileError {
    fn passing(message: &str) -> Self {
        Self {
            message: message.into(),
            definitive: false,
        }
    }
}

/// A person's public profile. A failed read is an error and never an empty
/// profile, which would pass for a person with nothing to show.
pub async fn profile_view(session: &Session, id: &str) -> Result<ProfileView, ProfileError> {
    let client = session.spclient();
    let read = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        client.get_user_profile(id, Some(50), Some(0)),
    );
    let bytes = match read.await {
        Ok(Ok(bytes)) => bytes,
        // The kind alone: the whole error can name the person.
        Ok(Err(error)) => {
            return Err(ProfileError {
                message: format!("Spotify could not show this profile ({}).", error.kind),
                definitive: matches!(
                    error.kind,
                    ErrorKind::NotFound | ErrorKind::PermissionDenied
                ),
            });
        }
        Err(_) => return Err(ProfileError::passing("Spotify took too long to answer.")),
    };
    let json = profile_json(&bytes)?;
    let mut view = ProfileView {
        user: profile_from_json(&json),
        playlist_count: json["total_public_playlists_count"].as_u64(),
        followers_count: json["followers_count"].as_u64(),
        following_count: json["following_count"].as_u64(),
        playlists: profile_entries(&json, "public_playlists", false),
        ..Default::default()
    };
    if json["show_follows"].as_bool() != Some(false) {
        let (followers, following) = tokio::join!(
            tokio::time::timeout(
                std::time::Duration::from_secs(8),
                client.get_user_followers(id)
            ),
            tokio::time::timeout(
                std::time::Duration::from_secs(8),
                client.get_user_following(id)
            )
        );
        for (list, response, entries, failed) in [
            (
                "followers",
                followers,
                &mut view.followers,
                &mut view.followers_failed,
            ),
            (
                "following",
                following,
                &mut view.following,
                &mut view.following_failed,
            ),
        ] {
            // The profile still shows without a list. The list's page says it
            // was not read and offers it again, and the log says why.
            let reason = match response {
                Ok(Ok(bytes)) => match profile_people(&bytes) {
                    Some(people) => {
                        *entries = people;
                        continue;
                    }
                    None => "Spotify's answer was not a list".to_owned(),
                },
                Ok(Err(error)) => error.kind.to_string(),
                Err(_) => "Spotify took too long to answer".to_owned(),
            };
            log::warn!("profile {list} not read: {reason}");
            *failed = true;
        }
    }
    if let Some(playlists) = &view.playlists {
        let missing = playlists.iter().filter(|e| e.image.is_none()).count();
        if missing > 0 {
            // Only the scheme, so the log says what Spotify sent and not
            // which picture.
            let unknown = json["public_playlists"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|item| item.get("image_url")?.as_str())
                .find(|reference| card_image_url(reference).is_none())
                .map(reference_scheme);
            log::info!(
                "{missing} of {} profile playlist cards have no cover; first unknown reference scheme: {}",
                playlists.len(),
                unknown.unwrap_or("none")
            );
        }
    }
    Ok(view)
}

/// A profile answer, which is an object. Anything else, `null` included,
/// is a failed read to be asked again, never a profile with nothing on it.
fn profile_json(bytes: &[u8]) -> Result<serde_json::Value, ProfileError> {
    serde_json::from_slice::<serde_json::Value>(bytes)
        .ok()
        .filter(serde_json::Value::is_object)
        .ok_or_else(|| ProfileError::passing("Spotify's answer was not a profile."))
}

/// The people in a followers or following answer. An answer without the
/// list holds nobody; one that is no list at all is a failed read, never an
/// empty one.
fn profile_people(bytes: &[u8]) -> Option<Vec<ProfileEntry>> {
    let json: serde_json::Value = serde_json::from_slice(bytes).ok()?;
    if !json.is_object() {
        return None;
    }
    if json.get("profiles").is_none_or(serde_json::Value::is_null) {
        return Some(Vec::new());
    }
    profile_entries(&json, "profiles", true)
}

/// A reference up to its second colon, such as `spotify:mosaic`. One
/// without a colon has no scheme to name, and is not logged whole.
fn reference_scheme(reference: &str) -> &str {
    match reference.match_indices(':').nth(1) {
        Some((at, _)) => &reference[..at],
        None => reference
            .split_once(':')
            .map_or("no scheme", |(scheme, _)| scheme),
    }
}

/// What one friend is listening to, or last played, with names to show.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FriendActivity {
    pub user_uri: String,
    pub user_name: String,
    pub image_url: Option<String>,
    /// Milliseconds since the epoch.
    pub timestamp_ms: i64,
    /// Whether the friend is playing the song right now. Only the live feed
    /// says so; the older buddy list never does.
    pub playing: bool,
    pub track_uri: String,
    pub track_name: String,
    pub artist_uri: Option<String>,
    pub artist_name: String,
    pub album_uri: Option<String>,
    pub cover_url: Option<String>,
    pub context_uri: Option<String>,
    pub context_name: Option<String>,
}

/// How many entries to ask the live feed for.
const LISTENING_ACTIVITY_LIMIT: u32 = 100;

/// Names that rarely change, kept between polls so each refresh asks only
/// for the songs. Only answers are kept: a read that failed is asked again
/// on the next refresh.
#[derive(Default)]
pub struct FriendNames {
    profiles: HashMap<String, UserProfile>,
    playlists: HashMap<String, String>,
}

/// How many name reads run at once on a first load.
const NAME_READS: usize = 6;

/// A person's or a playlist's name, read for the panel; `None` when the
/// read failed.
enum NameRead {
    Profile(String, Option<UserProfile>),
    Playlist(String, Option<String>),
}

/// The user id at the end of `spotify:user:…`.
fn user_id(uri: &str) -> String {
    uri.rsplit(':').next().unwrap_or_default().to_string()
}

/// The playlist id a context names, if it is a playlist.
fn playlist_id(uri: &str) -> Option<String> {
    uri.contains(":playlist:")
        .then(|| uri.rsplit(':').next().unwrap_or_default().to_string())
}

/// Reads the names the cache lacks, a few at a time, without holding it.
async fn read_names(session: &Session, users: Vec<String>, lists: Vec<String>) -> Vec<NameRead> {
    let limit = std::sync::Arc::new(tokio::sync::Semaphore::new(NAME_READS));
    let mut reads = tokio::task::JoinSet::new();
    for id in users {
        let (session, limit) = (session.clone(), limit.clone());
        reads.spawn(async move {
            let _turn = limit.acquire_owned().await;
            let profile = user_profile(&session, &id).await;
            NameRead::Profile(id, profile)
        });
    }
    for id in lists {
        let (session, limit) = (session.clone(), limit.clone());
        reads.spawn(async move {
            let _turn = limit.acquire_owned().await;
            let name = playlist(&session, &id).await.ok().map(|list| list.name);
            NameRead::Playlist(id, name)
        });
    }
    let mut done = Vec::new();
    while let Some(read) = reads.join_next().await {
        if let Ok(read) = read {
            done.push(read);
        }
    }
    done
}

/// One friend's latest entry in the live feed, before the song and the
/// person have names.
#[derive(Clone, Debug, PartialEq, Eq)]
struct LiveActivity {
    user_uri: String,
    track_uri: String,
    context_uri: Option<String>,
    playing: bool,
    timestamp_ms: i64,
}

/// What friends are listening to, newest first, as Spotify's own Listening
/// Activity shows it, read with the session's own token. There is no Web
/// API for it. When the live feed does not answer, the older buddy list
/// stands in.
pub async fn friend_activity(
    session: &Session,
    names: &tokio::sync::Mutex<FriendNames>,
) -> anyhow::Result<Vec<FriendActivity>> {
    let live = match live_activity(session).await {
        Ok(live) => live,
        Err(error) => {
            log::warn!("listening activity feed unavailable, using the buddy list: {error:#}");
            return buddy_list(session).await;
        }
    };
    let uris: Vec<SpotifyUri> = live
        .iter()
        .filter_map(|entry| SpotifyUri::from_uri(&entry.track_uri).ok())
        .collect();
    let tracks = metadata(session, uris.iter())
        .await
        .map_err(|failure| match failure {
            Failure::Definitive(error) => anyhow::anyhow!("{error:?}"),
            Failure::Retry(error) => error,
        })?;
    let (users, lists) = {
        let names = names.lock().await;
        let users: BTreeSet<String> = live
            .iter()
            .map(|entry| user_id(&entry.user_uri))
            .filter(|id| !names.profiles.contains_key(id))
            .collect();
        let lists: BTreeSet<String> = live
            .iter()
            .filter_map(|entry| entry.context_uri.as_deref().and_then(playlist_id))
            .filter(|id| !names.playlists.contains_key(id))
            .collect();
        (users.into_iter().collect(), lists.into_iter().collect())
    };
    let read = read_names(session, users, lists).await;
    let mut names = names.lock().await;
    for read in read {
        match read {
            NameRead::Profile(id, Some(profile)) => {
                names.profiles.insert(id, profile);
            }
            NameRead::Playlist(id, Some(name)) => {
                names.playlists.insert(id, name);
            }
            NameRead::Profile(_, None) | NameRead::Playlist(_, None) => {}
        }
    }
    let mut friends = Vec::with_capacity(live.len());
    for entry in live {
        let Some(PlayableItem::Track(track)) = tracks.get(&entry.track_uri) else {
            continue;
        };
        let user_id = user_id(&entry.user_uri);
        let profile = names.profiles.get(&user_id);
        let user_name = profile
            .and_then(|profile| profile.name.clone())
            .unwrap_or_else(|| user_id.clone());
        let image_url = profile.and_then(|profile| profile.image_url.clone());
        let album = track.album.as_ref().filter(|album| !album.uri.is_empty());
        let artist = track.artists.first();
        // Without a context Spotify names the song's album, as its own
        // panel does.
        let context_uri = entry
            .context_uri
            .or_else(|| album.map(|album| album.uri.clone()));
        let context_name = match context_uri.as_deref() {
            Some(uri) if uri.contains(":playlist:") => {
                playlist_id(uri).and_then(|id| names.playlists.get(&id).cloned())
            }
            // A song played on its own names itself as where it plays from.
            Some(uri) if uri == entry.track_uri => Some(track.name.clone()),
            Some(uri) => album
                .filter(|album| album.uri == uri)
                .map(|album| album.name.clone())
                .or_else(|| {
                    track
                        .artists
                        .iter()
                        .find(|artist| artist.uri.as_deref() == Some(uri))
                        .map(|artist| artist.name.clone())
                }),
            None => None,
        };
        friends.push(FriendActivity {
            user_uri: entry.user_uri,
            user_name,
            image_url,
            timestamp_ms: entry.timestamp_ms,
            playing: entry.playing,
            track_uri: entry.track_uri,
            track_name: track.name.clone(),
            artist_uri: artist
                .and_then(|artist| artist.uri.clone())
                .filter(|uri| !uri.is_empty()),
            artist_name: artist.map(|artist| artist.name.clone()).unwrap_or_default(),
            album_uri: album
                .map(|album| album.uri.clone())
                .filter(|uri| !uri.is_empty()),
            cover_url: album
                .and_then(|album| crate::api::models::pick_image(&album.images, 128))
                .map(str::to_string),
            context_uri,
            context_name,
        });
    }
    Ok(friends)
}

/// The feed behind Spotify's Listening Activity panel. It lists the same
/// people the desktop app shows, with the song playing now, where the older
/// buddy list reports a song only once it has finished.
async fn live_activity(session: &Session) -> anyhow::Result<Vec<LiveActivity>> {
    let bytes = session
        .spclient()
        .get_listening_activity(LISTENING_ACTIVITY_LIMIT)
        .await?;
    let json: serde_json::Value = serde_json::from_slice(&bytes)?;
    live_from_json(&json)
}

/// Reads the live feed: each friend's latest song, newest first. Entries
/// that are not a person playing a song are passed over; an answer without
/// its list fails, rather than pass for nobody listening.
fn live_from_json(json: &serde_json::Value) -> anyhow::Result<Vec<LiveActivity>> {
    let entities = json
        .get("entities")
        .and_then(|entities| entities.as_array())
        .ok_or_else(|| anyhow::anyhow!("listening activity answered without entities"))?;
    let mut latest: HashMap<String, LiveActivity> = HashMap::new();
    for item in entities {
        let Some(entity) = item.get("userEntity").or_else(|| item.get("followEntity")) else {
            continue;
        };
        let Some(user_uri) = entity
            .get("uri")
            .and_then(|uri| uri.as_str())
            .filter(|uri| uri.starts_with("spotify:user:"))
        else {
            continue;
        };
        let Some(activity) = entity.get("activity") else {
            continue;
        };
        let Some(track_uri) = activity
            .get("entityUri")
            .and_then(|uri| uri.as_str())
            .filter(|uri| uri.starts_with("spotify:track:"))
        else {
            continue;
        };
        let Some(timestamp_ms) = activity
            .get("timestamp")
            .and_then(|time| time.as_str())
            .and_then(|time| time.parse::<jiff::Timestamp>().ok())
            .map(|time| time.as_millisecond())
        else {
            continue;
        };
        let context_uri = activity
            .get("contextUri")
            .and_then(|uri| uri.as_str())
            .map(live_context)
            .filter(|uri| !uri.is_empty());
        let entry = LiveActivity {
            user_uri: user_uri.to_string(),
            track_uri: track_uri.to_string(),
            context_uri,
            playing: activity
                .get("isPlaying")
                .and_then(|playing| playing.as_bool())
                .unwrap_or(false),
            timestamp_ms,
        };
        if latest
            .get(user_uri)
            .is_none_or(|known| known.timestamp_ms < timestamp_ms)
        {
            latest.insert(user_uri.to_string(), entry);
        }
    }
    let mut live: Vec<LiveActivity> = latest.into_values().collect();
    live.sort_by_key(|entry| std::cmp::Reverse(entry.timestamp_ms));
    Ok(live)
}

/// The live feed names play from an artist's Popular songs as a list of its
/// own; that is the artist.
fn live_context(uri: &str) -> String {
    uri.strip_prefix("spotify:list:popular-release-segments-main-roles:artist_")
        .map(|id| format!("spotify:artist:{id}"))
        .unwrap_or_else(|| uri.to_string())
}

/// The older buddy list Spotify's desktop app read before the live feed.
async fn buddy_list(session: &Session) -> anyhow::Result<Vec<FriendActivity>> {
    let bytes = session.spclient().get_buddylist().await?;
    let json: serde_json::Value = serde_json::from_slice(&bytes)?;
    Ok(friends_from_json(&json))
}

/// Reads the buddy list answer, most recent first, skipping friends whose
/// entry lacks a user or a track.
fn friends_from_json(json: &serde_json::Value) -> Vec<FriendActivity> {
    let text = |value: &serde_json::Value, key: &str| {
        value
            .get(key)
            .and_then(|value| value.as_str())
            .filter(|value| !value.is_empty())
            .map(str::to_string)
    };
    let mut friends: Vec<FriendActivity> = json
        .get("friends")
        .and_then(|friends| friends.as_array())
        .into_iter()
        .flatten()
        .filter_map(|friend| {
            let user = friend.get("user")?;
            let track = friend.get("track")?;
            let context = track.get("context");
            let artist = track.get("artist");
            Some(FriendActivity {
                user_uri: text(user, "uri")?,
                user_name: text(user, "name").or_else(|| text(user, "uri"))?,
                image_url: text(user, "imageUrl"),
                timestamp_ms: friend.get("timestamp")?.as_i64()?,
                playing: false,
                track_uri: text(track, "uri")?,
                track_name: text(track, "name")?,
                artist_uri: artist.and_then(|artist| text(artist, "uri")),
                artist_name: artist
                    .and_then(|artist| text(artist, "name"))
                    .unwrap_or_default(),
                album_uri: track.get("album").and_then(|album| text(album, "uri")),
                cover_url: text(track, "imageUrl"),
                context_uri: context.and_then(|context| text(context, "uri")),
                context_name: context.and_then(|context| text(context, "name")),
            })
        })
        .collect();
    friends.sort_by_key(|friend| std::cmp::Reverse(friend.timestamp_ms));
    friends
}

/// The list's header and the `length` rows from `from`; none for the header
/// alone.
async fn window(
    session: &Session,
    id: &str,
    from: u32,
    length: u32,
) -> Result<SessionPlaylist, Failure> {
    let uri = SpotifyUri::Playlist {
        id: SpotifyId::from_base62(id)?,
        user: None,
    };
    SessionPlaylist::get_range(session, &uri, from as usize, length as usize)
        .await
        .map_err(refused)
}

/// The owner's user id, which the session decorates onto the playlist's URI.
fn owner_of(list: &SessionPlaylist) -> &str {
    match &list.id {
        SpotifyUri::Playlist {
            user: Some(user), ..
        } => user,
        _ => "",
    }
}

/// How many rows the whole list holds.
fn total(list: &SessionPlaylist) -> u32 {
    u32::try_from(list.length).unwrap_or_default()
}

fn header(id: &str, list: &SessionPlaylist) -> Playlist {
    let attributes = &list.attributes;
    let owner = non_empty(owner_of(list));
    Playlist {
        id: id.to_string(),
        name: attributes.name.clone(),
        uri: format!("spotify:playlist:{id}"),
        description: non_empty(&attributes.description),
        images: playlist_images(attributes),
        owner: Owner {
            uri: owner.as_ref().map(|owner| format!("spotify:user:{owner}")),
            id: owner,
            display_name: None,
        },
        collaborative: attributes.is_collaborative,
        snapshot_id: Some(snapshot(&list.revision)),
        items_count: Some(TrackCount { total: total(list) }),
        blend_members: blend_members(attributes),
        ..Default::default()
    }
}

/// The members a Blend's header names, keyed `blend.userinfo-<id>` with a
/// `.name` and `.profileimage` beside each id. The list carries them, so
/// the table need not look anyone up.
fn blend_members(attributes: &PlaylistAttributes) -> Vec<BlendMember> {
    let mut members: BTreeMap<&str, BlendMember> = BTreeMap::new();
    for (key, value) in attributes.format_attributes.iter() {
        let Some((id, field)) = key
            .strip_prefix("blend.userinfo-")
            .and_then(|member| member.rsplit_once('.'))
        else {
            continue;
        };
        if id.is_empty() {
            continue;
        }
        let member = members.entry(id).or_insert_with(|| BlendMember {
            id: id.to_string(),
            ..Default::default()
        });
        match field {
            "name" => member.name = non_empty(value),
            "profileimage" => member.image = image_url(value),
            _ => {}
        }
    }
    members.into_values().collect()
}

/// The Web API's snapshot id is the playlist revision in base64, so a
/// header read here matches one read there, and the disk cache with both.
fn snapshot(revision: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD_NO_PAD.encode(revision)
}

/// The cover, from the sized pictures when the list carries them, else the
/// one picture every list has.
fn playlist_images(attributes: &PlaylistAttributes) -> Vec<Image> {
    let sized: Vec<Image> = attributes
        .picture_sizes
        .iter()
        .filter_map(|picture| {
            Some(Image {
                url: image_url(&picture.url)?,
                width: match picture.target_name.as_str() {
                    "small" => Some(60),
                    "default" => Some(300),
                    "large" => Some(640),
                    _ => None,
                },
                height: None,
            })
        })
        .collect();
    if !sized.is_empty() {
        return sized;
    }
    if attributes.picture.is_empty() {
        return Vec::new();
    }
    vec![Image {
        url: format!("{IMAGE_HOST}{}", FileId::from_raw(&attributes.picture)),
        width: None,
        height: None,
    }]
}

/// A picture reference as the list gives it: a web address, an image URI,
/// or a bare image id, naming a file on Spotify's image host.
fn image_url(reference: &str) -> Option<String> {
    if reference.starts_with("https://") || reference.starts_with("http://") {
        return Some(reference.to_string());
    }
    if let Some(hex) = reference.strip_prefix("spotify:image:") {
        return Some(format!("{IMAGE_HOST}{hex}"));
    }
    let bare = !reference.is_empty() && reference.bytes().all(|byte| byte.is_ascii_hexdigit());
    bare.then(|| format!("{IMAGE_HOST}{reference}"))
}

/// A card's picture on a profile page: as `image_url`, and also a list's
/// four-cover mosaic, which the profile names `spotify:mosaic:<id>:<id>...`
/// and the Web API serves from the mosaic host with the ids joined.
fn card_image_url(reference: &str) -> Option<String> {
    image_url(reference).or_else(|| mosaic_url(reference))
}

fn mosaic_url(reference: &str) -> Option<String> {
    let ids: Vec<&str> = reference
        .strip_prefix("spotify:mosaic:")?
        .split(':')
        .collect();
    let valid = (1..=4).contains(&ids.len())
        && ids
            .iter()
            .all(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_hexdigit()));
    valid.then(|| format!("https://mosaic.scdn.co/300/{}", ids.concat()))
}

/// The rows at `offset`, at most `limit` of them, within rows that start at
/// `position`: the `from` asked for, or zero should Spotify send the whole
/// list.
fn range(len: usize, position: i32, offset: u32, limit: u32) -> std::ops::Range<usize> {
    let position = u32::try_from(position).unwrap_or_default();
    let start = (offset.saturating_sub(position) as usize).min(len);
    let end = start.saturating_add(limit as usize).min(len);
    start..end
}

fn non_empty(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_string())
}

/// A row as the Web API gives it. The same song can sit in a list twice,
/// so its details are looked up, not taken. A local file has no details
/// to look up; its URI carries what the Web API would have said of it.
fn item(row: &SessionRow, playables: &HashMap<String, PlayableItem>) -> PlaylistItem {
    let uri = row.id.to_uri();
    PlaylistItem {
        added_at: iso8601(row.attributes.timestamp.as_timestamp_ms()),
        added_by: non_empty(&row.attributes.added_by).map(|id| UserRef { id: Some(id) }),
        is_local: matches!(row.id, SpotifyUri::Local { .. }),
        item: playables
            .get(&uri)
            .cloned()
            .or_else(|| local_track(&row.id, uri)),
        ..Default::default()
    }
}

/// A local file as a track, from the only description Spotify holds of
/// it: the artist, album, title, and length written into its URI. Rows for
/// local files must stay in the list, or every row after them moves.
fn local_track(id: &SpotifyUri, uri: String) -> Option<PlayableItem> {
    let SpotifyUri::Local {
        artist,
        album_title,
        track_title,
        duration,
    } = id
    else {
        return None;
    };
    let mut track = Track {
        uri,
        name: track_title.clone(),
        duration_ms: u32::try_from(duration.as_millis()).unwrap_or(u32::MAX),
        artists: non_empty(artist)
            .map(|name| ArtistRef {
                name,
                ..Default::default()
            })
            .into_iter()
            .collect(),
        album: non_empty(album_title).map(|name| Album {
            name,
            ..Default::default()
        }),
        is_local: true,
        ..Default::default()
    };
    normalize_local_track_labels(&mut track);
    Some(PlayableItem::Track(track))
}

/// Repair URI-derived labels, including old cached ones. Compare with the raw
/// component first so custom names and already-decoded labels stay unchanged.
pub(crate) fn normalize_local_track_labels(track: &mut Track) {
    if !track.uri.starts_with("spotify:local:") {
        return;
    }
    let Ok(SpotifyUri::Local {
        artist,
        album_title,
        track_title,
        ..
    }) = SpotifyUri::from_uri(&track.uri)
    else {
        return;
    };
    let decode = |name: &mut String, encoded: &str| {
        if name != encoded || !encoded.contains(['+', '%']) {
            return;
        }
        // Replace spaces before unescaping, so %2B stays a literal plus.
        let spaced = encoded.replace('+', " ");
        if let Ok(decoded) = percent_encoding::percent_decode_str(&spaced).decode_utf8() {
            *name = decoded.into_owned();
        }
    };
    decode(&mut track.name, &track_title);
    if let [artist_ref] = track.artists.as_mut_slice() {
        decode(&mut artist_ref.name, &artist);
    }
    if let Some(album) = &mut track.album {
        decode(&mut album.name, &album_title);
    }
}

/// Track and episode details for the given URIs, in one batched request.
/// A URI Spotify says it has no item for is absent, as the Web API leaves
/// such a row's item empty. An answer Spotify could not give, or one this
/// cannot read, fails the page rather than pass for rows without songs.
async fn metadata(
    session: &Session,
    uris: impl Iterator<Item = &SpotifyUri>,
) -> Result<HashMap<String, PlayableItem>, Failure> {
    let market = Market::of(session);
    metadata_tolerating(session, market.as_ref(), uris, &BTreeSet::new()).await
}

/// As `metadata`, but a URI in `tolerated` may be left unanswered, refused,
/// or carry unreadable details without failing the whole batch. A provider
/// error over the batch still fails it. Playability is judged for `market`,
/// the one the caller read before asking.
async fn metadata_tolerating(
    session: &Session,
    market: Option<&Market>,
    uris: impl Iterator<Item = &SpotifyUri>,
    tolerated: &BTreeSet<String>,
) -> Result<HashMap<String, PlayableItem>, Failure> {
    let (request, asked) = batch(uris);
    if asked.is_empty() {
        return Ok(HashMap::new());
    }
    let response = session.spclient().get_extended_metadata(request).await?;
    answers_tolerating(market, &asked, tolerated, response)
}

/// Where the account listens and on which catalogue: what decides, as the
/// Web API's market does, whether Spotify lets it play a song.
#[derive(Clone, Debug, PartialEq)]
struct Market {
    country: String,
    catalogue: String,
}

impl Market {
    /// The signed-in session's market; `None` before Spotify names the
    /// account's country.
    fn of(session: &Session) -> Option<Self> {
        let data = session.user_data();
        let catalogue = data
            .attributes
            .get("catalogue")
            .cloned()
            .unwrap_or_else(|| "premium".to_string());
        (!data.country.is_empty()).then_some(Self {
            country: data.country,
            catalogue,
        })
    }

    /// Whether the account may play `track` here, judged as librespot's
    /// player judges it before playing: released, and not withheld from this
    /// country on this catalogue. A withheld song with other releases of the
    /// same recording is left unknown: librespot refuses it, while players
    /// that follow Spotify's relinking may play one of those releases.
    fn plays(&self, track: &SessionTrack) -> Option<bool> {
        let now = librespot_core::date::Date::now_utc();
        let released = now >= track.earliest_live_timestamp
            && (track.availability.is_empty()
                || track.availability.iter().any(|window| now >= window.start));
        if released && self.allows(&track.restrictions) {
            Some(true)
        } else if track.alternatives.is_empty() {
            Some(false)
        } else {
            None
        }
    }

    /// The first restriction on this catalogue decides: an allow list must
    /// name the country, a deny list must not.
    fn allows(&self, restrictions: &[librespot_metadata::restriction::Restriction]) -> bool {
        let applies = |restriction: &&librespot_metadata::restriction::Restriction| {
            restriction.catalogue_strs.contains(&self.catalogue)
        };
        for restriction in restrictions.iter().filter(applies) {
            if let Some(allowed) = &restriction.countries_allowed {
                return allowed.contains(&self.country);
            }
            if let Some(forbidden) = &restriction.countries_forbidden {
                return !forbidden.contains(&self.country);
            }
        }
        true
    }
}

/// Song details looked up for queues, by URI, for one market: whether a
/// song plays depends on it, so another account's market starts over.
/// Bounded: a long session starts over rather than grow without end.
struct Details {
    market: Option<Market>,
    items: HashMap<String, PlayableItem>,
}

static DETAILS: std::sync::Mutex<Option<Details>> = std::sync::Mutex::new(None);

/// The cached details for `market`, emptied when they were read for another.
fn details_for(
    cache: &mut Option<Details>,
    market: Option<Market>,
) -> &mut HashMap<String, PlayableItem> {
    if cache
        .as_ref()
        .is_some_and(|details| details.market != market)
    {
        *cache = None;
    }
    &mut cache
        .get_or_insert_with(|| Details {
            market,
            items: HashMap::new(),
        })
        .items
}
const DETAILS_LIMIT: usize = 2000;

/// Whether details can be reused for the rest of the session. A song that
/// cannot play now may be released or allowed later, so it is read again.
fn lasting(details: &PlayableItem) -> bool {
    !matches!(details, PlayableItem::Track(track) if track.is_playable == Some(false))
}

/// Whether an item is only a URI: Soloist sends its later queue entries
/// without names or lengths.
fn bare(item: &PlayableItem) -> bool {
    match item {
        PlayableItem::Track(track) => track.name.is_empty(),
        PlayableItem::Episode(episode) => episode.name.is_empty(),
    }
}

/// Fills in the details of queue entries that came as bare URIs, from the
/// cache or one batched metadata read. What cannot be read stays as it was.
pub async fn fill_details(session: &Session, queue: &mut crate::api::models::Queue) {
    let mut found: HashMap<String, PlayableItem> = HashMap::new();
    let mut missing = Vec::new();
    let market = Market::of(session);
    {
        let mut cache = DETAILS
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let cache = details_for(&mut cache, market.clone());
        for item in queue.currently_playing.iter().chain(&queue.queue) {
            if !bare(item) || found.contains_key(item.uri()) {
                continue;
            }
            match cache.get(item.uri()) {
                Some(details) => {
                    found.insert(item.uri().to_string(), details.clone());
                }
                None => missing.extend(SpotifyUri::from_uri(item.uri()).ok()),
            }
        }
    }
    if !missing.is_empty() {
        let tolerated = missing.iter().map(SpotifyUri::to_uri).collect();
        match metadata_tolerating(session, market.as_ref(), missing.iter(), &tolerated).await {
            Ok(read) => {
                let mut cache = DETAILS
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                let cache = details_for(&mut cache, market);
                if cache.len() + read.len() > DETAILS_LIMIT {
                    cache.clear();
                }
                for (uri, details) in read {
                    if lasting(&details) {
                        cache.insert(uri.clone(), details.clone());
                    }
                    found.insert(uri, details);
                }
            }
            Err(error) => log::debug!("queue details unavailable: {error:?}"),
        }
    }
    for item in queue
        .currently_playing
        .iter_mut()
        .chain(queue.queue.iter_mut())
    {
        if bare(item)
            && let Some(details) = found.get(item.uri())
        {
            *item = details.clone();
        }
    }
}

/// Every song of `albums`, album by album in the order given and each in its
/// own order, with the album as the list knows it. Two metadata batches: one
/// for the albums' track lists, one for the songs.
pub async fn album_tracks(session: &Session, albums: &[Album]) -> Result<Vec<Track>, Failure> {
    let mut request = BatchedEntityRequest::new();
    for album in albums {
        request.entity_request.push(EntityRequest {
            entity_uri: album.uri.clone(),
            query: vec![ExtensionQuery {
                extension_kind: EnumOrUnknown::new(ExtensionKind::ALBUM_V4),
                ..Default::default()
            }],
            ..Default::default()
        });
    }
    if request.entity_request.is_empty() {
        return Ok(Vec::new());
    }
    let response = session.spclient().get_extended_metadata(request).await?;
    let lists = album_track_lists(&response)?;
    let uris: Vec<SpotifyUri> = albums
        .iter()
        .flat_map(|album| lists.get(&album.uri).into_iter().flatten())
        .cloned()
        .collect();
    let found = metadata(session, uris.iter()).await?;
    let mut tracks = Vec::new();
    for album in albums {
        for uri in lists.get(&album.uri).into_iter().flatten() {
            if let Some(PlayableItem::Track(track)) = found.get(&uri.to_uri()) {
                let mut track = track.clone();
                track.album = Some(Album {
                    tracks: None,
                    ..album.clone()
                });
                tracks.push(track);
            }
        }
    }
    Ok(tracks)
}

/// Each album's songs, by album URI, from an `ALBUM_V4` metadata answer.
/// An album Spotify no longer has is left out; any other refusal is a retry.
fn album_track_lists(
    response: &BatchedExtensionResponse,
) -> Result<HashMap<String, Vec<SpotifyUri>>, Failure> {
    answered_albums(response)?
        .into_iter()
        .map(|(uri, album)| {
            let album = album.map_err(|reason| Failure::Retry(anyhow::anyhow!(reason)))?;
            let songs = album
                .disc
                .iter()
                .flat_map(|disc| &disc.track)
                .filter_map(|track| SpotifyId::from_raw(track.gid()).ok())
                .map(|id| SpotifyUri::Track { id })
                .collect();
            Ok((uri, songs))
        })
        .collect()
}

/// Whether each of `uris` is an EP, as Spotify's own metadata types it,
/// from one batched read rather than one read per album. An album the
/// answer has no usable entry for is left out, so only that album goes
/// untyped; a refused read fails them all.
pub async fn album_types(
    session: &Session,
    uris: &[String],
) -> Result<HashMap<String, bool>, Failure> {
    let request = album_request(uris.iter().map(String::as_str));
    if request.entity_request.is_empty() {
        return Ok(HashMap::new());
    }
    let response = session.spclient().get_extended_metadata(request).await?;
    album_eps(&response)
}

/// Which albums of an `ALBUM_V4` metadata answer are EPs, by album URI.
/// An entry Spotify refused or sent unreadable is left out.
fn album_eps(response: &BatchedExtensionResponse) -> Result<HashMap<String, bool>, Failure> {
    Ok(answered_albums(response)?
        .into_iter()
        .filter_map(|(uri, album)| match album {
            Ok(album) => {
                let ep = album.type_() == librespot_protocol::metadata::album::Type::EP;
                Some((uri, ep))
            }
            Err(reason) => {
                log::debug!("album type unavailable: {reason}");
                None
            }
        })
        .collect())
}

/// One `ALBUM_V4` metadata request for `uris`, in their order.
fn album_request<'a>(uris: impl Iterator<Item = &'a str>) -> BatchedEntityRequest {
    let mut request = BatchedEntityRequest::new();
    for uri in uris {
        request.entity_request.push(EntityRequest {
            entity_uri: uri.to_string(),
            query: vec![ExtensionQuery {
                extension_kind: EnumOrUnknown::new(ExtensionKind::ALBUM_V4),
                ..Default::default()
            }],
            ..Default::default()
        });
    }
    request
}

/// An album entry of an `ALBUM_V4` metadata answer: the album, or why
/// Spotify did not give it.
type AlbumEntry = (String, Result<librespot_protocol::metadata::Album, String>);

/// The albums an `ALBUM_V4` metadata answer holds, with their URIs. An
/// album Spotify no longer has is left out, and an entry it refused or sent
/// unreadable carries the reason; a refusal of the whole read is a retry.
fn answered_albums(response: &BatchedExtensionResponse) -> Result<Vec<AlbumEntry>, Failure> {
    let mut albums = Vec::new();
    for array in &response.extended_metadata {
        let provider = array.header.provider_error_status;
        if !matches!(provider, 0 | 200) {
            return Err(Failure::Retry(anyhow::anyhow!(
                "metadata provider answered {provider}"
            )));
        }
        if array.extension_kind.enum_value() != Ok(ExtensionKind::ALBUM_V4) {
            continue;
        }
        for data in &array.extension_data {
            let album = match data.header.status_code {
                0 | 200 => data
                    .extension_data
                    .as_ref()
                    .and_then(|any| {
                        librespot_protocol::metadata::Album::parse_from_bytes(&any.value).ok()
                    })
                    .ok_or_else(|| format!("unreadable metadata for {}", data.entity_uri)),
                404 | 451 => continue,
                code => Err(format!("{} answered {code}", data.entity_uri)),
            };
            albums.push((data.entity_uri.clone(), album));
        }
    }
    Ok(albums)
}

/// One request for the details of every track and episode among `uris`,
/// with the URIs it asks for. A playlist can hold the same song twice; it
/// is asked for once.
fn batch<'a>(
    uris: impl Iterator<Item = &'a SpotifyUri>,
) -> (BatchedEntityRequest, BTreeSet<String>) {
    let mut request = BatchedEntityRequest::new();
    let mut asked = BTreeSet::new();
    for uri in uris {
        let kind = match uri {
            SpotifyUri::Track { .. } => ExtensionKind::TRACK_V4,
            SpotifyUri::Episode { .. } => ExtensionKind::EPISODE_V4,
            _ => continue,
        };
        let text = uri.to_uri();
        if !asked.insert(text.clone()) {
            continue;
        }
        request.entity_request.push(EntityRequest {
            entity_uri: text,
            query: vec![ExtensionQuery {
                extension_kind: EnumOrUnknown::new(kind),
                ..Default::default()
            }],
            ..Default::default()
        });
    }
    (request, asked)
}

/// The details Spotify answered with for the URIs `asked`, by URI. Spotify
/// marks each answer: a 404 is a song it no longer has, a 451 one it
/// withholds for legal reasons, and the Web API shows both as a row without
/// one. Any other refusal, a provider error over the whole batch, bytes that
/// do not read as a song, or a URI left unanswered is a retry, since a page
/// cached without those songs would stay wrong. A URI in `tolerated` may be
/// unanswered, refused, or unreadable without failing the page. Kinds the
/// request never asked for are passed over.
fn answers_tolerating(
    market: Option<&Market>,
    asked: &BTreeSet<String>,
    tolerated: &BTreeSet<String>,
    response: BatchedExtensionResponse,
) -> Result<HashMap<String, PlayableItem>, Failure> {
    let retry = |reason: String| Failure::Retry(anyhow::anyhow!(reason));
    let mut unanswered: BTreeSet<&str> = asked.iter().map(String::as_str).collect();
    let mut playables = HashMap::new();
    for array in response.extended_metadata {
        // Spotify marks a batch it answered with 200, as it does each row.
        let provider = array.header.provider_error_status;
        if !matches!(provider, 0 | 200) {
            return Err(retry(format!("metadata provider answered {provider}")));
        }
        let kind = match array.extension_kind.enum_value() {
            Ok(kind @ (ExtensionKind::TRACK_V4 | ExtensionKind::EPISODE_V4)) => kind,
            _ => continue,
        };
        for data in array.extension_data {
            let uri = data.entity_uri;
            let optional = tolerated.contains(&uri);
            unanswered.remove(uri.as_str());
            match data.header.status_code {
                0 | 200 => {}
                404 | 451 => continue,
                _ if optional => continue,
                code => return Err(retry(format!("{uri} answered {code}"))),
            }
            let Some(item) = data
                .extension_data
                .as_ref()
                .and_then(|any| playable(kind, &any.value, market))
            else {
                if optional {
                    continue;
                }
                return Err(retry(format!("unreadable metadata for {uri}")));
            };
            playables.insert(uri, item);
        }
    }
    if let Some(uri) = unanswered.iter().find(|uri| !tolerated.contains(**uri)) {
        return Err(retry(format!("no metadata answer for {uri}")));
    }
    Ok(playables)
}

fn playable(kind: ExtensionKind, bytes: &[u8], market: Option<&Market>) -> Option<PlayableItem> {
    match kind {
        ExtensionKind::TRACK_V4 => {
            let message = librespot_protocol::metadata::Track::parse_from_bytes(bytes).ok()?;
            Some(PlayableItem::Track(track(
                SessionTrack::try_from(&message).ok()?,
                market,
            )))
        }
        ExtensionKind::EPISODE_V4 => {
            let message = librespot_protocol::metadata::Episode::parse_from_bytes(bytes).ok()?;
            // The typed episode keeps the show's name but not its id, which
            // the row's link to the show needs.
            let show_id = SpotifyId::from_raw(message.show.gid())
                .ok()
                .map(|id| id.to_base62());
            Some(PlayableItem::Episode(episode(
                SessionEpisode::try_from(&message).ok()?,
                show_id,
            )))
        }
        _ => None,
    }
}

/// A song as the Web API gives it. With the account's market known, the
/// song says whether the account may play it, as the Web API's does.
fn track(track: SessionTrack, market: Option<&Market>) -> Track {
    Track {
        is_playable: market.and_then(|market| market.plays(&track)),
        external_ids: ExternalIds {
            isrc: track
                .external_ids
                .iter()
                .find(|id| id.external_type.eq_ignore_ascii_case("isrc") && !id.id.is_empty())
                .map(|id| id.id.clone()),
        },
        id: Some(track.id.to_id()),
        uri: track.id.to_uri(),
        name: track.name,
        duration_ms: u32::try_from(track.duration).unwrap_or_default(),
        explicit: track.is_explicit,
        artists: track.artists.iter().map(artist_ref).collect(),
        album: Some(album(track.album)),
        track_number: Some(u32::try_from(track.number).unwrap_or_default()),
        disc_number: Some(u32::try_from(track.disc_number).unwrap_or_default()),
        popularity: Some(track.popularity.clamp(0, 100) as u8),
        ..Default::default()
    }
}

fn album(album: SessionAlbum) -> Album {
    Album {
        id: album.id.to_id(),
        uri: album.id.to_uri(),
        images: images(&album.covers),
        artists: album.artists.iter().map(artist_ref).collect(),
        label: non_empty(&album.label),
        name: album.name,
        ..Default::default()
    }
}

fn episode(episode: SessionEpisode, show_id: Option<String>) -> Episode {
    Episode {
        id: episode.id.to_id(),
        uri: episode.id.to_uri(),
        name: episode.name,
        duration_ms: u32::try_from(episode.duration).unwrap_or_default(),
        description: episode.description,
        images: images(&episode.covers),
        release_date: iso8601(episode.publish_time.as_timestamp_ms()),
        explicit: episode.is_explicit,
        show: show_id.map(|id| Show {
            uri: format!("spotify:show:{id}"),
            id,
            name: episode.show_name,
            ..Default::default()
        }),
        ..Default::default()
    }
}

fn artist_ref(artist: &SessionArtist) -> ArtistRef {
    ArtistRef {
        id: Some(artist.id.to_id()),
        name: artist.name.clone(),
        uri: Some(artist.id.to_uri()),
    }
}

fn images(images: &Images) -> Vec<Image> {
    images
        .iter()
        .map(|image| Image {
            url: format!("{IMAGE_HOST}{}", image.id),
            width: u32::try_from(image.width).ok().filter(|width| *width > 0),
            height: u32::try_from(image.height)
                .ok()
                .filter(|height| *height > 0),
        })
        .collect()
}

/// Milliseconds since the epoch as the Web API writes a time; `None` for
/// the zero a list gives when it never recorded one.
fn iso8601(timestamp_ms: i64) -> Option<String> {
    jiff::Timestamp::from_millisecond(timestamp_ms)
        .ok()
        .filter(|_| timestamp_ms > 0)
        .map(|time| time.to_string())
}

#[cfg(test)]
mod tests {

    /// A scan ends with the last row, goes on after a short window, and
    /// fails on an empty window short of the end rather than miss rows.
    #[test]
    fn a_scan_reads_to_the_end_or_fails() {
        assert!(scan_done(500, 1500, 1500).unwrap());
        assert!(scan_done(0, 0, 0).unwrap());
        assert!(!scan_done(1000, 1000, 1500).unwrap());
        assert!(!scan_done(400, 1400, 1500).unwrap());
        assert!(scan_done(0, 1000, 1500).is_err());
    }

    /// A duplicate check names the asked songs the list holds, once each and
    /// in the order asked; a song the list lacks is not one.
    #[test]
    fn duplicates_are_the_asked_songs_the_list_holds() {
        let present: Vec<String> = ["spotify:track:a", "spotify:track:b", "spotify:track:a"]
            .map(String::from)
            .to_vec();
        let wanted: Vec<String> = ["spotify:track:c", "spotify:track:b", "spotify:track:a"]
            .map(String::from)
            .to_vec();
        assert_eq!(
            duplicates_among(&present, &wanted),
            vec!["spotify:track:b".to_string(), "spotify:track:a".to_string()]
        );
        assert!(duplicates_among(&present, &["spotify:track:z".into()]).is_empty());
        assert!(duplicates_among(&[], &wanted).is_empty());
    }

    #[test]
    fn only_queue_entries_without_a_name_are_looked_up() {
        let bare_track = PlayableItem::Track(Track {
            uri: "spotify:track:a".into(),
            ..Default::default()
        });
        let named = PlayableItem::Track(Track {
            uri: "spotify:track:b".into(),
            name: "Song".into(),
            ..Default::default()
        });
        let bare_episode = PlayableItem::Episode(Episode {
            uri: "spotify:episode:c".into(),
            ..Default::default()
        });
        assert!(bare(&bare_track));
        assert!(bare(&bare_episode));
        assert!(!bare(&named));
    }

    /// Pathfinder's counts arrive as strings of digits; rows without a
    /// track URI or a count are left out, and every row counts toward the
    /// page's length.
    #[test]
    fn play_counts_read_pathfinder_rows() {
        let list = serde_json::json!({"items": [
            {"track": {"uri": "spotify:track:a", "playcount": "10808862"}},
            {"track": {"uri": "spotify:track:b", "playcount": 7}},
            {"track": {"uri": "spotify:track:c"}},
            {"track": {"uri": "spotify:episode:d", "playcount": "3"}},
            {"track": {"playcount": "5"}},
            {"uid": "no track"},
        ]});
        let mut counts = HashMap::new();
        assert_eq!(super::play_counts_from(&list, &mut counts), 6);
        assert_eq!(
            counts,
            HashMap::from([
                ("spotify:track:a".to_string(), 10_808_862),
                ("spotify:track:b".to_string(), 7),
            ])
        );
        assert_eq!(
            super::play_counts_from(&serde_json::json!({}), &mut counts),
            0
        );
    }

    /// Only a row that says it cannot play is greyed out; a missing answer
    /// leaves the song as it was.
    #[test]
    fn unplayable_album_songs_read_pathfinder_rows() {
        let list = serde_json::json!({"items": [
            {"track": {"uri": "spotify:track:a", "playability": {"playable": false, "reason": "COUNTRY_RESTRICTED"}}},
            {"track": {"uri": "spotify:track:b", "playability": {"playable": true}}},
            {"track": {"uri": "spotify:track:c"}},
            {"track": {"uri": "spotify:episode:d", "playability": {"playable": false}}},
            {"track": {"playability": {"playable": false}}},
            {"uid": "no track"},
        ]});
        let mut unplayable = HashSet::new();
        super::unplayable_from(&list, &mut unplayable);
        assert_eq!(unplayable, HashSet::from(["spotify:track:a".to_string()]));
    }

    #[test]
    fn a_malformed_upcoming_release_is_left_out() {
        let artist = serde_json::from_str(include_str!("testdata/artist-prerelease.json")).unwrap();
        assert!(super::upcoming_release(&artist).is_some());
        assert!(super::upcoming_release(&serde_json::json!({"preRelease": "odd"})).is_none());
        assert!(super::upcoming_release(&serde_json::json!({})).is_none());
    }

    #[test]
    fn an_artist_overview_carries_its_monthly_listeners() {
        let body = serde_json::json!({"data": {"artistUnion": {
            "stats": {"followers": 52, "monthlyListeners": 8_123_456}
        }}});
        assert_eq!(super::monthly_listeners(&body), Some(8_123_456));
        assert_eq!(super::monthly_listeners(&serde_json::json!({})), None);
    }

    /// A lost reply is uncertain, including when the server accepted the write.
    /// HTTP errors and redirect responses must never resend the mutation either.
    #[tokio::test]
    async fn presave_writes_are_not_replayed_after_failure_or_redirect() {
        use std::time::Duration;
        use tokio::io::{AsyncReadExt, AsyncWriteExt};

        for status in [None, Some(429), Some(503), Some(307)] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let address = listener.local_addr().unwrap();
            let endpoint = format!("http://{address}/collection/v2/write");
            let location = endpoint.clone();
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut bytes = Vec::new();
                let mut buffer = [0u8; 4096];
                while !bytes.ends_with(b"mutation") {
                    let received = socket.read(&mut buffer).await.unwrap();
                    assert!(received > 0);
                    bytes.extend_from_slice(&buffer[..received]);
                }
                assert!(bytes.starts_with(b"POST /collection/v2/write "));
                if let Some(status) = status {
                    let response = format!(
                        "HTTP/1.1 {status} Test\r\nRetry-After: 0\r\nLocation: {location}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    socket.write_all(response.as_bytes()).await.unwrap();
                }
                drop(socket);
                assert!(
                    tokio::time::timeout(Duration::from_millis(250), listener.accept())
                        .await
                        .is_err(),
                    "one button press must send exactly one write"
                );
            });
            let http =
                crate::http::build_collection_client(&crate::settings::ProxyConfig::Off).unwrap();
            let result = tokio::time::timeout(
                Duration::from_secs(2),
                write_collection(&http, &endpoint, "dummy", "dummy", b"mutation".to_vec()),
            )
            .await
            .expect("write must return without retrying");
            assert!(result.is_err());
            server.await.unwrap();
        }
    }
    use librespot_metadata::Metadata as _;

    use super::*;

    #[test]
    fn related_artist_cards_keep_order_identity_and_images() {
        let body = serde_json::json!({"data":{"artistUnion":{"relatedContent":{"relatedArtists":{"items":[
            {"uri":"spotify:artist:0000000000000000000002", "profile":{"name":"Second artist"},
             "visuals":{"avatarImage":{"sources":[{"url":"https://example.invalid/avatar.jpg","width":640,"height":640}]}}},
            {"uri":"spotify:track:0000000000000000000003", "profile":{"name":"Not an artist"}},
            {"uri":"spotify:artist:0000000000000000000001", "profile":{"name":"First artist"}}
        ]}}}}});
        let artists = related_artist_headers(&body).unwrap();
        assert_eq!(
            artists
                .iter()
                .map(|artist| artist.id.as_str())
                .collect::<Vec<_>>(),
            ["0000000000000000000002", "0000000000000000000001"]
        );
        assert_eq!(artists[0].uri, "spotify:artist:0000000000000000000002");
        assert_eq!(artists[0].name, "Second artist");
        assert_eq!(
            artists[0].images[0].url,
            "https://example.invalid/avatar.jpg"
        );
        assert_eq!(artists[0].images[0].width, Some(640));
        assert_eq!(artists[0].images[0].height, Some(640));
        assert!(artists[1].images.is_empty());
    }

    #[test]
    fn related_artists_keep_explicit_empty_but_retry_unknown_payloads() {
        let empty = serde_json::json!({"data":{"artistUnion":{"relatedContent":{"relatedArtists":{"items":[]}}}}});
        assert!(related_artist_headers(&empty).unwrap().is_empty());
        for body in [
            serde_json::json!({}),
            serde_json::json!({"data":{"artistUnion":{"relatedContent":{"relatedArtists":{"items":[
                {"uri":"spotify:artist:0000000000000000000001"},
                {"uri":"spotify:artist:0000000000000000000002", "profile":{"name":" "}}
            ]}}}}}),
        ] {
            assert!(matches!(
                related_artist_headers(&body),
                Err(Failure::Retry(_))
            ));
        }
    }

    const TRACK: &str = "spotify:track:4uLU6hMCjMI75M1A2tKUQC";
    const EPISODE: &str = "spotify:episode:7GhIk7Il098yCjg4BQjzvb";

    fn removed(uri: &str, position: u32, copy: u32) -> RemovedRow {
        RemovedRow {
            uri: uri.into(),
            position: Some(position),
            copy: Some(copy),
        }
    }

    /// The picked copy is the row removed, never the first copy (#937).
    #[test]
    fn removal_finds_the_picked_copy_of_a_repeated_song() {
        let list: Vec<String> = ["a", "b", "a", "c", "a"].map(String::from).to_vec();
        assert_eq!(
            removal_indices(&list, &[removed("a", 2, 1)]),
            Some(vec![(2, "a".into())])
        );
        // Spotify's list holds a row the app's did not count before it, so
        // the copy is found by its place among the song's copies instead.
        assert_eq!(
            removal_indices(&list, &[removed("a", 3, 2)]),
            Some(vec![(4, "a".into())])
        );
        // Several rows come back highest first, each once.
        assert_eq!(
            removal_indices(
                &list,
                &[removed("a", 0, 0), removed("c", 3, 0), removed("a", 4, 2)]
            ),
            Some(vec![(4, "a".into()), (3, "c".into()), (0, "a".into())])
        );
        // A copy no longer there removes nothing.
        assert_eq!(removal_indices(&list, &[removed("a", 9, 3)]), None);
        assert_eq!(
            removal_indices(&list, &[removed("b", 1, 0), removed("d", 5, 0)]),
            None
        );
        assert_eq!(removal_indices(&list, &[]), None);
    }

    /// Local files match across `%20` / `+` spelling differences, emit
    /// Spotify's own URI string, and support both windowed and URI-only
    /// removals (#1535).
    #[test]
    fn removal_matches_local_files_and_unpositioned_rows() {
        let session_local = "spotify:local:The+Artist:An+Album:A+Song:215";
        let web_local = "spotify:local:The%20Artist:An%20Album:A%20Song:215";
        let literal_plus = "spotify:local:The%2BArtist:An+Album:A+Song:215";
        let list = vec![
            TRACK.to_string(),
            session_local.to_string(),
            literal_plus.to_string(),
            session_local.to_string(),
        ];

        // Exact position with different space encoding emits the session's URI.
        assert_eq!(
            removal_indices(&list, &[removed(web_local, 1, 0)]),
            Some(vec![(1, session_local.to_string())])
        );
        // `%2B` (literal '+') must not match '+' (space).
        assert_eq!(removal_indices(&list, &[removed(literal_plus, 1, 1)]), None);
        // Distinct non-UTF-8 byte sequences must not collapse together.
        assert!(!same_playlist_uri(
            "spotify:local:%FE:Album:Song:10",
            "spotify:local:%FF:Album:Song:10",
        ));
        // A distant window has a position without a copy count: accept an exact
        // match and refuse a shifted list.
        let windowed = RemovedRow {
            uri: web_local.into(),
            position: Some(3),
            copy: None,
        };
        assert_eq!(
            removal_indices(&list, &[windowed]),
            Some(vec![(3, session_local.to_string())])
        );
        let shifted = RemovedRow {
            uri: web_local.into(),
            position: Some(2),
            copy: None,
        };
        assert_eq!(removal_indices(&list, &[shifted]), None);
        // Without a position, every matching copy is removed highest first.
        let by_uri = RemovedRow {
            uri: web_local.into(),
            position: None,
            copy: None,
        };
        assert_eq!(
            removal_indices(&list, &[by_uri]),
            Some(vec![
                (3, session_local.to_string()),
                (1, session_local.to_string()),
            ])
        );
        let missing = RemovedRow {
            uri: "spotify:local:No:Match:Here:10".into(),
            position: None,
            copy: None,
        };
        assert_eq!(removal_indices(&list, &[missing]), None);
    }

    #[test]
    fn removal_changes_remove_rows_by_index_against_the_revision() {
        let changes = removal_changes(
            b"revision",
            "dummy-user",
            1_700_000_000_000,
            &[(4, "a".into()), (0, "a".into())],
        );
        let decoded = librespot_protocol::playlist4_external::ListChanges::parse_from_bytes(
            &changes.write_to_bytes().unwrap(),
        )
        .unwrap();
        assert_eq!(decoded.base_revision(), b"revision");
        let [delta] = decoded.deltas.as_slice() else {
            panic!("one change");
        };
        assert_eq!(delta.info.user(), "dummy-user");
        assert_eq!(delta.info.timestamp(), 1_700_000_000_000);
        let removals: Vec<(i32, i32, Vec<&str>, bool)> = delta
            .ops
            .iter()
            .map(|op| {
                assert_eq!(
                    op.kind(),
                    librespot_protocol::playlist4_external::op::Kind::REM
                );
                (
                    op.rem.from_index(),
                    op.rem.length(),
                    op.rem.items.iter().map(|item| item.uri()).collect(),
                    op.rem.has_items_as_key(),
                )
            })
            .collect();
        assert_eq!(
            removals,
            vec![(4, 1, vec!["a"], false), (0, 1, vec!["a"], false)]
        );
    }

    /// Another market's ranking must not replace the account's own or worldwide list.
    #[test]
    fn popular_tracks_prefer_the_account_market_and_preserve_its_first_ten() {
        use librespot_metadata::artist::TopTracks;
        use librespot_metadata::track::Tracks;
        let ranked: Vec<SpotifyUri> = (1..=12)
            .map(|id| SpotifyUri::Track {
                id: SpotifyId::from_base62(&format!("{id:022}")).unwrap(),
            })
            .collect();
        let world = SpotifyUri::from_uri(TRACK).unwrap();
        let lists = CountryTopTracks(vec![
            TopTracks {
                country: "ZZ".into(),
                tracks: Tracks(vec![world.clone()]),
            },
            TopTracks {
                country: "US".into(),
                tracks: Tracks(ranked.clone()),
            },
        ]);
        assert_eq!(
            artist_top_track_uris(&lists, "US"),
            Some(ranked[..10].to_vec())
        );
        assert_eq!(artist_top_track_uris(&lists, "HU"), Some(vec![world]));
        let only_other_market = CountryTopTracks(vec![TopTracks {
            country: "DE".into(),
            tracks: Tracks(ranked),
        }]);
        assert_eq!(
            artist_top_track_uris(&only_other_market, "US"),
            None,
            "do not substitute another market's ranking"
        );
        assert_eq!(
            artist_top_track_uris(&CountryTopTracks::default(), "US"),
            None
        );
        let empty_market = CountryTopTracks(vec![TopTracks {
            country: "US".into(),
            tracks: Tracks::default(),
        }]);
        assert_eq!(
            artist_top_track_uris(&empty_market, "US"),
            Some(Vec::new()),
            "a known empty ranking is successful"
        );
    }

    /// An artist with an explicitly empty ranking needs no Web API fallback.
    #[test]
    fn an_empty_popular_ranking_is_a_successful_empty_answer() {
        assert!(
            resolved_artist_top_tracks(&[], &HashMap::new())
                .unwrap()
                .is_empty()
        );
    }

    /// A nonempty ranking whose metadata is entirely 404/451 must try the Web API.
    #[test]
    fn popular_tracks_retry_when_every_ranked_track_is_unavailable() {
        let gone = "spotify:track:0000000000000000000001";
        let uris: Vec<_> = [TRACK, gone]
            .into_iter()
            .map(|uri| SpotifyUri::from_uri(uri).unwrap())
            .collect();
        let found = answers(
            &asked(&[TRACK, gone]),
            response([
                answer(ExtensionKind::TRACK_V4, TRACK, 404, None),
                answer(ExtensionKind::TRACK_V4, gone, 451, None),
            ]),
        )
        .unwrap();
        assert!(matches!(
            resolved_artist_top_tracks(&uris, &found),
            Err(Failure::Retry(_))
        ));
    }

    /// A resolved episode cannot stand in for the only ranked artist track.
    #[test]
    fn popular_tracks_retry_when_metadata_contains_only_non_tracks() {
        let uris = [SpotifyUri::from_uri(TRACK).unwrap()];
        let found = HashMap::from([(TRACK.to_string(), PlayableItem::Episode(Episode::default()))]);
        assert!(matches!(
            resolved_artist_top_tracks(&uris, &found),
            Err(Failure::Retry(_))
        ));
    }

    /// Partial metadata preserves the remaining tracks in ranking order without fallback.
    #[test]
    fn partial_popular_metadata_keeps_the_available_ranking_order() {
        let other = "spotify:track:0000000000000000000001";
        let gone = "spotify:track:0000000000000000000002";
        let uris: Vec<_> = [other, gone, TRACK]
            .into_iter()
            .map(|uri| SpotifyUri::from_uri(uri).unwrap())
            .collect();
        let mut found = playables();
        found.insert(
            other.to_string(),
            PlayableItem::Track(Track {
                uri: other.into(),
                ..Default::default()
            }),
        );
        let tracks = resolved_artist_top_tracks(&uris, &found).unwrap();
        assert_eq!(
            tracks
                .iter()
                .map(|track| track.uri.as_str())
                .collect::<Vec<_>>(),
            [other, TRACK]
        );
    }

    fn playlist_uri() -> SpotifyUri {
        SpotifyUri::Playlist {
            id: SpotifyId::from_base62("37i9dQZF1DXbIbVYph0Zr5").unwrap(),
            user: None,
        }
    }

    /// A row as the session lists it, with the details Spotify attaches.
    fn row(uri: &str, added_by: &str, timestamp: i64) -> SessionRow {
        let mut message = Item::new();
        message.set_uri(uri.into());
        let attributes = message.attributes.mut_or_insert_default();
        attributes.set_added_by(added_by.into());
        attributes.set_timestamp(timestamp);
        SessionRow::try_from(&message).unwrap()
    }

    fn playables() -> HashMap<String, PlayableItem> {
        HashMap::from([
            (
                TRACK.to_string(),
                PlayableItem::Track(Track {
                    uri: TRACK.into(),
                    name: "Never Gonna Give You Up".into(),
                    ..Default::default()
                }),
            ),
            (
                EPISODE.to_string(),
                PlayableItem::Episode(Episode {
                    uri: EPISODE.into(),
                    name: "Episode 1".into(),
                    ..Default::default()
                }),
            ),
        ])
    }

    #[test]
    fn times_are_written_as_the_web_api_writes_them() {
        assert_eq!(
            iso8601(1_700_000_000_000).as_deref(),
            Some("2023-11-14T22:13:20Z")
        );
        assert_eq!(iso8601(0), None, "never recorded");
    }

    #[test]
    fn mixed_profile_entries_keep_their_kind_and_ignore_unknown_uris() {
        use crate::model::Page;
        let json = serde_json::json!({"profiles":[{"uri":"spotify:user:juniper","name":"Juniper"},
            {"uri":"spotify:artist:abc","image_url":"spotify:image:ab12"}, {"uri":"spotify:track:abc"}, {}]});
        let entries = profile_entries(&json, "profiles", true).unwrap();
        assert_eq!(entries.len(), 2);
        assert_eq!(entries[0].page, Page::User("juniper".into()));
        assert_eq!(entries[1].page, Page::Artist("abc".into()));
        assert_eq!(
            entries[1].image.as_deref(),
            Some("https://i.scdn.co/image/ab12")
        );
        assert!(profile_entries(&json, "public_playlists", false).is_none());
    }

    /// The profile view gives a user's name and avatar; blanks and nulls
    /// read as absent.
    #[test]
    fn a_profile_read_carries_the_name_and_avatar() {
        let json: serde_json::Value = serde_json::from_str(
            r#"{"uri":"spotify:user:alice","name":"Alice","image_url":"https://i.scdn.co/image/avatar"}"#,
        )
        .unwrap();
        assert_eq!(
            profile_from_json(&json),
            UserProfile {
                name: Some("Alice".into()),
                image_url: Some("https://i.scdn.co/image/avatar".into()),
            }
        );

        let json: serde_json::Value =
            serde_json::from_str(r#"{"name":"Bob","image_url":null}"#).unwrap();
        assert_eq!(
            profile_from_json(&json),
            UserProfile {
                name: Some("Bob".into()),
                image_url: None,
            }
        );

        let json: serde_json::Value = serde_json::from_str("{}").unwrap();
        assert_eq!(profile_from_json(&json), UserProfile::default());
    }

    #[test]
    fn pictures_resolve_to_the_image_host() {
        assert_eq!(
            image_url("spotify:image:ab12").as_deref(),
            Some("https://i.scdn.co/image/ab12")
        );
        assert_eq!(
            image_url("https://mosaic.scdn.co/300/x").as_deref(),
            Some("https://mosaic.scdn.co/300/x")
        );
        assert_eq!(
            image_url("ab12").as_deref(),
            Some("https://i.scdn.co/image/ab12"),
            "a bare image id is a file on the image host"
        );
        assert_eq!(image_url("spotify:mosaic:x"), None);
    }

    /// A profile's list without its own picture shows its four-cover
    /// mosaic, from the host the Web API serves mosaics on.
    #[test]
    fn profile_cards_resolve_mosaics_to_the_mosaic_host() {
        assert_eq!(
            card_image_url("spotify:mosaic:ab01:cd02:ef03:0a04").as_deref(),
            Some("https://mosaic.scdn.co/300/ab01cd02ef030a04")
        );
        assert_eq!(
            card_image_url("spotify:mosaic:ab01").as_deref(),
            Some("https://mosaic.scdn.co/300/ab01")
        );
        assert_eq!(
            card_image_url("spotify:image:ab12").as_deref(),
            Some("https://i.scdn.co/image/ab12")
        );
        for odd in [
            "spotify:mosaic:",
            "spotify:mosaic:ab01::cd02",
            "spotify:mosaic:zz",
            "spotify:mosaic:a:b:c:d:e",
            "spotify:other:ab01",
        ] {
            assert_eq!(card_image_url(odd), None, "{odd}");
        }
        assert_eq!(reference_scheme("spotify:other:ab01:cd"), "spotify:other");
        assert_eq!(reference_scheme("data:abc"), "data");
        assert_eq!(reference_scheme("ab01cd02"), "no scheme");
    }

    #[test]
    fn a_profile_answer_that_is_no_object_is_a_failed_read() {
        let broken: [&[u8]; 5] = [b"null", b"[]", b"3", b"\"profile\"", b"not json"];
        for broken in broken {
            let error = profile_json(broken).unwrap_err();
            assert!(!error.definitive, "asked again");
        }
        let empty: [&[u8]; 2] = [b"{}", br#"{"public_playlists":[],"show_follows":false}"#];
        for profile in empty {
            assert!(
                profile_json(profile).is_ok(),
                "nothing to show is a profile"
            );
        }
    }

    #[test]
    fn a_people_answer_that_is_no_list_is_a_failed_read() {
        let answer = br#"{"profiles":[{"uri":"spotify:user:juniper"}]}"#;
        let people = profile_people(answer).unwrap();
        assert_eq!(people[0].page, crate::model::Page::User("juniper".into()));
        assert_eq!(people[0].name, "juniper", "the id, for want of a name");
        let answer = br#"{"profiles":[{"uri":"spotify:user:zo%C3%A9"}]}"#;
        let people = profile_people(answer).unwrap();
        assert_eq!(people[0].page, crate::model::Page::User("zo%C3%A9".into()));
        assert_eq!(people[0].name, "zoé", "as people read it");
        let nobody: [&[u8]; 2] = [b"{}", br#"{"profiles":null}"#];
        for answer in nobody {
            assert_eq!(profile_people(answer).map(|p| p.len()), Some(0));
        }
        let broken: [&[u8]; 3] = [b"not json", b"[]", br#"{"profiles":3}"#];
        for broken in broken {
            assert!(profile_people(broken).is_none());
        }
    }

    #[test]
    fn rows_are_taken_relative_to_where_the_answer_starts() {
        // Spotify answered the `from` asked for.
        assert_eq!(range(50, 100, 100, 50), 0..50);
        // Spotify sent the whole list.
        assert_eq!(range(120, 0, 100, 50), 100..120);
        // Nothing past the end.
        assert_eq!(range(0, 500, 500, 50), 0..0);
    }

    #[test]
    fn the_header_reads_as_a_web_api_playlist() {
        use librespot_protocol::playlist4_external::FormatListAttribute;

        let mut message = SelectedListContent::new();
        message.set_revision(vec![0, 0, 0, 7]);
        message.set_length(3);
        message.set_owner_username("someone".into());
        let attributes = message.attributes.mut_or_insert_default();
        attributes.set_name("Road trip".into());
        attributes.set_collaborative(true);
        attributes.set_picture(vec![0xab, 0xcd]);
        for (key, value) in [
            ("blend.userinfo-alice.name", "Alice"),
            ("blend.userinfo-alice.profileimage", "ab12"),
            ("blend.userinfo-bob.name", "Bob"),
            (
                "blend.userinfo-bob.profileimage",
                "https://i.scdn.co/image/cd34",
            ),
            ("something.else", "ignored"),
        ] {
            let mut attribute = FormatListAttribute::new();
            attribute.set_key(key.into());
            attribute.set_value(value.into());
            attributes.format_attributes.push(attribute);
        }
        let list = SessionPlaylist::parse(&message, &playlist_uri()).unwrap();

        let playlist = header("pl1", &list);
        let mut nobody = SelectedListContent::new();
        nobody.set_length(0);
        let nobody = header(
            "pl2",
            &SessionPlaylist::parse(&nobody, &playlist_uri()).unwrap(),
        );
        assert_eq!(nobody.owner.id, None, "no owner named means none");
        assert_eq!(nobody.owner.uri, None);
        assert!(nobody.images.is_empty(), "no picture at all");
        assert_eq!(playlist.name, "Road trip");
        assert_eq!(playlist.uri, "spotify:playlist:pl1");
        assert_eq!(playlist.description, None, "empty means none");
        assert!(playlist.collaborative);
        assert_eq!(playlist.owner.id.as_deref(), Some("someone"));
        assert_eq!(playlist.owner.uri.as_deref(), Some("spotify:user:someone"));
        assert_eq!(playlist.track_total(), 3);
        assert_eq!(playlist.snapshot_id.as_deref(), Some("AAAABw"));
        assert!(playlist.images[0].url.starts_with(IMAGE_HOST));
        assert_eq!(
            playlist.blend_members,
            vec![
                BlendMember {
                    id: "alice".into(),
                    name: Some("Alice".into()),
                    image: Some(format!("{IMAGE_HOST}ab12")),
                },
                BlendMember {
                    id: "bob".into(),
                    name: Some("Bob".into()),
                    image: Some("https://i.scdn.co/image/cd34".into()),
                },
            ]
        );
    }

    #[test]
    fn a_row_carries_who_added_it_and_when() {
        let mapped = item(&row(TRACK, "friend", 1_700_000_000_000), &playables());
        assert_eq!(
            mapped.added_by.and_then(|adder| adder.id).as_deref(),
            Some("friend")
        );
        assert_eq!(mapped.added_at.as_deref(), Some("2023-11-14T22:13:20Z"));
        assert!(!mapped.is_local);
        assert_eq!(
            mapped.item.as_ref().map(PlayableItem::uri),
            Some(TRACK),
            "the details are looked up by uri"
        );

        // A local file keeps its row, described from its URI, as the Web
        // API describes one.
        let local = item(
            &row("spotify:local:Artist:Album:Song:180", "", 0),
            &playables(),
        );
        assert!(local.is_local);
        assert_eq!(local.added_at, None);
        let Some(PlayableItem::Track(track)) = local.item else {
            panic!("a local file is a track");
        };
        assert!(track.is_local);
        assert_eq!(track.name, "Song");
        assert_eq!(track.artist_names(), "Artist");
        assert_eq!(
            track.album.map(|album| album.name).as_deref(),
            Some("Album")
        );
        assert_eq!(track.duration_ms, 180_000);
        assert_eq!(track.uri, "spotify:local:Artist:Album:Song:180");
    }

    #[test]
    fn local_track_labels_decode_uri_components_without_changing_the_uri() {
        let uri = "spotify:local:Tan+Bi%C3%B3nica:Boquitas+Pintadas:Tel%C3%A9fonos:180";
        let local = item(&row(uri, "", 0), &HashMap::new());
        let Some(PlayableItem::Track(track)) = local.item else {
            panic!("a local file is a track");
        };
        assert_eq!(track.name, "Teléfonos");
        assert_eq!(track.artist_names(), "Tan Biónica");
        assert_eq!(track.album.unwrap().name, "Boquitas Pintadas");
        assert_eq!(track.uri, uri);
        assert_eq!(track.duration_ms, 180_000);
    }

    #[test]
    fn local_track_labels_decode_once_and_preserve_invalid_utf8() {
        for (encoded, expected) in [
            ("A+B", "A B"),
            ("C%2B%2B", "C++"),
            ("100%25+Pure", "100% Pure"),
            ("%252B", "%2B"),
            ("%FF+Name", "%FF+Name"),
            ("%C3%28", "%C3%28"),
            ("Already decoded", "Already decoded"),
            ("", ""),
        ] {
            let uri = format!("spotify:local:{encoded}:{encoded}:{encoded}:180");
            let local = item(&row(&uri, "", 0), &HashMap::new());
            let Some(PlayableItem::Track(track)) = local.item else {
                panic!("a local file is a track");
            };
            assert_eq!(track.name, expected);
            assert_eq!(track.artist_names(), expected);
            assert_eq!(
                track.album.as_ref().map_or("", |album| &album.name),
                expected
            );
            assert_eq!(track.uri, uri);
            // A corrected row can be cached and restored repeatedly.
            let mut restored: Track =
                serde_json::from_str(&serde_json::to_string(&track).unwrap()).unwrap();
            normalize_local_track_labels(&mut restored);
            normalize_local_track_labels(&mut restored);
            assert_eq!(restored, track);
        }
    }

    #[test]
    fn local_track_labels_preserve_custom_names_and_nonlocal_tracks() {
        let local = item(
            &row("spotify:local:A+B:C%2BD:%252B:180", "", 0),
            &HashMap::new(),
        );
        let Some(PlayableItem::Track(mut track)) = local.item else {
            panic!("a local file is a track");
        };
        track.name = "Custom %2B+title".into();
        track.artists[0].name = "Custom+artist".into();
        track.album.as_mut().unwrap().name = "Custom%25album".into();
        let custom = track.clone();
        normalize_local_track_labels(&mut track);
        assert_eq!(track, custom);

        for uri in [TRACK, "spotify:local:malformed"] {
            track.uri = uri.into();
            track.name = "A+B".into();
            let unchanged = track.clone();
            normalize_local_track_labels(&mut track);
            assert_eq!(track, unchanged);
        }
    }

    #[test]
    fn a_track_listed_twice_keeps_its_details_both_times() {
        let playables = playables();
        let rows = [row(TRACK, "", 0), row(TRACK, "", 0)];
        let items: Vec<PlaylistItem> = rows.iter().map(|row| item(row, &playables)).collect();
        assert!(
            items.iter().all(|item| item.item.is_some()),
            "the second occurrence must not go without"
        );
    }

    #[test]
    fn an_episode_listed_twice_keeps_its_details_both_times() {
        let playables = playables();
        let rows = [row(EPISODE, "", 0), row(TRACK, "", 0), row(EPISODE, "", 0)];
        let items: Vec<PlaylistItem> = rows.iter().map(|row| item(row, &playables)).collect();
        assert_eq!(
            items
                .iter()
                .filter(|item| matches!(item.item, Some(PlayableItem::Episode(_))))
                .count(),
            2
        );
    }

    /// Sixteen bytes Spotify would hand out as a gid, and the id it names.
    const GID: [u8; 16] = [
        0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd, 0xef, 0x01, 0x23, 0x45, 0x67, 0x89, 0xab, 0xcd,
        0xef,
    ];
    fn id_of(gid: &[u8]) -> String {
        SpotifyId::from_raw(gid).unwrap().to_base62()
    }

    fn cover(file_id: u8, width: i32) -> librespot_protocol::metadata::Image {
        let mut image = librespot_protocol::metadata::Image::new();
        image.set_file_id(vec![file_id; 20]);
        image.set_width(width);
        image.set_height(width);
        image
    }

    /// A song with one streaming restriction on the premium catalogue,
    /// shaped by `rule`.
    fn restricted_message(
        rule: impl FnOnce(&mut librespot_protocol::metadata::Restriction),
    ) -> librespot_protocol::metadata::Track {
        let mut message = librespot_protocol::metadata::Track::new();
        message.set_gid(GID.to_vec());
        message
            .album
            .mut_or_insert_default()
            .set_gid(vec![0x03; 16]);
        let mut restriction = librespot_protocol::metadata::Restriction::new();
        restriction.catalogue_str.push("premium".into());
        rule(&mut restriction);
        message.restriction.push(restriction);
        message
    }

    fn restricted(
        rule: impl FnOnce(&mut librespot_protocol::metadata::Restriction),
    ) -> SessionTrack {
        SessionTrack::try_from(&restricted_message(rule)).unwrap()
    }

    fn india() -> Market {
        Market {
            country: "IN".into(),
            catalogue: "premium".into(),
        }
    }

    /// A song plays where its restriction on the account's catalogue lets
    /// it: an allow list must name the country, a deny list must not, and a
    /// restriction on another catalogue does not apply.
    #[test]
    fn a_song_plays_only_where_its_restrictions_allow() {
        let market = india();
        assert_eq!(Some(true), market.plays(&restricted(|_| {})));
        assert_eq!(
            Some(true),
            market.plays(&restricted(|r| r.set_countries_forbidden("USGB".into())))
        );
        assert_eq!(
            Some(false),
            market.plays(&restricted(|r| r.set_countries_forbidden("USIN".into())))
        );
        assert_eq!(
            Some(true),
            market.plays(&restricted(|r| r.set_countries_allowed("GBIN".into())))
        );
        assert_eq!(
            Some(false),
            market.plays(&restricted(|r| r.set_countries_allowed("USGB".into())))
        );
        assert_eq!(
            Some(true),
            market.plays(&restricted(|r| {
                r.catalogue_str = vec!["free".into()];
                r.set_countries_allowed("US".into());
            }))
        );
    }

    /// A song that cannot play today may tomorrow, so its details are read
    /// again rather than remembered.
    #[test]
    fn songs_that_cannot_play_yet_are_not_kept() {
        let song = |is_playable| {
            PlayableItem::Track(Track {
                is_playable,
                ..Default::default()
            })
        };
        assert!(lasting(&song(Some(true))));
        assert!(lasting(&song(None)));
        assert!(!lasting(&song(Some(false))), "read again once released");
    }

    /// Cached queue details belong to the market they were read for: a
    /// sign-in elsewhere starts over instead of reusing what another
    /// account may play.
    #[test]
    fn queue_details_start_over_in_another_market() {
        let mut cache = None;
        details_for(&mut cache, Some(india())).insert(
            "spotify:track:a".into(),
            PlayableItem::Track(Track::default()),
        );
        assert!(details_for(&mut cache, Some(india())).contains_key("spotify:track:a"));
        let elsewhere = Market {
            country: "US".into(),
            catalogue: "premium".into(),
        };
        assert!(details_for(&mut cache, Some(elsewhere)).is_empty());
    }

    /// A song withheld here that Spotify relinks to another recording is
    /// neither greyed out nor promised: librespot refuses the original, while
    /// Spotify's own players may play the other release.
    #[test]
    fn a_withheld_song_with_other_releases_is_unknown() {
        let mut message = restricted_message(|r| r.set_countries_forbidden("IN".into()));
        let mut alternative = librespot_protocol::metadata::Track::new();
        alternative.set_gid(vec![0x09; 16]);
        message.alternative.push(alternative);
        assert_eq!(
            india().plays(&SessionTrack::try_from(&message).unwrap()),
            None
        );
    }

    /// Rows say whether the account may play the song once the session
    /// knows its market, and say nothing before then.
    #[test]
    fn rows_say_whether_the_song_plays_once_the_market_is_known() {
        let withheld = || restricted(|r| r.set_countries_forbidden("IN".into()));
        assert_eq!(track(withheld(), Some(&india())).is_playable, Some(false));
        assert_eq!(
            track(restricted(|_| {}), Some(&india())).is_playable,
            Some(true)
        );
        assert_eq!(track(withheld(), None).is_playable, None);
    }

    /// A track as the metadata service describes it, mapped to what the
    /// Web API would have said: uris, the album cover on the image host,
    /// and the numbers the rows show.
    #[test]
    fn a_track_maps_with_its_album_and_artists() {
        let mut message = librespot_protocol::metadata::Track::new();
        message.set_gid(GID.to_vec());
        message.set_name("Never Gonna Give You Up".into());
        message.set_duration(213_000);
        message.set_number(1);
        message.set_disc_number(1);
        message.set_popularity(150);
        message.set_explicit(true);
        let mut isrc = librespot_protocol::metadata::ExternalId::new();
        isrc.set_type("isrc".into());
        isrc.set_id("GBARL9300135".into());
        message.external_id.push(isrc);
        let mut artist = librespot_protocol::metadata::Artist::new();
        artist.set_gid(vec![0x02; 16]);
        artist.set_name("Rick Astley".into());
        message.artist.push(artist);
        let album = message.album.mut_or_insert_default();
        album.set_gid(vec![0x03; 16]);
        album.set_name("Whenever You Need Somebody".into());
        album.set_label("RCA".into());
        let covers = album.cover_group.mut_or_insert_default();
        covers.image.push(cover(0xab, 300));
        covers.image.push(cover(0xcd, 0));

        let track = track(SessionTrack::try_from(&message).unwrap(), None);
        assert_eq!(track.uri, format!("spotify:track:{}", id_of(&GID)));
        assert_eq!(track.id.as_deref(), Some(id_of(&GID).as_str()));
        assert_eq!(track.name, "Never Gonna Give You Up");
        assert_eq!(track.duration_ms, 213_000);
        assert_eq!(track.track_number, Some(1));
        assert_eq!(track.disc_number, Some(1));
        assert!(track.explicit, "the E badge");
        assert_eq!(track.popularity, Some(100), "held to the Web API's range");
        assert_eq!(
            track.is_playable, None,
            "the session says nothing of the market"
        );
        assert_eq!(track.artist_names(), "Rick Astley");
        assert_eq!(
            track.recording_key().as_deref(),
            Some("isrc:GBARL9300135"),
            "the recording other releases of the song share"
        );
        assert_eq!(
            track.artists[0].uri.as_deref(),
            Some(format!("spotify:artist:{}", id_of(&[0x02; 16])).as_str())
        );
        let album = track.album.as_ref().unwrap();
        assert_eq!(album.uri, format!("spotify:album:{}", id_of(&[0x03; 16])));
        assert_eq!(album.label.as_deref(), Some("RCA"));
        assert_eq!(
            track.image(300),
            Some(format!("{IMAGE_HOST}{}", "ab".repeat(20)).as_str()),
            "the cover is on the image host at its stated size"
        );
        assert_eq!(album.images[1].width, None, "a size Spotify left out");
    }

    /// An episode brings its show and its date along.
    #[test]
    fn an_episode_maps_with_its_show_and_date() {
        let mut message = librespot_protocol::metadata::Episode::new();
        message.set_gid(GID.to_vec());
        message.set_name("Episode 1".into());
        message.set_duration(1_800_000);
        message.set_description("The first one.".into());
        message.set_explicit(true);
        let published = message.publish_time.mut_or_insert_default();
        published.set_year(2024);
        published.set_month(5);
        published.set_day(6);
        message
            .cover_image
            .mut_or_insert_default()
            .image
            .push(cover(0xcd, 640));
        let show = message.show.mut_or_insert_default();
        show.set_name("The Show".into());
        show.set_gid(vec![0x04; 16]);

        let show_id = SpotifyId::from_raw(message.show.gid())
            .ok()
            .map(|id| id.to_base62());
        let episode = episode(SessionEpisode::try_from(&message).unwrap(), show_id);
        assert_eq!(episode.uri, format!("spotify:episode:{}", id_of(&GID)));
        assert_eq!(episode.name, "Episode 1");
        assert_eq!(episode.duration_ms, 1_800_000);
        assert_eq!(episode.description, "The first one.");
        assert!(episode.explicit);
        assert_eq!(
            episode.release_date.as_deref(),
            Some("2024-05-06T00:00:00Z")
        );
        let show = episode.show.as_ref().unwrap();
        assert_eq!(show.name, "The Show");
        assert_eq!(
            show.uri,
            format!("spotify:show:{}", id_of(&[0x04; 16])),
            "the row's link to the show"
        );
        assert_eq!(episode.images[0].width, Some(640));
    }

    /// A list's sized pictures are preferred, with the widths the Web API
    /// would state, and references that name no file are left out.
    #[test]
    fn a_playlist_cover_prefers_the_sized_pictures() {
        let mut attributes = librespot_protocol::playlist4_external::ListAttributes::new();
        attributes.set_picture(vec![0xab, 0xcd]);
        for (target, url) in [
            ("default", "https://mosaic.scdn.co/300/x"),
            ("large", "spotify:image:abcd"),
            ("odd", "spotify:mosaic:zz"),
        ] {
            let mut picture = librespot_protocol::playlist4_external::PictureSize::new();
            picture.set_target_name(target.into());
            picture.set_url(url.into());
            attributes.picture_size.push(picture);
        }
        let attributes =
            librespot_metadata::playlist::attribute::PlaylistAttributes::try_from(&attributes)
                .unwrap();
        let images = playlist_images(&attributes);
        assert_eq!(images.len(), 2);
        assert_eq!(
            (images[0].url.as_str(), images[0].width),
            ("https://mosaic.scdn.co/300/x", Some(300))
        );
        assert_eq!(
            (images[1].url.as_str(), images[1].width),
            ("https://i.scdn.co/image/abcd", Some(640))
        );
    }

    /// Pages chain while rows remain and stop where the list does, as the
    /// app's paged list reads them.
    #[test]
    fn a_page_ends_where_the_list_does() {
        let full = |count: usize| vec![PlaylistItem::default(); count];
        let next = |items, total, offset| page(items, total, offset, 50).next_offset();
        assert_eq!(next(full(50), 170, 100), Some(150));
        assert_eq!(next(full(20), 170, 150), None, "the last, short page");
        assert_eq!(next(Vec::new(), 0, 0), None, "an empty list");
        assert_eq!(next(Vec::new(), 170, 500), None, "past the end");
    }

    /// A window cut short while rows remain is refused, so the Web API
    /// pages it rather than the next page starting past rows never shown.
    #[test]
    fn a_short_window_is_not_paged_past() {
        let short = complete(30, 0, 50, 500).unwrap_err();
        assert!(matches!(short, Failure::Retry(_)), "{short:?}");
        assert!(format!("{short:?}").contains("30 rows of 500"));
        assert!(complete(0, 0, 50, 500).is_err(), "nothing at all");
        assert!(complete(50, 100, 50, 170).is_ok());
        assert!(complete(20, 150, 50, 170).is_ok(), "the last, short page");
        assert!(complete(0, 0, 50, 0).is_ok(), "an empty list");
        assert!(complete(0, 500, 50, 170).is_ok(), "past the end");
    }

    #[test]
    fn a_missing_playlist_is_final_and_a_dropped_line_is_not() {
        let missing = refused(librespot_core::Error::not_found("gone"));
        assert!(matches!(
            missing,
            Failure::Definitive(ApiError::Status { status: 404, .. })
        ));
        let private = refused(librespot_core::Error::permission_denied("private"));
        assert!(matches!(
            private,
            Failure::Definitive(ApiError::Status { status: 403, .. })
        ));
        let dropped = refused(librespot_core::Error::unavailable("offline"));
        assert!(matches!(dropped, Failure::Retry(_)));
        // Any other call's refusal is its own, not the playlist's.
        let elsewhere = Failure::from(librespot_core::Error::not_found("no such profile"));
        assert!(matches!(elsewhere, Failure::Retry(_)));
    }

    /// The Web API writes a snapshot id as the revision in standard base64
    /// without padding: 24 bytes, 32 characters, with `+` and `/`. Cache
    /// files written from either source carry the same string for an
    /// unchanged playlist, so the id here has to match that exactly.
    #[test]
    fn the_snapshot_is_written_as_the_web_api_writes_it() {
        // As the Web API wrote it for one playlist, and the session later
        // wrote it again for the same, unchanged playlist.
        let written = "AAAABn+T46sp6JrgGzA8MWmCMCN72SB2";
        let revision = base64::engine::general_purpose::STANDARD_NO_PAD
            .decode(written)
            .expect("standard alphabet, no padding");
        assert_eq!(revision.len(), 24, "a sequence number and a hash");
        assert_eq!(snapshot(&revision), written);
    }

    /// The rows are read from where the answer starts, and the total from
    /// the whole list, whatever window Spotify sent.
    #[test]
    fn rows_come_from_the_window_and_the_total_from_the_list() {
        let mut message = SelectedListContent::new();
        message.set_length(500);
        let contents = message.contents.mut_or_insert_default();
        contents.set_pos(100);
        for track in ["4uLU6hMCjMI75M1A2tKUQC", "7GhIk7Il098yCjg4BQjzvb"] {
            let mut item = Item::new();
            item.set_uri(format!("spotify:track:{track}"));
            contents.items.push(item);
        }
        let list = SessionPlaylist::parse(&message, &playlist_uri()).unwrap();
        assert_eq!(rows(&list, 100, 50).len(), 2);
        assert_eq!(rows(&list, 101, 50).len(), 1, "one row into the window");
        assert_eq!(total(&list), 500);
    }

    /// One request asks for each track and episode once, and for nothing
    /// Spotify has no details for.
    #[test]
    fn a_batch_asks_once_for_each_song_and_episode() {
        let uris = [
            SpotifyUri::from_uri(TRACK).unwrap(),
            SpotifyUri::from_uri(EPISODE).unwrap(),
            SpotifyUri::from_uri(TRACK).unwrap(),
            SpotifyUri::from_uri("spotify:local:Artist:Album:Song:180").unwrap(),
            SpotifyUri::from_uri("spotify:album:4uLU6hMCjMI75M1A2tKUQC").unwrap(),
        ];
        let (request, uris_asked) = batch(uris.iter());
        assert_eq!(uris_asked.len(), request.entity_request.len());
        let asked: Vec<(&str, ExtensionKind)> = request
            .entity_request
            .iter()
            .map(|entity| {
                (
                    entity.entity_uri.as_str(),
                    entity.query[0].extension_kind.enum_value().unwrap(),
                )
            })
            .collect();
        assert_eq!(
            asked,
            [
                (TRACK, ExtensionKind::TRACK_V4),
                (EPISODE, ExtensionKind::EPISODE_V4)
            ]
        );
        assert!(batch([].iter()).1.is_empty());
    }

    /// One answer in Spotify's batch: the kind it is for, the URI, the code
    /// Spotify marks it with, and the bytes it carries, if any.
    fn answer(
        kind: ExtensionKind,
        uri: &str,
        status: i32,
        bytes: Option<Vec<u8>>,
    ) -> librespot_protocol::extended_metadata::EntityExtensionDataArray {
        use librespot_protocol::entity_extension_data::EntityExtensionData;
        use librespot_protocol::extended_metadata::EntityExtensionDataArray;
        let mut array = EntityExtensionDataArray::new();
        array.extension_kind = EnumOrUnknown::new(kind);
        let mut data = EntityExtensionData::new();
        data.entity_uri = uri.into();
        data.header.mut_or_insert_default().status_code = status;
        if let Some(bytes) = bytes {
            data.extension_data.mut_or_insert_default().value = bytes;
        }
        array.extension_data.push(data);
        array
    }

    fn album_bytes(kind: librespot_protocol::metadata::album::Type) -> Vec<u8> {
        let mut album = librespot_protocol::metadata::Album::new();
        album.set_gid(vec![0x03; 16]);
        album.set_type(kind);
        album.write_to_bytes().unwrap()
    }

    /// One batched answer types every album it holds: an EP is one, a
    /// single is not, and an album Spotify no longer has, refused or sent
    /// unreadable is left out for the caller to report as unavailable. Only
    /// a refusal of the whole read fails the batch.
    #[test]
    fn a_batch_says_which_albums_are_eps() {
        use librespot_protocol::metadata::album::Type;
        let mut response = BatchedExtensionResponse::new();
        response.extended_metadata = vec![
            answer(
                ExtensionKind::ALBUM_V4,
                "spotify:album:ep",
                200,
                Some(album_bytes(Type::EP)),
            ),
            answer(
                ExtensionKind::ALBUM_V4,
                "spotify:album:single",
                200,
                Some(album_bytes(Type::SINGLE)),
            ),
            answer(ExtensionKind::ALBUM_V4, "spotify:album:gone", 404, None),
        ];
        response.extended_metadata.push(answer(
            ExtensionKind::ALBUM_V4,
            "spotify:album:busy",
            503,
            None,
        ));
        response.extended_metadata.push(answer(
            ExtensionKind::ALBUM_V4,
            "spotify:album:garbled",
            200,
            Some(vec![0xff, 0xff]),
        ));
        let types = album_eps(&response).unwrap();
        assert_eq!(
            types.get("spotify:album:ep"),
            Some(&true),
            "a bad neighbour costs nothing"
        );
        assert_eq!(types.get("spotify:album:single"), Some(&false));
        for left_out in ["gone", "busy", "garbled"] {
            assert!(!types.contains_key(&format!("spotify:album:{left_out}")));
        }

        response.extended_metadata[0]
            .header
            .mut_or_insert_default()
            .provider_error_status = 500;
        assert!(
            album_eps(&response).is_err(),
            "a refused read fails the batch"
        );
    }

    /// Album songs stay strict: an album entry Spotify refused fails the
    /// read rather than leave its songs out.
    #[test]
    fn album_songs_fail_on_a_refused_entry() {
        use librespot_protocol::metadata::album::Type;
        let mut response = BatchedExtensionResponse::new();
        response.extended_metadata = vec![
            answer(
                ExtensionKind::ALBUM_V4,
                "spotify:album:ep",
                200,
                Some(album_bytes(Type::EP)),
            ),
            answer(ExtensionKind::ALBUM_V4, "spotify:album:gone", 404, None),
        ];
        assert!(album_track_lists(&response).is_ok());
        response.extended_metadata.push(answer(
            ExtensionKind::ALBUM_V4,
            "spotify:album:busy",
            503,
            None,
        ));
        assert!(album_track_lists(&response).is_err());
    }

    /// The batch asks for each album as metadata, in the order given.
    #[test]
    fn an_album_batch_asks_for_each_album_in_order() {
        let request = album_request(["spotify:album:a", "spotify:album:b"].into_iter());
        let asked: Vec<&str> = request
            .entity_request
            .iter()
            .map(|entity| entity.entity_uri.as_str())
            .collect();
        assert_eq!(asked, ["spotify:album:a", "spotify:album:b"]);
        assert!(request.entity_request.iter().all(|entity| {
            entity.query[0].extension_kind.enum_value() == Ok(ExtensionKind::ALBUM_V4)
        }));
    }

    fn track_bytes() -> Vec<u8> {
        let mut track = librespot_protocol::metadata::Track::new();
        track.set_gid(GID.to_vec());
        track.set_name("Never Gonna Give You Up".into());
        track.album.mut_or_insert_default().set_gid(vec![0x03; 16]);
        track.write_to_bytes().unwrap()
    }

    fn episode_bytes() -> Vec<u8> {
        let mut episode = librespot_protocol::metadata::Episode::new();
        episode.set_gid(vec![0x05; 16]);
        episode.set_name("Episode 1".into());
        episode.write_to_bytes().unwrap()
    }

    fn show_bytes(audiobook: bool) -> Vec<u8> {
        let mut show = librespot_protocol::metadata::Show::new();
        show.set_gid(vec![0x07; 16]);
        show.set_name("I, Robot".into());
        show.set_is_audiobook(audiobook);
        show.write_to_bytes().unwrap()
    }

    /// Only shows Spotify marks as audiobooks are reported. A show it does
    /// not answer for, or answers with another kind, stays a podcast.
    #[test]
    fn only_shows_marked_as_audiobooks_are_reported() {
        let book = "spotify:show:book";
        let podcast = "spotify:show:podcast";
        let answers = response([
            answer(ExtensionKind::SHOW_V4, book, 200, Some(show_bytes(true))),
            answer(ExtensionKind::SHOW_V4, podcast, 0, Some(show_bytes(false))),
            answer(ExtensionKind::SHOW_V4, "spotify:show:gone", 404, None),
            answer(
                ExtensionKind::TRACK_V4,
                "spotify:show:odd",
                200,
                Some(show_bytes(true)),
            ),
        ]);
        assert_eq!(audiobooks_in(&answers), vec![book.to_string()]);

        let request = show_request(&[book.into(), "spotify:episode:chapter".into()]);
        assert_eq!(
            request.entity_request.len(),
            1,
            "only shows are asked about"
        );
        assert_eq!(request.entity_request[0].entity_uri, book);
    }

    /// The bytes Spotify sent for a subscriber-only episode (#1361) lock
    /// it. A subscriber, an episode outside the paywall, an episode Spotify
    /// does not answer for, and a garbled answer all stay playable.
    #[test]
    fn only_paywalled_episodes_without_a_subscription_are_locked() {
        // is_paywalled = true, field 5 = 1 (as sent by Spotify).
        assert!(locked_by_paywall(&[0x08, 0x01, 0x28, 0x01]));
        // ... and is_user_subscribed = true.
        assert!(!locked_by_paywall(&[0x08, 0x01, 0x10, 0x01]));
        assert!(!locked_by_paywall(&[0x08, 0x00]));
        assert!(!locked_by_paywall(&[]));
        assert!(!locked_by_paywall(&[0x08]));
        assert!(!locked_by_paywall(&[0x08, 0x01, 0x00, 0x00]));

        let locked = "spotify:episode:locked";
        let answers = response([
            answer(
                ExtensionKind::EPISODE_ACCESS,
                locked,
                200,
                Some(vec![0x08, 0x01, 0x28, 0x01]),
            ),
            answer(
                ExtensionKind::EPISODE_ACCESS,
                "spotify:episode:subscribed",
                200,
                Some(vec![0x08, 0x01, 0x10, 0x01]),
            ),
            answer(
                ExtensionKind::EPISODE_ACCESS,
                "spotify:episode:free",
                404,
                None,
            ),
            answer(
                ExtensionKind::SHOW_V4,
                "spotify:episode:odd",
                200,
                Some(vec![0x08, 0x01]),
            ),
        ]);
        let asked: Vec<String> = ["locked", "subscribed", "free", "odd"]
            .map(|id| format!("spotify:episode:{id}"))
            .to_vec();
        assert_eq!(
            subscriber_only_in(&answers, &asked),
            vec![locked.to_string()]
        );
        // Neither an answer nobody asked for nor an empty one locks anything.
        assert!(subscriber_only_in(&answers, &asked[1..]).is_empty());
        assert!(subscriber_only_in(&BatchedExtensionResponse::new(), &asked).is_empty());
        let empty = [None, Some(Vec::new())]
            .map(|bytes| answer(ExtensionKind::EPISODE_ACCESS, locked, 200, bytes));
        assert!(subscriber_only_in(&response(empty), &asked).is_empty());

        // A failed metadata provider locks nothing.
        let mut failed = answer(
            ExtensionKind::EPISODE_ACCESS,
            locked,
            200,
            Some(vec![0x08, 0x01]),
        );
        failed.header.mut_or_insert_default().provider_error_status = 503;
        assert!(subscriber_only_in(&response([failed]), &asked).is_empty());

        let request = episode_access_request(&[locked.into(), "spotify:track:song".into()]);
        assert_eq!(
            request.entity_request.len(),
            1,
            "only episodes are asked about"
        );
        assert_eq!(request.entity_request[0].entity_uri, locked);
    }

    fn asked(uris: &[&str]) -> BTreeSet<String> {
        let uris: Vec<_> = uris
            .iter()
            .map(|uri| SpotifyUri::from_uri(uri).unwrap())
            .collect();
        batch(uris.iter()).1
    }

    fn response(
        arrays: impl IntoIterator<
            Item = librespot_protocol::extended_metadata::EntityExtensionDataArray,
        >,
    ) -> BatchedExtensionResponse {
        let mut response = BatchedExtensionResponse::new();
        response.extended_metadata.extend(arrays);
        response
    }

    fn answers(
        asked: &BTreeSet<String>,
        response: BatchedExtensionResponse,
    ) -> Result<HashMap<String, PlayableItem>, Failure> {
        answers_tolerating(None, asked, &BTreeSet::new(), response)
    }

    /// Spotify's answer is read by URI and kind, whether it marks the batch
    /// and each answer with 200 or leaves them unmarked; a kind this does
    /// not read is passed over.
    #[test]
    fn an_answer_is_read_by_uri_and_kind() {
        let mut marked = answer(ExtensionKind::TRACK_V4, TRACK, 200, Some(track_bytes()));
        marked.header.mut_or_insert_default().provider_error_status = 200;
        let playables = answers(
            &asked(&[TRACK, EPISODE]),
            response([
                marked,
                answer(
                    ExtensionKind::ALBUM_V4,
                    "spotify:album:x",
                    200,
                    Some(track_bytes()),
                ),
                answer(ExtensionKind::EPISODE_V4, EPISODE, 0, Some(episode_bytes())),
            ]),
        )
        .unwrap();
        assert_eq!(
            playables.len(),
            2,
            "{:?}",
            playables.keys().collect::<Vec<_>>()
        );
        assert_eq!(
            playables.get(TRACK).map(PlayableItem::uri),
            Some(format!("spotify:track:{}", id_of(&GID)).as_str())
        );
        assert!(matches!(
            playables.get(EPISODE),
            Some(PlayableItem::Episode(_))
        ));
    }

    /// A song Spotify no longer has is a row without one, as the Web API
    /// shows it, and the rest of the page keeps its songs.
    #[test]
    fn a_song_spotify_no_longer_has_leaves_its_row_empty() {
        let gone = "spotify:track:0000000000000000000001";
        let playables = answers(
            &asked(&[TRACK, gone]),
            response([
                answer(ExtensionKind::TRACK_V4, TRACK, 200, Some(track_bytes())),
                answer(ExtensionKind::TRACK_V4, gone, 404, None),
            ]),
        )
        .unwrap();
        assert!(playables.contains_key(TRACK));
        assert!(!playables.contains_key(gone));
        let rows = [row(TRACK, "", 0), row(gone, "", 0)];
        let items: Vec<_> = rows.iter().map(|row| item(row, &playables)).collect();
        assert!(items[0].item.is_some());
        assert!(items[1].item.is_none(), "an empty row, not a dropped one");
    }

    /// A song Spotify withholds for legal reasons, an episode blocked in
    /// the account's country, is likewise a row without one: the Web API
    /// answers `null` for it, and a page that fell back there on its
    /// account would land on the shared app's quota at every open.
    #[test]
    fn a_song_spotify_withholds_leaves_its_row_empty() {
        let playables = answers(
            &asked(&[TRACK, EPISODE]),
            response([
                answer(ExtensionKind::TRACK_V4, TRACK, 200, Some(track_bytes())),
                answer(ExtensionKind::EPISODE_V4, EPISODE, 451, None),
            ]),
        )
        .unwrap();
        assert!(playables.contains_key(TRACK));
        assert!(!playables.contains_key(EPISODE));
        let rows = [row(TRACK, "", 0), row(EPISODE, "", 0)];
        let items: Vec<_> = rows.iter().map(|row| item(row, &playables)).collect();
        assert!(items[0].item.is_some());
        assert!(items[1].item.is_none(), "an empty row, not a retried page");
    }

    /// One bad answer fails the page, so it is asked for again rather than
    /// cached without the song: Spotify refusing the song for any reason
    /// other than not having it, its provider failing the whole batch,
    /// bytes that do not read as a song, and a song it never answered for.
    #[test]
    fn a_partly_failed_batch_is_retried_not_cached_with_empty_rows() {
        let good = || answer(ExtensionKind::TRACK_V4, TRACK, 200, Some(track_bytes()));
        let retried = |arrays: Vec<_>| {
            let failure = answers(&asked(&[TRACK, EPISODE]), response(arrays)).unwrap_err();
            assert!(matches!(failure, Failure::Retry(_)), "{failure:?}");
            failure
        };

        let refused = retried(vec![
            good(),
            answer(ExtensionKind::EPISODE_V4, EPISODE, 500, None),
        ]);
        assert!(format!("{refused:?}").contains("500"));

        let mut failed = answer(
            ExtensionKind::EPISODE_V4,
            EPISODE,
            200,
            Some(episode_bytes()),
        );
        failed.header.mut_or_insert_default().provider_error_status = 503;
        retried(vec![good(), failed]);

        retried(vec![
            good(),
            answer(
                ExtensionKind::EPISODE_V4,
                EPISODE,
                200,
                Some(b"not an episode".to_vec()),
            ),
        ]);
        retried(vec![
            good(),
            answer(ExtensionKind::EPISODE_V4, EPISODE, 200, None),
        ]);

        let unanswered = retried(vec![good()]);
        assert!(format!("{unanswered:?}").contains(EPISODE));
    }

    /// Bytes that are not the kind asked for read as nothing.
    #[test]
    fn bytes_of_the_wrong_kind_read_as_nothing() {
        assert!(playable(ExtensionKind::TRACK_V4, b"not a track", None).is_none());
        assert!(playable(ExtensionKind::ALBUM_V4, &track_bytes(), None).is_none());
    }

    #[test]
    fn a_station_lists_each_song_once_in_spotify_order() {
        use librespot_protocol::context::Context;
        use librespot_protocol::context_page::ContextPage;
        use librespot_protocol::context_track::ContextTrack;
        let by_uri = |uri: &str| ContextTrack {
            uri: Some(uri.into()),
            ..Default::default()
        };
        let context = Context {
            pages: vec![
                ContextPage {
                    tracks: vec![
                        by_uri("spotify:track:3JA9Jsuxr4xgHXEawAdCp4"),
                        ContextTrack {
                            gid: Some(vec![0; 16]),
                            ..Default::default()
                        },
                        by_uri("spotify:episode:3JA9Jsuxr4xgHXEawAdCp4"),
                        ContextTrack::default(),
                    ],
                    ..Default::default()
                },
                ContextPage {
                    tracks: vec![
                        by_uri("spotify:track:3JA9Jsuxr4xgHXEawAdCp4"),
                        by_uri("spotify:track:4uLU6hMCjMI75M1A2tKUQC"),
                    ],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let uris: Vec<String> = station_songs(&context)
            .iter()
            .map(SpotifyUri::to_uri)
            .collect();
        assert_eq!(
            uris,
            [
                "spotify:track:3JA9Jsuxr4xgHXEawAdCp4",
                "spotify:track:0000000000000000000000",
                "spotify:track:4uLU6hMCjMI75M1A2tKUQC",
            ]
        );
    }

    const STATION_SEED_ID: &str = "3JA9Jsuxr4xgHXEawAdCp4";
    const STATION_SEED: &str = "spotify:track:3JA9Jsuxr4xgHXEawAdCp4";
    const STATION_OTHER: &str = "spotify:track:4uLU6hMCjMI75M1A2tKUQC";
    const STATION_THIRD: &str = "spotify:track:7GhIk7Il098yCjg4BQjzvb";

    fn station_context(uris: &[&str]) -> librespot_protocol::context::Context {
        use librespot_protocol::context::Context;
        use librespot_protocol::context_page::ContextPage;
        use librespot_protocol::context_track::ContextTrack;
        Context {
            pages: vec![ContextPage {
                tracks: uris
                    .iter()
                    .map(|uri| ContextTrack {
                        uri: Some((*uri).into()),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            }],
            ..Default::default()
        }
    }

    fn normalized_station(station: &str, raw: &[&str]) -> Vec<String> {
        station_uris(station, &station_context(raw))
            .unwrap()
            .iter()
            .map(SpotifyUri::to_uri)
            .collect()
    }

    #[test]
    fn a_song_station_puts_its_seed_first_and_keeps_the_other_order() {
        let station = format!("spotify:station:track:{STATION_SEED_ID}");
        assert_eq!(
            normalized_station(&station, &[STATION_OTHER, STATION_THIRD]),
            [STATION_SEED, STATION_OTHER, STATION_THIRD]
        );
        assert_eq!(
            normalized_station(&station, &[STATION_SEED, STATION_OTHER, STATION_THIRD]),
            [STATION_SEED, STATION_OTHER, STATION_THIRD],
            "a seed already first stays there, exactly once"
        );
        assert_eq!(
            normalized_station(
                &station,
                &[STATION_OTHER, STATION_SEED, STATION_THIRD, STATION_SEED]
            ),
            [STATION_SEED, STATION_OTHER, STATION_THIRD],
            "a seed later in the mix moves to the front, exactly once"
        );
    }

    #[test]
    fn a_song_station_still_lists_repeated_other_songs_once() {
        let station = format!("spotify:station:track:{STATION_SEED_ID}");
        assert_eq!(
            normalized_station(
                &station,
                &[STATION_OTHER, STATION_SEED, STATION_OTHER, STATION_THIRD]
            ),
            [STATION_SEED, STATION_OTHER, STATION_THIRD]
        );
    }

    #[test]
    fn other_station_kinds_keep_spotifys_order() {
        for station in [
            "spotify:station:playlist:37i9dQZF1DXbIbVYph0Zr5",
            "spotify:station:album:4uLU6hMCjMI75M1A2tKUQC",
            "spotify:station:artist:4uLU6hMCjMI75M1A2tKUQC",
        ] {
            assert_eq!(
                normalized_station(station, &[STATION_OTHER, STATION_THIRD]),
                [STATION_OTHER, STATION_THIRD],
                "{station}"
            );
        }
    }

    #[test]
    fn an_invalid_song_seed_adds_nothing_and_panics_not() {
        let raw = [STATION_OTHER, STATION_THIRD];
        for station in [
            "spotify:station:track:xyz",
            "spotify:station:track:",
            "spotify:station:",
            "spotify:station:show:4uLU6hMCjMI75M1A2tKUQC",
            "not-a-station",
        ] {
            assert_eq!(normalized_station(station, &raw), raw, "{station}");
        }
    }

    #[test]
    fn an_empty_station_remains_an_error_even_for_a_song_seed() {
        let station = format!("spotify:station:track:{STATION_SEED_ID}");
        let error = station_uris(&station, &station_context(&[])).unwrap_err();
        assert_eq!(error.to_string(), "Spotify has no songs for this radio");
    }

    #[test]
    fn a_seed_without_metadata_leaves_the_usable_station_songs() {
        let station = format!("spotify:station:track:{STATION_SEED_ID}");
        let uris = station_uris(
            &station,
            &station_context(&[STATION_OTHER, STATION_SEED, STATION_THIRD]),
        )
        .unwrap();
        let mut found = HashMap::from([
            (
                STATION_OTHER.to_string(),
                PlayableItem::Track(Track {
                    uri: STATION_OTHER.into(),
                    name: "Other".into(),
                    ..Default::default()
                }),
            ),
            (
                STATION_THIRD.to_string(),
                PlayableItem::Track(Track {
                    uri: STATION_THIRD.into(),
                    name: "Third".into(),
                    ..Default::default()
                }),
            ),
        ]);
        assert_eq!(
            resolved_station(&uris, &found, 3)
                .iter()
                .map(|track| track.uri.as_str())
                .collect::<Vec<_>>(),
            [STATION_OTHER, STATION_THIRD],
            "an unavailable seed is left out, not fabricated"
        );

        found.insert(
            STATION_SEED.to_string(),
            PlayableItem::Track(Track {
                uri: STATION_SEED.into(),
                name: "Seed".into(),
                ..Default::default()
            }),
        );
        assert_eq!(
            resolved_station(&uris, &found, 3)
                .iter()
                .map(|track| track.uri.as_str())
                .collect::<Vec<_>>(),
            [STATION_SEED, STATION_OTHER, STATION_THIRD]
        );
    }

    fn numbered_song(n: usize) -> String {
        format!("spotify:track:{n:022}")
    }

    fn station_track(uri: &str) -> PlayableItem {
        PlayableItem::Track(Track {
            uri: uri.into(),
            ..Default::default()
        })
    }

    /// Spotify's own song radio is as long as the station, its seed
    /// counted, while the songs the station returns leave the seed out. The
    /// seed put in front takes the last song's place, so 50 stay 50.
    #[test]
    fn a_song_radio_keeps_the_length_of_spotifys_station() {
        let station = format!("spotify:station:track:{STATION_SEED_ID}");
        let others: Vec<String> = (0..50).map(numbered_song).collect();
        let raw: Vec<&str> = others.iter().map(String::as_str).collect();
        let uris = station_uris(&station, &station_context(&raw)).unwrap();
        let mut found: HashMap<String, PlayableItem> = others
            .iter()
            .map(|uri| (uri.clone(), station_track(uri)))
            .collect();
        found.insert(STATION_SEED.into(), station_track(STATION_SEED));
        let resolved = |found: &HashMap<String, PlayableItem>| -> Vec<String> {
            resolved_station(&uris, found, raw.len())
                .into_iter()
                .map(|track| track.uri)
                .collect()
        };
        let songs = resolved(&found);
        assert_eq!(songs.len(), 50);
        assert_eq!(songs[0], STATION_SEED);
        assert_eq!(songs[1..], others[..49], "the last song makes way");

        // A seed Spotify cannot play leaves all of the station's songs.
        found.remove(STATION_SEED);
        assert_eq!(resolved(&found), others);

        // A station of one other song keeps it after the seed.
        let uris = station_uris(&station, &station_context(&[STATION_OTHER])).unwrap();
        let found = HashMap::from([
            (STATION_SEED.to_string(), station_track(STATION_SEED)),
            (STATION_OTHER.to_string(), station_track(STATION_OTHER)),
        ]);
        let songs: Vec<String> = resolved_station(&uris, &found, 1)
            .into_iter()
            .map(|track| track.uri)
            .collect();
        assert_eq!(songs, [STATION_SEED, STATION_OTHER]);
    }

    /// The seed joins the station's one metadata batch, but an answer Spotify
    /// cannot use for it leaves the rest of the mix usable rather than
    /// failing the page.
    #[test]
    fn an_unusable_seed_does_not_fail_the_rest_of_the_station() {
        let asked = asked(&[STATION_SEED, STATION_OTHER, STATION_THIRD]);
        let tolerated = BTreeSet::from([STATION_SEED.to_string()]);
        let other = || {
            answer(
                ExtensionKind::TRACK_V4,
                STATION_OTHER,
                200,
                Some(track_bytes()),
            )
        };
        let third = || {
            answer(
                ExtensionKind::TRACK_V4,
                STATION_THIRD,
                200,
                Some(track_bytes()),
            )
        };
        for seed_answer in [
            answer(
                ExtensionKind::TRACK_V4,
                STATION_SEED,
                200,
                Some(b"not a track".to_vec()),
            ),
            answer(ExtensionKind::TRACK_V4, STATION_SEED, 404, None),
            answer(ExtensionKind::TRACK_V4, STATION_SEED, 451, None),
            answer(ExtensionKind::TRACK_V4, STATION_SEED, 500, None),
        ] {
            let found = answers_tolerating(
                None,
                &asked,
                &tolerated,
                response([seed_answer, other(), third()]),
            )
            .expect("the usable station songs remain");
            assert_eq!(
                found.keys().cloned().collect::<BTreeSet<_>>(),
                BTreeSet::from([STATION_OTHER.to_string(), STATION_THIRD.to_string()]),
                "the seed is left out, not fabricated"
            );
        }

        // An unanswered seed is tolerated the same way.
        let found =
            answers_tolerating(None, &asked, &tolerated, response([other(), third()])).unwrap();
        assert_eq!(found.len(), 2);
    }

    /// Only the seed is tolerated. Another song's refusal, unreadable
    /// details, or missing answer still fails the station, as does a
    /// provider error over the whole batch.
    #[test]
    fn unusable_other_station_songs_and_batch_failures_still_fail() {
        let asked = asked(&[STATION_SEED, STATION_OTHER]);
        let tolerated = BTreeSet::from([STATION_SEED.to_string()]);
        let seed_answer = answer(ExtensionKind::TRACK_V4, STATION_SEED, 404, None);
        for other_answer in [
            answer(ExtensionKind::TRACK_V4, STATION_OTHER, 500, None),
            answer(
                ExtensionKind::TRACK_V4,
                STATION_OTHER,
                200,
                Some(b"not a track".to_vec()),
            ),
        ] {
            assert!(
                answers_tolerating(
                    None,
                    &asked,
                    &tolerated,
                    response([seed_answer.clone(), other_answer]),
                )
                .is_err()
            );
        }
        assert!(
            answers_tolerating(None, &asked, &tolerated, response([seed_answer])).is_err(),
            "an unanswered other song"
        );

        let mut failed_batch = answer(
            ExtensionKind::TRACK_V4,
            STATION_OTHER,
            200,
            Some(track_bytes()),
        );
        failed_batch
            .header
            .mut_or_insert_default()
            .provider_error_status = 500;
        assert!(
            answers_tolerating(None, &asked, &tolerated, response([failed_batch])).is_err(),
            "a provider error over the batch"
        );
    }

    /// An account name that is not plain ASCII is encoded in the rootlist's
    /// path: Spotify answers the raw name with 400, which left Spotify's own
    /// playlists out of the library (#1540).
    #[test]
    fn the_rootlist_is_asked_for_by_an_encoded_account_name() {
        assert_eq!(
            rootlist_endpoint("jürgen", 500),
            "/playlist/v2/user/j%C3%BCrgen/rootlist?decorate=revision,attributes,length,owner,capabilities,status_code&from=500&length=500"
        );
        assert!(rootlist_endpoint("alice", 0).starts_with("/playlist/v2/user/alice/rootlist?"));
    }

    /// A rootlist row and the details Spotify decorates it with.
    fn listed(uri: &str, decorate: impl FnOnce(&mut MetaItem)) -> (Item, MetaItem) {
        let mut item = Item::new();
        item.set_uri(uri.into());
        let mut meta = MetaItem::new();
        decorate(&mut meta);
        (item, meta)
    }

    fn rootlist_page(rows: Vec<(Item, MetaItem)>) -> ListItems {
        let mut page = ListItems::new();
        for (item, meta) in rows {
            page.items.push(item);
            page.meta_items.push(meta);
        }
        page
    }

    fn rootlist_answer(length: Option<i32>, contents: Option<ListItems>) -> SelectedListContent {
        let mut response = SelectedListContent::new();
        if let Some(length) = length {
            response.set_length(length);
        }
        if let Some(contents) = contents {
            response.contents = protobuf::MessageField::some(contents);
        }
        response
    }

    fn rootlist_contents(rows: usize, truncated: bool) -> ListItems {
        let mut contents = ListItems::new();
        contents.set_truncated(truncated);
        contents.items = (0..rows).map(|_| Item::new()).collect();
        contents
    }

    /// An answer that leaves rows out while saying some remain is retried,
    /// not taken as the whole list; one with no rows left ends the read,
    /// and so does a present empty page, the empty library's answer.
    #[test]
    fn a_rootlist_answer_missing_rows_it_owes_is_an_error() {
        let page =
            |length, contents, from| rootlist_answer_page(rootlist_answer(length, contents), from);

        assert!(
            page(Some(700), None, 500).is_err(),
            "no page with rows left"
        );
        assert!(page(Some(500), None, 500).unwrap().is_none(), "none left");
        assert!(page(None, None, 0).unwrap().is_none(), "no length at all");
        assert!(
            page(Some(700), Some(rootlist_contents(0, true)), 500).is_err(),
            "an empty page cut short"
        );

        let (empty, more) = page(Some(0), Some(rootlist_contents(0, false)), 0)
            .unwrap()
            .unwrap();
        assert!(empty.items.is_empty());
        assert!(!more);

        let (first, more) = page(Some(700), Some(rootlist_contents(500, true)), 0)
            .unwrap()
            .unwrap();
        assert_eq!(first.items.len(), 500);
        assert!(more);
        let (last, more) = page(Some(700), Some(rootlist_contents(200, false)), 500)
            .unwrap()
            .unwrap();
        assert_eq!(last.items.len(), 200);
        assert!(!more);
    }

    /// The rootlist's playlists become the library's rows in Spotify's
    /// order, Spotify's own among them, with the name, cover, owner, song
    /// count, snapshot, and public flag the Web API's list would carry.
    /// Folder markers, and playlists Spotify says are gone, are not rows.
    #[test]
    fn the_rootlist_becomes_the_playlist_library() {
        let mine = listed("spotify:playlist:mine", |meta| {
            meta.set_owner_username("me".into());
            meta.set_length(12);
            meta.set_revision(vec![1, 2, 3]);
            let attributes = meta.attributes.mut_or_insert_default();
            attributes.set_name("Road trip".into());
            attributes.set_description("Loud".into());
            let mut picture = librespot_protocol::playlist4_external::PictureSize::new();
            picture.set_target_name("default".into());
            picture.set_url("spotify:image:ab67".into());
            attributes.picture_size.push(picture);
        });
        let (mut item, meta) = listed("spotify:playlist:daily", |meta| {
            meta.set_owner_username("spotify".into());
            meta.set_status_code(200);
            meta.attributes
                .mut_or_insert_default()
                .set_name("Daily Mix 1".into());
        });
        item.attributes.mut_or_insert_default().set_public(false);
        let gone = listed("spotify:playlist:gone", |meta| {
            meta.set_status_code(404);
            meta.attributes
                .mut_or_insert_default()
                .set_name("Gone".into());
        });
        let pages = [
            rootlist_page(vec![
                listed("spotify:start-group:f1:Mixes", |_| {}),
                (item, meta),
                listed("spotify:end-group:f1", |_| {}),
            ]),
            rootlist_page(vec![gone, mine]),
        ];
        let Ok(rows) = library_rows(&pages) else {
            panic!("expected the library");
        };
        let ids: Vec<_> = rows.iter().map(|row| row.id.as_str()).collect();
        assert_eq!(ids, ["daily", "mine"]);

        let daily = &rows[0];
        assert_eq!(daily.name, "Daily Mix 1");
        assert_eq!(daily.uri, "spotify:playlist:daily");
        assert_eq!(daily.owner.id.as_deref(), Some("spotify"));
        assert_eq!(daily.owner_name(), "Spotify");
        assert_eq!(daily.public, Some(false));
        assert_eq!(daily.items_count, None, "no length given");

        let mine = &rows[1];
        assert_eq!(mine.name, "Road trip");
        assert_eq!(mine.description.as_deref(), Some("Loud"));
        assert_eq!(mine.owner.uri.as_deref(), Some("spotify:user:me"));
        assert_eq!(mine.track_total(), 12);
        assert_eq!(mine.public, None, "unknown, not private");
        assert_eq!(mine.snapshot_id.as_deref(), Some("AQID"));
        assert_eq!(mine.images.len(), 1);
        assert_eq!(mine.images[0].url, "https://i.scdn.co/image/ab67");
        assert_eq!(mine.images[0].width, Some(300));
    }

    /// A page whose rows came without their details would list nameless
    /// playlists, so the Web API is asked instead.
    #[test]
    fn an_undecorated_rootlist_page_is_left_to_the_web_api() {
        let mut page = rootlist_page(vec![listed("spotify:playlist:a", |_| {})]);
        let mut bare = Item::new();
        bare.set_uri("spotify:playlist:b".into());
        page.items.push(bare);
        assert!(matches!(library_rows(&[page]), Err(Failure::Retry(_))));
        assert!(matches!(library_rows(&[]), Ok(rows) if rows.is_empty()));
    }

    /// #779: a hidden song is the song and its playlist; one shown again
    /// is the same item marked removed.
    #[test]
    fn hiding_writes_the_song_and_its_playlist() {
        use librespot_protocol::collection2v2::{ItemProvider, item_data};
        let hide = hidden_item(
            "spotify:playlist:dw",
            "spotify:track:t",
            true,
            1_792_000_000,
        );
        assert_eq!(hide.uri, "spotify:track:t");
        assert_eq!(hide.context_uri.as_deref(), Some("spotify:playlist:dw"));
        assert!(!hide.is_removed);
        assert_eq!(hide.added_at, 1_792_000_000);
        assert!(matches!(
            &hide.item_data.data,
            Some(item_data::Data::PlayContextBansItemData(data))
                if data.item_provider.enum_value() == Ok(ItemProvider::PROVIDER_CONTEXT)
        ));
        let show = hidden_item("spotify:playlist:dw", "spotify:track:t", false, 1);
        assert!(show.is_removed);

        let removed = librespot_protocol::collection2v2::CollectionItem {
            is_removed: true,
            ..hide.clone()
        };
        let no_playlist = librespot_protocol::collection2v2::CollectionItem {
            context_uri: None,
            ..hide.clone()
        };
        let pairs: Vec<_> = hidden_pairs(&[hide, removed, no_playlist]).collect();
        assert_eq!(
            pairs,
            [(
                "spotify:playlist:dw".to_string(),
                "spotify:track:t".to_string()
            )]
        );
    }

    /// The live feed keeps each friend's latest song, newest first, says
    /// who is playing now, and reads an artist's Popular list as the artist.
    #[test]
    fn the_live_feed_reads_each_friends_latest_song() {
        let json = serde_json::json!({"entities": [
            {"followEntity": {"uri": "spotify:user:a", "activity": {
                "entityUri": "spotify:track:1", "isPlaying": false,
                "contextUri": "spotify:playlist:p", "timestamp": "2026-10-14T17:00:00Z"}}},
            {"userEntity": {"uri": "spotify:user:b", "activity": {
                "entityUri": "spotify:track:2", "isPlaying": true,
                "contextUri": "spotify:list:popular-release-segments-main-roles:artist_X",
                "timestamp": "2026-10-14T17:30:00Z"}}},
            {"followEntity": {"uri": "spotify:user:a", "activity": {
                "entityUri": "spotify:track:3", "contextUri": "spotify:track:3",
                "timestamp": "2026-10-14T17:10:00Z"}}},
            {"followEntity": {"uri": "spotify:user:c", "activity": {
                "entityUri": "spotify:episode:4", "timestamp": "2026-10-14T17:20:00Z"}}},
            {"followEntity": {"uri": "spotify:artist:d"}},
        ]});
        let live = live_from_json(&json).unwrap();
        assert_eq!(live.len(), 2);
        assert_eq!(live[0].user_uri, "spotify:user:b");
        assert!(live[0].playing);
        assert_eq!(live[0].context_uri.as_deref(), Some("spotify:artist:X"));
        assert_eq!(live[1].track_uri, "spotify:track:3");
        assert!(!live[1].playing);
        assert_eq!(live[1].context_uri.as_deref(), Some("spotify:track:3"));
        assert!(live_from_json(&serde_json::json!({})).is_err());
    }

    /// The buddy list reads newest first, and an entry without a user or a
    /// track is skipped rather than shown blank.
    #[test]
    fn friend_activity_reads_newest_first_and_skips_incomplete_entries() {
        let json = serde_json::json!({"friends": [
            {"timestamp": 1000, "user": {"uri": "spotify:user:a", "name": "Ann"},
             "track": {"uri": "spotify:track:1", "name": "Old", "imageUrl": "http://i.scdn.co/image/x",
                       "artist": {"uri": "spotify:artist:1", "name": "Band"},
                       "album": {"uri": "spotify:album:1", "name": "Record"},
                       "context": {"uri": "spotify:playlist:p", "name": "Mix", "index": 0}}},
            {"timestamp": 2000, "user": {"uri": "spotify:user:b", "name": ""},
             "track": {"uri": "spotify:track:2", "name": "New"}},
            {"timestamp": 3000, "user": {"uri": "spotify:user:c", "name": "Cy"}},
        ]});
        let friends = friends_from_json(&json);
        assert_eq!(friends.len(), 2);
        assert_eq!(friends[0].track_name, "New");
        assert_eq!(friends[0].user_name, "spotify:user:b");
        assert_eq!(friends[0].context_uri, None);
        assert_eq!(friends[1].user_name, "Ann");
        assert_eq!(friends[1].artist_name, "Band");
        assert_eq!(friends[1].artist_uri.as_deref(), Some("spotify:artist:1"));
        assert_eq!(friends[1].album_uri.as_deref(), Some("spotify:album:1"));
        assert_eq!(friends[0].album_uri, None);
        assert_eq!(friends[1].context_name.as_deref(), Some("Mix"));
        assert!(friends_from_json(&serde_json::json!({})).is_empty());
    }

    /// The request spotatui found the service to take: a JSON body, both
    /// tokens, and nothing added to the address (#1630).
    #[tokio::test]
    async fn device_settings_are_sent_as_the_service_takes_them() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let settings = serde_json::json!({"device_descriptor": {"device_id": "own"}});
        for (status, stored) in [("200 OK", true), ("404 Not Found", false)] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let endpoint = format!("http://{}/write", listener.local_addr().unwrap());
            let server = tokio::spawn(async move {
                let (mut stream, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"}}") {
                    let mut chunk = [0; 1024];
                    let read = stream.read(&mut chunk).await.unwrap();
                    assert_ne!(read, 0);
                    request.extend_from_slice(&chunk[..read]);
                }
                let answer =
                    format!("HTTP/1.1 {status}\r\ncontent-length: 0\r\nconnection: close\r\n\r\n");
                stream.write_all(answer.as_bytes()).await.unwrap();
                String::from_utf8(request).unwrap()
            });
            let http = crate::http::build_collection_client(&Default::default()).unwrap();
            let result =
                write_device_settings(&http, &endpoint, "bearer", "client", &settings).await;
            assert_eq!(result.is_ok(), stored, "{result:?}");
            let request = server.await.unwrap();
            assert!(request.starts_with("POST /write HTTP/1.1\r\n"), "{request}");
            assert!(request.contains("authorization: Bearer bearer\r\n"));
            assert!(request.contains("client-token: client\r\n"));
            assert!(request.contains("content-type: application/json\r\n"));
            assert!(request.ends_with(&settings.to_string()));
        }
    }
}
