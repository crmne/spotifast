use spotifast::{app, backend, paths, settings, single_instance, util};

use clap::{CommandFactory, FromArgMatches, Parser};
use fastframe_shell::window::Geometry;

/// A fast, native Spotify client.
#[derive(Debug, Parser)]
#[command(name = env!("CARGO_BIN_NAME"), version, about)]
struct Cli {
    /// A command for the running instance; without one, the app starts.
    #[command(subcommand)]
    control: Option<Control>,

    /// A Spotify link to open: spotify:track:…, or an open.spotify.com
    /// address. The running Spotifast opens it when there is one, which
    /// is how the desktop hands links over.
    #[arg(value_name = "LINK")]
    link: Option<String>,

    /// Spotify Connect device name for this session.
    #[arg(long)]
    device_name: Option<String>,

    /// Log more from librespot and the Web API client.
    #[arg(short, long)]
    verbose: bool,

    /// Start in the tray, without a window, as a start at login in the
    /// tray does. Without the tray, or with "Keep music playing when the
    /// window closes" off, the window opens anyway.
    #[arg(long)]
    start_hidden: bool,

    /// Start with sample data and no Spotify connection (for screenshots).
    #[cfg(feature = "demo")]
    #[arg(long)]
    demo: bool,

    #[cfg(feature = "demo")]
    #[arg(long, requires = "demo")]
    demo_update_feed: Option<String>,

    #[cfg(feature = "demo")]
    #[arg(long, requires = "demo")]
    demo_data: Option<std::path::PathBuf>,

    /// Page to open in demo mode, e.g. `home`, `playlist:pl1`, `artist:art0`.
    #[cfg(feature = "demo")]
    #[arg(long)]
    demo_page: Option<String>,

    /// Extra demo surfaces: a comma-separated list of `queue`, `playing-next`,
    /// `devices`, `sonos-idle`, `sonos-active`, `cast-idle`, `cast-connecting`, `phone-playing`,
    /// `shortcuts`, `create`, `light`, `system-light`, `system-dark`, `focus`, `update`, `personal-app`,
    /// `windows-taskbar`, `start-in-tray`, `german`, `lyrics`, `lyrics-fullscreen`, `collection-loading`,
    /// `shuffle-selected`, `shuffle-started`, `undated-mix`, `signed-out`, `connecting`, `library-list`,
    /// `library-list-narrow`, `library-list-wide`, `library-grid`, `library-grid-narrow`,
    /// `library-grid-wide`, `waiting-for-browser`, `sign-in-returning`, `sign-in-malformed`,
    /// `sign-in-shared-retired`, `sign-in-unknown-client`, `sign-in-not-allowed`,
    /// `shared-grant`, or `own-app`. `wmp-skin=PATH` wears a Windows Media
    /// Player skin, and `wmp-run=SCRIPT` runs script in it once it starts
    /// (`|` for a comma), to open a drawer or view for a capture.
    #[cfg(feature = "demo")]
    #[arg(long)]
    demo_show: Option<String>,

    /// Interface language, in place of the saved setting and the system's.
    /// Requires demo mode.
    #[cfg(feature = "demo")]
    #[arg(long, value_enum)]
    demo_language: Option<spotifast::i18n::Locale>,

    /// Write a PNG of the demo window to this path and exit. Implies
    /// `--demo`. Without `--demo-size`, the shot is the window's own frame
    /// buffer: full screen where that request is honoured, and the size of
    /// the tile under a tiling window manager, which decides for itself.
    #[cfg(feature = "demo")]
    #[arg(long, value_name = "PATH")]
    demo_shot: Option<std::path::PathBuf>,

    /// How long to let cover art download before the shot is taken.
    #[cfg(feature = "demo")]
    #[arg(long, value_name = "MS", default_value_t = 6000)]
    demo_shot_delay: u64,

    /// Inner window size for `--demo-shot`, as `WIDTHxHEIGHT`.
    #[cfg(feature = "demo")]
    #[arg(long, value_name = "WIDTHxHEIGHT", value_parser = parse_demo_size)]
    demo_size: Option<[f32; 2]>,

    /// Hold a drag for `--demo-shot`: press the primary button at the first
    /// point, move to the second and keep it held, as `X,Y:X,Y` in points.
    #[cfg(feature = "demo")]
    #[arg(long, value_name = "X,Y:X,Y", value_parser = parse_demo_drag)]
    demo_drag: Option<[egui::Pos2; 2]>,

    /// Click the primary button at `X,Y` in points before `--demo-shot`,
    /// for a shot of an open menu.
    #[cfg(feature = "demo")]
    #[arg(long, value_name = "X,Y", value_parser = parse_demo_point, conflicts_with = "demo_drag")]
    demo_click: Option<egui::Pos2>,
}

