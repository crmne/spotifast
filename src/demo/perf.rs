//! Timings of whole frames and bulk edits on a large account. They assert
//! nothing about speed, so they are ignored; run them with
//!
//!   cargo test --release --lib demo::perf -- --ignored --nocapture --test-threads 1

use super::*;
use crate::app::AppOptions;
use crate::model::{SortColumn, TableSort};
use crate::paths::AppDirs;
use crate::settings::{LibrarySort, Settings};
use std::hint::black_box;
use std::time::{Duration, Instant};

const SONGS: usize = 10_000;
const PLAYLISTS_HELD: usize = 2_000;

/// Makes `playlists` the whole library, in this order.
fn list_playlists(app: &mut App, playlists: Vec<Playlist>) {
    app.rootlist.clear();
    app.rootlist.extend(
        playlists
            .iter()
            .map(|playlist| crate::player::RootlistEntry::Playlist(playlist.uri.clone())),
    );
    if let Some(listed) = app.library.playlists.get_mut() {
        *listed = playlists;
    }
}

/// A cover to draw in place of the demo's, which are on the network.
fn cover() -> Vec<u8> {
    let picture = image::RgbImage::from_fn(300, 300, |x, y| {
        image::Rgb([(x % 256) as u8, (y % 256) as u8, ((x + y) % 256) as u8])
    });
    let mut bytes = std::io::Cursor::new(Vec::new());
    picture
        .write_to(&mut bytes, image::ImageFormat::Png)
        .unwrap();
    bytes.into_inner()
}

fn big_app(name: &str) -> (egui::Context, App) {
    let root = std::env::temp_dir().join(format!("spotifast-perf-{name}-{}", std::process::id()));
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
            restore_sign_in: false,
            tray: false,
            autostart: false,
        },
    );
    app.backend.art().stand_in(cover());
    app.attach(&ctx);
    populate(&mut app);
    app.reveal_theme_changes = false;

    let playlists: Vec<Playlist> = (0..PLAYLISTS_HELD).map(playlist).collect();
    list_playlists(&mut app, playlists.clone());

    let mut liked = PagedList::default();
    liked.absorb(
        0,
        page(
            (0..SONGS)
                .map(|index| SavedTrack {
                    added_at: Some("2026-08-24T05:00:00Z".into()),
                    track: track(index),
                })
                .collect(),
        ),
    );
    app.library.liked = liked;
    let mut held = PlaylistPage {
        playlist: Loadable::Loaded(playlists[3].clone()),
        ..PlaylistPage::default()
    };
    held.items.absorb(
        0,
        page(
            (0..SONGS)
                .map(|index| PlaylistItem {
                    added_at: Some("2026-08-24T05:00:00Z".into()),
                    is_local: false,
                    added_by: None,
                    item: Some(PlayableItem::Track(track(index))),
                    track: None,
                })
                .collect(),
        ),
    );
    app.playlist_pages.insert("pl3".into(), held);
    (ctx, app)
}

fn frame(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) -> Duration {
    let started = Instant::now();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1280.0, 800.0),
            )),
            events,
            ..Default::default()
        },
        |ui| app.frame_ui(ui),
    );
    let took = started.elapsed();
    output.textures_delta.clear();
    black_box(output);
    took
}

fn report(name: &str, mut times: Vec<Duration>) {
    times.sort();
    println!(
        "PERF {name:<34} median {:>12.3?}  min {:>12.3?}",
        times[times.len() / 2],
        times[0]
    );
}

fn frames(name: &str, ctx: &egui::Context, app: &mut App) {
    for _ in 0..5 {
        frame(ctx, app, vec![]);
    }
    report(name, (0..60).map(|_| frame(ctx, app, vec![])).collect());
}

fn select_all() -> Vec<egui::Event> {
    vec![egui::Event::Key {
        key: egui::Key::A,
        physical_key: None,
        pressed: true,
        repeat: false,
        modifiers: egui::Modifiers::COMMAND,
    }]
}

#[test]
#[ignore = "a benchmark"]
fn frame_times() {
    let (ctx, mut app) = big_app("frames");
    app.open(Page::Home);
    frames("frame: home", &ctx, &mut app);
    app.open(Page::LikedSongs);
    frames("frame: liked songs", &ctx, &mut app);
    frame(&ctx, &mut app, select_all());
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.picked_rows(&Page::LikedSongs).unwrap().len(), SONGS);
    frames("frame: liked songs, all selected", &ctx, &mut app);
    let list = Page::Playlist("pl3".into());
    app.open(list.clone());
    frames("frame: playlist", &ctx, &mut app);
    frame(&ctx, &mut app, select_all());
    frame(&ctx, &mut app, vec![]);
    assert_eq!(app.picked_rows(&list).unwrap().len(), SONGS);
    frames("frame: playlist, all selected", &ctx, &mut app);
    app.open(Page::Home);
    app.settings.library_sort = std::collections::BTreeMap::new();
    let items = vec![PlayableItem::Track(track(0))];
    let mut query = String::new();
    let mut times = Vec::new();
    for _ in 0..40 {
        let started = Instant::now();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            crate::ui::widgets::playlist_picker(ui, &mut app, &items, &mut query, None);
        });
        times.push(started.elapsed());
        output.textures_delta.clear();
    }
    report("frame: playlist picker alone", times);
}

