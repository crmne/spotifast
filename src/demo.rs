//! Sample data for screenshots and headless rendering tests.
//!
//! Nothing here talks to Spotify: the backend is switched offline, the
//! session is marked connected, and every page is filled with plausible
//! content. The records and podcasts are real, artwork included, so the artwork
//! pipeline (download, disk cache, accent colour) is exercised too.

use std::time::Instant;

use crate::api::models::{
    Album, Artist, ArtistRef, Context, Copyright, Device, Episode, Followers, Image, Owner,
    Page as ApiPage, PlayHistory, PlayableItem, PlaybackState, Playlist, PlaylistItem, Queue,
    ResumePoint, SavedAlbum, SavedEpisode, SavedShow, SavedTrack, SearchResults, Show, Track,
    TrackCount, User,
};
use crate::app::{App, RemoteSnapshot};
use crate::backend::AuthStatus;
use crate::demo_records::{DISCOGRAPHY, PODCASTS, RECORDS};
use crate::model::*;

/// Artwork in the three sizes Spotify offers.
fn image(address: &str) -> Vec<Image> {
    [640, 300, 64]
        .map(|size| Image {
            url: format!("{address}/{size}x{size}cc.jpg"),
            width: Some(size),
            height: Some(size),
        })
        .to_vec()
}

/// The record the first sample track is from. Its words are traditional, so
/// the lyrics can be shown anywhere.
const PLAYING: usize = 8;

const PLAYLISTS: &[&str] = &[
    "Discover Weekly",
    "Late night focus",
    "Sunday morning",
    "Running 2026",
    "Release Radar",
    "Berlin nights",
    "Dinner party",
    "Deep work",
    "Road trip",
    "Kitchen jams",
];

fn artist_ref(index: usize) -> ArtistRef {
    ArtistRef {
        id: Some(format!("art{index}")),
        name: RECORDS[index].artist.to_string(),
        uri: Some(format!("spotify:artist:art{index}")),
    }
}

fn artist(index: usize) -> Artist {
    Artist {
        id: format!("art{index}"),
        name: RECORDS[index].artist.to_string(),
        uri: format!("spotify:artist:art{index}"),
        images: image(RECORDS[index].portrait),
        genres: vec!["electronic".into(), "downtempo".into(), "ambient".into()],
        followers: Some(Followers {
            total: 1_284_930 + index as u64 * 10_431,
        }),
    }
}

fn album(index: usize) -> Album {
    let record = &RECORDS[index];
    Album {
        id: format!("alb{index}"),
        name: record.name.to_string(),
        uri: format!("spotify:album:alb{index}"),
        album_type: Some("album".into()),
        total_tracks: Some(record.total),
        images: image(record.cover),
        artists: vec![artist_ref(index)],
        release_date: Some(record.released.into()),
        copyrights: vec![Copyright {
            text: record.label.into(),
            kind: "C".into(),
        }],
        ..Album::default()
    }
}

/// The first artist's albums, newest first.
fn discography() -> Vec<Album> {
    let mut albums = vec![album(0)];
    albums.extend(
        DISCOGRAPHY
            .iter()
            .enumerate()
            .map(|(index, (name, released, cover))| Album {
                id: format!("dis{index}"),
                name: (*name).to_string(),
                uri: format!("spotify:album:dis{index}"),
                images: image(cover),
                release_date: Some((*released).to_string()),
                ..album(0)
            }),
    );
    albums.sort_by(|a, b| b.release_date.cmp(&a.release_date));
    albums
}

/// The sample tracks go round the records, so neighbours never match.
fn track(index: usize) -> Track {
    let records = RECORDS.len();
    record_track((index + PLAYING) % records, index / records)
}

fn record_track(record: usize, slot: usize) -> Track {
    let records = RECORDS.len();
    let id = slot * records + (record + records - PLAYING) % records;
    let (name, duration_ms, explicit) = RECORDS[record].tracks[slot];
    Track {
        id: Some(format!("trk{id}")),
        name: name.to_string(),
        uri: format!("spotify:track:trk{id}"),
        duration_ms,
        explicit,
        artists: vec![artist_ref(record)],
        album: Some(album(record)),
        ..Track::default()
    }
}

/// The first record from start to end.
fn first_record() -> Vec<Track> {
    (0..RECORDS[0].tracks.len())
        .map(|slot| record_track(0, slot))
        .collect()
}

fn playlist(index: usize) -> Playlist {
    let name = PLAYLISTS[index % PLAYLISTS.len()];
    let spotify_owned = matches!(name, "Discover Weekly" | "Release Radar");
    Playlist {
        id: format!("pl{index}"),
        name: name.to_string(),
        uri: format!("spotify:playlist:pl{index}"),
        description: Some(if spotify_owned {
            "Your weekly mixtape of fresh music. Enjoy new music and deep cuts picked for you. Updates every Monday.".into()
        } else {
            String::new()
        }),
        images: image(RECORDS[(index * 2 + 1) % RECORDS.len()].cover),
        owner: Owner {
            id: Some(if spotify_owned {
                "spotify".into()
            } else {
                "demo".into()
            }),
            display_name: Some(if spotify_owned {
                "Spotify".into()
            } else {
                "Carmine".into()
            }),
        },
        public: Some(index.is_multiple_of(2)),
        collaborative: false,
        snapshot_id: Some("snap".into()),
        tracks: Some(TrackCount {
            total: 30 + index as u32 * 7,
        }),
        ..Playlist::default()
    }
}

fn episode(index: usize, show_index: usize) -> Episode {
    let (name, duration_ms, released, about) = PODCASTS[show_index].episodes[index];
    Episode {
        id: format!("ep{show_index}_{index}"),
        name: name.to_string(),
        uri: format!("spotify:episode:ep{show_index}_{index}"),
        duration_ms,
        description: about.to_string(),
        images: image(PODCASTS[show_index].cover),
        release_date: Some(released.to_string()),
        resume_point: Some(ResumePoint {
            fully_played: index % 5 == 4,
            resume_position_ms: if index % 3 == 1 { 600_000 } else { 0 },
        }),
        show: Some(show(show_index)),
        ..Episode::default()
    }
}

fn show(index: usize) -> Show {
    let podcast = &PODCASTS[index];
    Show {
        id: format!("sh{index}"),
        name: podcast.name.into(),
        uri: format!("spotify:show:sh{index}"),
        publisher: podcast.publisher.into(),
        description: podcast.about.into(),
        images: image(podcast.cover),
        total_episodes: Some(podcast.total),
        ..Show::default()
    }
}

fn page<T>(items: Vec<T>) -> ApiPage<T> {
    let total = items.len() as u32;
    ApiPage {
        items,
        total,
        limit: total,
        offset: 0,
        next: None,
    }
}

#[cfg(feature = "demo")]
const SAMPLE_NOTES: &str = "\
A quieter library and a few long-standing fixes.

### New

- Woofer can hide songs you never want to hear again.
- The queue remembers its order after a restart.
- Lyrics follow the song when you change its speed.

### Fixed

- Playlists of more than a thousand songs open without a pause.
- A speaker that leaves the network no longer stops the music here.
";