/// Remote control of the running instance, for Raycast scripts, launchers,
/// and hands on keyboards.
#[derive(Debug, clap::Subcommand)]
enum Control {
    /// Toggle play/pause
    PlayPause,
    /// Start playback if paused
    Play,
    /// Pause playback if playing
    Pause,
    /// Skip to the next track
    Next,
    /// Return to the previous track
    Previous,
    /// Seek by this many seconds; negative seeks backwards
    Seek {
        #[arg(allow_negative_numbers = true)]
        seconds: i64,
    },
    /// Seek to a position, in seconds from the start
    SeekTo { seconds: u32 },
    /// Set the volume to a percentage
    Volume {
        #[arg(value_parser = clap::value_parser!(u8).range(0..=100))]
        percent: u8,
    },
    /// Raise the volume
    VolumeUp {
        #[arg(default_value_t = 10, value_parser = clap::value_parser!(u8).range(1..=100))]
        percent: u8,
    },
    /// Lower the volume
    VolumeDown {
        #[arg(default_value_t = 10, value_parser = clap::value_parser!(u8).range(1..=100))]
        percent: u8,
    },
    /// Toggle mute
    Mute,
    /// Toggle shuffle, or set it outright
    Shuffle { state: Option<OnOff> },
    /// Cycle the repeat mode, or set it outright
    Repeat { mode: Option<Repeat> },
    /// Save the playing track to your library, or take it back out
    Like,
    /// Play a Spotify URI: a track, album, playlist, artist, or show
    PlayUri { uri: String },
    /// Search Spotify and play the best match: `play-search danza rota`, or
    /// `play-search --kind artist soda stereo`
    PlaySearch {
        /// What to look for: a song, or an album, artist, or playlist to play from the start
        #[arg(long, value_enum, default_value_t = SearchKind::Track)]
        kind: SearchKind,
        /// The words to search for
        #[arg(required = true, num_args = 1..)]
        query: Vec<String>,
    },
    /// List the Spotify Connect devices
    Devices {
        /// Print the JSON the running instance sent instead.
        #[arg(long)]
        raw: bool,
    },
    /// Move playback to a device, by the id `devices` prints
    Transfer { device_id: String },
    /// Print the playing track
    NowPlaying {
        /// Print the fields tab-separated instead: state, title, artists,
        /// album, position_ms, duration_ms, volume, shuffle, repeat,
        /// art_url, saved, device, track_uri, context_uri.
        #[arg(long, conflicts_with_all = ["json", "track_uri", "context_uri"])]
        raw: bool,
        /// Print the fields as one JSON object instead.
        #[arg(long, conflicts_with_all = ["track_uri", "context_uri"])]
        json: bool,
        /// Print the playing track's URI.
        #[arg(long)]
        track_uri: bool,
        /// Print the URI of the playlist, album, artist, or other context it
        /// plays from, after the track's when both are asked for.
        #[arg(long)]
        context_uri: bool,
    },
    /// Bring the window of the running instance forward
    Show,
    /// Reload local palette files without starting the app or interrupting playback
    ReloadThemes,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum SearchKind {
    Track,
    Album,
    Artist,
    Playlist,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum OnOff {
    On,
    Off,
}

#[derive(Clone, Copy, Debug, clap::ValueEnum)]
enum Repeat {
    /// Play through and stop
    Off,
    /// Repeat the album, playlist, or queue
    Context,
    /// Repeat this track
    Track,
}

/// Sends one control verb to the running instance over the
/// single-instance channel.
fn run_control(control: Control) -> i32 {
    let output = match control {
        Control::NowPlaying { raw: true, .. } | Control::Devices { raw: true } => Output::Raw,
        Control::NowPlaying { json: true, .. } => Output::Json,
        Control::NowPlaying {
            track_uri,
            context_uri,
            ..
        } if track_uri || context_uri => Output::Uris {
            track: track_uri,
            context: context_uri,
        },
        _ => Output::Readable,
    };
    let verb = match control {
        Control::PlayPause => "playpause".to_owned(),
        Control::Play => "play".to_owned(),
        Control::Pause => "pause".to_owned(),
        Control::Next => "next".to_owned(),
        Control::Previous => "previous".to_owned(),
        Control::Seek { seconds } => format!("seek-by {}", seconds.saturating_mul(1000)),
        Control::SeekTo { seconds } => format!("seek-to {}", u64::from(seconds) * 1000),
        Control::Volume { percent } => format!("volume-set {percent}"),
        Control::VolumeUp { percent } => format!("volume-by {percent}"),
        Control::VolumeDown { percent } => format!("volume-by -{percent}"),
        Control::Mute => "mute".to_owned(),
        Control::Shuffle { state: None } => "shuffle".to_owned(),
        Control::Shuffle { state: Some(state) } => {
            let state = match state {
                OnOff::On => "on",
                OnOff::Off => "off",
            };
            format!("shuffle-set {state}")
        }
        Control::Repeat { mode: None } => "repeat".to_owned(),
        Control::Repeat { mode: Some(mode) } => {
            let mode = match mode {
                Repeat::Off => "off",
                Repeat::Context => "context",
                Repeat::Track => "track",
            };
            format!("repeat-set {mode}")
        }
        Control::Like => "save-toggle".to_owned(),
        Control::PlayUri { uri } => format!("play-uri {uri}"),
        Control::PlaySearch { kind, query } => {
            let kind = match kind {
                SearchKind::Track => "track",
                SearchKind::Album => "album",
                SearchKind::Artist => "artist",
                SearchKind::Playlist => "playlist",
            };
            format!("play-search {kind} {}", query.join(" "))
        }
        Control::Devices { .. } => "devices".to_owned(),
        Control::Transfer { device_id } => format!("transfer {device_id}"),
        Control::NowPlaying { .. } => "nowplaying".to_owned(),
        Control::Show => "show".to_owned(),
        Control::ReloadThemes => "reload-themes".to_owned(),
    };
    let printed = match single_instance::send(&verb) {
        Ok(single_instance::Reply::Ok) => return 0,
        Ok(single_instance::Reply::NowPlaying(snapshot)) => match output {
            Output::Raw => format!("{snapshot}\n"),
            Output::Json => format!("{}\n", now_playing_json(&snapshot)),
            Output::Uris { track, context } => now_playing_uris(&snapshot, track, context),
            Output::Readable => format!("{}\n", format_now_playing(&snapshot)),
        },
        Ok(single_instance::Reply::Devices(snapshot)) => {
            if output == Output::Raw {
                format!("{snapshot}\n")
            } else {
                format_devices(&snapshot)
            }
        }
        Err(error) => {
            eprintln!("Spotifast is not running or does not support remote control: {error}");
            return 1;
        }
    };
    write_reply(&mut std::io::stdout().lock(), &printed)
}

/// Writes a command's reply to standard output. A reader that stops early,
/// such as `head`, closes the pipe; that ends the command quietly instead of
/// panicking as `println!` does.
fn write_reply(out: &mut impl std::io::Write, text: &str) -> i32 {
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => 0,
        Err(error) if error.kind() == std::io::ErrorKind::BrokenPipe => 0,
        Err(error) => {
            eprintln!("cannot print the reply: {error}");
            1
        }
    }
}

/// The desktop entry's name, which the window's app id has to match for the
/// desktop to find its icon: inside a Flatpak the entry is exported under the
/// sandbox's app id, which Flatpak always sets in `FLATPAK_ID`.
#[cfg(target_os = "linux")]
fn desktop_entry() -> String {
    fastframe_now_playing::desktop_entry("spotifast")
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Output {
    Readable,
    Raw,
    Json,
    Uris { track: bool, context: bool },
}

struct NowPlayingFields<'a> {
    state: &'a str,
    title: &'a str,
    artists: &'a str,
    album: &'a str,
    position_ms: u32,
    duration_ms: u32,
    volume: u8,
    shuffle: &'a str,
    repeat: &'a str,
    art_url: &'a str,
    saved: &'a str,
    device: &'a str,
    track_uri: &'a str,
    context_uri: &'a str,
}

impl<'a> NowPlayingFields<'a> {
    fn parse(snapshot: &'a str) -> Self {
        let mut fields = snapshot.split('\t');
        let mut text = || fields.next().unwrap_or_default();
        Self {
            state: text(),
            title: text(),
            artists: text(),
            album: text(),
            position_ms: text().parse().unwrap_or(0),
            duration_ms: text().parse().unwrap_or(0),
            volume: text().parse().unwrap_or(0),
            shuffle: text(),
            repeat: text(),
            art_url: text(),
            saved: text(),
            device: text(),
            track_uri: text(),
            context_uri: text(),
        }
    }

