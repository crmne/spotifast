//! Radio pages: Spotify's station for a song, playlist, album, or artist.
//!
//! Spotify mixes a station afresh each time it is resolved, so the page
//! keeps the songs it was given and its Play button plays exactly those,
//! with the station as their context so the queue names the radio.

use super::*;

/// A radio slower than this is not waited for: the song plays alone.
const SONG_RADIO_WAIT: Duration = Duration::from_secs(2);

/// A lone song asked of a remote device, held a moment for its radio.
pub(super) struct SongRadio {
    pub(super) seed: String,
    request: PlayRequest,
    device_id: Option<String>,
    shuffle: bool,
    pub(super) asked: Instant,
}

/// A single sent as its song and its radio. Its album is assumed as the
/// context only while its own song plays.
pub(super) struct SingleRadio {
    album: String,
    seed: String,
    /// The songs sent after the single. The radio's page is only a cache,
    /// dropped once enough other radios have been opened.
    radio: Vec<String>,
}

impl App {
    /// "`<Name>` Radio" for a seed whose name is known.
    pub fn radio_name(&self, seed: &str) -> Option<String> {
        let id = util::uri_id(seed)?;
        let name = match util::uri_kind(seed)? {
            "track" => self.track_cache.get(id).map(|track| track.name.clone()),
            "playlist" => self
                .playlist_pages
                .get(id)
                .and_then(|page| page.playlist.get())
                .or_else(|| self.known_playlist(id))
                .map(|playlist| playlist.name.clone()),
            "album" => self
                .album_pages
                .get(id)
                .and_then(|page| page.album.get())
                .or_else(|| self.known_album(id))
                .map(|album| album.name.clone()),
            "artist" => self
                .artist_pages
                .get(id)
                .and_then(|page| page.artist.get())
                .or_else(|| self.known_artist(id))
                .map(|artist| artist.name.clone()),
            _ => None,
        }?;
        Some(
            // Translators: Keep {track} unchanged. It is the name of the song,
            // playlist, album, or artist the radio is based on, not translated.
            gettext(self.locale, "{track} Radio").replace("{track}", &name),
        )
    }

    /// The seed's artwork, for the radio page's cover.
    pub fn radio_images(&self, seed: &str) -> Vec<crate::api::models::Image> {
        let Some(id) = util::uri_id(seed) else {
            return Vec::new();
        };
        let images = match util::uri_kind(seed) {
            Some("track") => self
                .track_cache
                .get(id)
                .and_then(|track| track.album.as_ref())
                .map(|album| album.images.clone()),
            Some("playlist") => self
                .playlist_pages
                .get(id)
                .and_then(|page| page.playlist.get())
                .or_else(|| self.known_playlist(id))
                .map(|playlist| playlist.images.clone()),
            Some("album") => self
                .album_pages
                .get(id)
                .and_then(|page| page.album.get())
                .or_else(|| self.known_album(id))
                .map(|album| album.images.clone()),
            Some("artist") => self
                .artist_pages
                .get(id)
                .and_then(|page| page.artist.get())
                .or_else(|| self.known_artist(id))
                .map(|artist| artist.images.clone()),
            _ => None,
        };
        images.unwrap_or_default()
    }

    /// Opens the radio of a song shown in a list. The page takes its name
    /// and cover from the song cache, which holds only songs that played or
    /// came back from a radio, so a song from Liked Songs, a playlist or a
    /// search opened as an unnamed "Radio" with no cover (#644). The row
    /// already has the song's details, so cache them first. A cached entry
    /// is kept, but takes the row's album when it has no artwork of its own:
    /// an album's song list comes without the album.
    pub(crate) fn open_song_radio(&mut self, uri: &str, track: &Track) {
        if let Some(id) = util::uri_id(uri) {
            let cached = self
                .track_cache
                .entry(id.to_owned())
                .or_insert_with(|| track.clone());
            let has_art = |t: &Track| t.album.as_ref().is_some_and(|a| !a.images.is_empty());
            if !has_art(cached) && has_art(track) {
                cached.album = track.album.clone();
            }
            self.track_used.insert(id.to_owned(), Instant::now());
        }
        self.open(Page::Radio(uri.to_string()));
    }

