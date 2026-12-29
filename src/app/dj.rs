//! Spotify DJ: its playlist is an empty shell naming a DJ session, so DJ
//! starts as its context alone, never as a list of songs or at a row.
//!
//! Soloist and other Spotify devices open the session themselves. This
//! computer's own player and older Soloist builds load an empty playlist
//! instead, so a start or a move there is refused.

use super::*;

/// The oldest Soloist build that plays the DJ's playlist.
const SOLOIST_DJ: [u32; 4] = [2, 1, 1, 13];
/// A second click on DJ this soon after one is the rest of a double click,
/// which is one start or pause, not two.
const DJ_CLICK_GAP: Duration = Duration::from_millis(400);
/// How long the DJ button waits for the answer to a jump before it takes
/// another.
const DJ_JUMP_WAIT: Duration = crate::dj::JUMP_WAIT.saturating_add(Duration::from_secs(5));
/// How long the answer to a Play that resumes DJ on one of its spoken
/// lines may take to still be that Play's.
const DJ_LINE_RESUME_WAIT: Duration = Duration::from_secs(15);
/// How long a DJ start may show the DJ in place of what plays.
const DJ_START_HOLD: Duration = Duration::from_secs(15);

/// A DJ start, until the DJ speaks or plays a song of its own. Until then
/// the player shows the DJ, not the song left playing before.
pub(super) struct DjStart {
    pub(super) asked: Instant,
    /// The song shown when DJ was started.
    before: Option<String>,
    /// Whether the DJ has spoken since.
    spoke: bool,
}

impl DjStart {
    pub(super) fn new(before: Option<String>) -> Self {
        Self {
            asked: Instant::now(),
            before: before.filter(|uri| !crate::dj::is_dj_line(uri)),
            spoke: false,
        }
    }
}

/// Whether `request` starts DJ.
pub(super) fn plays_dj(request: &PlayRequest) -> bool {
    request
        .context_uri
        .as_deref()
        .is_some_and(crate::dj::is_dj_context)
}

/// DJ picks its own songs: a start names no row, song or position.
pub(super) fn dj_only(request: &mut PlayRequest) {
    *request = PlayRequest::context(crate::dj::CONTEXT_URI);
}

impl App {
    pub(super) fn cancel_dj_work(&mut self) {
        self.dj_work
            .store(true, std::sync::atomic::Ordering::SeqCst);
        self.dj_work = Default::default();
        self.dj_jump = None;
        self.dj_start = None;
        self.dj_line_resume = None;
        self.dj_line_skip = None;
    }

    /// Whether Spotify's DJ is the context playing, on any device.
    pub fn dj_playing(&self) -> bool {
        self.playing_context_uri()
            .is_some_and(|uri| crate::dj::is_dj_context(&uri))
    }

    /// Whether the Soloist build here plays DJ, or `None` before it has told
    /// its version. A version that does not read counts as too old.
    fn soloist_opens_dj(&self) -> Option<bool> {
        use crate::soloist::Status;
        let (Status::Ready { version, .. } | Status::Pairing { version, .. }) =
            &self.soloist_status
        else {
            return None;
        };
        let build: Option<Vec<u32>> = version.split('.').map(|part| part.parse().ok()).collect();
        Some(
            build.is_some_and(|build| {
                build.len() == SOLOIST_DJ.len() && build[..] >= SOLOIST_DJ[..]
            }),
        )
    }

    /// Whether DJ plays where a play goes now. A Soloist on its way back
    /// takes DJ like any other play, to be judged once it tells its version
    /// (`refuse_held_dj`).
    pub(super) fn dj_plays_on_target(&self) -> bool {
        if self.soloist_waiting() || self.targets_own_soloist() {
            return self
                .soloist_opens_dj()
                .unwrap_or_else(|| self.soloist_recovering());
        }
        match self.target() {
            Target::Local => false,
            Target::Remote(None) => self.remote_elsewhere().is_some(),
            Target::Remote(Some(_)) => true,
        }
    }