    fn active(&self) -> bool {
        matches!(self.state, "playing" | "paused")
    }
}

/// The `nowplaying` snapshot as one human-readable line.
fn format_now_playing(snapshot: &str) -> String {
    let now = NowPlayingFields::parse(snapshot);
    if !now.active() {
        return "Nothing playing".to_owned();
    }
    let clock = |ms: u32| format!("{}:{:02}", ms / 60_000, ms % 60_000 / 1000);
    let mark = if now.state == "playing" { "▶" } else { "⏸" };
    format!(
        "{mark} {} — {}  [{} / {}]",
        now.title,
        now.artists,
        clock(now.position_ms),
        clock(now.duration_ms)
    )
}

fn now_playing_json(snapshot: &str) -> String {
    let now = NowPlayingFields::parse(snapshot);
    if !now.active() {
        return serde_json::json!({ "state": single_instance::NOTHING_PLAYING }).to_string();
    }
    let text = |value: &'_ str| (!value.is_empty()).then(|| value.to_owned());
    let saved = match now.saved {
        "yes" => Some(true),
        "no" => Some(false),
        _ => None,
    };
    serde_json::json!({
        "state": now.state,
        "title": now.title,
        "artists": now.artists,
        "album": now.album,
        "position_ms": now.position_ms,
        "duration_ms": now.duration_ms,
        "volume": now.volume,
        "shuffle": now.shuffle == "on",
        "repeat": now.repeat,
        "art_url": text(now.art_url),
        "saved": saved,
        "device": text(now.device),
        "track_uri": text(now.track_uri),
        "context_uri": text(now.context_uri),
    })
    .to_string()
}

fn now_playing_uris(snapshot: &str, track: bool, context: bool) -> String {
    let now = NowPlayingFields::parse(snapshot);
    let (track_uri, context_uri) = match now.active() {
        true => (now.track_uri, now.context_uri),
        false => ("", ""),
    };
    [(track, track_uri), (context, context_uri)]
        .into_iter()
        .filter(|(wanted, _)| *wanted)
        .map(|(_, uri)| format!("{uri}\n"))
        .collect()
}

/// The `devices` snapshot as one line per device, the active one marked.
/// The id comes first because `spotifast transfer` is what it is for.
fn format_devices(snapshot: &str) -> String {
    let Ok(devices) = serde_json::from_str::<Vec<serde_json::Value>>(snapshot) else {
        return String::new();
    };
    let field =
        |device: &serde_json::Value, key: &str| device[key].as_str().unwrap_or_default().to_owned();
    devices
        .iter()
        .map(|device| {
            format!(
                "{}{}\t{}\t{}\n",
                if device["active"].as_bool().unwrap_or(false) {
                    "* "
                } else {
                    "  "
                },
                field(device, "id"),
                field(device, "name"),
                field(device, "kind"),
            )
        })
        .collect()
}

pub(crate) fn run() -> eframe::Result<()> {
    // First of all: `--apply-update <job>` makes this process the update
    // helper, which installs and exits; otherwise the receipt and error an
    // update relaunch carries are taken out of the arguments.
    let launch = fastframe_update::intercept(&spotifast::updates::CONFIG);
    // Before any output is listed or opened.
    spotifast::sink::name_in_mixers();
    // A MilkDrop child launch is a bare visualiser window, not the app: it has
    // its own event loop and OpenGL context, reads the sound from a shared
    // buffer, and never touches the app's state. Handle it before anything
    // else, including the argument parser, which does not know its flags.
    #[cfg(feature = "milkdrop")]
    if let Some(args) = spotifast::milkdrop::child::Args::parse() {
        std::process::exit(spotifast::milkdrop::child::run(args));
    }

    let cli = Cli::from_arg_matches(&Cli::command().get_matches_from(&launch.arguments))
        .unwrap_or_else(|error| error.exit());
    // Demo mode invents plays, settings, and a signed-in account. Without a
    // folder of its own it would write them into the real profile, where
    // they would pass for the user's history.
    #[cfg(feature = "demo")]
    let cli = if (cli.demo || cli.demo_shot.is_some()) && cli.demo_data.is_none() {
        Cli {
            demo_data: Some(
                std::env::temp_dir().join(format!("spotifast-demo-{}", std::process::id())),
            ),
            ..cli
        }
    } else {
        cli
    };
    // A control launch is a client, not a second app: talk to the running
    // instance and exit before touching the log file it is writing to.
    if let Some(control) = cli.control {
        std::process::exit(run_control(control));
    }
    // A link is read before anything starts: one that is not a Spotify
    // link ends the launch here rather than reaching the running instance.
    let link = cli
        .link
        .as_deref()
        .map(|text| match spotifast::link::parse(text) {
            Some(uri) => uri,
            None => {
                eprintln!("not a Spotify link: {text}");
                std::process::exit(2);
            }
        });
    // The application (audio engine, Web API, MPRIS, tray) outlives any
    // window. Closing to the tray destroys the window and the shell below
    // creates a new one when the tray or MPRIS asks for it. Plain window
    // lifecycle, portable across desktops.
    let waker = backend::Waker::default();

    // A second launch surfaces the instance already running instead of
    // starting a rival one. Held for the lifetime of the process.
    #[cfg(feature = "demo")]
    let demo = cli.demo || cli.demo_shot.is_some();
    #[cfg(feature = "demo")]
    let guarded = !demo;
    #[cfg(not(feature = "demo"))]
    let guarded = true;
    let instance = if guarded {
        let hidden = cli.start_hidden && link.is_none();
        match single_instance::acquire(&waker, link.as_deref(), hidden) {
            single_instance::Outcome::Only(guard) => Some(guard),
            single_instance::Outcome::Surfaced if hidden => {
                log::info!("Spotifast is already running");
                return Ok(());
            }
            single_instance::Outcome::Surfaced => {
                log::info!("Spotifast is already running; asked it to show its window");
                return Ok(());
            }
        }
    } else {
        None
    };
    let default_filter = if cli.verbose {
        "info,librespot=info,spotifast=debug"
    } else {
        // Which system face draws each script the interface font lacks,
        // one line per script at startup, for reports of odd-looking text.
        "warn,spotifast=info,fastframe_fonts=info"
    };
    #[cfg(feature = "demo")]
    let demo_dirs = cli.demo_data.as_ref().map(|base| paths::AppDirs {
        config: base.join("config"),
        state: base.join("state"),
        cache: base.join("cache"),
    });
    #[cfg(not(feature = "demo"))]
    let demo_dirs: Option<paths::AppDirs> = None;
    // Now that this is the running copy: a portable copy's own folder, made
    // the first time from the per-user one (#703), or the per-user one.
    let folders = match demo_dirs {
        Some(dirs) => paths::Found::given(dirs),
        None => paths::AppDirs::discover(),
    };
    let dirs = folders.dirs.clone();
    let window_file = folders.window_file();
    let dirs_ready = dirs.ensure();
    // Launched from a desktop, stderr goes nowhere; keep the run's log where
    // a bug report can find it, and a line per panic in the panic log (with
    // any link in its message removed: a URL can carry a token).
    if let Err(error) = fastframe_log::Logging::new("spotifast", env!("CARGO_PKG_VERSION"))
        .filter(default_filter)
        .file(dirs.log_file())
        // A repeated warning once grew the log to 155 GB (#1233). 10 MiB
        // holds days of ordinary use and a verbose run's detail, and still
        // attaches to a GitHub issue (25 MB per file). Past it the file
        // becomes spotifast.1.log and a new one starts.
        .max_file_size(10 * 1024 * 1024)
        .panic_log(dirs.panic_log())
        .panic_message(fastframe_log::PanicMessage::Redacted(
            fastframe_log::redact::links,
        ))
        .init()
    {
        eprintln!("not logging: {error}");
    }
    folders.log();
    if let Err(error) = dirs_ready {
        log::warn!("unable to create the application directories: {error}");
    }
    // A Cargo run has no app bundle to supply its Dock icon. Use the same
    // artwork as the packaged app; Fastframe preserves a bundle's own icon.
    #[cfg(target_os = "macos")]
    if let Err(error) = fastframe_dock::set_icon(include_bytes!("../packaging/macos/icon-1024.png"))
    {
        log::warn!("unable to set the Dock icon: {error}");
    }
    let mut settings = settings::Settings::load(&dirs.settings_file());
    // An update an earlier run downloaded installs now, before anything
    // opens, when it installs on its own. The helper relaunches the new
    // version with this launch's link and options; it shows the window,
    // as every restart after an update does, to confirm it started.
    if guarded {
        let newest_run = spotifast::updates::policy::newest_run(
            spotifast::updates::VERSION,
            settings.newest_run.as_deref(),
        );
        let relaunch =
            relaunch_arguments(cli.link.as_deref(), cli.device_name.as_deref(), cli.verbose);
        if spotifast::updates::install_kept(
            settings.update_automatically,
            Some(&newest_run),
            relaunch,
        ) {
            drop(instance);
            return Ok(());
        }
    }
    if let Some(name) = cli.device_name {
        settings.device_name = name;
    }
    fastframe_titlebar::init();
    fastframe_titlebar::set_enabled(settings.custom_titlebar);
    // Colour emoji: the fonts are found off this thread. A demo capture
    // draws every picture in the frame that shows it.
    #[cfg(feature = "demo")]
    spotifast::emoji::install(demo);
    #[cfg(not(feature = "demo"))]
    spotifast::emoji::install(false);
    // macOS delivers links as Apple Events; install before the event loop.
    #[cfg(target_os = "macos")]
    if let Some(guard) = &instance {
        spotifast::mac_links::install(guard.commands(), waker.clone());
    }

    // A capture run is a throwaway process next to the real one: no tray
    // icon of its own, and no second MPRIS service to fight over media keys.
    #[allow(unused_mut)]
    let mut options = app::AppOptions::default();
    #[cfg(feature = "demo")]
    if demo {
        options.restore_sign_in = false;
        // A demo never reads or changes the real login registration.
        options.autostart = false;
    }
    #[cfg(feature = "demo")]
    if cli.demo_shot.is_some() {
        options = app::AppOptions {
            media_controls: false,
            restore_sign_in: false,
            tray: false,
            autostart: false,
        };
    }
    #[cfg(windows)]
    let desktop_surfaces = options.media_controls;
    // Out of the Dock before AppKit finishes launching, so a packaged app
    // that Settings keeps out of it starts in the menu bar only (#837).
    // Each window applies the setting again.
    #[cfg(target_os = "macos")]
    if !app::shows_in_dock(settings.mac_show_in_dock, options.tray) {
        fastframe_dock::set_dock_icon_visible(false);
    }
    #[allow(unused_mut)]
    let mut app = app::App::new(&waker, dirs, settings, options);
    if guarded {
        app.remember_newest_run();
        app.enable_desktop_themes();
    }
    #[cfg(feature = "demo")]
    let load_themes = guarded || cli.demo_data.is_some();
    #[cfg(not(feature = "demo"))]
    let load_themes = true;
    if load_themes {
        app.load_custom_themes(&waker);
    }
    let receipt_shown = launch.receipt.is_some();
    app.update_receipt = launch.receipt;
    if let Some(error) = launch.error {
        app.report_update_failure(error);
    }
    if let Some(guard) = &instance {
        app.set_remote_control(guard);
    }
    let link_given = link.is_some();
    if let Some(uri) = link {
        app.open_link(uri);
    }
    #[cfg(feature = "demo")]
    if demo {
        spotifast::demo::populate(&mut app);
        spotifast::demo::apply_flags(&mut app, cli.demo_page.as_deref(), cli.demo_show.as_deref());
        if let Some(feed) = &cli.demo_update_feed {
            match fastframe_update::Source::local(feed) {
                Ok(source) => app.update_source = source,
                Err(error) => {
                    eprintln!("{error:#}");
                    std::process::exit(2);
                }
            }
            app.update_restart_arguments =
                vec!["--demo".into(), "--demo-page".into(), "settings".into()];
            if let Some(base) = &cli.demo_data {
                app.update_restart_arguments
                    .extend(["--demo-data".into(), base.to_string_lossy().into_owned()]);
            }
            app.actions.push(spotifast::model::Action::CheckForUpdates);
        }
        if let Some(locale) = cli.demo_language {
            app.settings.language = spotifast::settings::LanguageChoice::Locale(locale);
            app.locale = locale;
        }
    }
    #[cfg(feature = "demo")]
    let shot = cli.demo_shot.clone().map(|path| Shot {
        path,
        due: std::time::Instant::now() + std::time::Duration::from_millis(cli.demo_shot_delay),
        asked: false,
    });
    #[cfg(feature = "demo")]
    let demo_drag = cli
        .demo_drag
        .map(|[from, to]| DemoDrag {
            from,
            to,
            frame: 0,
            click: false,
        })
        .or(cli.demo_click.map(|at| DemoDrag {
            from: at,
            to: at,
            frame: 0,
            click: true,
        }));
    #[cfg(feature = "demo")]
    let demo_inner = cli.demo_size;
    #[cfg(feature = "demo")]
    spotifast::window::set_fixed_size(demo_inner.is_some());
    #[cfg(feature = "demo")]
    let demo_storage = app.dirs.cache.join("demo-window.ron");
    // A start at login in the tray. A link asked to be seen, so it opens
    // the window; so does a restart after an update, which shows its
    // receipt. Without a tray the app opens the window itself
    // (`Resident::start_hidden`).
    #[cfg(feature = "demo")]
    let start_hidden = start_hidden(cli.start_hidden, link_given, demo, receipt_shown);
    #[cfg(not(feature = "demo"))]
    let start_hidden = start_hidden(cli.start_hidden, link_given, false, receipt_shown);
    // From here a polite SIGTERM quits like Quit, stopping Soloist and
    // saving the state, rather than ending the process where it stands.
    spotifast::terminate::listen(waker.clone());
    let shell = fastframe_shell::Shell::new(app, &waker).start_hidden(start_hidden);
    // The menu-bar item answers only while AppKit's loop runs. Elsewhere
    // nothing needs the main thread between headless ticks, so the shell
    // sleeps until the waker wakes it.
    #[cfg(target_os = "macos")]
    let shell = shell.idle(fastframe_tray::idle);
    shell.run(|lease| {
        #[cfg(windows)]
        let creator_waker = waker.clone();
        #[cfg(feature = "demo")]
        let creator_shot = shot.clone();
        let mini = lease.peek(MiniWindow::wanted);
        let geometry = lease.peek(main_geometry);
        let locale = lease.peek(|app| app.locale);
        #[cfg(feature = "demo")]
        let options = {
            let options = native_options(
                shot.is_some() && mini.is_none() && demo_inner.is_none(),
                mini,
                demo_inner,
                geometry,
            );
            if demo {
                demo_native_options(options, demo_storage.clone())
            } else {
                options
            }
        };
        #[cfg(not(feature = "demo"))]
        let options = native_options(false, mini, None, geometry);
        let options = profile_options(options, window_file.clone());
        #[cfg(windows)]
        let thumbbar_enabled = desktop_surfaces && options.viewport.taskbar != Some(false);
        #[cfg(target_os = "linux")]
        let hide_from_taskbar = options.viewport.taskbar == Some(false);
        // Without the wgpu feature OpenGL is the only renderer, so there is
        // one try and each of these is asked for once. When it cannot draw,
        // fastframe-graphics says why in a native dialog rather than letting
        // the app quit without a word.
        let mut options = Some(options);
        let mut creator: Option<eframe::AppCreator<'_>> = Some(Box::new(move |cc| {
            if let Some(gl) = &cc.gl {
                use eframe::glow::HasContext;
                // eframe has made this window's GL context current
                // before calling the app creator. These identify the
                // renderer actually selected, which may differ from
                // the listed GPU.
                unsafe {
                    log::info!(
                        "OpenGL renderer: {}; vendor: {}; version: {}",
                        gl.get_parameter_string(eframe::glow::RENDERER),
                        gl.get_parameter_string(eframe::glow::VENDOR),
                        gl.get_parameter_string(eframe::glow::VERSION)
                    );
                }
            }
            let mut app = lease.take(&cc.egui_ctx);
            // Built once per window, before the first frame; the
            // handler wakes the loop so a menu pick is not held until
            // the next repaint.
            #[cfg(target_os = "macos")]
            {
                spotifast::mac_touchbar_crash_guard::install();
                spotifast::mac_menu::init();
                let ctx = cc.egui_ctx.clone();
                spotifast::mac_menu::set_waker(move || ctx.request_repaint());

                spotifast::notch::init();
                let ctx_notch = cc.egui_ctx.clone();
                spotifast::notch::set_waker(move || ctx_notch.request_repaint());
            }
            {
                use raw_window_handle::HasDisplayHandle;
                if let Ok(display) = cc.display_handle() {
                    app.window_level_supported =
                        spotifast::window::supports_window_level(display.as_raw());
                    app.taskbar_hiding_supported =
                        spotifast::window::supports_hiding_from_taskbar(display.as_raw());
                }
            }
            // winit hides a taskbar button on Windows only; X11 is
            // asked here, while the window is still unmapped.
            #[cfg(target_os = "linux")]
            if hide_from_taskbar {
                use raw_window_handle::HasWindowHandle;
                if let Ok(handle) = cc.window_handle() {
                    spotifast::window::skip_x11_taskbar(handle.as_raw());
                }
            }
            app.attach(&cc.egui_ctx);
            #[cfg(windows)]
            let thumbbar = {
                use raw_window_handle::{HasWindowHandle, RawWindowHandle};
                let mut toolbar = spotifast::thumbbar::ThumbBar::new();
                if thumbbar_enabled
                    && let Ok(handle) = cc.window_handle()
                    && let RawWindowHandle::Win32(window) = handle.as_raw()
                {
                    let wake = creator_waker.clone();
                    // The shell and toolbar share this window's thread
                    // and lifetime; the toolbar is detached on shell
                    // drop.
                    unsafe { toolbar.attach(window.hwnd.get(), move || wake.wake()) };
                }
                toolbar
            };
            Ok(Box::new(Shell {
                app,
                recovery_checked: false,
                #[cfg(windows)]
                thumbbar,
                #[cfg(feature = "demo")]
                shot: creator_shot.clone(),
                #[cfg(feature = "demo")]
                drag: demo_drag,
                stalls: fastframe_shell::StallWatch::default(),
                screen_asked: None,
            }))
        }));
        fastframe_graphics::Graphics::new("Spotifast")
            .help(spotifast::window::DOWNLOAD_PAGE)
            .dialog(move |trouble| spotifast::window::no_window_dialog(locale, trouble))
            .run_native(
                || options.take().expect("one try opens the window"),
                || creator.take().expect("one try opens the window"),
            )
            .inspect_err(|error| log::error!("Native window failed: {error}"))
    })
}