/// Which part of a frame grows with the account.
#[test]
#[ignore = "a benchmark"]
fn frame_parts() {
    for held in [10, 500, PLAYLISTS_HELD, 4 * PLAYLISTS_HELD] {
        let (ctx, mut app) = big_app("parts");
        let playlists: Vec<Playlist> = (0..held).map(playlist).collect();
        list_playlists(&mut app, playlists);
        app.open(Page::Playlist("pl3".into()));
        frames(&format!("part: library of {held}"), &ctx, &mut app);
        for sort in [LibrarySort::Name, LibrarySort::RecentlyPlayed] {
            app.settings
                .library_sort
                .insert(crate::settings::LibraryShelf::Playlists, sort);
            frames(
                &format!("part: library of {held}, {sort:?}"),
                &ctx,
                &mut app,
            );
        }
    }
    for songs in [50, 1_000, SONGS] {
        let (ctx, mut app) = big_app("songs");
        list_playlists(&mut app, vec![playlist(3)]);
        app.rootlist.clear();
        app.library.liked.items.truncate(songs);
        app.library.liked.total = Some(songs as u32);
        app.open(Page::LikedSongs);
        frames(&format!("part: {songs} liked songs"), &ctx, &mut app);
    }
}

fn timed(name: &str, runs: usize, mut prepare: impl FnMut() -> (egui::Context, App, Action)) {
    let times = (0..runs)
        .map(|_| {
            let (ctx, mut app, action) = prepare();
            let started = Instant::now();
            app.apply(action, &ctx);
            started.elapsed()
        })
        .collect();
    report(name, times);
}

#[test]
#[ignore = "a benchmark"]
fn bulk_edits() {
    let uris = |step: usize| -> Vec<String> {
        (0..SONGS)
            .step_by(step)
            .map(|index| track(index).uri)
            .collect()
    };
    timed("edit: remove 5000 of 10000 rows", 3, || {
        let (ctx, app) = big_app("remove");
        let action = Action::RemoveFromPlaylist {
            playlist_id: "pl3".into(),
            uris: uris(2),
            positions: (0..SONGS as u32).step_by(2).collect(),
        };
        (ctx, app, action)
    });
    timed("edit: same, list has a repeat", 3, || {
        let (ctx, mut app) = big_app("remove-repeat");
        let rows = &mut app.playlist_pages.get_mut("pl3").unwrap().items.items;
        rows[SONGS - 1] = rows[SONGS - 2].clone();
        let action = Action::RemoveFromPlaylist {
            playlist_id: "pl3".into(),
            uris: uris(2),
            positions: (0..SONGS as u32).step_by(2).collect(),
        };
        (ctx, app, action)
    });
    timed("edit: unlike 5000 of 10000", 3, || {
        let (ctx, app) = big_app("unlike");
        let action = Action::SetSavedMany {
            uris: uris(2),
            saved: false,
        };
        (ctx, app, action)
    });
    timed("edit: queue 10000 songs", 1, || {
        let (ctx, app) = big_app("queue");
        let songs = (0..SONGS)
            .map(|index| (track(index).uri, "x".into()))
            .collect();
        (ctx, app, Action::QueueMany { songs })
    });
    timed("edit: queue 10000 liked songs", 1, || {
        // Liked Songs alone holds their details.
        let (ctx, mut app) = big_app("queue-liked");
        app.playlist_pages.clear();
        let songs = (0..SONGS)
            .map(|index| (track(index).uri, "x".into()))
            .collect();
        (ctx, app, Action::QueueMany { songs })
    });
    timed("edit: play 10000 songs next", 1, || {
        let (ctx, mut app) = big_app("play-next");
        app.local.track = Some(crate::player::LocalTrack {
            uri: track(0).uri,
            ..Default::default()
        });
        app.local.playback = crate::player::Playback::Playing;
        assert!(app.queue_locally_reorderable());
        let items = (0..SONGS)
            .map(|index| PlayableItem::Track(track(index)))
            .collect();
        (ctx, app, Action::PlayNext { items })
    });
    timed("edit: paste 10000 copied songs", 1, || {
        let (ctx, mut app) = big_app("paste");
        // An empty playlist, since songs it already holds open a question
        // in place of being added.
        let empty = &mut app.playlist_pages.get_mut("pl3").unwrap().items;
        *empty = PagedList::default();
        empty.absorb(0, page(Vec::new()));
        let songs: Vec<_> = (0..SONGS)
            .map(|index| PlayableItem::Track(track(index)))
            .collect();
        assert_eq!(
            app.local_playlist_duplicates("pl3", &songs),
            Some(Vec::new())
        );
        app.apply(Action::CopySongs(songs), &ctx);
        let text = uris(1).join("\n");
        let action = Action::PasteSongs {
            playlist_id: "pl3".into(),
            text,
        };
        (ctx, app, action)
    });
}