    pub(super) fn soloist_refuses_dj(&self) -> bool {
        self.soloist_opens_dj() == Some(false)
    }

    /// Whether `action` starts DJ.
    pub(super) fn starts_dj(&self, action: &Action) -> bool {
        match action {
            Action::PlayContext { uri, .. } | Action::ShufflePlay(uri) => {
                crate::dj::is_dj_context(uri)
            }
            Action::PlaySearchMatch { uri, serial } => {
                *serial == self.play_search_serial && crate::dj::is_dj_context(uri)
            }
            Action::PlayFromRow {
                context: RowContext::Context { uri, .. },
                ..
            } => crate::dj::is_dj_context(uri),
            _ => false,
        }
    }

    /// Whether a DJ start waits for Soloist.
    pub(super) fn dj_held(&self) -> bool {
        self.queued_play.as_ref().is_some_and(plays_dj)
    }

    /// Takes back what a DJ start that comes to nothing shows.
    pub(super) fn forget_dj_start(&mut self) {
        self.cancel_dj_work();
        if self
            .assumed_context
            .as_ref()
            .is_some_and(|assumed| crate::dj::is_dj_context(&assumed.uri))
        {
            self.assumed_context = None;
            self.queue_start_pending = None;
        }
    }

    /// Drops a DJ start already shown that has nowhere to play, and says why.
    pub(super) fn refuse_dj_start(&mut self) {
        self.clear_play_pending();
        self.forget_dj_start();
        self.say_dj_cannot_play();
    }

    /// Drops a DJ start held for a Soloist that proves too old for DJ, so
    /// that what played before goes on.
    pub(super) fn refuse_held_dj(&mut self) {
        if self.dj_held() && self.soloist_refuses_dj() {
            self.queued_play = None;
            self.refuse_dj_start();
        }
    }

    /// DJ loses the Soloist it plays on. The songs it had lined up are not
    /// what plays next here.
    pub(super) fn leave_dj_with_soloist(&mut self) {
        if !self.dj_playing() || !self.targets_own_soloist() {
            return;
        }
        let shown = self.shown_queue_len();
        if let Loadable::Loaded(queue) = &mut self.queue {
            queue.queue.truncate(shown);
        }
        self.remote_dj = None;
        self.forget_dj_start();
    }

    /// Whether DJ, playing now, cannot move to `device_id`.
    pub(super) fn dj_stays_put(&self, device_id: &str) -> bool {
        let here = Some(device_id) == self.local_device_id.as_deref() && !self.local.is_active();
        let old_soloist = Some(device_id) == self.soloist_device_id.as_deref()
            && self.soloist_opens_dj() != Some(true);
        (here || old_soloist) && self.dj_playing()
    }

    pub(super) fn say_dj_cannot_play(&mut self) {
        self.toast(gettext(
            self.locale,
            "DJ needs Soloist 2.1.1.13 or later, or another Spotify device",
        ));
    }

    /// Notes the rows DJ keeps out of sight as another list starts. The
    /// queue on show holds them until the device lists the new songs:
    /// shown meanwhile, DJ's songs and spoken lines flashed under the new
    /// list's heading and went again.
    pub(super) fn leave_dj_rows(&mut self, dj: bool) {
        if dj {
            self.dj_rows_left = None;
            return;
        }
        if !self.dj_playing() {
            // A play held and sent again, or another list picked before
            // the device listed the first: the rows are still DJ's.
            if self.dj_rows_left_len() > 0
                && let Some((_, at)) = &mut self.dj_rows_left
            {
                *at = Instant::now();
            }
            return;
        }
        self.dj_rows_left = None;
        let Some(queue) = self.queue.get() else {
            return;
        };
        let shown = self.queued_rows_len().min(queue.queue.len());
        let left: Vec<String> = queue.queue[shown..]
            .iter()
            .map(|item| item.uri().to_owned())
            .collect();
        if !left.is_empty() {
            self.dj_rows_left = Some((left, Instant::now()));
        }
    }