/// The Winamp mini player's window, when that is the window to open.
struct MiniWindow {
    /// A first size; the window corrects it once it knows the display.
    size: egui::Vec2,
    /// Where it was. Only the position is used: the skin sets the size,
    /// and the mini player is never maximized.
    geometry: Geometry,
    on_top: bool,
    taskbar: bool,
    storage_path: std::path::PathBuf,
}

impl MiniWindow {
    fn wanted(app: &app::App) -> Option<Self> {
        app.settings.winamp_window.then(|| Self {
            size: spotifast::ui::winamp::initial_size(&app.settings, &app.winamp.skin),
            geometry: Geometry {
                position: app.winamp.geometry.position,
                ..Geometry::default()
            },
            on_top: app.settings.winamp_on_top,
            taskbar: app.settings.winamp_show_taskbar,
            storage_path: app.dirs.cache.join("winamp.ron"),
        })
    }
}

/// What the new version starts with after an update installed at start:
/// the link this launch opens and the options that change the session.
fn relaunch_arguments(link: Option<&str>, device_name: Option<&str>, verbose: bool) -> Vec<String> {
    let mut arguments = Vec::new();
    if let Some(name) = device_name {
        arguments.extend(["--device-name".to_owned(), name.to_owned()]);
    }
    if verbose {
        arguments.push("--verbose".to_owned());
    }
    // Never after `--`: the helper adds `--update-receipt` after these, and
    // `fastframe_update::intercept` reads no flag past `--`. A link given
    // here already parsed as a link, so it can't be taken for a flag.
    if let Some(link) = link {
        arguments.push(link.to_owned());
    }
    arguments
}

/// The main window's remembered geometry. A demo run opens at its default
/// size, wherever the window manager puts it.
/// Whether the first window waits in the tray: asked for (a start at login
/// in the tray), with no link to show, outside a demo, and not a restart
/// after an update, which shows what it installed.
fn start_hidden(requested: bool, link: bool, demo: bool, receipt: bool) -> bool {
    requested && !link && !demo && !receipt
}

fn main_geometry(app: &app::App) -> Geometry {
    if app.offline {
        Geometry::default()
    } else {
        app.window_geometry
    }
}

const fn main_window_decorated(custom_titlebar: bool) -> bool {
    !custom_titlebar
}