    /// Asks for the seed's songs unless the page already has or awaits them.
    pub(super) fn load_radio(&mut self, seed: &str) {
        let name = self.radio_name(seed);
        let images = self.radio_images(seed);
        let page = self.radio_pages.entry(seed.to_string()).or_default();
        if name.is_some() {
            page.name = name;
        }
        if !images.is_empty() {
            page.images = images;
        }
        if !page.songs.needs_load() {
            return;
        }
        self.load_generation = self.load_generation.wrapping_add(1);
        page.generation = self.load_generation;
        page.songs = Loadable::Loading;
        self.backend.send(Command::Radio {
            seed: seed.to_string(),
            generation: page.generation,
        });
    }

    /// Asks for a new mix while the page keeps showing its songs. False
    /// when there are no songs to keep, so the page loads afresh.
    pub(super) fn refresh_radio(&mut self, seed: &str) -> bool {
        let Some(page) = self
            .radio_pages
            .get_mut(seed)
            .filter(|page| page.songs.get().is_some())
        else {
            return false;
        };
        if !page.refreshing {
            self.load_generation = self.load_generation.wrapping_add(1);
            page.generation = self.load_generation;
            page.refreshing = true;
            self.backend.send(Command::Radio {
                seed: seed.to_string(),
                generation: page.generation,
            });
        }
        true
    }

    pub(super) fn receive_radio(
        &mut self,
        seed: &str,
        generation: u64,
        result: Result<Vec<Track>, String>,
    ) {
        let Some(page) = self
            .radio_pages
            .get_mut(seed)
            .filter(|page| page.generation == generation)
        else {
            return;
        };
        let refreshing = std::mem::take(&mut page.refreshing);
        match result {
            Ok(songs) => {
                let uris = songs.iter().map(|track| track.uri.clone()).collect();
                for track in &songs {
                    if let Some(id) = &track.id {
                        self.track_cache
                            .entry(id.clone())
                            .or_insert_with(|| track.clone());
                    }
                }
                page.songs = Loadable::Loaded(songs);
                // The table's cached rows follow the new songs.
                self.load_generation = self.load_generation.wrapping_add(1);
                page.generation = self.load_generation;
                self.request_contains(uris);
            }
            // A failed refresh keeps the mix on screen and says why.
            Err(error) if refreshing => self.toast(error),
            Err(error) => page.songs = Loadable::Failed(error),
        }
        // A song held for this radio goes now, followed by it or alone.
        if let Some(wait) = &self.song_radio
            && wait.seed == seed
        {
            self.send_song_radio();
        }
    }

    /// Plays `request` on a remote device. A lone song would stop there,
    /// as a Sonos does, or, on Soloist, show nothing coming until Spotify's
    /// Autoplay picks songs at its end. So with Autoplay on its radio
    /// follows it, as it does in Spotify's apps, and is in the queue from
    /// the start; the song waits a moment for the radio.
    pub(super) fn play_remote(
        &mut self,
        device_id: Option<String>,
        request: PlayRequest,
        shuffle: bool,
    ) {
        let Some(seed) = self.lone_song(&request) else {
            self.send_remote_play(device_id, request, shuffle);
            return;
        };
        self.show_chosen_song(&seed, &request);
        self.single_radio = request
            .context_uri
            .clone()
            .filter(|context| context.starts_with("spotify:album:"))
            .map(|album| SingleRadio {
                album,
                seed: seed.clone(),
                radio: Vec::new(),
            });
        if let Some(followed) = self.with_radio(&seed, &request) {
            self.note_single_radio(&seed, &followed);
            self.send_remote_play(device_id, followed, shuffle);
            return;
        }
        self.load_radio(&seed);
        self.song_radio = Some(SongRadio {
            seed,
            request,
            device_id,
            shuffle,
            asked: Instant::now(),
        });
    }