    /// How many rows at the queue's end DJ lined up before the list
    /// started since. None once the queue ends otherwise, which the new
    /// list's own rows do, or once the device had its time to list them.
    pub(super) fn dj_rows_left_len(&self) -> usize {
        let (Some((left, at)), Some(queue)) = (&self.dj_rows_left, self.queue.get()) else {
            return 0;
        };
        let rows = &queue.queue;
        if at.elapsed() < ASSUMED_CONTEXT_HOLD
            && rows.len() >= left.len()
            && rows[rows.len() - left.len()..]
                .iter()
                .map(PlayableItem::uri)
                .eq(left.iter().map(String::as_str))
        {
            left.len()
        } else {
            0
        }
    }

    /// Whether the queue holds rows DJ lined up, kept out of sight: Next
    /// up then never says nothing is queued.
    pub fn hides_dj_rows(&self) -> bool {
        self.dj_playing() || self.dj_rows_left_len() > 0
    }

    /// How many rows of the queue Next up shows. The DJ chooses its own
    /// songs and speaks between them, so while it plays only the songs
    /// queued by hand show, as in Spotify's apps. The rows it lined up
    /// stay out of sight after it too, until the list started since has
    /// its own.
    pub fn shown_queue_len(&self) -> usize {
        let len = self.queue.get().map_or(0, |queue| queue.queue.len());
        if self.dj_playing() {
            self.queued_rows_len().min(len)
        } else {
            len - self.dj_rows_left_len()
        }
    }

    /// What a click on DJ does, which shows as a playlist but has no page
    /// to open: it starts DJ, or pauses and resumes it while DJ is what
    /// plays. `None` while a start is already under way, and for the
    /// second click of a double click.
    pub(super) fn dj_click(&mut self) -> Option<Action> {
        let again = self
            .dj_clicked
            .replace(Instant::now())
            .is_some_and(|last| last.elapsed() < DJ_CLICK_GAP);
        if again || self.play_pending(crate::dj::CONTEXT_URI) {
            return None;
        }
        Some(if self.dj_playing() {
            Action::TogglePlay
        } else {
            Action::PlayContext {
                uri: crate::dj::CONTEXT_URI.to_owned(),
                offset_uri: None,
                offset_index: None,
            }
        })
    }

    /// Spotify's DJ button: asks DJ to leave the set it plays for its next.
    pub(super) fn jump_dj(&mut self) {
        if !self.can_jump_dj() || self.dj_jump_pending() {
            return;
        }
        let Target::Remote(device_id) = self.target() else {
            return;
        };
        self.dj_jump = Some(Instant::now());
        self.backend.dj_jump(device_id, self.dj_work.clone());
    }

    /// Whether the device playing DJ offers the jump to another set, which
    /// it does during a song only.
    pub fn can_jump_dj(&self) -> bool {
        self.dj_playing()
            && !self.dj_line_playing()
            && self.dj_push().is_some_and(|push| push.can_jump)
    }

    /// What the device that takes the playback commands last pushed of DJ.
    fn dj_push(&self) -> Option<&crate::player::DjView> {
        let push = self.remote_dj.as_ref()?;
        let here = match self.target() {
            Target::Local => false,
            // The Web API reports a Sonos without its device id.
            Target::Remote(device_id) => device_id.is_none_or(|id| id == push.device),
        };
        here.then_some(push)
    }

    /// Whether the DJ speaks now.
    pub fn dj_line_playing(&self) -> bool {
        self.now_playing()
            .is_some_and(|now| crate::dj::is_dj_line(&now.uri))
    }

    /// Whether DJ was asked for its next set and has not answered.
    pub fn dj_jump_pending(&self) -> bool {
        self.dj_jump
            .is_some_and(|asked| asked.elapsed() < DJ_JUMP_WAIT)
    }

    /// Takes the answer to a jump asked of DJ.
    pub(super) fn receive_dj_jump(&mut self, jumped: bool) {
        if self.dj_jump.take().is_none() {
            return;
        }
        if jumped {
            self.poll_remote_soon();
        } else if self.dj_playing() {
            // Left for other music meanwhile, DJ has nothing to switch.
            self.toast_error(gettext(self.locale, "DJ didn't switch. Try again."));
        }
    }