#[cfg(any(test, feature = "demo"))]
fn parse_demo_size(spec: &str) -> Result<[f32; 2], String> {
    let (width, height) = spec
        .split_once(['x', 'X'])
        .ok_or_else(|| format!("expected WIDTHxHEIGHT, got {spec}"))?;
    let width: f32 = width
        .trim()
        .parse()
        .map_err(|_| format!("invalid width in {spec}"))?;
    let height: f32 = height
        .trim()
        .parse()
        .map_err(|_| format!("invalid height in {spec}"))?;
    if width < 1.0 || height < 1.0 {
        return Err(format!("size must be at least 1x1, got {spec}"));
    }
    Ok([width, height])
}

#[cfg(feature = "demo")]
fn parse_demo_point(point: &str) -> Result<egui::Pos2, String> {
    let (x, y) = point
        .split_once(',')
        .ok_or_else(|| format!("expected X,Y, got {point}"))?;
    let x: f32 = x
        .trim()
        .parse()
        .map_err(|_| format!("invalid x in {point}"))?;
    let y: f32 = y
        .trim()
        .parse()
        .map_err(|_| format!("invalid y in {point}"))?;
    Ok(egui::pos2(x, y))
}

#[cfg(feature = "demo")]
fn parse_demo_drag(spec: &str) -> Result<[egui::Pos2; 2], String> {
    let (from, to) = spec
        .split_once(':')
        .ok_or_else(|| format!("expected X,Y:X,Y, got {spec}"))?;
    Ok([parse_demo_point(from)?, parse_demo_point(to)?])
}

/// The window to open: the mini player when `mini` says so, else the main
/// window, at the demo's fixed `inner_size` or where `geometry` remembers.
fn native_options(
    fullscreen: bool,
    mini: Option<MiniWindow>,
    inner_size: Option<[f32; 2]>,
    geometry: Geometry,
) -> eframe::NativeOptions {
    // The app keeps the mini player's position and shaded size separately.
    // Its closing window must not replace the main window's eframe geometry.
    let persist_window = mini.is_none();
    // Disabling saving does not disable eframe's startup restore. Give the
    // mini player its own path, and Shell disables its egui-memory saving too,
    // so it neither reads the main window's geometry nor creates a state file.
    let persistence_path = mini.as_ref().map(|mini| mini.storage_path.clone());
    #[cfg(target_os = "linux")]
    // Keep the native profile path even when Flatpak supplies its app ID.
    let persistence_path = persistence_path.or_else(paths::installed_window_file);
    #[cfg(target_os = "linux")]
    let app_id = desktop_entry();
    #[cfg(not(target_os = "linux"))]
    let app_id = "spotifast";
    let icon = if cfg!(target_os = "macos") {
        // macOS takes the dock icon from the bundle's .icns, which is the
        // 1024px drawing with the platform's rounding. Setting a window
        // icon there replaces it with this flat 128px square.
        egui::IconData::default()
    } else {
        app_icon()
    };
    let viewport = egui::ViewportBuilder::default()
        .with_title("Spotifast")
        .with_app_id(app_id)
        .with_taskbar(true)
        .with_icon(icon);
    let viewport = match mini {
        Some(mini) => {
            let level = app::on_top_window_level(mini.on_top);
            // See-through, for skins that are not rectangles; the skin
            // paints every pixel that is the window. MilkDrop runs in its own
            // process, so nothing else shares this window's surface.
            let viewport = viewport
                .with_decorations(false)
                .with_transparent(true)
                .with_resizable(false)
                .with_maximize_button(false)
                .with_inner_size(mini.size)
                .with_min_inner_size(mini.size)
                .with_max_inner_size(mini.size)
                .with_window_level(level);
            // egui applies this native attribute on Windows only; the app
            // creator asks X11 itself (window::skip_x11_taskbar).
            let viewport = viewport.with_taskbar(mini.taskbar);
            // Where it was, before the window exists. A position on no
            // connected display is dropped on macOS, and moved back onto one
            // on the first frame elsewhere (recover_offscreen).
            Geometry {
                position: mini.geometry.position,
                ..Geometry::default()
            }
            .apply(viewport)
        }
        None => {
            let size = inner_size.unwrap_or([1240.0, 800.0]);
            let viewport = viewport
                // macOS: no title bar strip above the app. The content runs to
                // the top edge and the traffic lights float over it, the way
                // every other music player on the platform looks; the interface
                // leaves room for them with `theme::titlebar_inset`.
                .with_fullsize_content_view(true)
                .with_titlebar_shown(false)
                .with_title_shown(false)
                // Windows has no equivalent to macOS's floating traffic lights.
                // Removing its decorations lets the app surface fill the window.
                .with_decorations(main_window_decorated(fastframe_titlebar::enabled()))
                .with_inner_size(size)
                .with_min_inner_size(inner_size.unwrap_or(spotifast::window::MAIN_MIN_SIZE))
                .with_fullscreen(fullscreen);
            if inner_size.is_some() {
                viewport.with_max_inner_size(size)
            } else {
                // The size, position and maximized state it was left in,
                // before the window exists. eframe's own saved window, where
                // there is one, still wins over this.
                geometry.apply(viewport)
            }
        }
    };
    eframe::NativeOptions {
        viewport,
        persist_window,
        persistence_path,
        ..Default::default()
    }
}

/// Points the main window at `window_file`, which a portable copy keeps in
/// its own folder.
fn profile_options(
    mut options: eframe::NativeOptions,
    window_file: Option<std::path::PathBuf>,
) -> eframe::NativeOptions {
    if options.persist_window {
        options.persistence_path = window_file;
    }
    options
}

#[cfg(any(test, feature = "demo"))]
fn demo_native_options(
    mut options: eframe::NativeOptions,
    storage: std::path::PathBuf,
) -> eframe::NativeOptions {
    // Saving and loading are separate in eframe. An unused, unsaved path
    // prevents the normal profile's geometry and zoom from entering a demo.
    options.persistence_path = Some(storage);
    options.persist_window = false;
    options
}

#[cfg(test)]
mod native_window_tests {
    use super::*;

    /// A reader that closes the pipe early ends the command quietly.
    #[test]
    fn a_closed_pipe_ends_a_reply_quietly() {
        struct Closed;
        impl std::io::Write for Closed {
            fn write(&mut self, _: &[u8]) -> std::io::Result<usize> {
                Err(std::io::ErrorKind::BrokenPipe.into())
            }
            fn flush(&mut self) -> std::io::Result<()> {
                Ok(())
            }
        }
        assert_eq!(write_reply(&mut Closed, "playing\n"), 0);
        let mut buffer = Vec::new();
        assert_eq!(write_reply(&mut buffer, "playing\n"), 0);
        assert_eq!(buffer, b"playing\n");
    }

    #[test]
    fn window_geometry_is_kept_without_touching_demo_storage() {
        let window_file = std::path::PathBuf::from("spotifast-data/state/app.ron");
        let main = profile_options(
            native_options(false, None, None, Geometry::default()),
            Some(window_file.clone()),
        );
        assert_eq!(main.persistence_path, Some(window_file.clone()));
        let demo_path = std::path::PathBuf::from("temporary/demo.ron");
        let demo = profile_options(
            demo_native_options(
                native_options(false, None, None, Geometry::default()),
                demo_path.clone(),
            ),
            Some(window_file),
        );
        assert_eq!(demo.persistence_path, Some(demo_path));
    }

    #[test]
    fn launcher_identity_preserves_main_and_mini_storage() {
        let main = native_options(false, None, None, Geometry::default());
        let mini_path = std::path::PathBuf::from("cache/winamp.ron");
        let mini = native_options(
            false,
            Some(MiniWindow {
                size: egui::vec2(550.0, 232.0),
                geometry: Geometry::default(),
                on_top: false,
                taskbar: true,
                storage_path: mini_path.clone(),
            }),
            None,
            Geometry::default(),
        );
        #[cfg(target_os = "linux")]
        {
            let id = desktop_entry();
            assert_eq!(main.viewport.app_id.as_deref(), Some(id.as_str()));
            assert_eq!(mini.viewport.app_id, main.viewport.app_id);
            assert_eq!(main.persistence_path, paths::installed_window_file());
        }
        #[cfg(not(target_os = "linux"))]
        {
            assert_eq!(main.viewport.app_id.as_deref(), Some("spotifast"));
            assert_eq!(mini.viewport.app_id, main.viewport.app_id);
            assert_eq!(main.persistence_path, None);
        }
        assert_eq!(mini.persistence_path, Some(mini_path));
        assert!(main.persist_window);
        assert!(!mini.persist_window);
    }