    /// The song `request` plays on its own, when its radio may follow it:
    /// Autoplay is on, Repeat is off, and the session can find the radio.
    /// On Soloist a single's one song counts too.
    fn lone_song(&self, request: &PlayRequest) -> Option<String> {
        // A song can also be its own context, as a search match is; the
        // song its offset names, when it names one, is the one that plays.
        let uri = match (request.context_uri.as_deref(), request.uris.as_slice()) {
            (None, [uri]) => uri.clone(),
            (Some(context), []) if util::uri_kind(context) == Some("track") => request
                .offset_uri
                .clone()
                .unwrap_or_else(|| context.to_owned()),
            // Soloist asks Autoplay for songs only once a single's one song
            // has ended, so its queue shows nothing coming until then, where
            // Spotify's apps and a Sonos show them from the start.
            (Some(context), []) if self.targets_own_soloist() => {
                self.single_song(context, request)?
            }
            _ => return None,
        };
        let repeat = self.now_playing().map(|now| now.repeat).unwrap_or_default();
        (self.settings.autoplay
            && self.local_ready
            && repeat == RepeatMode::Off
            && util::uri_kind(&uri) == Some("track")
            && util::station_uri(&uri).is_some())
        .then_some(uri)
    }

    /// The song of `context` when it is a single, an album of one song.
    /// It is sent as a list with its radio, so the single still shows as
    /// playing while the queue shows the radio as Next up. A card in Search
    /// or Home names no song, so before the single's page has loaded only
    /// an album that came with its songs names it; otherwise the single
    /// plays as its album.
    fn single_song(&self, context: &str, request: &PlayRequest) -> Option<String> {
        let id = context.strip_prefix("spotify:album:")?;
        let page = self.album_pages.get(id);
        let album = page
            .and_then(|page| page.album.get())
            .or_else(|| self.known_album(id));
        let total = album
            .and_then(|album| album.total_tracks)
            .or_else(|| page?.tracks.total)?;
        if total != 1 {
            return None;
        }
        let listed = page
            .and_then(|page| page.tracks.items.first())
            .or_else(|| album?.tracks.as_ref()?.items.first());
        request
            .offset_uri
            .clone()
            .or_else(|| listed.map(|track| track.uri.clone()))
            .filter(|uri| !uri.is_empty())
    }

    /// Whether a song of the single's radio has taken over from the single
    /// assumed as `context`, after Next or once the single ends. Soloist
    /// reports no context for the list, so nothing else would end the
    /// assumption. A poll still naming the song from before the single is
    /// no radio song, so the single stays assumed while it starts.
    pub(super) fn single_radio_took_over(&self, context: &str) -> bool {
        let Some(single) = self
            .single_radio
            .as_ref()
            .filter(|single| single.album == context)
        else {
            return false;
        };
        let Some(current) = self.current_track_uri().filter(|uri| *uri != single.seed) else {
            return false;
        };
        single.radio.contains(&current)
    }

    /// Shows the song `request` starts in the player bar from the press,
    /// while its radio is fetched. A single names only its album, and a
    /// Recent or Search row may name a song never cached, so the bar kept
    /// the song before it until the play went out.
    fn show_chosen_song(&mut self, seed: &str, request: &PlayRequest) {
        if let Some(context) = &request.context_uri {
            self.cache_track_from_context(context, seed);
        }
        if let Some(id) = util::uri_id(seed)
            && !self.track_cache.contains_key(id)
            && let Some(track) = self.listed_song(seed, request)
        {
            self.remember_track_recording(&track);
            self.track_cache.insert(id.to_owned(), track);
            self.track_used.insert(id.to_owned(), Instant::now());
        }
        if self
            .intent_track
            .as_ref()
            .is_none_or(|intent| intent.uri != seed)
        {
            self.expect_track(seed.to_owned(), request.position_ms);
        }
    }