    /// Shows what Next brings while DJ plays the moment Next is pressed: a
    /// song, or the line that introduces one, from the device's own list.
    /// Returns false where songs queued by hand come first, for the queue's
    /// Next to show them.
    pub(super) fn show_dj_next(&mut self, target: &Target) -> bool {
        if !self.dj_playing() || *target == Target::Local || self.queued_rows_len() > 0 {
            return false;
        }
        let next = self.current_track_uri().and_then(|current| {
            let push = self.dj_push()?;
            let row = if push.track == current {
                0
            } else {
                push.rows.iter().position(|row| *row == current)? + 1
            };
            push.rows.get(row).cloned()
        });
        if let Some(next) = next {
            if !crate::dj::is_dj_line(&next) {
                self.prepare_dj_song(&next);
            }
            self.mark_queue_start(target.clone());
            self.expect_track(next, 0);
        }
        true
    }

    /// Takes a push of the device playing DJ, or that none plays it.
    pub(super) fn receive_dj_push(&mut self, push: Option<crate::player::DjView>) {
        self.remote_dj = push;
        if !self.dj_playing() {
            return;
        }
        // Read ahead, so that Next shows its song at once.
        let song = self.remote_dj.as_ref().and_then(|push| {
            std::iter::once(&push.track)
                .chain(&push.rows)
                .filter(|uri| uri.starts_with("spotify:track:"))
                .find(|uri| **uri != push.track || self.remote_item_missing())
                .cloned()
        });
        if let Some(song) = song {
            self.prepare_dj_song(&song);
        }
        self.on_now_playing_changed();
    }

    pub(super) fn remote_item_missing(&self) -> bool {
        self.remote
            .as_ref()
            .is_some_and(|remote| remote.state.item.is_none())
    }

    /// Keeps the details of the song `uri` for the player bar to name it:
    /// those the queue read has, or else asked for.
    fn prepare_dj_song(&mut self, uri: &str) {
        let Some(id) = util::uri_id(uri) else {
            return;
        };
        if self.track_cache.contains_key(id) {
            return;
        }
        let queued = self.queue.get().and_then(|queue| {
            queue.queue.iter().find_map(|item| match item {
                PlayableItem::Track(track) if track.uri == uri && !track.name.is_empty() => {
                    Some(track.clone())
                }
                _ => None,
            })
        });
        if let Some(track) = queued {
            self.track_cache.insert(id.to_owned(), track);
            self.track_used.insert(id.to_owned(), Instant::now());
        } else if self.track_requests.insert(id.to_owned()) {
            self.backend.api(ApiRequest::Track { id: id.to_owned() });
        }
    }

    /// Whether `state` is DJ on a device whose answer names no item, as the
    /// Web API gives while the DJ speaks on a phone or a Sonos.
    pub(super) fn dj_without_item(state: &PlaybackState) -> bool {
        state.item.is_none()
            && state
                .context
                .as_ref()
                .is_some_and(|context| crate::dj::is_dj_context(&context.uri))
    }

    /// What another device's DJ plays while the playback poll shows the DJ
    /// with no item: what the device's latest Connect push names, which is
    /// the line it speaks or the song it went on to, and without a push a
    /// line of its own.
    pub(super) fn dj_item_elsewhere(&self, remote: &RemoteSnapshot) -> Option<String> {
        if !Self::dj_without_item(&remote.state) {
            return None;
        }
        // The Web API reports a Sonos without its device id.
        let device = remote
            .state
            .device
            .as_ref()
            .and_then(|device| device.id.as_deref());
        let pushed = self
            .remote_dj
            .as_ref()
            .filter(|push| device.is_none_or(|id| id == push.device))
            .map(|push| push.track.as_str())
            .filter(|uri| crate::dj::is_dj_line(uri) || uri.starts_with("spotify:track:"));
        Some(pushed.unwrap_or(crate::dj::LINE_PREFIX).to_owned())
    }