    /// The main window opens with the size, position and maximized state it
    /// was left in, set before it exists; a demo's fixed size wins.
    #[test]
    fn the_main_window_opens_where_it_was_left() {
        let geometry = Geometry {
            size: Some([1100.0, 700.0]),
            position: Some([100.0, 150.0]),
            maximized: true,
        };
        let options = native_options(false, None, None, geometry);
        assert_eq!(options.viewport.inner_size, Some(egui::vec2(1100.0, 700.0)));
        assert_eq!(options.viewport.position, Some(egui::pos2(100.0, 150.0)));
        assert_eq!(options.viewport.maximized, Some(true));

        let fresh = native_options(false, None, None, Geometry::default());
        assert_eq!(fresh.viewport.inner_size, Some(egui::vec2(1240.0, 800.0)));
        assert_eq!(fresh.viewport.position, None);
        assert_eq!(fresh.viewport.maximized, None);

        let demo = native_options(false, None, Some([760.0, 520.0]), geometry);
        assert_eq!(demo.viewport.inner_size, Some(egui::vec2(760.0, 520.0)));
        assert_eq!(demo.viewport.position, None);
        assert_eq!(demo.viewport.maximized, None);
    }

    /// The mini player takes only its position from what was remembered: the
    /// skin sets its size, and it is never maximized.
    #[test]
    fn the_mini_player_takes_only_its_position() {
        let mini = MiniWindow {
            size: egui::vec2(550.0, 232.0),
            geometry: Geometry {
                size: Some([1100.0, 700.0]),
                position: Some([300.0, 200.0]),
                maximized: true,
            },
            on_top: false,
            taskbar: true,
            storage_path: "cache/winamp.ron".into(),
        };
        let options = native_options(false, Some(mini), None, Geometry::default());
        assert_eq!(options.viewport.inner_size, Some(egui::vec2(550.0, 232.0)));
        assert_eq!(options.viewport.position, Some(egui::pos2(300.0, 200.0)));
        assert_eq!(options.viewport.maximized, None);
    }

    #[test]
    fn only_the_main_window_persists_framework_geometry() {
        assert!(native_options(false, None, None, Geometry::default()).persist_window);
        for shaded in [false, true] {
            let settings = settings::Settings {
                winamp_shaded: shaded,
                skin_scale: Some(2),
                ..Default::default()
            };
            let size =
                spotifast::ui::winamp::initial_size(&settings, &spotifast::skin::Skin::builtin());
            let options = native_options(
                false,
                Some(MiniWindow {
                    size,
                    geometry: Geometry {
                        position: Some([300.0, 200.0]),
                        ..Geometry::default()
                    },
                    on_top: false,
                    taskbar: true,
                    storage_path: std::path::PathBuf::from("cache/winamp.ron"),
                }),
                None,
                Geometry::default(),
            );
            assert!(
                !options.persist_window,
                "mini geometry must not overwrite main"
            );
            assert_eq!(options.viewport.inner_size, Some(size));
            assert_eq!(options.viewport.position, Some(egui::pos2(300.0, 200.0)));
            assert!(options.persistence_path.is_some());
        }
    }

    #[test]
    fn main_window_uses_the_platform_decoration_policy() {
        let options = native_options(false, None, None, Geometry::default());
        assert_eq!(
            options.viewport.decorations,
            Some(!fastframe_titlebar::enabled())
        );
        assert_eq!(options.viewport.fullsize_content_view, Some(true));
        assert_eq!(options.viewport.titlebar_shown, Some(false));
        assert_eq!(options.viewport.title_shown, Some(false));
    }

    /// Both windows ask for vsync: AppKit resize animations need it, and on
    /// Wayland eframe paces frames by the compositor's frame callbacks
    /// instead of waiting in the swap, so a hidden window cannot block (#266).
    #[test]
    fn windows_wait_for_vsync() {
        assert!(
            native_options(false, None, None, Geometry::default())
                .glow_options
                .vsync
        );
        let mini = MiniWindow {
            size: egui::vec2(550.0, 232.0),
            geometry: Geometry::default(),
            on_top: false,
            taskbar: true,
            storage_path: "cache/winamp.ron".into(),
        };
        assert!(
            native_options(false, Some(mini), None, Geometry::default())
                .glow_options
                .vsync
        );
    }

    #[test]
    fn hiding_the_mini_taskbar_button_never_hides_the_main_window_button() {
        for taskbar in [false, true] {
            let mini = MiniWindow {
                size: egui::vec2(550.0, 232.0),
                geometry: Geometry {
                    position: Some([123.0, 456.0]),
                    ..Geometry::default()
                },
                on_top: true,
                taskbar,
                storage_path: "cache/winamp.ron".into(),
            };
            let options = native_options(false, Some(mini), None, Geometry::default());
            assert_eq!(options.viewport.taskbar, Some(taskbar));
            assert_eq!(options.viewport.position, Some(egui::pos2(123.0, 456.0)));
            assert_eq!(options.viewport.inner_size, Some(egui::vec2(550.0, 232.0)));
            assert_eq!(
                options.viewport.window_level,
                Some(egui::WindowLevel::AlwaysOnTop)
            );
            assert_eq!(
                native_options(false, None, None, Geometry::default())
                    .viewport
                    .taskbar,
                Some(true)
            );
        }
    }

    #[cfg(feature = "demo")]
    #[test]
    fn demo_drag_presses_at_the_first_point_and_holds_at_the_second() {
        let [from, to] = parse_demo_drag("10,20:110, 220").unwrap();
        assert_eq!(
            (from, to),
            (egui::pos2(10.0, 20.0), egui::pos2(110.0, 220.0))
        );
        assert!(parse_demo_drag("10,20").is_err());
        assert!(parse_demo_drag("10:20").is_err());
        let mut drag = DemoDrag {
            from,
            to,
            frame: 0,
            click: false,
        };
        let frames: Vec<_> = (0..=DemoDrag::rest() + DemoDrag::GLIDE + 5)
            .map(|_| drag.events())
            .collect();
        let presses = frames
            .iter()
            .flatten()
            .filter(|event| matches!(event, egui::Event::PointerButton { pressed: true, .. }))
            .count();
        assert_eq!(presses, 1, "one press, never a release");
        assert!(
            !frames
                .iter()
                .flatten()
                .any(|event| matches!(event, egui::Event::PointerButton { pressed: false, .. }))
        );
        assert_eq!(frames[0][0], egui::Event::PointerMoved(from));
        assert_eq!(frames.last().unwrap()[0], egui::Event::PointerMoved(to));
    }

    #[cfg(feature = "demo")]
    #[test]
    fn demo_click_presses_and_releases_once_where_it_points() {
        let at = parse_demo_point("30, 40").unwrap();
        assert_eq!(at, egui::pos2(30.0, 40.0));
        assert!(parse_demo_point("30").is_err());
        let mut click = DemoDrag {
            from: at,
            to: at,
            frame: 0,
            click: true,
        };
        let events: Vec<_> = (0..=DemoDrag::rest() + DemoDrag::GLIDE + 5)
            .flat_map(|_| click.events())
            .collect();
        let buttons: Vec<bool> = events
            .iter()
            .filter_map(|event| match event {
                egui::Event::PointerButton { pressed, pos, .. } if *pos == at => Some(*pressed),
                _ => None,
            })
            .collect();
        assert_eq!(buttons, [true, false], "one press, then its release");
        assert!(
            events
                .iter()
                .all(|event| !matches!(event, egui::Event::PointerMoved(pos) if *pos != at))
        );
    }

    #[test]
    fn demo_size_parses_width_by_height() {
        assert_eq!(parse_demo_size("760x800").unwrap(), [760.0, 800.0]);
        assert!(parse_demo_size("wide").is_err());
        let options = native_options(false, None, Some([760.0, 800.0]), Geometry::default());
        assert_eq!(options.viewport.inner_size, Some(egui::vec2(760.0, 800.0)));
        assert_eq!(
            options.viewport.min_inner_size,
            Some(egui::vec2(760.0, 800.0))
        );
        assert_eq!(
            options.viewport.max_inner_size,
            Some(egui::vec2(760.0, 800.0))
        );
    }

    #[test]
    fn demo_window_storage_is_separate_and_never_saved() {
        let cache = std::path::PathBuf::from("isolated-demo/cache");
        for mini in [
            None,
            Some(MiniWindow {
                size: egui::vec2(550.0, 232.0),
                geometry: Geometry::default(),
                on_top: false,
                taskbar: true,
                storage_path: cache.join("winamp.ron"),
            }),
        ] {
            let options = demo_native_options(
                native_options(false, mini, Some([760.0, 520.0]), Geometry::default()),
                cache.join("demo-window.ron"),
            );
            assert_eq!(
                options.persistence_path,
                Some(cache.join("demo-window.ron"))
            );
            assert!(!options.persist_window);
            // Shell keeps this policy in its own field, so it holds even
            // after on_exit has handed the App back.
        }
    }

    #[test]
    fn only_windows_removes_the_native_frame() {
        assert!(!main_window_decorated(true));
        assert!(main_window_decorated(false));
    }
}