/// What one step costs that waits on a large list: the first frame after it.
#[test]
#[ignore = "a benchmark"]
fn single_steps() {
    let first = |name: &str, step: &mut dyn FnMut(&egui::Context, &mut App, usize)| {
        let (ctx, mut app) = big_app("steps");
        app.open(Page::LikedSongs);
        for _ in 0..5 {
            frame(&ctx, &mut app, vec![]);
        }
        let times = (0..12)
            .map(|turn| {
                let started = Instant::now();
                step(&ctx, &mut app, turn);
                frame(&ctx, &mut app, vec![]);
                started.elapsed()
            })
            .collect();
        report(&format!("step: {name}"), times);
    };
    first("type in the filter", &mut |ctx, _, turn| {
        let text = ["t", "ti", "tid", "o"][turn % 4];
        ctx.data_mut(|data| {
            data.insert_temp(egui::Id::unique("liked-filter"), text.to_string());
        });
    });
    for column in [SortColumn::Title, SortColumn::Added] {
        first(&format!("sort by {column:?}"), &mut |_, app, turn| {
            app.table_sorts.insert(
                Page::LikedSongs,
                TableSort {
                    column,
                    ascending: turn % 2 == 0,
                },
            );
        });
    }
    // A fresh app each time: rows, their order and the page are all kept
    // once a playlist has been shown.
    let opened = (0..5)
        .map(|_| {
            let (ctx, mut app) = big_app("steps");
            app.open(Page::LikedSongs);
            for _ in 0..5 {
                frame(&ctx, &mut app, vec![]);
            }
            let started = Instant::now();
            app.open(Page::Playlist("pl3".into()));
            frame(&ctx, &mut app, vec![]);
            started.elapsed()
        })
        .collect();
    report("step: open a playlist cold", opened);
    first("like one song", &mut |ctx, app, turn| {
        // Liked Songs already holds every song below `SONGS`.
        let song = track(SONGS + turn);
        let uri = song.uri.clone();
        app.track_cache.insert(format!("trk{}", SONGS + turn), song);
        assert_ne!(app.is_saved(&uri), Some(true));
        let held = app.library.liked.items.len();
        app.apply(Action::ToggleSaved(uri), ctx);
        assert_eq!(app.library.liked.items.len(), held + 1);
    });
    first("go home and back", &mut |_, app, turn| {
        app.open(if turn % 2 == 0 {
            Page::Home
        } else {
            Page::LikedSongs
        });
    });
    let (ctx, mut app) = big_app("queue");
    app.queue = Loadable::Loaded(crate::api::models::Queue {
        currently_playing: Some(PlayableItem::Track(track(0))),
        queue: (1..SONGS)
            .map(|index| PlayableItem::Track(track(index)))
            .collect(),
    });
    app.open(Page::Home);
    app.show_queue_panel = true;
    frames("frame: queue of 10000 open", &ctx, &mut app);
    app.open(Page::Search);
    frames("frame: search page", &ctx, &mut app);
    app.show_queue_panel = false;
    app.open(Page::Artist("art0".into()));
    frames("frame: artist page", &ctx, &mut app);
    app.open(Page::Album("alb0".into()));
    frames("frame: album page", &ctx, &mut app);
    app.open(Page::Settings);
    frames("frame: settings page", &ctx, &mut app);
}

/// What a start reads from the desktop before its first window. Each is read
/// once per process, so each has one time.
#[test]
#[ignore = "a benchmark"]
fn startup_reads() {
    // Another benchmark in this process may have read them already.
    const FRESH: &str = "SPOTIFAST_PERF_FRESH_PROCESS";
    if std::env::var_os(FRESH).is_none() {
        let status = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["demo::perf::startup_reads", "--exact"])
            .args(["--ignored", "--nocapture"])
            .env(FRESH, "1")
            .status()
            .unwrap();
        assert!(status.success());
        return;
    }
    let once = |name: &str, read: &mut dyn FnMut()| {
        let started = Instant::now();
        read();
        report(&format!("start: {name}"), vec![started.elapsed()]);
    };
    once("text rendering", &mut || {
        black_box(fastframe_text::detect());
    });
    once("fallback fonts", &mut || {
        black_box(fastframe_fonts::system::fallbacks());
    });
    once("playlist face", &mut || {
        black_box(crate::system_fonts::pledit_face());
    });
    once("kept update", &mut || {
        black_box(crate::updates::install_kept(false, None, Vec::new()));
    });
}
