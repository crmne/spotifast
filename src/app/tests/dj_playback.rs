//! Spotify DJ on Soloist and on other Spotify devices: how it starts, where
//! it is refused, what shows while it speaks and what it leaves behind.

use super::*;
use crate::soloist::{Failure, Status, Update};

const DJ_PLAYLIST: &str = crate::dj::CONTEXT_URI;
const DJ_SESSION: &str = "hm://lexicon-session-provider/session/abc";
const OTHER: &str = "spotify:playlist:1234567890123456789012";
const LINE: &str = "spotify:media:4uLU6hMCjMI75M1A2tKUQC";
const DJ_BUTTON: &str = "DJ: play something else";
const REFUSED: &str = "DJ needs Soloist 2.1.1.13 or later, or another Spotify device";

fn dj_line(uri: &str) -> PlayableItem {
    PlayableItem::Track(crate::api::models::Track {
        uri: uri.into(),
        name: "DJ".into(),
        duration_ms: 3_200,
        ..Default::default()
    })
}

/// The Web API's report of `item` playing from `context` on `device`.
fn plays(device: Option<&str>, context: &str, item: Option<PlayableItem>) -> RemoteSnapshot {
    RemoteSnapshot {
        state: PlaybackState {
            device: Some(Device {
                id: device.map(str::to_string),
                name: "Kitchen".into(),
                ..Default::default()
            }),
            context: Some(crate::api::models::Context {
                uri: context.into(),
                ..Default::default()
            }),
            item,
            progress_ms: Some(1_200),
            is_playing: true,
            ..Default::default()
        },
        received_at: Instant::now(),
    }
}

/// The Connect push of a `device` playing DJ.
fn push(device: &str, track: &str, can_jump: bool, rows: &[&str]) -> crate::player::DjView {
    crate::player::DjView {
        device: device.into(),
        track: track.into(),
        can_jump,
        rows: rows.iter().map(|uri| uri.to_string()).collect(),
    }
}

/// "speaker" playing `item` from `context`, with one song queued by hand and
/// two rows of the context after it.
fn on_a_speaker(context: &str, item: PlayableItem, can_jump: bool) -> App {
    let mut app = headless_app();
    app.backend.set_offline(true);
    let now = item.uri().to_string();
    app.manual_queue = vec!["spotify:track:a".into()];
    app.queue = Loadable::Loaded(Queue {
        currently_playing: Some(item.clone()),
        queue: vec![
            queued_song("spotify:track:a"),
            dj_line("spotify:media:b"),
            queued_song("spotify:track:b"),
        ],
    });
    app.remote = Some(plays(Some("speaker"), context, Some(item)));
    app.remote_dj = crate::dj::is_dj_context(context).then(|| {
        push(
            "speaker",
            &now,
            can_jump,
            &["spotify:media:b", "spotify:track:b"],
        )
    });
    app.refresh_frame_now();
    app
}

/// Soloist `version`, chosen and ready.
fn on_soloist_version(name: &str, version: &str) -> (egui::Context, App) {
    let (ctx, mut app) = listening_on_soloist(name);
    app.soloist_status = ready(version);
    app.selected_device = Some("own".into());
    app.toasts.clear();
    app.backend.take_remote_play_requests();
    app.backend.take_transfer_requests();
    (ctx, app)
}

fn ready(version: &str) -> Status {
    Status::Ready {
        name: "owned".into(),
        version: version.into(),
        expires: u64::MAX,
    }
}

fn start_dj() -> Action {
    Action::PlayContext {
        uri: DJ_PLAYLIST.into(),
        offset_uri: None,
        offset_index: None,
    }
}

fn dj_page() -> Page {
    Page::Playlist(DJ_PLAYLIST.rsplit(':').next().unwrap().to_owned())
}

fn know_the_dj(app: &mut App) {
    let image = |url: &str, width| Image {
        url: url.into(),
        width: Some(width),
        height: Some(width),
    };
    app.home.made_for_you = Loadable::Loaded(vec![Playlist {
        id: "37i9dQZF1EYkqdzj48dyYq".into(),
        uri: DJ_PLAYLIST.into(),
        name: "DJ".into(),
        images: vec![
            image("https://i.scdn.co/image/dj-large", 640),
            image("https://i.scdn.co/image/dj-small", 64),
        ],
        ..Default::default()
    }]);
}

fn loads(app: &App) -> Vec<crate::player::LoadSpec> {
    app.backend
        .take_player_commands()
        .into_iter()
        .filter_map(|command| match command {
            PlayerCommand::Load(load) => Some(load),
            _ => None,
        })
        .collect()
}

fn was_refused(app: &App) -> bool {
    app.toasts.iter().any(|toast| toast.message == REFUSED)
}

/// Nothing shows of a DJ start that came to nothing.
fn assert_no_dj_left(app: &App, case: &str) {
    assert!(!app.dj_playing(), "{case}");
    assert!(app.dj_start.is_none(), "{case}");
    assert!(app.queued_play.is_none(), "{case}");
    assert!(app.assumed_context.is_none(), "{case}");
    assert!(app.queue_start_pending.is_none(), "{case}");
    assert!(!app.any_play_pending(), "{case}");
}

fn draw(
    ctx: &egui::Context,
    app: &mut App,
    size: [f32; 2],
    events: Vec<egui::Event>,
    view: fn(&mut App, &mut egui::Ui),
) -> egui::FullOutput {
    app.refresh_frame_now();
    let mut output = ctx.run_ui(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, size.into())),
            events,
            ..Default::default()
        },
        |ui| view(app, ui),
    );
    output.textures_delta.clear();
    output
}