/// The eframe adapter around the long-lived [`app::App`]: delegates frames
/// and, when the window goes away, hands the state back for the next window.
struct Shell {
    app: fastframe_shell::Held<app::App>,
    /// Whether this window's first frame checked that a monitor shows it.
    recovery_checked: bool,
    #[cfg(windows)]
    thumbbar: spotifast::thumbbar::ThumbBar,
    /// A pending `--demo-shot` capture, if this is a screenshot run.
    #[cfg(feature = "demo")]
    shot: Option<Shot>,
    /// A drag held for `--demo-drag`, if this run shows one.
    #[cfg(feature = "demo")]
    drag: Option<DemoDrag>,
    /// Logs a warning when an update freezes the window.
    stalls: fastframe_shell::StallWatch,
    /// Where the window was when it last asked its monitor's refresh rate,
    /// and when.
    screen_asked: Option<(Option<egui::Rect>, std::time::Instant)>,
}

impl Shell {
    /// Asks the monitor showing the window how often it refreshes, for the
    /// visualizers' frame-rate dial: whenever the window moves, and
    /// otherwise once a second, as a display can change its mode in place
    /// and Wayland names the monitor only once the window is on it. A
    /// monitor with no usable answer clears the window's rate rather than
    /// keeping the last screen's, so the dial falls back to MilkDrop's.
    fn read_screen_hz(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        let place = ctx.input(|input| input.viewport().outer_rect);
        if let Some((asked, when)) = self.screen_asked
            && asked == place
            && when.elapsed() < std::time::Duration::from_secs(1)
        {
            return;
        }
        self.screen_asked = Some((place, std::time::Instant::now()));
        self.app.screen_hz = frame
            .winit_window()
            .and_then(|window| window.current_monitor())
            .and_then(|monitor| monitor.refresh_rate_millihertz())
            .and_then(spotifast::milkdrop::screen_hz)
            .unwrap_or(0);
    }

    /// One pass of the window's logic, run under the stall watch.
    fn run_logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // A window restored where no monitor shows it any more (a display
        // unplugged since) comes back onto one.
        if !std::mem::replace(&mut self.recovery_checked, true) {
            fastframe_shell::window::recover_offscreen(ctx, frame);
        }
        self.read_screen_hz(ctx, frame);
        let app = &mut *self.app;
        #[cfg(target_os = "macos")]
        for command in spotifast::mac_menu::drain_commands() {
            use spotifast::mac_menu::MenuCommand;
            use spotifast::model::{Action, Dialog, Page};
            let action = match command {
                MenuCommand::PlayPause => Action::TogglePlay,
                MenuCommand::Next => Action::Next,
                MenuCommand::Previous => Action::Previous,
                MenuCommand::SeekForward => Action::SeekBy(10_000),
                MenuCommand::SeekBackward => Action::SeekBy(-10_000),
                MenuCommand::ToggleShuffle => Action::ToggleShuffle,
                MenuCommand::CycleRepeat => Action::CycleRepeat,
                MenuCommand::VolumeUp => Action::VolumeBy(5),
                MenuCommand::VolumeDown => Action::VolumeBy(-5),
                MenuCommand::ToggleMute => Action::ToggleMute,
                MenuCommand::Home => Action::Open(Page::Home),
                MenuCommand::Search => Action::FocusSearch,
                MenuCommand::LikedSongs => Action::Open(Page::LikedSongs),
                MenuCommand::Sidebar => Action::ToggleSidebar,
                MenuCommand::Queue => Action::ToggleQueuePanel,
                MenuCommand::Settings => Action::Open(Page::Settings),
                MenuCommand::CheckForUpdates => Action::CheckForUpdates,
                MenuCommand::Shortcuts => Action::ShowDialog(Dialog::Shortcuts),
                MenuCommand::Back => Action::Back,
                MenuCommand::Forward => Action::Forward,
                MenuCommand::OpenRepo => {
                    ctx.open_url(egui::OpenUrl::new_tab("https://github.com/crmne/spotifast"));
                    continue;
                }
                // Editing goes through egui, which owns the text field
                // and the clipboard.
                MenuCommand::Cut => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestCut);
                    continue;
                }
                MenuCommand::Copy => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestCopy);
                    continue;
                }
                MenuCommand::Paste => {
                    ctx.send_viewport_cmd(egui::ViewportCommand::RequestPaste);
                    continue;
                }
                MenuCommand::SelectAll => {
                    ctx.input_mut(|input| {
                        input.events.push(egui::Event::Key {
                            key: egui::Key::A,
                            physical_key: None,
                            pressed: true,
                            repeat: false,
                            modifiers: egui::Modifiers::COMMAND,
                        });
                    });
                    continue;
                }
            };
            app.actions.push(action);
        }
        #[cfg(windows)]
        for command in self.thumbbar.drain_commands() {
            if let Some(action) = command.action(&app.thumb_state(false)) {
                app.actions.push(action);
            }
        }
        app.background_frame(ctx);
        #[cfg(windows)]
        self.thumbbar
            .sync(app.thumb_state(ctx.system_theme() != Some(egui::Theme::Light)));
        #[cfg(feature = "demo")]
        self.drive_shot(ctx);
    }

    fn draw(&mut self, ui: &mut egui::Ui) {
        let app = &mut *self.app;
        app.frame_ui(ui);
        if let Some(receipt) = app.update_receipt.take() {
            std::thread::spawn(move || {
                if let Err(error) = receipt.acknowledge() {
                    log::error!("Could not confirm the update: {error:#}");
                }
            });
        }
        #[cfg(windows)]
        self.thumbbar
            .sync(app.thumb_state(ui.ctx().system_theme() != Some(egui::Theme::Light)));
    }
}

/// A scripted pointer for `--demo-drag`: rest on `from`, press there, glide
/// to `to` and hold, so the shot shows a drag in progress through the same
/// code a real pointer runs. For `--demo-click`, `from` and `to` are the
/// same point and the press is released on the next frame.
#[cfg(feature = "demo")]
#[derive(Clone, Copy)]
struct DemoDrag {
    from: egui::Pos2,
    to: egui::Pos2,
    frame: u32,
    click: bool,
}

#[cfg(feature = "demo")]
impl DemoDrag {
    /// Frames to rest before pressing, so the rows under `from` are laid
    /// out. `SPOTIFAST_DEMO_REST` asks for longer, for a skin still loading.
    fn rest() -> u32 {
        std::env::var("SPOTIFAST_DEMO_REST")
            .ok()
            .and_then(|frames| frames.parse().ok())
            .unwrap_or(20)
    }
    /// Frames the glide from `from` to `to` takes.
    const GLIDE: u32 = 20;

    fn events(&mut self) -> Vec<egui::Event> {
        let frame = self.frame;
        self.frame = self.frame.saturating_add(1);
        let rest = Self::rest();
        let pos = if frame <= rest {
            self.from
        } else {
            let t = ((frame - rest) as f32 / Self::GLIDE as f32).min(1.0);
            self.from.lerp(self.to, t)
        };
        let mut events = vec![egui::Event::PointerMoved(pos)];
        if frame == rest || (self.click && frame == rest + 1) {
            events.push(egui::Event::PointerButton {
                pos,
                button: egui::PointerButton::Primary,
                pressed: frame == rest,
                modifiers: egui::Modifiers::NONE,
            });
        }
        events
    }
}

/// A screenshot the window still owes us.
///
/// Cover art arrives over the network, so the capture waits for `due` before
/// asking egui for the frame buffer. The image comes back as an input event
/// on a later frame, which is where it gets written and the window closed.
#[cfg(feature = "demo")]
#[derive(Clone)]
struct Shot {
    path: std::path::PathBuf,
    due: std::time::Instant,
    asked: bool,
}