    /// The song another device's DJ went on to after a line, named by the
    /// device's push before the Web API names it: shown from what is known
    /// of it from its start, or, while nothing is, as the DJ still
    /// speaking. Nothing else, such as the song played before, shows in
    /// between.
    pub(super) fn dj_song_pushed(&self, now: NowPlaying) -> NowPlaying {
        match self.cached_track_preview(&now.uri, 0) {
            Some(song) => NowPlaying {
                id: song.id,
                title: song.title,
                subtitle: song.subtitle,
                artists: song.artists,
                album_name: song.album_name,
                album_id: song.album_id,
                art_url: song.art_url,
                art_small: song.art_small,
                duration_ms: song.duration_ms,
                position_ms: 0,
                is_episode: false,
                ..now
            },
            None => self.dj_loading(NowPlaying {
                uri: crate::dj::line_for(&now.uri),
                ..now
            }),
        }
    }

    fn dj_loading(&self, now: NowPlaying) -> NowPlaying {
        let mut shown = self.dj_speaking(now);
        shown.title = crate::dj::TITLE.to_string();
        shown.subtitle = gettext(self.locale, "Loading…").into_owned();
        shown
    }

    /// One of the DJ's spoken lines, shown as "Up next" by "DJ X" under the
    /// DJ's own cover, as Spotify's apps show it. The line is named after the
    /// song it introduces, so nothing of that song may show: no title, artist,
    /// cover or heart, and no song to save, drag or look up lyrics for, as
    /// with an episode. The player bar shows no times or seek bar for it.
    pub(super) fn dj_speaking(&self, now: NowPlaying) -> NowPlaying {
        let cover = |target: u32| -> Option<String> {
            let id = util::uri_id(crate::dj::CONTEXT_URI)?;
            crate::api::models::pick_image(&self.known_playlist(id)?.images, target)
                .map(str::to_string)
        };
        NowPlaying {
            id: None,
            title: gettext(
                self.locale,
                // Translators: Title in the player bar, over "DJ X", while Spotify's DJ talks between songs.
                "Up next",
            )
            .into_owned(),
            artists: Vec::new(),
            subtitle: crate::dj::VOICE.to_string(),
            album_name: String::new(),
            album_id: None,
            show_id: None,
            art_url: cover(640),
            art_small: cover(64),
            is_episode: true,
            ..now
        }
    }

    /// Notes a Play sent to resume DJ on one of its spoken lines.
    pub(super) fn note_dj_line_resume(&mut self) {
        self.dj_line_resume = self
            .now_playing()
            .is_some_and(|now| crate::dj::is_dj_line(&now.uri))
            .then(Instant::now);
    }

    /// Takes the answer to a Play: where it was sent to resume DJ on one
    /// of its spoken lines and the device refuses media, DJ starts again. A device plays
    /// no line by itself, and Spotify's own player, stopped on one,
    /// answers "Unsupported uri kind: media". Returns whether DJ starts.
    pub(super) fn restart_dj_line(&mut self, error: Option<&crate::api::ApiError>) -> bool {
        let resumed = self
            .dj_line_resume
            .take()
            .is_some_and(|asked| asked.elapsed() < DJ_LINE_RESUME_WAIT);
        if !resumed
            || !matches!(error, Some(crate::api::ApiError::Network(message)) if message.contains("Unsupported uri kind: media"))
        {
            return false;
        }
        self.optimistic_playing = None;
        self.dj_line_skip = None;
        self.actions.push(Action::PlayContext {
            uri: crate::dj::CONTEXT_URI.to_owned(),
            offset_uri: None,
            offset_index: None,
        });
        true
    }

    /// Notes a Play sent to resume DJ on one of its lines on a Sonos. The
    /// Sonos takes the Play but never plays on from where the line was
    /// paused, so DJ would stay silent there: once the Play is through, DJ
    /// goes on to the song the line introduces (`skip_dj_line`).
    pub(super) fn note_dj_line_skip(&mut self, device_id: Option<&str>) {
        // The Web API reports a Sonos without its id; its push names it.
        let device = device_id
            .map(str::to_owned)
            .or_else(|| self.remote_dj.as_ref().map(|push| push.device.clone()));
        self.dj_line_skip = device
            .filter(|device| {
                self.dj_line_resume.is_some()
                    && self.receivers.iter().any(|receiver| {
                        crate::sonos::is_sonos(receiver)
                            && receiver.device_id.as_deref() == Some(device)
                    })
            })
            .map(|device| (device, Instant::now()));
    }

