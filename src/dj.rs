//! Spotify's DJ as it shows here: its context, which chooses its own songs,
//! the lines it speaks between them, and the jump to another set.
//!
//! A device that runs the DJ may report the session it resolved instead of
//! the DJ's playlist, a `hm://lexicon-session-provider/` URL.
//!
//! A device names each spoken line `spotify:media:` and an ID, on Soloist
//! that of the song it introduces. The player bar shows such an item as the
//! DJ speaking, never as a song.
//!
//! The DJ plays its songs in sets, each opened by a spoken line. A device
//! playing the DJ lists, among its next tracks, the line that leads into the
//! next set and that set's first song.

use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use librespot_protocol::player::{PlayerState, ProvidedTrack};
use serde_json::{Value, json};

/// The DJ's own playlist, which starts it.
pub(crate) const CONTEXT_URI: &str = "spotify:playlist:37i9dQZF1EYkqdzj48dyYq";

/// The session a running DJ reports as its context.
const SESSION_URL: &str = "hm://lexicon-session-provider/";

/// A spoken line.
pub(crate) const LINE_PREFIX: &str = "spotify:media:";

/// A song, as a device names it.
const SONG_PREFIX: &str = "spotify:track:";

/// The signal the DJ button of Spotify's apps sends.
const JUMP_SIGNAL: &str = "jump";
/// What provides the line that leads into another set.
const JUMP_PROVIDER: &str = "narration/jump";
/// What provides the line that opens a start.
const WELCOME_PROVIDER: &str = "narration/welcome";
/// The metadata that marks the first song of a set.
const SET_START: &str = "dj.jump_target";
/// How long a device may take to show a jump it was asked for.
pub(crate) const JUMP_WAIT: Duration = Duration::from_secs(5);
/// How often what it pushed is looked at meanwhile.
const JUMP_POLL: Duration = Duration::from_millis(250);

/// The title the player bar shows while the DJ starts or its song is still
/// unknown. "DJ" is Spotify's name for the feature, so it is not translated.
pub(crate) const TITLE: &str = "DJ";

/// Who speaks the DJ's lines, under "Up next" in the player bar. It is
/// Spotify's name for the voice, so it is not translated.
pub(crate) const VOICE: &str = "DJ X";

/// Whether a context URI, or the URL of a running session, is the DJ.
pub(crate) fn is_dj_context(uri_or_url: &str) -> bool {
    uri_or_url == CONTEXT_URI || uri_or_url.starts_with(SESSION_URL)
}

/// Whether `page` is the page of the DJ's playlist. The DJ shows as a
/// playlist, as in Spotify's apps, but has no page to open: a click on it
/// starts it, or pauses and resumes it.
pub(crate) fn is_dj_page(page: &crate::model::Page) -> bool {
    matches!(page, crate::model::Page::Playlist(id)
        if CONTEXT_URI.strip_prefix("spotify:playlist:") == Some(id.as_str()))
}

/// Whether `state` is the DJ's.
pub(crate) fn plays_dj(state: &PlayerState) -> bool {
    is_dj_context(&state.context_uri) || is_dj_context(&state.context_url)
}

/// Whether a playing item is one of the DJ's spoken lines.
pub(crate) fn is_dj_line(uri: &str) -> bool {
    uri.starts_with(LINE_PREFIX)
}

/// The line the DJ speaks around a song, named as Soloist names it:
/// `spotify:media:` and the song's ID.
pub(crate) fn line_for(song_uri: &str) -> String {
    let id = song_uri.rsplit(':').next().unwrap_or_default();
    format!("{LINE_PREFIX}{id}")
}

/// What a device playing the DJ tells of a jump to its next set.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Jump {
    /// The item it plays, as its uid names it.
    from: String,
    /// Whether it offers the jump signal, which it does during a song,
    /// playing or paused.
    signal: bool,
    /// The line that leads into the next set, as a row of its next tracks:
    /// its URI and its uid.
    line: Option<(String, String)>,
    /// That set's first song, likewise.
    song: Option<(String, String)>,
}

