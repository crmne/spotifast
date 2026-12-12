//! An artist page's overview, read over the playback session the way
//! Spotify's own clients read it. The Web API no longer answers popular
//! songs or related artists for apps like this one, and never carried the
//! header banner or monthly listeners; one Pathfinder query has all four.

use serde_json::Value;

use crate::api::models::{Album, Artist, ArtistRef, Image, Track};

/// Spotify's persisted Pathfinder query for an artist page's overview.
pub const QUERY_HASH: &str = "4bc52527bb77a5f8bbb9afe491e9aa725698d29ab73bff58d49169ee29800167";
pub const ENDPOINT: &str = "https://api-partner.spotify.com/pathfinder/v2/query";

/// What the overview adds to an artist page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ArtistOverview {
    /// The wide banner some artists set; `None` for the rest.
    pub header: Option<String>,
    pub monthly_listeners: Option<u64>,
    pub top_tracks: Vec<Track>,
    pub related: Vec<Artist>,
}

/// The request body for one artist.
pub fn query(id: &str) -> Value {
    serde_json::json!({
        "operationName": "queryArtistOverview",
        "variables": {
            "uri": format!("spotify:artist:{id}"),
            "locale": "",
            "includePrerelease": false
        },
        "extensions": {"persistedQuery": {"version": 1, "sha256Hash": QUERY_HASH}}
    })
}

/// Reads the answer; an error names what was missing.
pub fn parse(body: &Value) -> Result<ArtistOverview, String> {
    let artist = body
        .pointer("/data/artistUnion")
        .filter(|artist| !artist.is_null())
        .ok_or("Spotify answered without the artist")?;
    let header = largest(artist.pointer("/visuals/headerImage/sources"))
        .or_else(|| largest(artist.pointer("/headerImage/data/sources")));
    let monthly_listeners = artist.pointer("/stats/monthlyListeners").and_then(count);
    let top_tracks = artist
        .pointer("/discography/topTracks/items")
        .and_then(Value::as_array)
        .map(|rows| {
            rows.iter()
                .filter_map(|row| track(row.get("track")?))
                .collect()
        })
        .unwrap_or_default();
    let related = artist
        .pointer("/relatedContent/relatedArtists/items")
        .and_then(Value::as_array)
        .map(|rows| rows.iter().filter_map(related_artist).collect())
        .unwrap_or_default();
    Ok(ArtistOverview {
        header,
        monthly_listeners,
        top_tracks,
        related,
    })
}

fn images(sources: Option<&Value>) -> Vec<Image> {
    sources
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|source| {
            let size = |key: &str| {
                source
                    .get(key)
                    .and_then(Value::as_u64)
                    .and_then(|size| u32::try_from(size).ok())
            };
            Some(Image {
                url: source.get("url")?.as_str()?.to_string(),
                width: size("width"),
                height: size("height"),
            })
        })
        .collect()
}

fn largest(sources: Option<&Value>) -> Option<String> {
    images(sources)
        .into_iter()
        .max_by_key(|image| image.width.unwrap_or(0))
        .map(|image| image.url)
}

/// A Pathfinder count: a string of digits or a number.
fn count(value: &Value) -> Option<u64> {
    match value {
        Value::String(text) => text.parse().ok(),
        other => other.as_u64(),
    }
}

fn id_of(uri: &str) -> Option<String> {
    uri.rsplit(':').next().map(str::to_string)
}

fn track(data: &Value) -> Option<Track> {
    let uri = data.get("uri")?.as_str()?;
    if !uri.starts_with("spotify:track:") {
        return None;
    }
    let artists = data
        .pointer("/artists/items")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|artist| {
            let uri = artist.get("uri")?.as_str()?;
            Some(ArtistRef {
                id: id_of(uri),
                name: artist.pointer("/profile/name")?.as_str()?.to_string(),
                uri: Some(uri.to_string()),
            })
        })
        .collect();
    let album = data.get("albumOfTrack").and_then(|album| {
        let uri = album.get("uri")?.as_str()?;
        Some(Album {
            id: id_of(uri)?,
            uri: uri.to_string(),
            name: album
                .get("name")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            images: images(album.pointer("/coverArt/sources")),
            ..Default::default()
        })
    });
    Some(Track {
        id: id_of(uri),
        name: data.get("name")?.as_str()?.to_string(),
        uri: uri.to_string(),
        duration_ms: data
            .pointer("/duration/totalMilliseconds")
            .and_then(Value::as_u64)
            .and_then(|ms| u32::try_from(ms).ok())
            .unwrap_or(0),
        explicit: data.pointer("/contentRating/label").and_then(Value::as_str) == Some("EXPLICIT"),
        artists,
        album,
        ..Default::default()
    })
}

fn related_artist(data: &Value) -> Option<Artist> {
    let uri = data.get("uri")?.as_str()?;
    Some(Artist {
        id: id_of(uri)?,
        uri: uri.to_string(),
        name: data.pointer("/profile/name")?.as_str()?.to_string(),
        images: images(data.pointer("/visuals/avatarImage/sources")),
        ..Default::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_overview_reads_the_banner_songs_listeners_and_neighbours() {
        let body = serde_json::json!({"data": {"artistUnion": {
            "visuals": {"headerImage": {"sources": [
                {"url": "https://i.scdn.co/image/small", "width": 640, "height": 200},
                {"url": "https://i.scdn.co/image/wide", "width": 2660, "height": 1140}
            ]}},
            "stats": {"monthlyListeners": "48211993"},
            "discography": {"topTracks": {"items": [{"track": {
                "uri": "spotify:track:abc", "name": "Creep",
                "duration": {"totalMilliseconds": 238640},
                "contentRating": {"label": "EXPLICIT"},
                "artists": {"items": [{"uri": "spotify:artist:rh", "profile": {"name": "Radiohead"}}]},
                "albumOfTrack": {"uri": "spotify:album:ph", "coverArt": {"sources": [
                    {"url": "https://i.scdn.co/image/cover", "width": 300, "height": 300}
                ]}}
            }}]}},
            "relatedContent": {"relatedArtists": {"items": [{
                "uri": "spotify:artist:tk", "profile": {"name": "Thom Yorke"},
                "visuals": {"avatarImage": {"sources": [{"url": "https://i.scdn.co/image/ty", "width": 320}]}}
            }]}}
        }}});
        let overview = parse(&body).unwrap();
        assert_eq!(
            overview.header.as_deref(),
            Some("https://i.scdn.co/image/wide")
        );
        assert_eq!(overview.monthly_listeners, Some(48_211_993));
        let creep = &overview.top_tracks[0];
        assert_eq!(creep.name, "Creep");
        assert_eq!(creep.duration_ms, 238_640);
        assert!(creep.explicit);
        assert_eq!(creep.artists[0].id.as_deref(), Some("rh"));
        assert_eq!(creep.album.as_ref().unwrap().id, "ph");
        assert_eq!(overview.related[0].name, "Thom Yorke");
    }

    #[test]
    fn an_artist_without_a_banner_or_neighbours_still_reads() {
        let body = serde_json::json!({"data": {"artistUnion": {"stats": {}}}});
        let overview = parse(&body).unwrap();
        assert_eq!(overview, ArtistOverview::default());
        assert!(parse(&serde_json::json!({"data": {"artistUnion": null}})).is_err());
    }
}