pub fn populate(app: &mut App) {
    app.backend.set_offline(true);
    app.offline = true;
    app.auth = AuthStatus::Connected {
        username: "demo".into(),
    };
    app.local_device_id = Some("local-demo".into());
    app.local_ready = true;
    app.local_playback = crate::backend::LocalPlayback::Ready {
        device_id: "local-demo".into(),
    };
    app.user = Some(User {
        id: "demo".into(),
        display_name: Some("Carmine".into()),
        images: Vec::new(),
        product: Some("premium".into()),
    });

    let playlists: Vec<Playlist> = (0..PLAYLISTS.len()).map(playlist).collect();
    for playlist in &playlists {
        app.saved.insert(playlist.uri.clone(), true);
    }
    app.library.playlists = Loadable::Loaded(playlists.clone());

    let tracks: Vec<Track> = (0..40).map(track).collect();
    for (index, track) in tracks.iter().enumerate() {
        app.saved.insert(track.uri.clone(), index % 3 == 0);
    }

    // Playlist page.
    let mut playlist_page = PlaylistPage {
        playlist: Loadable::Loaded(playlists[1].clone()),
        ..PlaylistPage::default()
    };
    playlist_page.items.absorb(
        0,
        page(
            tracks
                .iter()
                .enumerate()
                .map(|(index, track)| PlaylistItem {
                    added_at: Some(format!(
                        "2026-0{}-{:02}T10:00:00Z",
                        1 + index % 8,
                        1 + index % 27
                    )),
                    // A second pair of hands, so the page reads as made
                    // together: the Added By column and the byline show.
                    added_by: Some(crate::api::models::UserRef {
                        id: Some(if index % 3 == 1 { "kasia" } else { "sam" }.into()),
                    }),
                    item: Some(PlayableItem::Track(track.clone())),
                    track: None,
                })
                .collect(),
        ),
    );
    playlist_page.contributors.insert("kasia".into());
    playlist_page.contributors.insert("sam".into());
    app.playlist_pages.insert("pl1".into(), playlist_page);
    app.user_names.insert("kasia".into(), Some("Kasia".into()));
    app.user_names.insert("sam".into(), Some("Sam".into()));
    let mut discover_page = PlaylistPage {
        playlist: Loadable::Loaded(playlists[0].clone()),
        ..PlaylistPage::default()
    };
    discover_page.items.absorb(
        0,
        page(
            tracks
                .iter()
                .rev()
                .take(30)
                .map(|track| PlaylistItem {
                    added_at: Some("2026-08-24T05:00:00Z".into()),
                    added_by: None,
                    item: Some(PlayableItem::Track(track.clone())),
                    track: None,
                })
                .collect(),
        ),
    );
    app.playlist_pages.insert("pl0".into(), discover_page);

    // Album page.
    let mut album_page = AlbumPage {
        album: Loadable::Loaded(album(0)),
        ..AlbumPage::default()
    };
    album_page.tracks.absorb(0, page(first_record()));
    app.album_pages.insert("alb0".into(), album_page);
    app.saved.insert("spotify:album:alb0".into(), true);

    // Artist page.
    let mut artist_page = ArtistPage {
        artist: Loadable::Loaded(artist(0)),
        overview_requested: true,
        top_tracks: Loadable::Loaded(first_record().into_iter().take(10).collect()),
        related: Loadable::Loaded((1..8).map(artist).collect()),
        ..ArtistPage::default()
    };
    let mut albums = PagedList::default();
    albums.absorb(0, page(discography()));
    artist_page
        .albums
        .insert(DiscographyFilter::All.groups().to_string(), albums);
    app.artist_pages.insert("art0".into(), artist_page);
    app.saved.insert("spotify:artist:art0".into(), true);

    // Show page.
    let mut show_page = ShowPage {
        show: Loadable::Loaded(show(0)),
        ..ShowPage::default()
    };
    show_page
        .episodes
        .absorb(0, page((0..15).map(|index| episode(index, 0)).collect()));
    app.show_pages.insert("sh0".into(), show_page);

    // Library.
    app.library.liked.absorb(
        0,
        page(
            tracks
                .iter()
                .filter(|track| app.saved.get(&track.uri) == Some(&true))
                .map(|track| SavedTrack {
                    added_at: Some("2026-06-12T08:30:00Z".into()),
                    track: track.clone(),
                })
                .collect(),
        ),
    );
    app.library.albums.absorb(
        0,
        page(
            (0..8)
                .map(|index| SavedAlbum {
                    album: album(index),
                })
                .collect(),
        ),
    );
    app.library.artists.items = (0..8).map(artist).collect();
    app.library.artists.loaded_once = true;
    app.library.artists.complete = true;
    app.library.shows.absorb(
        0,
        page(
            (0..4)
                .map(|index| SavedShow { show: show(index) })
                .collect(),
        ),
    );
    app.library.episodes.absorb(
        0,
        page(
            (0..6)
                .map(|index| SavedEpisode {
                    episode: episode(index, index % 4),
                })
                .collect(),
        ),
    );

    // Home.
    app.home.loaded_at = Some(Instant::now());
    app.home.recently_played = Loadable::Loaded(
        tracks
            .iter()
            .skip(1)
            .take(12)
            .map(|track| PlayHistory {
                track: track.clone(),
                context: None,
            })
            .collect(),
    );
    app.home.top_artists = Loadable::Loaded((0..8).map(artist).collect());
    app.home.top_tracks = Loadable::Loaded(tracks.iter().skip(10).take(10).cloned().collect());
    app.home.top_songs = Loadable::Loaded(tracks.iter().skip(10).cloned().collect());
    app.home.top_songs_complete = true;
    app.home.recommendations = Loadable::Loaded(tracks.iter().skip(20).take(10).cloned().collect());
    for term in DISCOVER_TERMS {
        let matching: Vec<Playlist> = playlists
            .iter()
            .filter(|playlist| playlist.name.to_lowercase().contains(&term.to_lowercase()))
            .cloned()
            .collect();
        app.home
            .discover
            .insert((*term).to_string(), Loadable::Loaded(matching));
    }

    // Search.
    app.search.query = "Bonobo".into();
    app.search.committed = "Bonobo".into();
    app.search.results = Loadable::Loaded(SearchResults {
        tracks: Some(page(first_record().into_iter().take(10).collect())),
        artists: Some(page((0..6).map(artist).collect())),
        albums: Some(page(discography().into_iter().take(6).collect())),
        playlists: Some(page(playlists.iter().take(6).cloned().collect())),
        shows: Some(page((0..4).map(show).collect())),
        episodes: Some(page((0..4).map(|index| episode(index, 1)).collect())),
    });
    app.settings.search_history = vec!["Khruangbin".into(), "ambient".into(), "Rework".into()];

    // Playback: a remote speaker is playing the second playlist.
    app.queue = Loadable::Loaded(Queue {
        currently_playing: Some(PlayableItem::Track(tracks[0].clone())),
        queue: tracks
            .iter()
            .skip(1)
            .take(12)
            .cloned()
            .map(PlayableItem::Track)
            .collect(),
    });
    app.devices = vec![
        Device {
            id: Some("local-demo".into()),
            name: "Woofer".into(),
            is_active: false,
            is_restricted: false,
            volume_percent: Some(70),
            kind: "computer".into(),
        },
        Device {
            id: Some("remote1".into()),
            name: "Kitchen speaker".into(),
            is_active: true,
            is_restricted: false,
            volume_percent: Some(62),
            kind: "speaker".into(),
        },
        Device {
            id: Some("remote2".into()),
            name: "Pixel 9".into(),
            is_active: false,
            is_restricted: false,
            volume_percent: Some(40),
            kind: "smartphone".into(),
        },
    ];
    // A speaker announcing itself over ZeroConf that the account has not
    // adopted yet, so the device picker shows the row that offers to hand it
    // the account.
    app.receivers = vec![crate::zeroconf::Receiver {
        name: "House Spotify".into(),
        address: std::net::IpAddr::V4(std::net::Ipv4Addr::new(192, 168, 1, 42)),
        port: 5555,
        path: "/zc".into(),
    }];
    app.remote = Some(RemoteSnapshot {
        state: PlaybackState {
            device: Some(app.devices[1].clone()),
            repeat_state: "off".into(),
            shuffle_state: true,
            context: Some(Context {
                uri: playlists[1].uri.clone(),
            }),
            progress_ms: Some(83_000),
            is_playing: true,
            item: Some(PlayableItem::Track(tracks[0].clone())),
        },
        received_at: Instant::now(),
    });
    for track in &tracks {
        if let Some(id) = &track.id {
            app.track_cache.insert(id.clone(), track.clone());
        }
    }
}