impl Jump {
    /// Reads `state`, or `None` when the DJ is not what it plays.
    pub(crate) fn of(state: &PlayerState) -> Option<Self> {
        if !plays_dj(state) {
            return None;
        }
        let next = &state.next_tracks;
        let song_of = |line: &str| {
            line.strip_prefix(LINE_PREFIX)
                .map(|id| format!("{SONG_PREFIX}{id}"))
        };
        // The set a line opens is the one playing, not the next: the song
        // the line is named after, or the first song after a welcome.
        let opened = if state.track.provider == WELCOME_PROVIDER {
            next.iter()
                .find(|track| track.uri.starts_with(SONG_PREFIX))
                .map(|track| track.uri.clone())
        } else {
            song_of(&state.track.uri)
        };
        let starts_set = |track: &ProvidedTrack| {
            track.uri.starts_with(SONG_PREFIX)
                && track.metadata.contains_key(SET_START)
                && opened.as_deref() != Some(track.uri.as_str())
        };
        let song = next
            .iter()
            .position(starts_set)
            .or_else(|| {
                // No song is marked: the one the first line into another
                // set is named after.
                let line = next
                    .iter()
                    .position(|track| track.provider == JUMP_PROVIDER)?;
                let song = song_of(&next[line].uri)?;
                let after = next[line + 1..]
                    .iter()
                    .position(|track| track.uri == song)?;
                Some(line + 1 + after)
            })
            .or_else(|| {
                // A Sonos marks no song and names no line's kind, and its
                // lines are named after no song: the first song after the
                // first line.
                let line = next.iter().position(|track| is_dj_line(&track.uri))?;
                let after = next[line + 1..]
                    .iter()
                    .position(|track| track.uri.starts_with(SONG_PREFIX))?;
                Some(line + 1 + after)
            });
        // The line that leads into that song is named after it: the one
        // for a jump where there is one, else the one that introduces it.
        let line = song.and_then(|at| {
            let id = next[at].uri.strip_prefix(SONG_PREFIX)?;
            let named = format!("{LINE_PREFIX}{id}");
            let lines = || next[..at].iter().filter(|track| track.uri == named);
            lines()
                .find(|track| track.provider == JUMP_PROVIDER)
                .or_else(|| lines().last())
        });
        let row = |track: &ProvidedTrack| (track.uri.clone(), track.uid.clone());
        Some(Self {
            from: state.track.uid.clone(),
            signal: !state.is_buffering
                && !is_dj_line(&state.track.uri)
                && state.signals.iter().any(|signal| signal == JUMP_SIGNAL),
            line: line.map(row),
            song: song.map(|at| row(&next[at])),
        })
    }

    /// Whether the device takes a jump now.
    pub(crate) fn offered(&self) -> bool {
        self.signal
    }

    /// The command that asks the device for the jump: the signal Spotify's
    /// apps send.
    fn signal() -> Value {
        json!({ "command": { "endpoint": "signal", "signal_id": JUMP_SIGNAL } })
    }

    /// Whether `state` shows the jump made: the device plays another item,
    /// and it is a line into another set or a set's first song. The jump
    /// is asked during a song. Only a receiver without a named line,
    /// such as Sonos, can give that line a fresh id when it plays it.
    pub(crate) fn landed(&self, state: &PlayerState) -> bool {
        let track = &state.track;
        let named =
            |row: &Option<(String, String)>| row.as_ref().is_some_and(|(uri, _)| *uri == track.uri);
        plays_dj(state)
            && track.uid != self.from
            && (track.provider == JUMP_PROVIDER
                || (self.line.is_none() && is_dj_line(&track.uri))
                || track.metadata.contains_key(SET_START)
                || named(&self.line)
                || named(&self.song))
    }
}