    /// Takes the answer to a Play: one that `resumed` a Sonos on a line of
    /// the DJ goes on to the song the line introduces, as Next does, unless
    /// the line was paused again or playback moved meanwhile.
    pub(super) fn skip_dj_line(&mut self, resumed: bool) {
        let Some((device, asked)) = self.dj_line_skip.take() else {
            return;
        };
        let on_the_line = self
            .now_playing()
            .is_some_and(|now| now.playing && crate::dj::is_dj_line(&now.uri));
        let same_device = match self.target() {
            Target::Remote(Some(id)) => id == device,
            Target::Remote(None) => true,
            Target::Local => false,
        };
        if resumed && on_the_line && same_device && asked.elapsed() < DJ_LINE_RESUME_WAIT {
            self.actions.push(Action::Next);
        }
    }

    /// Whether a DJ start has held long enough. One waiting for Soloist has
    /// not begun.
    fn dj_start_expired(&self, start: &DjStart) -> bool {
        start.asked.elapsed() >= DJ_START_HOLD && !self.dj_held()
    }

    /// Whether `now` shows as the DJ while DJ starts: what played before
    /// until the device tells of DJ, and the song shown at the start until
    /// the DJ has spoken. A line is the DJ already; any other song is DJ's
    /// new pick.
    fn dj_start_holds(&self, now: &NowPlaying) -> bool {
        let Some(start) = &self.dj_start else {
            return false;
        };
        if crate::dj::is_dj_line(&now.uri) || self.dj_start_expired(start) {
            return false;
        }
        if !self.dj_playing() {
            return self.any_play_pending();
        }
        !start.spoke && start.before.as_deref() == Some(now.uri.as_str())
    }

    /// Shows `now` as the DJ while DJ starts (`dj_start_holds`).
    pub(super) fn held_for_dj_start(&self, now: NowPlaying) -> NowPlaying {
        if !self.dj_start_holds(&now) {
            return now;
        }
        let playing = match self.optimistic_playing {
            Some((playing, at)) if at.elapsed() < PLAYBACK_HOLD => playing,
            _ => now.playing,
        };
        self.dj_loading(NowPlaying {
            uri: crate::dj::line_for(&now.uri),
            playing,
            ..now
        })
    }

    /// Follows a DJ start by what plays, `now`, and lets it go once the
    /// DJ's own pick plays or it has held long enough.
    pub(super) fn settle_dj_start(&mut self, now: Option<&NowPlaying>) {
        let holds = now.is_some_and(|now| self.dj_start_holds(now));
        let expired = self
            .dj_start
            .as_ref()
            .is_some_and(|start| self.dj_start_expired(start));
        if expired {
            self.dj_start = None;
        }
        let Some(start) = &mut self.dj_start else {
            return;
        };
        let Some(now) = now else {
            return;
        };
        if crate::dj::is_dj_line(&now.uri) {
            start.spoke = true;
            return;
        }
        if !holds {
            self.dj_start = None;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dj_start_names_no_row_song_or_position() {
        let mut request = PlayRequest::context("hm://lexicon-session-provider/session/abc")
            .starting_at_uri("spotify:track:first")
            .starting_at_index(3);
        request.uris = vec!["spotify:track:first".into()];
        request.position_ms = 1_000;
        assert!(plays_dj(&request));
        dj_only(&mut request);
        assert_eq!(request.context_uri.as_deref(), Some(crate::dj::CONTEXT_URI));
        assert!(request.uris.is_empty());
        assert_eq!(request.offset_uri, None);
        assert_eq!(request.offset_position, None);
        assert_eq!(request.position_ms, 0);
    }
}