/// The old ballad's words, which nobody owns, timed so that the one being sung
/// sits mid-panel at the demo's playback position.
fn sample_lyrics() -> crate::lyrics::Lyrics {
    let lines = [
        (40_000, "Are you going to Scarborough Fair?"),
        (46_500, "Parsley, sage, rosemary and thyme"),
        (53_000, "Remember me to one who lives there"),
        (59_500, "She once was a true love of mine"),
        (66_000, "Tell her to make me a cambric shirt"),
        (72_500, "Parsley, sage, rosemary and thyme"),
        (79_000, "Without no seams nor needlework"),
        (85_500, "Then she'll be a true love of mine"),
        (92_000, "Tell her to find me an acre of land"),
        (98_500, "Parsley, sage, rosemary and thyme"),
        (105_000, "Between the salt water and the sea strand"),
        (111_500, "Then she'll be a true love of mine"),
        (118_000, "Tell her to reap it with a sickle of leather"),
        (124_500, "Parsley, sage, rosemary and thyme"),
    ];
    crate::lyrics::Lyrics {
        lines: lines
            .iter()
            .map(|(at_ms, text)| crate::lyrics::Line {
                at_ms: Some(*at_ms),
                text: (*text).to_string(),
            })
            .collect(),
        synced: true,
        instrumental: false,
    }
}

/// Spanish words for the sample lyrics, one per line, so the translation
/// line and its toggles have something to show.
fn sample_translation() -> crate::translate::Translation {
    let translated = [
        "¿Vas a la feria de Scarborough?",
        "Perejil, salvia, romero y tomillo",
        "Dale recuerdos a quien vive allí",
        "Una vez fue mi amor verdadero",
        "Dile que me haga una camisa de batista",
        "Perejil, salvia, romero y tomillo",
        "Sin costuras ni labor de aguja",
        "Y entonces será mi amor verdadero",
        "Dile que me encuentre un acre de tierra",
        "Perejil, salvia, romero y tomillo",
        "Entre el agua salada y la orilla del mar",
        "Y entonces será mi amor verdadero",
        "Dile que lo siegue con una hoz de cuero",
        "Perejil, salvia, romero y tomillo",
    ];
    crate::translate::Translation {
        // An English demo has nothing to romanize.
        romanized: vec![None; translated.len()],
        translated: translated
            .iter()
            .map(|line| Some((*line).to_string()))
            .collect(),
    }
}