/// Makes the DJ playing on `device` leave its set for the next one, as the
/// DJ button of Spotify's apps does. Returns whether the device then showed
/// the jump: it answers the command alike whether it jumps or not.
pub(crate) async fn jump(
    engine: &crate::player::Engine,
    device: &str,
    cancelled: &AtomicBool,
) -> bool {
    let Some(jump) = engine.dj_jump(device).filter(Jump::offered) else {
        return false;
    };
    if cancelled.load(Ordering::SeqCst) {
        return false;
    }
    let sent = Instant::now();
    if let Err(error) = crate::sonos::command(engine.session(), device, &Jump::signal()).await {
        log::warn!("DJ took no jump: {error}");
        return false;
    }
    // Looked at before the clock: a slow answer can come after the jump.
    while !cancelled.load(Ordering::SeqCst) {
        if engine.dj_jumped(device, &jump, sent) {
            return true;
        }
        if sent.elapsed() >= JUMP_WAIT {
            break;
        }
        tokio::time::sleep(JUMP_POLL).await;
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(uri: &str, uid: &str, provider: &str) -> ProvidedTrack {
        ProvidedTrack {
            uri: uri.into(),
            uid: uid.into(),
            provider: provider.into(),
            ..Default::default()
        }
    }

    fn set_start(uri: &str, uid: &str) -> ProvidedTrack {
        let mut track = row(uri, uid, "context");
        track.metadata.insert(SET_START.into(), "true".into());
        track
    }

    /// The DJ on a song of a set, as Soloist tells it: two more songs, the
    /// line into the next set, and that set.
    fn playing() -> PlayerState {
        let mut state = PlayerState {
            context_uri: CONTEXT_URI.into(),
            signals: vec![JUMP_SIGNAL.into(), "interact".into()],
            next_tracks: vec![
                row("spotify:track:b", "ub", "context"),
                row("spotify:track:c", "uc", "context"),
                row("spotify:media:d", "ld", JUMP_PROVIDER),
                set_start("spotify:track:d", "ud"),
                row("spotify:track:e", "ue", "context"),
            ],
            ..Default::default()
        };
        state.track = protobuf::MessageField::some(set_start("spotify:track:a", "ua"));
        state
    }

    #[test]
    fn a_jump_is_asked_by_signal_alone_and_during_a_song_only() {
        // #given the DJ on a song
        let jump = Jump::of(&playing()).expect("the DJ plays");

        // #then the device offers the jump, asked by the signal
        assert!(jump.signal);
        let signal = Jump::signal();
        assert_eq!(signal["command"]["endpoint"], "signal");
        assert_eq!(signal["command"]["signal_id"], "jump");

        // #and while the DJ speaks it offers none: the jump waits
        let mut speaking = playing();
        speaking.signals = vec!["interact".into()];
        assert!(!Jump::of(&speaking).expect("the DJ plays").signal);

        // #and nothing that is not the DJ jumps
        let mut other = playing();
        other.context_uri = "spotify:playlist:37i9dQZF1DXcBWIGoYBM5M".into();
        assert_eq!(Jump::of(&other), None);
    }

    #[test]
    fn a_jump_goes_to_the_set_after_the_one_playing_or_being_opened() {
        // #given the last song of a set: its closing line, the line that
        // introduces the next set, that set, and a line into the one after
        let mut state = playing();
        state.next_tracks = vec![
            row("spotify:media:a", "oa", "narration/outro"),
            row("spotify:media:d", "id", "narration/intro"),
            set_start("spotify:track:d", "ud"),
            row("spotify:track:e", "ue", "context"),
            row("spotify:media:f", "lf", JUMP_PROVIDER),
        ];

        // #then the jump goes to the next set by the line that introduces it
        let jump = Jump::of(&state).expect("the DJ plays");
        assert_eq!(jump.line, Some(("spotify:media:d".into(), "id".into())));
        assert_eq!(jump.song, Some(("spotify:track:d".into(), "ud".into())));

        // #given a start still on its welcome, opening with a set's song
        state.track = protobuf::MessageField::some(row("spotify:media:0", "w", WELCOME_PROVIDER));
        state.next_tracks = vec![
            row("spotify:media:a", "ia", "narration/intro"),
            set_start("spotify:track:a", "ua"),
            row("spotify:track:b", "ub", "context"),
            row("spotify:media:d", "ld", JUMP_PROVIDER),
            set_start("spotify:track:d", "ud"),
        ];

        // #then the set being opened is passed over for the one after
        let jump = Jump::of(&state).expect("the DJ plays");
        assert_eq!(jump.line, Some(("spotify:media:d".into(), "ld".into())));
        assert_eq!(jump.song, Some(("spotify:track:d".into(), "ud".into())));

        // #and so it is while the line that introduces that song speaks
        state.track = protobuf::MessageField::some(state.next_tracks.remove(0));
        let jump = Jump::of(&state).expect("the DJ plays");
        assert_eq!(jump.song, Some(("spotify:track:d".into(), "ud".into())));

        // #and where no song is marked, the line into a set names its song
        state.next_tracks = vec![
            row("spotify:track:b", "ub", "context"),
            row("spotify:media:d", "ld", JUMP_PROVIDER),
            row("spotify:track:d", "ud", "context"),
        ];
        let jump = Jump::of(&state).expect("the DJ plays");
        assert_eq!(jump.line, Some(("spotify:media:d".into(), "ld".into())));
        assert_eq!(jump.song, Some(("spotify:track:d".into(), "ud".into())));
    }

    #[test]
    fn a_jump_is_made_once_the_device_plays_into_another_set() {
        let jump = Jump::of(&playing()).expect("the DJ plays");

        // #then the song playing on, or the set's next song, is no jump
        let mut state = playing();
        assert!(!jump.landed(&state));
        state.track = protobuf::MessageField::some(row("spotify:track:b", "ub", "context"));
        assert!(!jump.landed(&state), "a plain Next");

        // #and the line into the next set, or its first song, is one
        state.track = protobuf::MessageField::some(row("spotify:media:d", "ld", JUMP_PROVIDER));
        assert!(jump.landed(&state));
        state.track = protobuf::MessageField::some(set_start("spotify:track:d", "ud"));
        assert!(jump.landed(&state));
        // #and so is the line or first song of a set not listed before
        state.track = protobuf::MessageField::some(row("spotify:media:x", "lx", JUMP_PROVIDER));
        assert!(jump.landed(&state));
    }

    /// A Sonos lists the DJ's lines as plain rows, marks no set's first
    /// song, and plays the line into the next set under a new id.
    #[test]
    fn a_jump_on_a_sonos_is_made_once_it_speaks_the_line_into_the_next_set() {
        // #given the DJ on a song on a Sonos
        let mut state = playing();
        state.track = protobuf::MessageField::some(row("spotify:track:a", "ua", "context"));
        state.next_tracks = vec![
            row("spotify:track:b", "ub", "context"),
            row("spotify:media:j", "lj", "context"),
            row("spotify:media:k", "lk", "context"),
            row("spotify:track:d", "ud", "context"),
            row("spotify:track:e", "ue", "context"),
        ];
        let jump = Jump::of(&state).expect("the DJ plays");

        // #then the next set opens with the first song after its lines
        assert_eq!(jump.song, Some(("spotify:track:d".into(), "ud".into())));

        // #and the set's next song is no jump
        state.track = protobuf::MessageField::some(row("spotify:track:b", "ub", "context"));
        assert!(!jump.landed(&state), "a plain Next");

        // #but a line spoken under an id it did not list is
        state.track = protobuf::MessageField::some(row("spotify:media:n", "ln", "context"));
        assert!(jump.landed(&state));
        // #and so is the next set's first song
        state.track = protobuf::MessageField::some(row("spotify:track:d", "ud", "context"));
        assert!(jump.landed(&state));
    }

    #[test]
    fn the_dj_is_its_playlist_or_its_running_session() {
        assert!(is_dj_context("spotify:playlist:37i9dQZF1EYkqdzj48dyYq"));
        assert!(is_dj_context("hm://lexicon-session-provider/session/abc"));
        assert!(!is_dj_context("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M"));
        assert!(!is_dj_context("spotify:album:37i9dQZF1EYkqdzj48dyYq"));
        assert!(!is_dj_context(""));
    }

    #[test]
    fn a_spoken_line_is_a_media_item() {
        assert!(is_dj_line("spotify:media:4uLU6hMCjMI75M1A2tKUQC"));
        assert!(!is_dj_line("spotify:track:4uLU6hMCjMI75M1A2tKUQC"));
        assert!(!is_dj_line("spotify:episode:4uLU6hMCjMI75M1A2tKUQC"));
        let line = line_for("spotify:track:4uLU6hMCjMI75M1A2tKUQC");
        assert_eq!(line, "spotify:media:4uLU6hMCjMI75M1A2tKUQC");
        assert!(is_dj_line(&line));
    }
}