#[cfg(feature = "demo")]
impl Shell {
    fn drive_shot(&mut self, ctx: &egui::Context) {
        let Some(shot) = self.shot.as_mut() else {
            return;
        };

        // Nothing here is driven by user input, so the frames have to be
        // asked for: art still has to load and the request has to be issued.
        ctx.request_repaint();

        if !shot.asked && std::time::Instant::now() >= shot.due {
            ctx.send_viewport_cmd(egui::ViewportCommand::Screenshot(egui::UserData::default()));
            shot.asked = true;
        }

        let image = ctx.input(|input| {
            input.events.iter().find_map(|event| match event {
                egui::Event::Screenshot { image, .. } => Some(image.clone()),
                _ => None,
            })
        });
        let Some(image) = image else {
            return;
        };

        let [width, height] = [image.size[0] as u32, image.size[1] as u32];
        let pixels: Vec<u8> = image
            .pixels
            .iter()
            .flat_map(|pixel| pixel.to_srgba_unmultiplied())
            .collect();
        match image::RgbaImage::from_raw(width, height, pixels) {
            Some(buffer) => match buffer.save(&shot.path) {
                Ok(()) => log::info!("wrote {}x{} to {}", width, height, shot.path.display()),
                Err(error) => log::error!("could not write {}: {error}", shot.path.display()),
            },
            None => log::error!("the frame buffer did not match {width}x{height}"),
        }
        self.shot = None;
        ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

impl eframe::App for Shell {
    /// egui's memory stays out of every profile: its options carry a zoom,
    /// which would be restored over the app's own (settings.zoom) and would
    /// scale the remembered window geometry the new window opens with.
    fn persist_egui_memory(&self) -> bool {
        false
    }

    #[cfg(feature = "demo")]
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        if let Some(drag) = self.drag.as_mut() {
            // The script owns the pointer: drop whatever the real one did.
            raw_input.events.retain(|event| {
                !matches!(
                    event,
                    egui::Event::PointerMoved(_)
                        | egui::Event::PointerButton { .. }
                        | egui::Event::PointerGone
                )
            });
            raw_input.events.extend(drag.events());
        }
    }

    fn logic(&mut self, ctx: &egui::Context, frame: &mut eframe::Frame) {
        // Taken out for the pass, so the logic can borrow the whole shell.
        let mut stalls = std::mem::take(&mut self.stalls);
        stalls.logic(|| self.run_logic(ctx, frame));
        self.stalls = stalls;
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let mut stalls = std::mem::take(&mut self.stalls);
        stalls.ui(|| self.draw(ui));
        self.stalls = stalls;
    }

    /// The mini player's window is see-through where the skin leaves it
    /// out; the big window paints itself over eframe's own ground.
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if self.app.settings.winamp_window {
            [0.0; 4]
        } else {
            egui::Color32::from_rgba_unmultiplied(12, 12, 12, 180).to_normalized_gamma_f32()
        }
    }

    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        let app = &mut *self.app;
        app.save_state();
        app.flush_files();
    }
}

/// The toolbar goes before the window; the app then returns to the shell
/// with the `Held` field.
#[cfg(windows)]
impl Drop for Shell {
    fn drop(&mut self) {
        self.thumbbar.detach();
    }
}

/// The window icon, from the shared runtime drawing.
fn app_icon() -> egui::IconData {
    const SIZE: usize = 128;
    egui::IconData {
        rgba: util::app_icon_rgba(SIZE),
        width: SIZE as u32,
        height: SIZE as u32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An update installed at start relaunches with this launch's link and
    /// options, and no `--` that would hide the receipt flag the helper adds.
    #[test]
    fn an_update_installed_at_start_relaunches_with_the_launchs_link() {
        let link = "https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC";
        let arguments = relaunch_arguments(Some(link), Some("Desk"), true);
        // fastframe_update::intercept reads no flag past `--`, and the
        // helper puts its receipt flag after these.
        assert!(!arguments.iter().any(|argument| argument == "--"));
        let mut relaunched = vec!["spotifast".to_owned()];
        relaunched.extend(arguments);
        let cli = Cli::try_parse_from(&relaunched).expect("it parses");
        assert_eq!(cli.link.as_deref(), Some(link));
        assert_eq!(cli.device_name.as_deref(), Some("Desk"));
        assert!(cli.verbose);
        assert!(relaunch_arguments(None, None, false).is_empty());
    }

    /// The login entry's `--start-hidden` starts in the tray, unless the
    /// launch has something to show.
    #[test]
    fn a_start_at_login_in_the_tray_waits_unless_there_is_something_to_show() {
        let launch = Cli::try_parse_from(["spotifast", "--start-hidden"]).expect("it parses");
        assert!(launch.start_hidden);
        assert!(
            !Cli::try_parse_from(["spotifast"])
                .expect("it parses")
                .start_hidden
        );
        assert_eq!(
            fastframe_autostart::START_HIDDEN,
            "--start-hidden",
            "the argument the login entry passes"
        );
        assert!(start_hidden(true, false, false, false));
        assert!(!start_hidden(false, false, false, false));
        assert!(!start_hidden(true, true, false, false), "a link is shown");
        assert!(
            !start_hidden(true, false, true, false),
            "a demo shows itself"
        );
        assert!(
            !start_hidden(true, false, false, true),
            "an update receipt is shown"
        );
    }

    /// A link on the command line is a link, and a control verb is still a
    /// verb: the two do not get in each other's way.
    #[test]
    fn a_link_and_a_verb_are_told_apart() {
        // #given / #when / #then
        let launch = Cli::try_parse_from(["spotifast", "spotify:track:4uLU6hMCjMI75M1A2tKUQC"])
            .expect("a link parses");
        assert_eq!(
            launch.link.as_deref(),
            Some("spotify:track:4uLU6hMCjMI75M1A2tKUQC")
        );
        assert!(launch.control.is_none());

        let launch = Cli::try_parse_from([
            "spotifast",
            "https://open.spotify.com/album/1DFixLWuPkv3KT3TnV35m3?si=x",
            "--verbose",
        ])
        .expect("a web address parses");
        assert!(launch.link.is_some());
        assert!(launch.verbose);

        let verb = Cli::try_parse_from(["spotifast", "next"]).expect("a verb parses");
        assert!(matches!(verb.control, Some(Control::Next)));
        assert!(verb.link.is_none());

        let bare = Cli::try_parse_from(["spotifast"]).expect("a plain launch parses");
        assert!(bare.link.is_none() && bare.control.is_none());
    }

    const SNAPSHOT: &str = "playing\tGo\tThe Band\tFirst\t20000\t200000\t35\ton\ttrack\t\
        https://i.scdn.co/image/abc\tyes\tSpotifast\tspotify:track:t1\tspotify:playlist:p1";

    #[test]
    fn now_playing_takes_one_output_format() {
        let launch =
            Cli::try_parse_from(["spotifast", "now-playing", "--track-uri", "--context-uri"])
                .expect("both URIs parse together");
        assert!(matches!(
            launch.control,
            Some(Control::NowPlaying {
                track_uri: true,
                context_uri: true,
                raw: false,
                json: false,
            })
        ));
        for pair in [
            ["--raw", "--json"],
            ["--raw", "--track-uri"],
            ["--json", "--context-uri"],
        ] {
            assert!(
                Cli::try_parse_from(["spotifast", "now-playing", pair[0], pair[1]]).is_err(),
                "{pair:?}"
            );
        }
    }

    #[test]
    fn now_playing_prints_the_track_and_context_uris() {
        assert_eq!(
            now_playing_uris(SNAPSHOT, true, false),
            "spotify:track:t1\n"
        );
        assert_eq!(
            now_playing_uris(SNAPSHOT, false, true),
            "spotify:playlist:p1\n"
        );
        assert_eq!(
            now_playing_uris(SNAPSHOT, true, true),
            "spotify:track:t1\nspotify:playlist:p1\n"
        );
        assert_eq!(
            now_playing_uris(single_instance::NOTHING_PLAYING, true, true),
            "\n\n"
        );
        assert_eq!(
            now_playing_uris("playing\tGo\tThe Band", true, true),
            "\n\n",
            "an older instance sends no URIs"
        );
    }

    #[test]
    fn now_playing_prints_json() {
        let json: serde_json::Value =
            serde_json::from_str(&now_playing_json(SNAPSHOT)).expect("valid JSON");
        assert_eq!(
            json,
            serde_json::json!({
                "state": "playing",
                "title": "Go",
                "artists": "The Band",
                "album": "First",
                "position_ms": 20000,
                "duration_ms": 200000,
                "volume": 35,
                "shuffle": true,
                "repeat": "track",
                "art_url": "https://i.scdn.co/image/abc",
                "saved": true,
                "device": "Spotifast",
                "track_uri": "spotify:track:t1",
                "context_uri": "spotify:playlist:p1",
            })
        );

        let loose: serde_json::Value = serde_json::from_str(&now_playing_json(
            "paused\tGo\tThe Band\tFirst\t0\t1000\t50\toff\toff\t\tunknown\t\tspotify:track:t1\t",
        ))
        .expect("valid JSON");
        assert_eq!(loose["shuffle"], false);
        assert!(loose["saved"].is_null());
        assert!(loose["art_url"].is_null());
        assert!(loose["context_uri"].is_null());

        assert_eq!(
            now_playing_json(single_instance::NOTHING_PLAYING),
            r#"{"state":"stopped"}"#
        );
    }

    #[test]
    fn the_readable_line_is_unchanged() {
        assert_eq!(
            format_now_playing(SNAPSHOT),
            "▶ Go — The Band  [0:20 / 3:20]"
        );
        assert_eq!(
            format_now_playing(single_instance::NOTHING_PLAYING),
            "Nothing playing"
        );
    }
}