/// Applies `--demo-page` and `--demo-show`.
#[cfg(feature = "demo")]
pub fn apply_flags(app: &mut App, page: Option<&str>, show: Option<&str>) {
    // Whatever the settings on this machine say, a shot is of the big
    // window unless the mini player is asked for.
    app.settings.winamp_window = false;
    if let Some(page) = page.and_then(Page::decode) {
        app.open(page);
    }
    if !matches!(app.page(), Page::Search) {
        app.search.query.clear();
    }
    for surface in show.unwrap_or("").split(',').map(str::trim) {
        match surface {
            "queue" => app.show_queue_panel = true,
            "toast" => {
                app.toast("Removed from Liked Songs");
                if let Some(toast) = app.toasts.last_mut() {
                    toast.undo = Some(Action::SetSaved("spotify:track:trk1".into(), true));
                }
            }
            "devices" => app.show_devices = true,
            "shortcuts" => app.dialog = Some(Dialog::Shortcuts),
            "compact" => {
                app.settings.sidebar_compact = true;
                app.settings.tracklist_compact = true;
            }
            "premium" => app.dialog = Some(Dialog::PremiumNeeded),
            "create" => {
                app.dialog = Some(Dialog::CreatePlaylist {
                    name: "Autumn drives".into(),
                    public: false,
                    add_uris: vec!["spotify:track:trk1".into()],
                })
            }
            // `update` waits to be pressed; the others are further along.
            "update" | "updating" | "update-failed" | "update-brew" => {
                use crate::updates::{Install, Package, install::Stage};
                let size = 9_120_449;
                app.update = Some(crate::updates::Release {
                    version: "0.6.0".into(),
                    url: "https://github.com/kreatzzz/woofer/releases".into(),
                    notes: SAMPLE_NOTES.into(),
                    package: (surface != "update-brew").then(|| Package {
                        name: "woofer-setup.exe".into(),
                        size,
                    }),
                });
                let install = match surface {
                    "update-brew" => Install::Homebrew,
                    _ => Install::WindowsInstaller("woofer.exe".into()),
                };
                let stage = match surface {
                    "updating" => Stage::Downloading(size * 62 / 100),
                    "update-failed" => Stage::Failed(
                        "The connection was lost during the download. Try again.".into(),
                    ),
                    _ => Stage::Idle,
                };
                app.updater.pose(install, stage);
                app.dialog = Some(Dialog::Update);
            }
            // the same news, before anyone has opened it.
            "update-waiting" => {
                apply_flags(app, page, Some("update"));
                app.dialog = None;
            }
            "install" => {
                app.dialog = Some(Dialog::ConfirmInstall {
                    name: "Translate".into(),
                    publisher: "kreatzzz".into(),
                    version: "1.0.0".into(),
                    domains: vec!["clients5.google.com".into(), "api.lingva.ml".into()],
                    wasm_url: "https://usewoofer.com/plugins/translate.wasm".into(),
                    sha256: "a".repeat(64),
                })
            }
            "light" => {
                app.settings.theme = crate::settings::ThemeChoice::Light;
                app.actions.push(Action::SettingsChanged);
            }
            "library" => app.settings.sidebar_visible = true,
            "stage" => {
                app.stage_open = true;
                // only this computer's sound moves the meter, and nothing
                // sounds in the demo: play here, and hand it a chord.
                if let Some(now) = app.now_playing() {
                    app.local = crate::player::LocalState {
                        playback: crate::player::Playback::Playing,
                        track: Some(crate::player::LocalTrack {
                            uri: now.uri,
                            title: now.title,
                            artists: vec![now.subtitle],
                            album: String::new(),
                            art_url: now.art_url,
                            art_small_url: now.art_small,
                            duration_ms: now.duration_ms,
                            is_episode: false,
                        }),
                        position_ms: now.position_ms,
                        position_at: Some(Instant::now()),
                        volume: app.settings.volume,
                        connected: true,
                        ..Default::default()
                    };
                }
                let sound: Vec<f64> = (0..22_050)
                    .flat_map(|i| {
                        let t = f64::from(i) / 44_100.0;
                        let sample: f64 = (1..90)
                            .map(|n| {
                                let n = f64::from(n);
                                let swell = 0.5 + 0.5 * (n * 1.7).sin();
                                (t * 82.4 * n * std::f64::consts::TAU + n * n).sin() * swell
                                    / n.powf(0.9)
                            })
                            .sum();
                        [sample * 0.16; 2]
                    })
                    .collect();
                app.winamp.tap.push(&sound, 1.0);
            }
            // The built-in skin, whatever the settings say, so shots are
            // the same everywhere and never show someone else's art.
            "winamp" => {
                app.settings.winamp_window = true;
                app.settings.skin = None;
            }
            "playlist" => app.settings.playlist_open = true,
            "shade" => app.settings.winamp_shaded = true,
            "playlist-shade" => app.settings.playlist_shaded = true,
            "eq" => {
                app.settings.eq_open = true;
                app.settings.eq_on = true;
                app.settings.eq_bands_db = crate::eq::PRESETS[13].bands_db;
            }
            "eq-shade" => {
                app.settings.eq_open = true;
                app.settings.eq_shaded = true;
            }
            "pins" => {
                app.settings.pinned_contexts =
                    vec!["spotify:playlist:pl2".into(), "spotify:playlist:pl4".into()];
            }
            "sorted" => {
                app.table_sorts.insert(
                    Page::Playlist("pl1".into()),
                    crate::model::TableSort {
                        column: crate::model::SortColumn::Added,
                        ascending: false,
                    },
                );
            }
            "lyrics" => {
                app.lyrics_uri = app.now_playing().map(|now| now.uri);
                app.lyrics = Loadable::Loaded(Some(sample_lyrics()));
                app.lyrics_following = true;
                app.show_lyrics_panel = true;
                app.settings.lyrics_show_translation = true;
                app.adopt_translation(sample_translation());
            }
            // Titles in scripts the interface font does not cover.
            "scripts" => {
                let titles = [
                    ("\u{591c}\u{306b}\u{99c6}\u{3051}\u{308b}", "YOASOBI"),
                    (
                        "\u{8d77}\u{98ce}\u{4e86}",
                        "\u{4e70}\u{8fa3}\u{6912}\u{4e5f}\u{7528}\u{5238}",
                    ),
                    (
                        "\u{bd04}\u{c5ec}\u{b984}\u{ac00}\u{c744}\u{aca8}\u{c6b8} (Still Life)",
                        "BIGBANG",
                    ),
                    (
                        "\u{6253}\u{4e0a}\u{82b1}\u{706b}",
                        "DAOKO, \u{7c73}\u{6d25}\u{7384}\u{5e2b}",
                    ),
                    (
                        "\u{5149}\u{5e74}\u{4e4b}\u{5916}",
                        "G.E.M. \u{9093}\u{7d2b}\u{68cb}",
                    ),
                    ("\u{bc24}\u{d3b8}\u{c9c0}", "IU"),
                    ("Lemon", "\u{7c73}\u{6d25}\u{7384}\u{5e2b}"),
                    (
                        "\u{7ea2}\u{8272}\u{9ad8}\u{8ddf}\u{978b}",
                        "\u{8521}\u{5065}\u{96c5}",
                    ),
                ];
                let rename = |track: &mut Track, (title, artist): (&str, &str)| {
                    track.name = title.to_string();
                    track.artists = vec![ArtistRef {
                        id: None,
                        name: artist.to_string(),
                        uri: None,
                    }];
                };
                if let Some(page) = app.playlist_pages.get_mut("pl1") {
                    for (entry, names) in page.items.items.iter_mut().zip(titles) {
                        if let Some(PlayableItem::Track(track)) = &mut entry.item {
                            rename(track, names);
                        }
                    }
                }
                if let Loadable::Loaded(queue) = &mut app.queue {
                    for (item, names) in queue.queue.iter_mut().zip(titles) {
                        if let PlayableItem::Track(track) = item {
                            rename(track, names);
                        }
                    }
                }
                if let Some(remote) = &mut app.remote
                    && let Some(PlayableItem::Track(track)) = &mut remote.state.item
                {
                    rename(track, titles[0]);
                }
                if let Some(track) = app.track_cache.get_mut("trk0") {
                    rename(track, titles[0]);
                }
                if let Loadable::Loaded(playlists) = &mut app.library.playlists {
                    let names = [
                        "\u{901a}\u{52e4}\u{306e}BGM",
                        "\u{7761}\u{524d}\u{6b4c}\u{5355}",
                        "\u{cd9c}\u{adfc}\u{ae38} \u{d50c}\u{b808}\u{c774}\u{b9ac}\u{c2a4}\u{d2b8}",
                    ];
                    for (playlist, name) in playlists.iter_mut().skip(3).zip(names) {
                        playlist.name = name.to_string();
                    }
                }
            }
            // A Spotify app of one's own, in use.
            "faster" => {
                let id = "8f2c1d0e4a6b4c3d9e7f5a1b2c3d4e5f".to_string();
                app.settings.web_client_id = Some(id.clone());
                app.web_app = Some(id);
            }
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::AppOptions;
    use crate::paths::AppDirs;
    use crate::settings::Settings;

    fn frame(ctx: &egui::Context, app: &mut App) {
        frame_events(ctx, app, Vec::new());
    }

    fn frame_events(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) {
        frame_events_at_size(ctx, app, egui::vec2(1280.0, 800.0), events);
    }

    fn frame_events_at_size(
        ctx: &egui::Context,
        app: &mut App,
        size: egui::Vec2,
        events: Vec<egui::Event>,
    ) -> egui::FullOutput {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
            events,
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            app.frame_ui(ui);
        });
        output.textures_delta.clear();
        output
    }

    fn pointer_button(pos: egui::Pos2, pressed: bool) -> egui::Event {
        egui::Event::PointerButton {
            pos,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        }
    }

    fn text_bounds(output: &egui::FullOutput, label: &str) -> Option<egui::Rect> {
        output.shapes.iter().find_map(|shape| match &shape.shape {
            egui::Shape::Text(text) if text.galley.job.text == label => {
                Some(text.visual_bounding_rect())
            }
            _ => None,
        })
    }

    fn panel_fixture(root: &std::path::Path) -> (egui::Context, App) {
        let ctx = egui::Context::default();
        let waker = crate::backend::Waker::default();
        waker.attach(&ctx);
        let mut app = App::new(
            &waker,
            AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            Settings::default(),
            AppOptions {
                media_controls: false,
                tray: false,
            },
        );
        app.attach(&ctx);
        populate(&mut app);
        (ctx, app)
    }

    #[test]
    fn the_player_stays_in_place_when_switching_library_and_queue() {
        let root = std::env::temp_dir().join(format!("woofer-library-{}", std::process::id()));
        let (ctx, mut app) = panel_fixture(&root);
        app.settings.sidebar_visible = true;
        let size = egui::vec2(1240.0, 800.0);
        let cover = || {
            ctx.read_response(egui::Id::new("now-playing-cover"))
                .unwrap()
                .rect
        };
        for _ in 0..3 {
            frame_events_at_size(&ctx, &mut app, size, Vec::new());
        }
        let before = cover();
        assert!(before.top() >= size.y - crate::theme::PLAYER_BAR_HEIGHT);
        for kind in [0_usize, 1] {
            frame_events_at_size(&ctx, &mut app, size, Vec::new());
            let pos = ctx
                .read_response(egui::Id::new(("library-kind", kind)))
                .expect("library kind")
                .rect
                .center();
            assert!(pos.x < app.settings.sidebar_width);
            frame_events_at_size(&ctx, &mut app, size, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame_events_at_size(&ctx, &mut app, size, vec![pointer_button(pos, pressed)]);
            }
        }
        app.show_queue_panel = true;
        // let the closing kind fold its name away.
        for _ in 0..20 {
            frame_events_at_size(&ctx, &mut app, size, Vec::new());
        }
        let output = frame_events_at_size(&ctx, &mut app, size, Vec::new());
        assert!(text_bounds(&output, "Albums").unwrap().left() < app.settings.sidebar_width);
        assert!(text_bounds(&output, "Playlists").is_none());
        assert!(text_bounds(&output, "Queue").is_some());
        assert_eq!(cover(), before);
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn scrolling_lyrics_reveals_a_working_follow_button_at_minimum_width() {
        let root = std::env::temp_dir().join(format!("woofer-follow-{}", std::process::id()));
        let (ctx, mut app) = panel_fixture(&root);
        let size = egui::vec2(760.0, 520.0);
        app.show_lyrics_panel = true;
        app.lyrics_uri = app.now_playing().map(|now| now.uri);
        app.lyrics = Loadable::Loaded(Some(sample_lyrics()));
        app.lyrics_following = true;
        let pos = egui::pos2(590.0, 230.0);
        for _ in 0..3 {
            frame_events_at_size(&ctx, &mut app, size, vec![egui::Event::PointerMoved(pos)]);
        }
        frame_events_at_size(
            &ctx,
            &mut app,
            size,
            vec![egui::Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0.0, -18.0),
                phase: egui::TouchPhase::Move,
                modifiers: egui::Modifiers::NONE,
            }],
        );
        assert!(!app.lyrics_following);
        let output = frame_events_at_size(&ctx, &mut app, size, Vec::new());
        let follow = text_bounds(&output, "Follow").expect("follow button");
        assert!(follow.bottom() < size.y && follow.right() < size.x);
        assert!(follow.top() > text_bounds(&output, "Lyrics").unwrap().bottom());
        let pos = follow.center();
        frame_events_at_size(&ctx, &mut app, size, vec![egui::Event::PointerMoved(pos)]);
        for pressed in [true, false] {
            frame_events_at_size(&ctx, &mut app, size, vec![pointer_button(pos, pressed)]);
        }
        assert!(app.lyrics_following);
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_collection_filter_stays_clickable_beside_the_lyrics_panel() {
        for (width, height) in [(760.0, 520.0), (1024.0, 680.0), (1280.0, 800.0)] {
            let root =
                std::env::temp_dir().join(format!("woofer-filter-{}-{width}", std::process::id()));
            let (ctx, mut app) = panel_fixture(&root);
            app.open(Page::Playlist("pl1".into()));
            app.show_lyrics_panel = true;
            let size = egui::vec2(width, height);
            for _ in 0..3 {
                frame_events_at_size(&ctx, &mut app, size, Vec::new());
            }
            let id = egui::Id::new(("collection-filter", "Late night focus"));
            let field = ctx
                .read_response(id)
                .expect("filter must remain visible")
                .rect;
            let buttons: Vec<_> = ctx
                .interactive_rects_last_pass()
                .into_iter()
                .filter(|rect| {
                    rect.height() == 44.0 && rect.top() > 100.0 && rect.left() < field.right()
                })
                .collect();
            assert!(!buttons.is_empty());
            assert!(
                buttons.iter().all(|rect| !rect.intersects(field)),
                "overlapping controls at {width}"
            );
            let pos = field.center();
            frame_events_at_size(&ctx, &mut app, size, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame_events_at_size(&ctx, &mut app, size, vec![pointer_button(pos, pressed)]);
            }
            assert!(ctx.memory(|memory| memory.has_focus(id)));
            frame_events_at_size(&ctx, &mut app, size, vec![egui::Event::Text("sun".into())]);
            assert_eq!(app.playlist_pages["pl1"].filter, "sun");
            app.backend.shutdown();
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn search_remains_usable_with_a_panel_at_the_minimum_window_size() {
        let size = egui::vec2(760.0, 520.0);
        for queue in [true, false] {
            let root = std::env::temp_dir().join(format!(
                "woofer-minimum-search-test-{}-{queue}",
                std::process::id()
            ));
            let (ctx, mut app) = panel_fixture(&root);
            app.settings.sidebar_visible = true;
            app.show_queue_panel = queue;
            app.show_lyrics_panel = !queue;
            app.lyrics_uri = app.now_playing().map(|now| now.uri);
            app.lyrics = Loadable::Loaded(Some(sample_lyrics()));
            for _ in 0..3 {
                frame_events_at_size(&ctx, &mut app, size, Vec::new());
            }
            let output = frame_events_at_size(&ctx, &mut app, size, Vec::new());
            let title =
                text_bounds(&output, "Scarborough Fair / Canticle").expect("playing record title");
            let panel_heading = text_bounds(&output, if queue { "Queue" } else { "Lyrics" })
                .expect("side panel heading must remain visible");
            let search_id = egui::Id::new("global-search");
            let search = ctx
                .read_response(search_id)
                .expect("search stays open")
                .rect;
            assert!(search.right() < panel_heading.left());
            assert!(search.bottom() < title.top());
            let pos = search.center();
            frame_events_at_size(&ctx, &mut app, size, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame_events_at_size(&ctx, &mut app, size, vec![pointer_button(pos, pressed)]);
            }
            frame_events_at_size(&ctx, &mut app, size, Vec::new());
            assert!(
                app.settings.sidebar_visible,
                "a folded sidebar keeps its preference"
            );
            assert_eq!(app.page(), &Page::Search);
            assert!(ctx.memory(|memory| memory.has_focus(search_id)));
            assert!(!app.search.focus_requested);
            assert_eq!(app.show_queue_panel, queue);
            assert_eq!(app.show_lyrics_panel, !queue);
            app.backend.shutdown();
            let _ = std::fs::remove_dir_all(root);
        }
    }

    #[test]
    fn settings_tabs_reach_every_group_at_minimum_width() {
        let root =
            std::env::temp_dir().join(format!("woofer-settings-tabs-{}", std::process::id()));
        let (ctx, mut app) = panel_fixture(&root);
        app.open(Page::Settings);
        let size = egui::vec2(760.0, 520.0);
        for (tab, control) in [
            ("Playback", "Playback on this computer"),
            ("Appearance", "Theme"),
            ("Equalizer", "Sound profile"),
            ("Lyrics", "Translate lyrics"),
            ("System", "About"),
            ("General", "Account"),
        ] {
            frame_events_at_size(&ctx, &mut app, size, vec![]);
            let before = frame_events_at_size(&ctx, &mut app, size, vec![]);
            let pos = text_bounds(&before, tab).expect("tab is visible").center();
            assert!(
                text_bounds(&before, control).is_none(),
                "{tab} was already showing"
            );
            frame_events_at_size(&ctx, &mut app, size, vec![egui::Event::PointerMoved(pos)]);
            for pressed in [true, false] {
                frame_events_at_size(&ctx, &mut app, size, vec![pointer_button(pos, pressed)]);
            }
            let after = frame_events_at_size(&ctx, &mut app, size, vec![]);
            assert!(
                text_bounds(&after, control).is_some(),
                "{tab} should reveal {control}"
            );
        }
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn home_shortcut_play_does_not_also_open_the_collection() {
        let root =
            std::env::temp_dir().join(format!("woofer-home-play-test-{}", std::process::id()));
        let ctx = egui::Context::default();
        let waker = crate::backend::Waker::default();
        waker.attach(&ctx);
        let mut app = App::new(
            &waker,
            AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            Settings::default(),
            AppOptions {
                media_controls: false,
                tray: false,
            },
        );
        app.attach(&ctx);
        populate(&mut app);

        fn home_frame(
            ctx: &egui::Context,
            app: &mut App,
            events: Vec<egui::Event>,
        ) -> egui::FullOutput {
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::vec2(760.0, 940.0),
                )),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| crate::ui::home::show(app, ui));
            output.textures_delta.clear();
            output
        }

        for _ in 0..3 {
            home_frame(&ctx, &mut app, Vec::new());
        }
        let output = home_frame(&ctx, &mut app, Vec::new());
        let label = text_bounds(&output, "Liked Songs").expect("liked shortcut must render");
        home_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(label.center())],
        );
        let play = ctx
            .interactive_rects_last_pass()
            .into_iter()
            .find(|rect| {
                rect.left() > label.right()
                    && rect.top() <= label.center().y
                    && rect.bottom() >= label.center().y
            })
            .expect("hovering the shortcut must expose a distinct play button")
            .center();
        home_frame(&ctx, &mut app, vec![egui::Event::PointerMoved(play)]);
        app.actions.clear();
        home_frame(&ctx, &mut app, vec![pointer_button(play, true)]);
        home_frame(&ctx, &mut app, vec![pointer_button(play, false)]);
        assert!(app.actions.iter().any(|action| matches!(action, Action::PlayContext { uri, .. } if uri.ends_with(":collection"))));
        assert!(
            !app.actions
                .iter()
                .any(|action| matches!(action, Action::Open(_)))
        );
        assert_eq!(app.page(), &Page::Home);
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn search_top_artist_play_does_not_open_the_artist() {
        let root =
            std::env::temp_dir().join(format!("woofer-artist-card-test-{}", std::process::id()));
        let ctx = egui::Context::default();
        let waker = crate::backend::Waker::default();
        waker.attach(&ctx);
        let mut app = App::new(
            &waker,
            AppDirs {
                config: root.join("config"),
                state: root.join("state"),
                cache: root.join("cache"),
            },
            Settings::default(),
            AppOptions {
                media_controls: false,
                tray: false,
            },
        );
        app.attach(&ctx);
        populate(&mut app);

        fn artist_frame(
            ctx: &egui::Context,
            app: &mut App,
            events: Vec<egui::Event>,
        ) -> crate::ui::widgets::CardResponse {
            let mut result = crate::ui::widgets::CardResponse::default();
            let mut output = ctx.run_ui(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(760.0, 520.0),
                    )),
                    events,
                    ..Default::default()
                },
                |ui| {
                    result = crate::ui::widgets::artist_search_result(
                        ui,
                        app,
                        None,
                        "A very long artist name",
                        "spotify:artist:a",
                    );
                },
            );
            output.textures_delta.clear();
            result
        }

        for _ in 0..3 {
            artist_frame(&ctx, &mut app, Vec::new());
        }
        let hit_areas = ctx.interactive_rects_last_pass();
        let play = hit_areas
            .iter()
            .find(|rect| (rect.size() - crate::ui::widgets::PLAY_PILL).length() < 0.1)
            .expect("artist play button must have its own hit area")
            .center();
        let open = hit_areas
            .iter()
            .find(|rect| rect.width() > 200.0)
            .expect("artist page must have its own hit area")
            .center();
        artist_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(play), pointer_button(play, true)],
        );
        let result = artist_frame(&ctx, &mut app, vec![pointer_button(play, false)]);
        assert!(result.play);
        assert!(!result.clicked);
        artist_frame(
            &ctx,
            &mut app,
            vec![egui::Event::PointerMoved(open), pointer_button(open, true)],
        );
        let result = artist_frame(&ctx, &mut app, vec![pointer_button(open, false)]);
        assert!(result.clicked);
        assert!(!result.play);
        // the shelf should fit four complete covers, with less than one point of rounding per cover.
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(880.0, 520.0),
            )),
            ..Default::default()
        };
        let mut output = ctx.run_ui(input, |ui| {
            let start = ui.cursor().min;
            crate::ui::widgets::card(ui, &mut app, None, "Bonobo", "Artist", true, Some("a"));
            let width = ui.min_rect().right() - start.x;
            let used = 4.0 * width + 3.0 * crate::ui::widgets::CARD_GAP;
            assert!((0.0..4.0).contains(&(880.0 - used)));
        });
        output.textures_delta.clear();
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    /// a slider answers on press, before any movement, follows a held
    /// press, and a plain click commits and clears the held value.
    #[test]
    fn slider_responds_on_press_and_commits_without_movement() {
        use crate::ui::widgets::{SliderEvent, SliderKind, slider};
        let ctx = egui::Context::default();
        let id = egui::Id::new("press-slider");
        let size = egui::vec2(300.0, 100.0);
        let origin = std::cell::Cell::new(egui::Pos2::ZERO);
        let frame = |events| {
            let mut event = SliderEvent::None;
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size)),
                events,
                ..Default::default()
            };
            let mut output = ctx.run_ui(input, |ui| {
                origin.set(ui.cursor().min);
                event = slider(
                    ui,
                    &crate::theme::Palette::dark(),
                    id,
                    0.2,
                    100.0,
                    SliderKind::Seek { live: true },
                );
            });
            output.textures_delta.clear();
            event
        };
        frame(Vec::new());
        // the slider is 100 wide and 20 high, laid out at the cursor.
        let pos = egui::pos2(origin.get().x + 75.0, origin.get().y + 8.0);
        let pressed = frame(vec![
            egui::Event::PointerMoved(pos),
            pointer_button(pos, true),
        ]);
        assert!(
            matches!(pressed, SliderEvent::Dragging(v) if (v - 0.75).abs() < 0.001),
            "the press previews without any mouse movement"
        );
        let released = frame(vec![pointer_button(pos, false)]);
        assert!(matches!(released, SliderEvent::Committed(v) if (v - 0.75).abs() < 0.001));
        assert!(ctx.data(|data| data.get_temp::<f32>(id)).is_none());
        // a quick click can arrive entirely within one frame.
        let clicked = frame(vec![pointer_button(pos, true), pointer_button(pos, false)]);
        assert!(matches!(clicked, SliderEvent::Committed(v) if (v - 0.75).abs() < 0.001));
    }

    /// Every page, panel, and dialog lays out without panicking.
    #[test]
    fn every_surface_renders_headless() {
        let root = std::env::temp_dir().join(format!("woofer-render-test-{}", std::process::id()));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let ctx = egui::Context::default();
        let waker = crate::backend::Waker::default();
        waker.attach(&ctx);
        let mut app = App::new(
            &waker,
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                tray: false,
            },
        );
        app.attach(&ctx);
        populate(&mut app);

        let pages = [
            Page::Home,
            Page::TopSongs,
            Page::Search,
            Page::LikedSongs,
            Page::Library,
            Page::Albums,
            Page::Artists,
            Page::Podcasts,
            Page::Episodes,
            Page::Playlist("pl1".into()),
            Page::Playlist("missing".into()),
            Page::Album("alb0".into()),
            Page::Artist("art0".into()),
            Page::Show("sh0".into()),
            Page::Queue,
            Page::Settings,
            Page::Plugins,
        ];
        for page in pages {
            app.open(page.clone());
            for _ in 0..3 {
                frame(&ctx, &mut app);
            }
            assert_eq!(app.page(), &page);
        }
        app.settings.sidebar_visible = false;
        frame(&ctx, &mut app);
        app.settings.sidebar_visible = true;
        app.show_queue_panel = true;
        app.show_devices = true;
        frame(&ctx, &mut app);
        // The lyrics panel, with both toggles on; Romanization finds
        // nothing to rewrite in the English sample and quietly shows it.
        app.show_queue_panel = false;
        app.show_lyrics_panel = true;
        app.lyrics_uri = app.now_playing().map(|now| now.uri);
        app.lyrics = Loadable::Loaded(Some(sample_lyrics()));
        app.adopt_translation(sample_translation());
        app.settings.lyrics_romanize = true;
        app.settings.lyrics_show_translation = true;
        frame(&ctx, &mut app);
        app.show_lyrics_panel = false;
        for dialog in [
            Dialog::Shortcuts,
            Dialog::Update,
            Dialog::CreatePlaylist {
                name: "x".into(),
                public: true,
                add_uris: vec![],
            },
            Dialog::EditPlaylist {
                id: "pl1".into(),
                name: "x".into(),
                description: String::new(),
                public: false,
            },
            Dialog::ConfirmDeletePlaylist {
                id: "pl1".into(),
                name: "x".into(),
                owned: true,
            },
            Dialog::ConfirmInstall {
                name: "Translate".into(),
                publisher: "kreatzzz".into(),
                version: "1.0.0".into(),
                domains: vec!["clients5.google.com".into(), "api.lingva.ml".into()],
                wasm_url: "https://usewoofer.com/plugins/translate.wasm".into(),
                sha256: "a".repeat(64),
            },
        ] {
            app.dialog = Some(dialog);
            frame(&ctx, &mut app);
        }
        #[cfg(feature = "demo")]
        for stage in ["update", "updating", "update-failed", "update-brew"] {
            apply_flags(&mut app, None, Some(stage));
            frame(&ctx, &mut app);
            assert!(matches!(app.dialog, Some(Dialog::Update)));
        }
        app.dialog = None;
        app.settings.theme = crate::settings::ThemeChoice::Light;
        app.actions.push(Action::SettingsChanged);
        app.open(Page::Home);
        for _ in 0..3 {
            frame(&ctx, &mut app);
        }
        assert!(!app.palette.dark);
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    /// A drag in flight renders, and releasing it over an owned playlist
    /// row lands in the same add-to-playlist plumbing the row menu uses.
    #[test]
    fn dropping_a_song_on_a_sidebar_playlist_adds_it() {
        let root = std::env::temp_dir().join(format!("woofer-drag-test-{}", std::process::id()));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let ctx = egui::Context::default();
        let waker = crate::backend::Waker::default();
        waker.attach(&ctx);
        let mut app = App::new(
            &waker,
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                tray: false,
            },
        );
        app.attach(&ctx);
        populate(&mut app);
        app.open(Page::Playlist("pl1".into()));
        for _ in 0..3 {
            frame(&ctx, &mut app);
        }

        // Sweep a held track down the sidebar; somewhere along the sweep
        // the pointer crosses an owned playlist row, and releasing there
        // must mark the playlist edit busy through the existing plumbing.
        // Where exactly the rows sit depends on the loaded fonts, so the
        // sweep does not hardcode a row position.
        let mut dropped = false;
        for step in 0..40 {
            let pos = egui::pos2(120.0, 120.0 + step as f32 * 15.0);
            egui::DragAndDrop::set_payload(
                &ctx,
                DragTrack {
                    uri: "spotify:track:trk0".into(),
                    title: "Fragments".into(),
                    image: None,
                    from: None,
                },
            );
            // the library is closed; carrying a song to the edge opens it.
            let edge = egui::pos2(8.0, pos.y);
            frame_events(&ctx, &mut app, vec![egui::Event::PointerMoved(edge)]);
            frame_events(&ctx, &mut app, vec![egui::Event::PointerMoved(pos)]);
            assert!(!app.settings.sidebar_visible);
            frame_events(
                &ctx,
                &mut app,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            assert!(!egui::DragAndDrop::has_any_payload(&ctx));
            if app.playlist_busy {
                dropped = true;
                break;
            }
        }
        assert!(dropped, "no sweep position landed on an owned playlist row");
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    /// Pins are pins: dropping a pinned row at the top of the block
    /// reorders the pins themselves, and the rest of the shelf stays in
    /// its automatic order.
    #[test]
    fn dragging_within_the_pinned_block_reorders_it() {
        let root = std::env::temp_dir().join(format!("woofer-reorder-test-{}", std::process::id()));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let ctx = egui::Context::default();
        let waker = crate::backend::Waker::default();
        waker.attach(&ctx);
        let mut app = App::new(
            &waker,
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                tray: false,
            },
        );
        app.attach(&ctx);
        populate(&mut app);
        app.settings.sidebar_visible = true;
        app.settings.pinned_contexts =
            vec!["spotify:playlist:pl2".into(), "spotify:playlist:pl4".into()];
        for _ in 0..3 {
            frame(&ctx, &mut app);
        }

        // Sweep from the top: the first slot inside the list drops the
        // dragged row right under Liked Songs. Where the list begins
        // depends on the loaded fonts, so the sweep does not hardcode it.
        let mut dropped = false;
        for step in 0..40 {
            let pos = egui::pos2(120.0, 100.0 + step as f32 * 10.0);
            egui::DragAndDrop::set_payload(
                &ctx,
                DragEntry {
                    uri: "spotify:playlist:pl4".into(),
                    title: "Release Radar".into(),
                    image: None,
                },
            );
            frame_events(&ctx, &mut app, vec![egui::Event::PointerMoved(pos)]);
            frame_events(
                &ctx,
                &mut app,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            egui::DragAndDrop::clear_payload(&ctx);
            if app.settings.pinned_contexts.first().map(String::as_str)
                == Some("spotify:playlist:pl4")
            {
                dropped = true;
                break;
            }
        }
        assert!(dropped, "no sweep position landed in the pinned block");
        assert_eq!(
            app.settings.pinned_contexts,
            vec![
                "spotify:playlist:pl4".to_string(),
                "spotify:playlist:pl2".to_string(),
            ],
        );
        assert!(app.settings.sidebar_order.is_empty());
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    /// A drop between two unpinned playlists creates the custom order too:
    /// nothing was pinned, so the snapshot is simply the shelf as shown
    /// with the moved row in its new place.
    #[test]
    fn dropping_between_unpinned_playlists_creates_the_custom_order() {
        let root =
            std::env::temp_dir().join(format!("woofer-unpinned-test-{}", std::process::id()));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let ctx = egui::Context::default();
        let waker = crate::backend::Waker::default();
        waker.attach(&ctx);
        let mut app = App::new(
            &waker,
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                tray: false,
            },
        );
        app.attach(&ctx);
        populate(&mut app);
        app.settings.sidebar_visible = true;
        assert!(app.settings.pinned_contexts.is_empty());
        assert!(app.settings.sidebar_order.is_empty());
        for _ in 0..3 {
            frame(&ctx, &mut app);
        }

        // Sweep from the top; the first slot inside the list is the one
        // right under Liked Songs, between what were the first two
        // unpinned playlists.
        let mut dropped = false;
        for step in 0..40 {
            let pos = egui::pos2(120.0, 100.0 + step as f32 * 10.0);
            egui::DragAndDrop::set_payload(
                &ctx,
                DragEntry {
                    uri: "spotify:playlist:pl4".into(),
                    title: "Release Radar".into(),
                    image: None,
                },
            );
            frame_events(&ctx, &mut app, vec![egui::Event::PointerMoved(pos)]);
            frame_events(
                &ctx,
                &mut app,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            egui::DragAndDrop::clear_payload(&ctx);
            if !app.settings.sidebar_order.is_empty() {
                dropped = true;
                break;
            }
        }
        assert!(dropped, "no sweep position landed below Liked Songs");
        let expected: Vec<String> = std::iter::once(4)
            .chain((0..PLAYLISTS.len()).filter(|index| *index != 4))
            .map(|index| format!("spotify:playlist:pl{index}"))
            .collect();
        assert_eq!(app.settings.sidebar_order, expected);
        assert!(app.settings.pinned_contexts.is_empty());
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    /// Dragging a row within an owned playlist's table moves it through
    /// the same MoveInPlaylist action the menu's move items use: the slot
    /// is Spotify's insert-before, which the handler mirrors locally
    /// before asking the server.
    #[test]
    fn dragging_a_row_within_a_playlist_reorders_it() {
        let root = std::env::temp_dir().join(format!("woofer-move-test-{}", std::process::id()));
        let dirs = AppDirs {
            config: root.join("config"),
            state: root.join("state"),
            cache: root.join("cache"),
        };
        let ctx = egui::Context::default();
        let waker = crate::backend::Waker::default();
        waker.attach(&ctx);
        let mut app = App::new(
            &waker,
            dirs,
            Settings::default(),
            AppOptions {
                media_controls: false,
                tray: false,
            },
        );
        app.attach(&ctx);
        populate(&mut app);
        app.open(Page::Playlist("pl1".into()));
        for _ in 0..3 {
            frame(&ctx, &mut app);
        }
        let order = |app: &App| -> Vec<String> {
            app.playlist_pages["pl1"]
                .items
                .items
                .iter()
                .filter_map(|item| item.playable().map(|playable| playable.uri().to_string()))
                .collect()
        };
        let original = order(&app);
        let from = 5usize;
        let held = |from: usize, uri: &str| DragTrack {
            uri: uri.to_string(),
            title: "Closer".into(),
            image: None,
            from: Some(("pl1".into(), from as u32)),
        };

        // Sweep the held row down the page; above the table nothing
        // bites, and the first slot inside it lands the row above its old
        // place. Where the table begins depends on the loaded fonts, so
        // the sweep does not hardcode it.
        let mut landed = None;
        for step in 0..45 {
            let pos = egui::pos2(700.0, 120.0 + step as f32 * 15.0);
            egui::DragAndDrop::set_payload(&ctx, held(from, &original[from]));
            frame_events(&ctx, &mut app, vec![egui::Event::PointerMoved(pos)]);
            frame_events(
                &ctx,
                &mut app,
                vec![egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            egui::DragAndDrop::clear_payload(&ctx);
            if app.playlist_busy {
                landed = Some(pos);
                break;
            }
        }
        let landed = landed.expect("no sweep position landed inside the table");
        let drop_at = |ctx: &egui::Context, app: &mut App, payload: DragTrack| {
            egui::DragAndDrop::set_payload(ctx, payload);
            frame_events(ctx, app, vec![egui::Event::PointerMoved(landed)]);
            frame_events(
                ctx,
                app,
                vec![egui::Event::PointerButton {
                    pos: landed,
                    button: egui::PointerButton::Primary,
                    pressed: false,
                    modifiers: egui::Modifiers::NONE,
                }],
            );
            egui::DragAndDrop::clear_payload(ctx);
        };
        // The handler mirrored the move locally: the dragged row moved
        // up, everything else kept its order.
        let now = order(&app);
        let to = now
            .iter()
            .position(|uri| *uri == original[from])
            .expect("the dragged row vanished");
        assert!(to < from, "the row should have moved up, not to {to}");
        let mut expected = original.clone();
        let moved = expected.remove(from);
        expected.insert(to, moved);
        assert_eq!(now, expected);

        // Dropping the row on the same slot again moves nothing: the slot
        // is insert-before, so a row's own edges are a no-op. A slot sent
        // one row out would move it here.
        app.playlist_busy = false;
        drop_at(&ctx, &mut app, held(to, &expected[to]));
        assert!(!app.playlist_busy, "a row dropped on its own slot moved");
        assert_eq!(order(&app), expected);

        // A sorted view refuses the move: positions on screen no longer
        // match the server's.
        app.table_sorts.insert(
            Page::Playlist("pl1".into()),
            TableSort {
                column: SortColumn::Title,
                ascending: true,
            },
        );
        frame(&ctx, &mut app);
        drop_at(&ctx, &mut app, held(to, &expected[to]));
        assert!(!app.playlist_busy, "a sorted view accepted a move");
        assert_eq!(order(&app), expected);
        app.backend.shutdown();
        let _ = std::fs::remove_dir_all(root);
    }

    /// The custom order is a setting like any other: it survives the trip
    /// through the settings file, and older files without it stay in the
    /// automatic order.
    #[test]
    fn custom_sidebar_order_round_trips_through_settings() {
        let settings = Settings {
            sidebar_order: vec![
                "spotify:playlist:pl4".to_string(),
                "spotify:playlist:pl0".to_string(),
            ],
            ..Settings::default()
        };
        let json = serde_json::to_string(&settings).unwrap();
        let restored: Settings = serde_json::from_str(&json).unwrap();
        assert_eq!(restored.sidebar_order, settings.sidebar_order);
        let older: Settings = serde_json::from_str("{}").unwrap();
        assert!(older.sidebar_order.is_empty());
    }
}