    /// A song's details from a list that holds it: the single's album read
    /// with its songs, Recent, or the search results.
    fn listed_song(&self, uri: &str, request: &PlayRequest) -> Option<Track> {
        let album = request
            .context_uri
            .as_deref()
            .and_then(|context| context.strip_prefix("spotify:album:"))
            .and_then(|id| self.known_album(id));
        if let Some(album) = album
            && let Some(track) = album
                .tracks
                .as_ref()
                .and_then(|tracks| tracks.items.iter().find(|track| track.uri == uri))
        {
            // An album's song list leaves out each song's album.
            let mut track = track.clone();
            if track.album.is_none() {
                track.album = Some(Album {
                    tracks: None,
                    ..album.clone()
                });
            }
            return Some(track);
        }
        let recent = self
            .recents
            .items
            .iter()
            .chain(self.home.recently_played.get().into_iter().flatten())
            .map(|played| &played.track);
        let found = self
            .search
            .results
            .get()
            .and_then(|results| results.tracks.as_ref())
            .into_iter()
            .flat_map(|tracks| &tracks.items);
        recent.chain(found).find(|track| track.uri == uri).cloned()
    }

    /// The song followed by its radio, once the radio has come.
    fn with_radio(&self, seed: &str, request: &PlayRequest) -> Option<PlayRequest> {
        let songs = self.radio_pages.get(seed)?.songs.get()?;
        let mut uris = vec![seed.to_string()];
        for song in songs {
            if !uris.contains(&song.uri) {
                uris.push(song.uri.clone());
            }
        }
        // A list starting at the song, whether it was asked as a list or
        // as its own context.
        Some(PlayRequest {
            context_uri: None,
            uris,
            offset_uri: None,
            offset_position: Some(0),
            ..request.clone()
        })
    }

    /// Remembers which songs follow the single, for `single_radio_took_over`.
    fn note_single_radio(&mut self, seed: &str, followed: &PlayRequest) {
        if let Some(single) = &mut self.single_radio
            && single.seed == seed
        {
            single.radio = followed.uris[1..].to_vec();
        }
    }

    /// Sends the song held for its radio, with the radio if it has come.
    pub(super) fn send_song_radio(&mut self) {
        let Some(wait) = self.song_radio.take() else {
            return;
        };
        // The song is asked of the device only now, so only a poll from now
        // on can confirm it, and the player bar holds it from now.
        if let Some(intent) = &mut self.intent_track
            && intent.uri == wait.seed
            && let TrackConfirmation::Remote { after_poll, .. } = &mut intent.confirmation
        {
            *after_poll = self.remote_poll_seq;
            intent.at = Instant::now();
        }
        let request = match self.with_radio(&wait.seed, &wait.request) {
            Some(followed) => {
                self.note_single_radio(&wait.seed, &followed);
                followed
            }
            None => wait.request,
        };
        self.send_remote_play(wait.device_id, request, wait.shuffle);
    }

    /// Lets the held song go alone once its radio is late. Returns how long
    /// it may still wait.
    pub(super) fn send_song_radio_when_due(&mut self) -> Option<Duration> {
        let waited = self.song_radio.as_ref()?.asked.elapsed();
        if waited < SONG_RADIO_WAIT {
            return Some(SONG_RADIO_WAIT - waited);
        }
        self.send_song_radio();
        None
    }

    /// Saves the radio's songs, as shown, to a new playlist named after it.
    pub(super) fn save_radio(&mut self, seed: &str) {
        let Some(songs) = self.radio_pages.get(seed).and_then(|page| page.songs.get()) else {
            return;
        };
        let add_uris: Vec<String> = songs.iter().map(|track| track.uri.clone()).collect();
        if add_uris.is_empty() {
            return;
        }
        let name = self
            .radio_name(seed)
            .or_else(|| self.radio_pages.get(seed)?.name.clone())
            .unwrap_or_else(|| gettext(self.locale, "Radio").into_owned());
        self.actions.push(Action::CreatePlaylist {
            name,
            public: false,
            add_uris,
        });
    }
}
