//! The one shape every row and card in the TV interface is drawn from.

use serde::Serialize;

use crate::api::models::{
    Album, Artist, ArtistRef, Episode, Image, PlayableItem, Playlist, Show, Track, pick_image,
};

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    /// track, episode, album, artist, playlist or show.
    pub kind: &'static str,
    pub uri: String,
    pub title: String,
    pub subtitle: String,
    /// Cover for cards and lists, about 300 pixels.
    pub image: Option<String>,
    /// Cover for the player, as large as Spotify has it.
    pub image_large: Option<String>,
    pub duration_ms: u32,
    pub explicit: bool,
    pub playable: bool,
    pub artists: Vec<Link>,
    pub album: Option<Link>,
    /// Songs in a playlist or album, where known.
    pub count: u32,
    /// Queued by the listener rather than by what is playing.
    pub queued: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct Link {
    pub name: String,
    pub uri: String,
}

const CARD: u32 = 300;
const LARGE: u32 = 640;

fn covers(images: &[Image]) -> (Option<String>, Option<String>) {
    let pick = |target| pick_image(images, target).map(str::to_owned);
    (pick(CARD), pick(LARGE))
}

fn links(artists: &[ArtistRef]) -> Vec<Link> {
    artists
        .iter()
        .filter(|artist| !artist.name.is_empty())
        .map(|artist| Link {
            name: artist.name.clone(),
            uri: artist.uri.clone().unwrap_or_default(),
        })
        .collect()
}

pub fn track(track: &Track) -> Item {
    let album = track.album.as_ref();
    let (image, image_large) = covers(album.map_or(&[], |album| &album.images));
    Item {
        kind: "track",
        uri: track.uri.clone(),
        title: track.name.clone(),
        subtitle: track.artist_names(),
        image,
        image_large,
        duration_ms: track.duration_ms,
        explicit: track.explicit,
        playable: track.is_playable != Some(false) && !track.is_local,
        artists: links(&track.artists),
        album: album.map(|album| Link {
            name: album.name.clone(),
            uri: album.uri.clone(),
        }),
        ..Item::default()
    }
}

pub fn episode(episode: &Episode) -> Item {
    let show = episode.show.as_ref();
    let images = match show {
        Some(show) if episode.images.is_empty() => &show.images,
        _ => &episode.images,
    };
    let (image, image_large) = covers(images);
    Item {
        kind: "episode",
        uri: episode.uri.clone(),
        title: episode.name.clone(),
        subtitle: show.map(|show| show.name.clone()).unwrap_or_default(),
        image,
        image_large,
        duration_ms: episode.duration_ms,
        explicit: episode.explicit,
        playable: true,
        ..Item::default()
    }
}

pub fn playable(item: &PlayableItem) -> Item {
    match item {
        PlayableItem::Track(item) => track(item),
        PlayableItem::Episode(item) => episode(item),
    }
}

pub fn album(album: &Album) -> Item {
    let (image, image_large) = covers(&album.images);
    let artists = links(&album.artists);
    let names = artists.iter().map(|artist| artist.name.as_str());
    let names = crate::api::models::join_names(names);
    Item {
        kind: "album",
        uri: album.uri.clone(),
        title: album.name.clone(),
        subtitle: match album.year() {
            Some(year) if !names.is_empty() => format!("{names} · {year}"),
            Some(year) => year.to_owned(),
            None => names,
        },
        image,
        image_large,
        playable: true,
        artists,
        count: album.total_tracks.unwrap_or_default(),
        ..Item::default()
    }
}

pub fn artist(artist: &Artist) -> Item {
    let (image, image_large) = covers(&artist.images);
    Item {
        kind: "artist",
        uri: artist.uri.clone(),
        title: artist.name.clone(),
        subtitle: "Artist".into(),
        image,
        image_large,
        playable: true,
        ..Item::default()
    }
}

pub fn playlist(playlist: &Playlist) -> Item {
    let (image, image_large) = covers(&playlist.images);
    Item {
        kind: "playlist",
        uri: playlist.uri.clone(),
        title: playlist.name.clone(),
        subtitle: playlist.owner_name().to_owned(),
        image,
        image_large,
        playable: true,
        count: playlist.track_total(),
        ..Item::default()
    }
}

pub fn show(show: &Show) -> Item {
    let (image, image_large) = covers(&show.images);
    Item {
        kind: "show",
        uri: show.uri.clone(),
        title: show.name.clone(),
        subtitle: show.publisher.clone(),
        image,
        image_large,
        playable: true,
        ..Item::default()
    }
}