fn drawn_texts(output: &egui::FullOutput) -> Vec<String> {
    fn texts(shape: &egui::epaint::Shape, out: &mut Vec<String>) {
        match shape {
            egui::epaint::Shape::Text(text) => out.push(text.galley.job.text.clone()),
            egui::epaint::Shape::Vec(shapes) => shapes.iter().for_each(|shape| texts(shape, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    for shape in &output.shapes {
        texts(&shape.shape, &mut out);
    }
    out
}

struct Control {
    name: String,
    rect: egui::Rect,
    enabled: bool,
}

/// The player bar's named controls in a window of `width`, after `events`.
fn bar(ctx: &egui::Context, app: &mut App, width: f32, events: Vec<egui::Event>) -> Vec<Control> {
    ctx.enable_accesskit();
    let size = [width, 800.0];
    draw(ctx, app, size, Vec::new(), crate::ui::player_bar::show);
    let output = draw(ctx, app, size, events, crate::ui::player_bar::show);
    output
        .platform_output
        .accesskit_update
        .expect("the bar's accessibility tree")
        .nodes
        .iter()
        .filter_map(|(_, node)| {
            let bounds = node.bounds()?;
            Some(Control {
                name: node.label()?.to_string(),
                rect: egui::Rect::from_min_max(
                    egui::pos2(bounds.x0 as f32, bounds.y0 as f32),
                    egui::pos2(bounds.x1 as f32, bounds.y1 as f32),
                ),
                enabled: !node.is_disabled(),
            })
        })
        .collect()
}

fn control<'a>(controls: &'a [Control], name: &str) -> Option<&'a Control> {
    controls.iter().find(|control| control.name == name)
}

fn click(pos: egui::Pos2) -> Vec<egui::Event> {
    let button = |pressed| egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    vec![egui::Event::PointerMoved(pos), button(true), button(false)]
}

/// Clicks the DJ's button and gives how many jumps the click asked.
fn click_dj_button(ctx: &egui::Context, app: &mut App) -> usize {
    let controls = bar(ctx, app, 1280.0, Vec::new());
    let button = control(&controls, DJ_BUTTON).expect("the DJ's button");
    app.actions.clear();
    bar(ctx, app, 1280.0, click(button.rect.center()));
    let asked = app
        .actions
        .iter()
        .filter(|action| matches!(action, Action::DjJump))
        .count();
    app.apply_actions(ctx);
    asked
}

/// DJ picked while Soloist restarts waits for it like any other play. Once
/// Soloist tells its version, one that plays DJ starts it, and an older one
/// refuses it and leaves nothing of the start behind.
#[test]
fn a_dj_start_waits_for_soloist_and_is_judged_by_its_version() {
    for (version, starts) in [("2.1.1.13", true), ("1.3.10", false)] {
        let (ctx, mut app) = on_soloist_version("dj-held-for-soloist", "2.1.1.13");
        app.on_soloist(Update::Status(Status::Starting));
        assert!(app.soloist_recovering());
        app.apply(start_dj(), &ctx);
        assert!(app.dj_held(), "{version}: held");
        assert!(!was_refused(&app), "{version}: not judged yet");
        assert!(app.backend.take_remote_play_requests().is_empty());
        // However long Soloist takes, the start shown does not run out.
        app.dj_start.as_mut().expect("a DJ start").asked = Instant::now()
            .checked_sub(Duration::from_secs(16))
            .expect("an instant 16 s ago");
        app.refresh_frame_now();
        assert!(app.dj_start.is_some(), "{version}: still held");

        app.on_soloist(Update::Status(ready(version)));
        app.bind_soloist_device();

        let sent = app.backend.take_remote_play_requests();
        assert_eq!(was_refused(&app), !starts, "{version}");
        if starts {
            assert_eq!(sent.len(), 1, "{sent:?}");
            assert_eq!(*sent_play(&sent[0]), PlayRequest::context(DJ_PLAYLIST));
        } else {
            assert!(sent.is_empty(), "{sent:?}");
            assert_no_dj_left(&app, version);
        }
        app.backend.shutdown();
    }
}

/// A Soloist known to be too old refuses DJ at once, restarting or not.
#[test]
fn a_dj_start_is_refused_by_an_older_soloist() {
    for (version, starts) in [
        ("2.1.1.12", false),
        ("2.1.1.13", true),
        ("2.1.2.0", true),
        ("2.2.0.0", true),
        ("1.3.10", false),
        ("test", false),
    ] {
        let (ctx, mut app) = on_soloist_version("dj-start-by-version", version);
        app.apply(start_dj(), &ctx);
        let sent = app.backend.take_remote_play_requests();
        assert_eq!(sent.len(), usize::from(starts), "{version}: {sent:?}");
        assert_eq!(was_refused(&app), !starts, "{version}");
        app.backend.shutdown();
    }
    let (ctx, mut app) = on_soloist_version("dj-start-pairing", "1.3.10");
    app.on_soloist(Update::Status(Status::Pairing {
        name: "owned".into(),
        version: "1.3.10".into(),
    }));
    app.apply(start_dj(), &ctx);
    assert!(was_refused(&app));
    assert_no_dj_left(&app, "pairing");
    app.backend.shutdown();
}

/// A DJ start held for a Soloist that does not come back shows no DJ, and
/// plays nowhere else.
#[test]
fn a_held_dj_start_goes_with_the_soloist_it_waits_for() {
    for turned_off in [false, true] {
        let (ctx, mut app) = on_soloist_version("dj-held-gives-up", "2.1.1.13");
        app.local_ready = true;
        app.local.connected = true;
        app.on_soloist(Update::Status(Status::Starting));
        app.apply(start_dj(), &ctx);
        assert!(app.dj_held());
        app.backend.take_player_commands();
        if turned_off {
            app.apply(Action::SetSoloist(false), &ctx);
        } else {
            app.on_soloist(Update::Status(Status::NeedsKey));
        }
        assert_no_dj_left(&app, if turned_off { "turned off" } else { "gave up" });
        assert!(loads(&app).is_empty());
        app.backend.shutdown();
    }
}

/// Pause while DJ waits for Soloist takes the start back.
#[test]
fn pause_takes_a_held_dj_start_back() {
    let (ctx, mut app) = on_soloist_version("dj-held-paused", "2.1.1.13");
    app.on_soloist(Update::Status(Status::Starting));
    app.apply(start_dj(), &ctx);
    app.cancel_queued_play();
    assert_no_dj_left(&app, "paused");
    app.backend.shutdown();
}

/// Soloist playing DJ, a song of its own with one queued by hand after it.
fn soloist_playing_dj(name: &str) -> (egui::Context, App) {
    let (ctx, mut app) = on_soloist_version(name, "2.1.1.13");
    let song = "spotify:track:song";
    app.remote = Some(plays(Some("own"), DJ_PLAYLIST, Some(queued_song(song))));
    app.remote_dj = Some(push("own", song, true, &["spotify:track:b"]));
    app.manual_queue = vec!["spotify:track:a".into()];
    app.queue = loaded_queue(song, &["spotify:track:a", "spotify:track:b"]);
    app.refresh_frame_now();
    assert!(app.dj_playing());
    assert_eq!(app.shown_queue_len(), 1);
    (ctx, app)
}

/// DJ plays on Soloist, which stops and is turned off. The rows DJ lined up
/// go with it, and Play on the built-in player starts DJ's song alone, never
/// the DJ's playlist, which is empty there.
#[test]
fn dj_leaves_with_its_soloist_and_its_song_plays_on_alone() {
    let (ctx, mut app) = soloist_playing_dj("dj-soloist-stops");
    app.dj_start = Some(super::dj::DjStart::new(None));

    app.on_soloist(Update::Status(Status::Failed(Failure::Stopped)));

    assert_no_dj_left(&app, "stopped");
    assert!(app.remote_dj.is_none());
    assert_eq!(queue_uris(&app).1, ["spotify:track:a"]);

    app.apply(Action::SetSoloist(false), &ctx);
    app.local_ready = true;
    app.local.connected = true;
    app.backend.take_player_commands();
    app.toggle_play();
    let loads = loads(&app);
    assert_eq!(loads.len(), 1, "{loads:?}");
    assert!(
        !loads[0]
            .context_uri
            .as_deref()
            .is_some_and(crate::dj::is_dj_context),
        "{loads:?}"
    );
    assert!(
        format!("{loads:?}").contains("spotify:track:song"),
        "{loads:?}"
    );
    app.backend.shutdown();
}

/// Soloist stops while it plays DJ and comes back: DJ is handed back to a
/// build that plays it. An older one, as after a rollback, gets the song.
#[test]
fn dj_returns_to_a_restarted_soloist_only_if_that_plays_it() {
    for (version, returns) in [("2.1.1.13", true), ("1.3.10", false)] {
        let (_ctx, mut app) = soloist_playing_dj("dj-soloist-returns");
        app.on_soloist(Update::Status(Status::Failed(Failure::Stopped)));
        app.on_soloist(Update::Status(ready(version)));
        app.bind_soloist_device();
        let moved = app.backend.take_transfer_requests();
        let sent = app.backend.take_remote_play_requests();
        assert_eq!(moved.len(), usize::from(returns), "{version}: {moved:?}");
        if !returns {
            assert_eq!(sent.len(), 1, "{version}: {sent:?}");
            let play = sent_play(&sent[0]);
            assert_eq!(play.context_uri, None);
            assert_eq!(play.uris, ["spotify:track:song"]);
        }
        app.backend.shutdown();
    }
}

/// A DJ start sent to a device that has left is sent again to this
/// computer's player only if that plays DJ.
#[test]
fn a_dj_start_for_a_departed_device_does_not_fall_back_to_a_player_without_dj() {
    for (soloist, starts) in [
        (None, false),
        (Some("1.3.10"), false),
        (Some("2.1.1.13"), true),
    ] {
        let mut app = headless_app();
        crate::demo::populate(&mut app);
        app.remote = None;
        app.local = LocalState {
            connected: true,
            ..Default::default()
        };
        app.local_ready = true;
        app.devices_loading = false;
        if let Some(version) = soloist {
            app.settings.soloist_enabled = true;
            app.soloist_status = ready(version);
            app.soloist_device_id = Some("own-soloist".into());
        }
        app.selected_device = Some("departed-phone".into());
        app.toasts.clear();
        app.play_request(PlayRequest::context(DJ_PLAYLIST), false);
        assert_eq!(app.backend.take_remote_play_requests().len(), 1);
        app.backend.take_player_commands();

        app.handle_api(ApiResponse::Remote {
            action: RemoteAction::Play,
            result: Err(crate::api::ApiError::Status {
                status: 404,
                message: "Device not found".into(),
            }),
        });
        app.handle_api(ApiResponse::Devices(Ok(Vec::new())));

        assert!(loads(&app).is_empty(), "{soloist:?}");
        let sent = app.backend.take_remote_play_requests();
        assert_eq!(sent.len(), usize::from(starts), "{soloist:?}: {sent:?}");
        assert_eq!(was_refused(&app), !starts, "{soloist:?}");
        if !starts {
            assert_no_dj_left(&app, "departed");
        }
        app.backend.shutdown();
    }
}

/// DJ on a phone stays there when it is moved to a player that cannot play
/// it, a Soloist not ready among them, and moves to any other.
#[test]
fn dj_moves_only_to_a_player_that_plays_it() {
    let (ctx, mut app) = on_soloist_version("dj-transfer", "2.1.1.13");
    app.local_ready = true;
    app.local_device_id = Some("this-computer".into());
    let mut moves = |to: &str, status: Status| {
        app.soloist_status = status;
        app.selected_device = Some("phone".into());
        app.transferring_to = None;
        app.remote = Some(plays(
            Some("phone"),
            DJ_PLAYLIST,
            Some(queued_song("spotify:track:song")),
        ));
        app.refresh_frame_now();
        app.toasts.clear();
        app.backend.take_player_commands();
        app.backend.take_transfer_requests();
        app.transfer(to.into());
        let moved = !app.backend.take_transfer_requests().is_empty()
            || app
                .backend
                .take_player_commands()
                .contains(&PlayerCommand::Transfer);
        assert_eq!(was_refused(&app), !moved, "{to}");
        if !moved {
            assert_eq!(app.selected_device.as_deref(), Some("phone"));
            assert!(app.dj_playing());
        }
        moved
    };
    assert!(!moves("this-computer", ready("2.1.1.13")));
    assert!(!moves("own", ready("2.1.1.12")));
    assert!(!moves("own", Status::Starting));
    assert!(moves("own", ready("2.1.1.13")));
    assert!(moves("speaker", ready("1.3.10")));
    drop(ctx);
    app.backend.shutdown();
}

/// Soloist, asked for while it still starts, takes over what plays. DJ
/// stays on the phone if the build turns out too old for it.
#[test]
fn an_older_soloist_does_not_take_dj_over_once_ready() {
    for (version, moves) in [("2.1.1.13", true), ("1.3.10", false)] {
        let (_ctx, mut app) = on_soloist_version("dj-taken-over", "2.1.1.13");
        app.selected_device = None;
        app.on_soloist(Update::Status(Status::Starting));
        app.remote = Some(plays(
            Some("phone"),
            DJ_PLAYLIST,
            Some(queued_song("spotify:track:song")),
        ));
        app.refresh_frame_now();
        app.soloist_select = true;
        app.on_soloist(Update::Status(ready(version)));
        app.bind_soloist_device();
        let moved = app.backend.take_transfer_requests();
        assert_eq!(moved.len(), usize::from(moves), "{version}: {moved:?}");
        assert_eq!(was_refused(&app), !moves, "{version}");
        assert!(app.dj_playing(), "{version}");
        app.backend.shutdown();
    }
}

/// A click on DJ with the built-in player only says what DJ needs: the song,
/// the queue, the context, Shuffle, Repeat and the sleep timer all stay.
#[test]
fn a_refused_click_on_dj_changes_nothing() {
    for action in [
        Action::Open(dj_page()),
        start_dj(),
        Action::ShufflePlay(DJ_PLAYLIST.into()),
        Action::PlayFromRow {
            context: RowContext::Context {
                uri: DJ_PLAYLIST.into(),
                editable_playlist: None,
            },
            uri: "spotify:track:x".into(),
            index: 0,
        },
    ] {
        let case = format!("{action:?}");
        let ctx = egui::Context::default();
        let mut app = app_with_local_manual_queue();
        app.backend.set_offline(true);
        app.local.connected = true;
        app.local.repeat = RepeatMode::Track;
        app.local.track.as_mut().expect("a song").duration_ms = 180_000;
        app.shuffle_wanted = true;
        app.refresh_frame_now();
        app.apply(Action::SleepAtTrackEnd, &ctx);
        assert!(app.sleep_timer.is_some());
        let page = app.page().clone();
        let queue = queue_uris(&app);
        let context = app.playing_context_uri();
        app.toasts.clear();
        app.backend.take_player_commands();

        app.apply(action, &ctx);
        app.apply_actions(&ctx);

        assert!(was_refused(&app), "{case}");
        assert!(app.backend.take_player_commands().is_empty(), "{case}");
        assert!(app.backend.take_remote_play_requests().is_empty(), "{case}");
        assert_no_dj_left(&app, &case);
        assert_eq!(app.page(), &page, "{case}");
        assert_eq!(queue_uris(&app), queue, "{case}");
        assert_eq!(app.playing_context_uri(), context, "{case}");
        assert_eq!(
            app.current_track_uri().as_deref(),
            Some("spotify:track:playing"),
            "{case}"
        );
        assert!(app.shuffle_wanted, "{case}");
        assert_eq!(app.local.repeat, RepeatMode::Track, "{case}");
        assert!(app.sleep_timer.is_some(), "{case}");
        app.backend.shutdown();
    }
}

/// DJ chooses its own songs: a start sends its context alone, with no row
/// and no shuffle, whatever was asked.
#[test]
fn a_dj_start_carries_no_offset_or_shuffle() {
    let mut app = headless_app();
    app.selected_device = Some("speaker".into());
    app.shuffle_wanted = true;
    app.play_request(PlayRequest::context(DJ_PLAYLIST).starting_at_index(0), true);
    let sent = app.backend.take_remote_play_requests();
    assert!(
        matches!(
            sent.as_slice(),
            [ApiRequest::Remote { play: Some(play), device_id: Some(device), .. }]
                if *play == PlayRequest::context(DJ_PLAYLIST) && device == "speaker"
        ),
        "{sent:?}"
    );
    assert!(
        app.shuffle_wanted,
        "the shuffle choice stays for later plays"
    );
    app.backend.shutdown();
}

/// A click on DJ starts it, or pauses and resumes it, and opens no page.
#[test]
fn a_click_on_dj_starts_or_pauses_it_and_opens_no_page() {
    let (ctx, mut app) = on_soloist_version("dj-click", "2.1.1.13");
    let shown = app.page().clone();

    app.apply(Action::Open(dj_page()), &ctx);
    app.apply_actions(&ctx);
    assert!(app.dj_start.is_some(), "DJ starts");
    assert_eq!(app.backend.take_remote_play_requests().len(), 1);
    assert_eq!(app.page(), &shown);

    // The second click of a double click, and one while DJ starts.
    app.apply(Action::Open(dj_page()), &ctx);
    app.dj_clicked = None;
    assert!(app.dj_click().is_none());
    app.apply_actions(&ctx);
    assert!(app.backend.take_remote_play_requests().is_empty());

    app.clear_play_pending();
    app.remote = Some(plays(
        Some("own"),
        DJ_PLAYLIST,
        Some(queued_song("spotify:track:song")),
    ));
    app.refresh_frame_now();
    app.dj_clicked = None;
    assert!(matches!(app.dj_click(), Some(Action::TogglePlay)));
    assert!(app.dj_click().is_none(), "the second click of a double");

    app.dj_clicked = Some(Instant::now());
    app.apply(Action::OpenUri(DJ_PLAYLIST.into()), &ctx);
    assert_eq!(app.page(), &shown);
    app.backend.shutdown();
}

/// While DJ plays its button stands left of Lyrics, on when the device
/// offers the jump. Shuffle and Repeat give way, and come back with the next
/// list, when the button goes.
#[test]
fn the_dj_button_stands_beside_lyrics_while_dj_plays() {
    let song = || queued_song("spotify:track:song");
    for (context, item, can_jump, usable) in [
        (DJ_PLAYLIST, song(), true, true),
        (DJ_SESSION, song(), true, true),
        (DJ_PLAYLIST, song(), false, false),
        // A line, whatever the push still offers.
        (DJ_PLAYLIST, dj_line(LINE), true, false),
    ] {
        let case = format!("{context} {} {can_jump}", item.uri());
        let line = crate::dj::is_dj_line(item.uri());
        let ctx = egui::Context::default();
        let mut app = on_a_speaker(context, item, can_jump);
        let controls = bar(&ctx, &mut app, 1280.0, Vec::new());
        let button = control(&controls, DJ_BUTTON).expect("the DJ's button");
        let lyrics = control(&controls, "Lyrics").expect("the Lyrics button");
        let gap = lyrics.rect.left() - button.rect.right();
        assert!((0.0..12.0).contains(&gap), "{case}: {gap}");
        assert_eq!(button.enabled, usable, "{case}");
        assert!(control(&controls, "Shuffle").is_none(), "{case}");
        assert!(
            !controls.iter().any(|c| c.name.starts_with("Repeat")),
            "{case}"
        );
        assert_eq!(
            control(&controls, "Playback position (%)").is_some(),
            !line,
            "{case}"
        );
        let asked = click_dj_button(&ctx, &mut app);
        assert_eq!(asked, usize::from(usable), "{case}");
        assert_eq!(app.dj_jump_pending(), usable, "{case}");
        app.backend.shutdown();
    }

    let ctx = egui::Context::default();
    let mut app = on_a_speaker(OTHER, song(), false);
    let controls = bar(&ctx, &mut app, 1280.0, Vec::new());
    assert!(control(&controls, DJ_BUTTON).is_none());
    assert!(control(&controls, "Shuffle").is_some());
    assert!(controls.iter().any(|c| c.name.starts_with("Repeat")));
    assert!(control(&controls, "Playback position (%)").is_some());
    app.apply(Action::DjJump, &ctx);
    assert!(!app.dj_jump_pending(), "nothing to jump in");
    app.backend.shutdown();
}

/// One click asks once. The button waits, lit, for the answer, and a jump
/// that did not come off is told.
#[test]
fn the_dj_button_asks_once_until_the_answer() {
    let ctx = egui::Context::default();
    let mut app = on_a_speaker(DJ_PLAYLIST, queued_song("spotify:track:song"), true);
    assert_eq!(click_dj_button(&ctx, &mut app), 1);
    let asked = app.dj_jump.expect("a jump asked of DJ");
    assert_eq!(click_dj_button(&ctx, &mut app), 0, "inert while it waits");
    app.apply(Action::DjJump, &ctx);
    assert_eq!(app.dj_jump, Some(asked), "asked once");

    app.toasts.clear();
    app.receive_dj_jump(true);
    assert!(!app.dj_jump_pending());
    assert!(app.toasts.is_empty(), "a jump that came off says nothing");

    assert_eq!(click_dj_button(&ctx, &mut app), 1, "free again");
    app.receive_dj_jump(false);
    assert!(!app.dj_jump_pending());
    assert_eq!(
        app.toasts.last().map(|toast| toast.message.as_str()),
        Some("DJ didn't switch. Try again.")
    );

    // An answer nobody waits for says nothing.
    app.toasts.clear();
    app.receive_dj_jump(false);
    assert!(app.toasts.is_empty());
    app.backend.shutdown();
}

/// In the narrowest window the DJ's button covers no other control.
#[test]
fn the_dj_button_overlaps_nothing_in_the_narrowest_window() {
    for item in [queued_song("spotify:track:song"), dj_line(LINE)] {
        let ctx = egui::Context::default();
        let mut app = on_a_speaker(DJ_PLAYLIST, item, true);
        let width = crate::window::MAIN_MIN_SIZE[0];
        let controls = bar(&ctx, &mut app, width, Vec::new());
        let named: Vec<_> = [
            "Previous",
            "Next",
            DJ_BUTTON,
            "Lyrics",
            "Queue",
            "Connect to a device",
            "Mute",
        ]
        .into_iter()
        .map(|name| control(&controls, name).unwrap_or_else(|| panic!("no {name}")))
        .collect();
        for pair in named.windows(2) {
            assert!(
                pair[0].rect.right() <= pair[1].rect.left() + 0.5,
                "{} {:?} runs into {} {:?}",
                pair[0].name,
                pair[0].rect,
                pair[1].name,
                pair[1].rect
            );
        }
        app.backend.shutdown();
    }
}

/// With no seek bar under them, the buttons stand on the bar's midline while
/// the DJ speaks.
#[test]
fn the_buttons_centre_in_the_bar_while_the_dj_speaks() {
    let previous = |item: PlayableItem| {
        let ctx = egui::Context::default();
        let mut app = on_a_speaker(DJ_PLAYLIST, item, true);
        let controls = bar(&ctx, &mut app, 1280.0, Vec::new());
        app.backend.shutdown();
        let button = control(&controls, "Previous").expect("the Previous button");
        button.rect.center().y
    };
    let song = previous(queued_song("spotify:track:song"));
    let line = previous(dj_line(LINE));
    assert!((line - song - 8.0).abs() < 0.5, "song {song}, DJ {line}");
}

/// A line shows as the DJ, under its cover once Home knows it, and tells
/// nothing of the song it introduces: no title, times, heart or format.
#[test]
fn a_dj_line_shows_as_the_dj_speaking() {
    let (ctx, mut app) = on_soloist_version("dj-line", "2.1.1.13");
    app.remote = Some(plays(Some("own"), DJ_PLAYLIST, Some(dj_line(LINE))));
    app.soloist_streams = vec![crate::soloist::quality::Stream {
        codec: "flac".into(),
        ..Default::default()
    }];
    let now = app.now_playing().expect("the DJ is on show");
    assert_eq!(now.uri, LINE);
    assert_eq!(
        (now.title.as_str(), now.subtitle.as_str()),
        ("Up next", "DJ X")
    );
    assert!(now.artists.is_empty());
    assert_eq!((now.id, now.art_url), (None, None));
    assert!(now.playing);
    assert!(app.now_playing_item().is_none(), "no song to save or drag");
    assert!(app.soloist_stream(LINE).is_none(), "no format for a line");
    assert!(app.soloist_stream("spotify:track:song").is_some());

    know_the_dj(&mut app);
    let now = app.now_playing().expect("the DJ is on show");
    assert_eq!(
        now.art_url.as_deref(),
        Some("https://i.scdn.co/image/dj-large")
    );
    assert_eq!(
        now.art_small.as_deref(),
        Some("https://i.scdn.co/image/dj-small")
    );
    let saves = |controls: &[Control]| {
        controls
            .iter()
            .any(|control| control.name.contains("Liked Songs"))
    };
    let line = bar(&ctx, &mut app, 1280.0, Vec::new());
    assert!(!saves(&line), "no heart for a line");
    app.remote = Some(plays(
        Some("own"),
        DJ_PLAYLIST,
        Some(PlayableItem::Track(crate::api::models::Track {
            id: Some("song".into()),
            uri: "spotify:track:song".into(),
            name: "Song".into(),
            duration_ms: 200_000,
            ..Default::default()
        })),
    ));
    let song = bar(&ctx, &mut app, 1280.0, Vec::new());
    assert!(saves(&song), "the song has its heart");
    app.backend.shutdown();
}

/// While a phone's or a speaker's DJ speaks, the Web API reports DJ with no
/// item (#1624). The device's push names the line, and then the song after
/// it. Without a push the DJ still shows, and no other context or device
/// does.
#[test]
fn a_dj_reported_with_no_item_shows_from_its_connect_push() {
    let mut app = headless_app();
    app.local_device_id = Some("this-computer".into());
    app.resume_track = Some("spotify:track:before".into());
    app.remote = Some(plays(Some("phone"), DJ_PLAYLIST, None));
    let now = app.now_playing().expect("the DJ shows without a push");
    assert!(crate::dj::is_dj_line(&now.uri));
    assert!(now.playing, "not the song before, paused");

    for device in [None, Some("sonos")] {
        app.remote = Some(plays(device, DJ_PLAYLIST, None));
        app.remote_dj = Some(push("sonos", LINE, false, &[]));
        let now = app.now_playing().expect("the DJ is on show");
        assert_eq!(now.uri, LINE);
        assert_eq!(now.title, "Up next");
        assert_eq!(now.device_name.as_deref(), Some("Kitchen"));
        assert!(!now.local && now.playing);
    }

    // The song after the line, first unknown and then known.
    app.remote_dj = Some(push("sonos", "spotify:track:a", true, &[]));
    let now = app.now_playing().expect("the DJ is on show");
    assert_eq!(now.title, "DJ");
    assert!(crate::dj::is_dj_line(&now.uri));
    app.track_cache.insert(
        "a".into(),
        crate::api::models::Track {
            id: Some("a".into()),
            uri: "spotify:track:a".into(),
            name: "Song A".into(),
            duration_ms: 200_000,
            ..Default::default()
        },
    );
    let now = app.now_playing().expect("the song is on show");
    assert_eq!(
        (now.uri.as_str(), now.title.as_str()),
        ("spotify:track:a", "Song A")
    );
    assert!(!now.is_episode && now.playing);

    app.resume_track = None;
    app.remote = Some(plays(None, OTHER, None));
    assert!(app.now_playing().is_none(), "another list");
    app.backend.shutdown();
}

/// A DJ start shows the DJ at once, not what played before it, until a song
/// of the DJ's own choice plays.
#[test]
fn a_dj_start_shows_the_dj_until_its_new_pick_plays() {
    let (_ctx, mut app) = on_soloist_version("dj-start-hold", "2.1.1.13");
    let shows = |app: &mut App, item: PlayableItem, context: &str| {
        app.remote = Some(plays(Some("own"), context, Some(item)));
        app.refresh_frame_now();
        app.now_playing().expect("something shows")
    };
    let the_dj = |now: &NowPlaying| crate::dj::is_dj_line(&now.uri) && now.playing;
    let before = || queued_song("spotify:track:before");
    assert!(!the_dj(&shows(&mut app, before(), OTHER)));

    app.play_request(PlayRequest::context(DJ_PLAYLIST), false);
    app.refresh_frame_now();
    let now = app.now_playing().expect("the DJ shows");
    assert!(the_dj(&now));
    assert_eq!(
        (now.title.as_str(), now.subtitle.as_str()),
        ("DJ", "Loading…")
    );
    // A state still naming the music before does not undo it, nor does DJ
    // reported on the song before.
    assert!(the_dj(&shows(&mut app, before(), OTHER)));
    assert!(the_dj(&shows(&mut app, before(), DJ_PLAYLIST)));

    let now = shows(&mut app, dj_line(LINE), DJ_PLAYLIST);
    assert!(the_dj(&now));
    assert_eq!(now.title, "Up next");
    let now = shows(&mut app, queued_song("spotify:track:pick"), DJ_PLAYLIST);
    assert_eq!(now.uri, "spotify:track:pick");
    assert!(app.dj_start.is_none());

    // DJ that plays on with the song before, and never speaks, shows it in
    // the end.
    app.play_request(PlayRequest::context(DJ_PLAYLIST), false);
    let pick = || queued_song("spotify:track:pick");
    assert!(the_dj(&shows(&mut app, pick(), DJ_PLAYLIST)));
    app.dj_start.as_mut().expect("a DJ start").asked = Instant::now()
        .checked_sub(Duration::from_secs(16))
        .expect("an instant 16 s ago");
    let now = shows(&mut app, pick(), DJ_PLAYLIST);
    assert_eq!(now.uri, "spotify:track:pick");
    assert!(app.dj_start.is_none());
    app.backend.shutdown();
}

/// The DJ's first song can come after the play's own holds have run out.
/// What shows then must not ask itself whether DJ plays.
#[test]
fn a_dj_song_after_the_play_holds_shows_without_recursing() {
    let (_ctx, mut app) = on_soloist_version("dj-start-late-song", "2.1.1.13");
    app.play_request(PlayRequest::context(DJ_PLAYLIST), false);
    assert!(app.dj_start.is_some());
    let ago = Instant::now()
        .checked_sub(Duration::from_secs(9))
        .expect("an instant 9 s ago");
    app.assumed_context = Some(AssumedContext {
        uri: DJ_PLAYLIST.into(),
        shuffle: None,
        at: ago,
    });
    app.optimistic_playing = Some((true, ago));
    app.remote = Some(plays(
        Some("own"),
        DJ_PLAYLIST,
        Some(queued_song("spotify:track:pick")),
    ));
    app.frame_now = None;
    let now = app.now_playing().expect("the song shows");
    assert_eq!(now.uri, "spotify:track:pick");
    assert!(now.playing);
    assert!(app.believed_playing());
    app.backend.shutdown();
}

/// Only the songs queued by hand show while DJ plays, on another device and
/// for either of its addresses, and only they can be saved nowhere.
#[test]
fn during_dj_only_the_songs_queued_by_hand_show() {
    for context in [DJ_PLAYLIST, DJ_SESSION] {
        let song = || queued_song("spotify:track:song");
        let mut app = on_a_speaker(OTHER, song(), false);
        assert_eq!(app.shown_queue_len(), 3, "another list shows its rows");
        assert!(!app.queue_playlist_uris().is_empty());
        app.backend.shutdown();

        let mut app = on_a_speaker(context, song(), false);
        assert!(app.dj_playing(), "{context}");
        assert_eq!(app.shown_queue_len(), 1);
        assert!(app.queue_playlist_uris().is_empty(), "nothing to save");
        app.save_queue_as_playlist();
        assert!(app.actions.is_empty());
        app.manual_queue.clear();
        assert_eq!(app.shown_queue_len(), 0);
        app.backend.shutdown();
    }
}

/// The songs DJ lined up stay out of sight when another list starts, until
/// the device lists that list's own.
#[test]
fn a_list_started_during_dj_keeps_the_djs_rows_out_of_sight() {
    let mut app = app_with_local_manual_queue();
    app.backend.set_offline(true);
    app.assumed_context = Some(AssumedContext {
        uri: DJ_PLAYLIST.into(),
        shuffle: None,
        at: Instant::now(),
    });
    assert_eq!(app.shown_queue_len(), 3);
    for _ in 0..2 {
        app.start_play(PlayRequest::context(OTHER), false);
        assert!(!app.dj_playing());
        assert_eq!(app.shown_queue_len(), 3, "DJ's row stays out of sight");
        assert!(app.hides_dj_rows());
    }
    app.queue = loaded_queue(
        "spotify:track:first",
        &[
            "spotify:track:a",
            "spotify:track:b",
            "spotify:track:c",
            "spotify:track:second",
            "spotify:track:third",
        ],
    );
    assert_eq!(app.shown_queue_len(), 5);
    assert!(!app.hides_dj_rows());
    app.start_play(
        PlayRequest::context("spotify:playlist:2234567890123456789012"),
        false,
    );
    assert_eq!(app.shown_queue_len(), 5, "a list started outside DJ");
    app.backend.shutdown();
}

fn queue_panel(ctx: &egui::Context, app: &mut App, events: Vec<egui::Event>) -> Vec<String> {
    app.show_queue_panel = true;
    app.queue_tab = QueueTab::Queue;
    let size = [1280.0, 800.0];
    draw(ctx, app, size, Vec::new(), crate::ui::queue::side_panel);
    drawn_texts(&draw(ctx, app, size, events, crate::ui::queue::side_panel))
}

/// The queue panel names DJ as plain text over its song. While the DJ speaks
/// it draws no row for the line, and never says that nothing is queued.
#[test]
fn the_queue_panel_shows_neither_the_dj_speaking_nor_an_empty_queue() {
    let panel = |context: &str, item: PlayableItem| {
        let ctx = egui::Context::default();
        crate::theme::install(&ctx);
        let mut app = on_a_speaker(context, item, false);
        app.manual_queue.clear();
        if let Loadable::Loaded(queue) = &mut app.queue {
            queue.queue.clear();
        }
        let page = app.playing_from().and_then(|from| from.page);
        let texts = queue_panel(&ctx, &mut app, Vec::new());
        app.backend.shutdown();
        (texts, page)
    };
    let has = |texts: &[String], text: &str| texts.iter().any(|drawn| drawn == text);

    let (other, page) = panel(OTHER, queued_song("spotify:track:song"));
    assert!(has(&other, "Nothing queued"), "{other:?}");
    assert!(page.is_some());

    let (song, page) = panel(DJ_PLAYLIST, queued_song("spotify:track:song"));
    assert!(!has(&song, "Nothing queued"), "{song:?}");
    assert!(has(&song, "Playing from") && has(&song, "DJ"), "{song:?}");
    assert_eq!(page, None, "no page to open");

    let (line, _) = panel(DJ_PLAYLIST, dj_line(LINE));
    for text in ["Nothing queued", "DJ", "DJ X", "Up next", "Now playing"] {
        assert!(!has(&line, text), "{text}: {line:?}");
    }
}

/// A song dropped on the queue panel during DJ is queued by hand, and shows.
#[test]
fn a_song_dropped_on_the_queue_during_dj_is_queued() {
    let ctx = egui::Context::default();
    crate::theme::install(&ctx);
    let mut app = on_a_speaker(DJ_PLAYLIST, queued_song("spotify:track:song"), false);
    queue_panel(&ctx, &mut app, Vec::new());
    app.actions.clear();
    egui::DragAndDrop::set_payload(
        &ctx,
        DragTrack {
            title: "Dropped".into(),
            image: None,
            items: vec![queued_song("spotify:track:dropped")],
            from: None,
            source_playlist: None,
            from_queue: false,
        },
    );
    let pos = egui::pos2(1180.0, 500.0);
    let drop = egui::Event::PointerButton {
        pos,
        button: egui::PointerButton::Primary,
        pressed: false,
        modifiers: egui::Modifiers::NONE,
    };
    queue_panel(&ctx, &mut app, vec![egui::Event::PointerMoved(pos), drop]);
    assert!(
        app.actions.iter().any(|action| matches!(
            action,
            Action::QueueMany { songs } if songs[0].0 == "spotify:track:dropped"
        )),
        "the drop queues the song"
    );
    app.apply_actions(&ctx);
    assert_eq!(app.shown_queue_len(), 2);
    app.backend.shutdown();
}

/// Neither DJ's playlist nor its session is a list of songs to queue.
#[test]
fn dj_cannot_be_queued() {
    for uri in [DJ_PLAYLIST, DJ_SESSION] {
        let mut app = app_with_local_manual_queue();
        app.backend.set_offline(true);
        let queue = queue_uris(&app);
        app.toasts.clear();
        app.add_to_queue(uri.into(), "DJ".into());
        assert_eq!(queue_uris(&app), queue);
        assert_eq!(app.manual_queue.len(), 3);
        assert!(app.backend.take_queue_requests().is_empty());
        assert!(app.toasts.is_empty());
        app.backend.shutdown();
    }
}

/// Next during DJ shows the item the device lists next, line or song, at
/// once.
#[test]
fn next_shows_the_djs_next_item_at_once() {
    let ctx = egui::Context::default();
    let mut app = on_a_speaker(DJ_PLAYLIST, queued_song("spotify:track:song"), true);
    app.manual_queue.clear();
    app.track_cache.insert(
        "b".into(),
        crate::api::models::Track {
            id: Some("b".into()),
            uri: "spotify:track:b".into(),
            name: "Pick".into(),
            duration_ms: 200_000,
            ..Default::default()
        },
    );
    let next = |app: &mut App| {
        app.apply(Action::Next, &ctx);
        app.refresh_frame_now();
        app.now_playing().expect("something shows")
    };
    let now = next(&mut app);
    assert_eq!(
        (now.uri.as_str(), now.title.as_str()),
        ("spotify:media:b", "Up next")
    );
    assert_eq!(now.id, None);
    let now = next(&mut app);
    assert_eq!(
        (now.uri.as_str(), now.title.as_str()),
        ("spotify:track:b", "Pick")
    );
    app.backend.shutdown();
}

/// The DJ speaking is no song to resume or to count as heard: the one before
/// it stays the resume point, with DJ as its context.
#[test]
fn a_dj_line_is_no_resume_point_and_no_song_heard() {
    let mut app = on_a_speaker(DJ_PLAYLIST, queued_song("spotify:track:song"), true);
    app.on_now_playing_changed();
    app.note_listening();
    assert_eq!(app.resume_track.as_deref(), Some("spotify:track:song"));
    assert!(app.listening.is_some(), "a song of DJ's counts");
    app.remote = Some(plays(Some("speaker"), DJ_PLAYLIST, Some(dj_line(LINE))));
    app.refresh_frame_now();
    app.on_now_playing_changed();
    app.note_listening();
    assert!(app.listening.is_none(), "a line does not");
    app.save_session();
    assert_eq!(app.resume_track.as_deref(), Some("spotify:track:song"));
    assert_eq!(app.resume_context.as_deref(), Some(DJ_PLAYLIST));
    app.backend.shutdown();
}

/// A session saved during DJ, by this version or an older one, comes back
/// with the songs queued by hand and none DJ had lined up. One saved in
/// another list loses only a stray line.
#[test]
fn a_session_saved_during_dj_restores_only_the_songs_queued_by_hand() {
    let root = std::env::temp_dir().join(format!("spotifast-dj-session-{}", std::process::id()));
    let dirs = || AppDirs {
        config: root.join("config"),
        state: root.join("state"),
        cache: root.join("cache"),
    };
    std::fs::create_dir_all(dirs().state).unwrap();
    for (context, expected) in [
        (DJ_PLAYLIST, &["spotify:track:a"][..]),
        (DJ_SESSION, &["spotify:track:a"]),
        (OTHER, &["spotify:track:a", "spotify:track:b"]),
    ] {
        SessionState {
            last_context: Some(context.into()),
            last_track: Some("spotify:track:song".into()),
            last_added_queue: vec!["spotify:track:a".into()],
            last_queue_rows: vec![
                queued_song("spotify:track:a"),
                dj_line(LINE),
                queued_song("spotify:track:b"),
            ],
            ..SessionState::default()
        }
        .save(&dirs().session_file());
        let mut app = App::new(
            &Waker::default(),
            dirs(),
            Settings::default(),
            AppOptions {
                media_controls: false,
                restore_sign_in: false,
                tray: false,
                autostart: false,
            },
        );
        assert_eq!(queue_uris(&app).1, expected, "{context}");
        app.backend.shutdown();
    }
    let _ = std::fs::remove_dir_all(&root);
}

/// DJ resumed on Soloist opens with a line or a new pick, never the song it
/// left, and still brings back what was queued by hand. Another list there
/// does not.
#[test]
fn a_resumed_dj_brings_back_the_songs_queued_by_hand() {
    let song = queued_song("spotify:track:new");
    for (context, first, expected) in [
        (DJ_PLAYLIST, dj_line(LINE), &["spotify:track:queued"][..]),
        (DJ_PLAYLIST, song.clone(), &["spotify:track:queued"]),
        (OTHER, song, &[]),
    ] {
        let (_ctx, mut app) = on_soloist_version("dj-saved-queue", "2.1.1.13");
        app.selected_device = None;
        app.remote = None;
        app.resume_context = Some(DJ_PLAYLIST.into());
        app.resume_track = Some("spotify:track:left".into());
        app.resume_queue = vec!["spotify:track:queued".into()];
        app.toggle_play();
        app.backend.take_queue_requests();
        app.assumed_context = None;
        app.remote = Some(plays(Some("own"), context, Some(first)));
        app.refresh_frame_now();
        app.on_now_playing_changed();
        assert_eq!(app.manual_queue, expected, "{context}");
        assert_eq!(app.backend.take_queue_requests().len(), expected.len());
        app.backend.shutdown();
    }
}

/// Play on a line the device cannot resume starts DJ again instead of
/// telling that it failed. A Play that fails on anything else still does.
#[test]
fn play_on_a_dj_line_that_does_not_resume_starts_dj() {
    let refused = || ApiResponse::Remote {
        action: RemoteAction::Play,
        result: Err(crate::api::ApiError::Network(
            "Unsupported uri kind: media".into(),
        )),
    };
    let mut app = on_a_speaker(DJ_PLAYLIST, dj_line(LINE), false);
    app.note_dj_line_resume();
    let timeout = crate::api::ApiError::Network("timeout".into());
    assert!(!app.restart_dj_line(Some(&timeout)));

    app.note_dj_line_resume();
    let toasts = app.toasts.len();
    app.actions.clear();
    app.handle_api(refused());
    assert_eq!(app.toasts.len(), toasts);
    assert!(matches!(
        app.actions.as_slice(),
        [Action::PlayContext { uri, offset_uri: None, offset_index: None }]
            if uri == DJ_PLAYLIST
    ));

    app.actions.clear();
    app.handle_api(refused());
    assert!(app.actions.is_empty());
    assert_eq!(app.toasts.len(), toasts + 1);
    app.backend.shutdown();
}

/// Next takes the place of a Play still on its way to a line: that Play's
/// refusal no longer starts DJ over it.
#[test]
fn next_ends_the_wait_for_a_resumed_dj_line() {
    let mut app = on_a_speaker(DJ_PLAYLIST, dj_line(LINE), false);
    app.note_dj_line_resume();
    app.apply(Action::Next, &egui::Context::default());
    app.actions.clear();
    app.handle_api(ApiResponse::Remote {
        action: RemoteAction::Play,
        result: Err(crate::api::ApiError::Network(
            "Unsupported uri kind: media".into(),
        )),
    });
    assert!(app.actions.is_empty());
    app.backend.shutdown();
}

/// A Sonos resumed on a line stays silent, so DJ goes on to the song the
/// line introduces. Another device only resumes.
#[test]
fn play_on_a_paused_dj_line_on_a_sonos_goes_on_to_its_song() {
    for (device, goes_on) in [("sonos", true), ("phone", false)] {
        let ctx = egui::Context::default();
        let mut app = headless_app();
        app.backend.set_offline(true);
        app.local_device_id = Some("this-computer".into());
        app.receivers = vec![crate::zeroconf::Receiver {
            name: "Kitchen".into(),
            device_id: Some("sonos".into()),
            address: "192.0.2.2".parse().unwrap(),
            port: 1400,
            path: "/spotifyzc".into(),
            cast: false,
        }];
        app.selected_device = Some(device.into());
        let mut paused = plays(Some(device), DJ_PLAYLIST, None);
        paused.state.is_playing = false;
        app.remote = Some(paused);
        app.remote_dj = Some(push(device, LINE, false, &[]));
        app.refresh_frame_now();
        assert!(app.dj_line_playing());

        app.apply(Action::TogglePlay, &ctx);
        app.actions.clear();
        // The song on show is read anew once its frame is over.
        app.frame_now = None;
        app.handle_api(ApiResponse::Remote {
            action: RemoteAction::Play,
            result: Ok(()),
        });
        assert_eq!(
            matches!(app.actions.as_slice(), [Action::Next]),
            goes_on,
            "{device}"
        );
        app.backend.shutdown();
    }
}
