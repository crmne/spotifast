//! UI state, loaded data, and pending actions.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Instant;

use crate::api::models::*;

/// Who put a song in a playlist: their Spotify id when Spotify names one,
/// and the name to show beside it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Adder {
    pub id: Option<String>,
    pub name: String,
}

/// One table row: the playable, when it was added, who added it.
pub type TableItem = (PlayableItem, Option<String>, Option<Adder>);

/// Cached track-table rows for one page.
///
/// Lives on the app, not in egui temp data, so it dies with page eviction,
/// sign-out, and `reset_data`. A generation token stops a recreated page
/// from reusing a stale copy that still has the old revision number.
pub struct TableRowsCache {
    pub generation: u64,
    pub items_revision: u64,
    pub user_names_revision: u64,
    pub items: Arc<Vec<TableItem>>,
    /// Playlist rows retain their server slots, including gaps for unavailable items.
    pub playlist_positions: Option<Arc<Vec<usize>>>,
    pub playlist_raw_count: usize,
    pub playlist_duration_ms: u64,
    pub playlist_owner: Option<(Option<String>, String)>,
    /// Set only when the next revision extends this cached playlist prefix.
    pub playlist_append_revision: Option<u64>,
}

impl TableRowsCache {
    /// Retained heap for this cache: nested track/episode metadata, not just
    /// the top-level URI and title.
    pub fn retained_bytes(&self) -> usize {
        std::mem::size_of::<Self>()
            + self.items.capacity() * std::mem::size_of::<TableItem>()
            + self.playlist_positions.as_ref().map_or(0, |positions| {
                positions.capacity() * std::mem::size_of::<usize>()
            })
            + self.playlist_owner.as_ref().map_or(0, |(id, name)| {
                id.as_ref().map_or(0, String::len) + name.len()
            })
            + self
                .items
                .iter()
                .map(|(item, added, by)| {
                    playable_retained_bytes(item)
                        + added.as_ref().map(String::len).unwrap_or(0)
                        + by.as_ref().map_or(0, |adder| {
                            adder.id.as_ref().map_or(0, String::len) + adder.name.len()
                        })
                })
                .sum::<usize>()
    }
}

fn playable_retained_bytes(item: &PlayableItem) -> usize {
    match item {
        PlayableItem::Track(track) => track_retained_bytes(track),
        PlayableItem::Episode(episode) => episode_retained_bytes(episode),
    }
}

fn artist_ref_retained_bytes(artist: &ArtistRef) -> usize {
    artist.name.len()
        + artist.id.as_ref().map(String::len).unwrap_or(0)
        + artist.uri.as_ref().map(String::len).unwrap_or(0)
}

fn image_retained_bytes(images: &[Image]) -> usize {
    images.iter().map(|image| image.url.len()).sum()
}

fn album_retained_bytes(album: &Album) -> usize {
    album.id.len()
        + album.name.len()
        + album.uri.len()
        + album.album_type.as_ref().map(String::len).unwrap_or(0)
        + album.release_date.as_ref().map(String::len).unwrap_or(0)
        + image_retained_bytes(&album.images)
        + album
            .artists
            .iter()
            .map(artist_ref_retained_bytes)
            .sum::<usize>()
}

fn track_retained_bytes(track: &Track) -> usize {
    std::mem::size_of::<Track>()
        + track.name.len()
        + track.uri.len()
        + track.id.as_ref().map(String::len).unwrap_or(0)
        + track
            .artists
            .iter()
            .map(artist_ref_retained_bytes)
            .sum::<usize>()
        + track.album.as_ref().map(album_retained_bytes).unwrap_or(0)
}

fn episode_retained_bytes(episode: &Episode) -> usize {
    std::mem::size_of::<Episode>()
        + episode.id.len()
        + episode.name.len()
        + episode.uri.len()
        + episode.description.len()
        + image_retained_bytes(&episode.images)
}

/// Every screen the central panel can show.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Page {
    Home,
    TopSongs,
    /// The songs of the latest releases from followed artists.
    NewReleases,
    Search,
    LikedSongs,
    Albums,
    Artists,
    Podcasts,
    Episodes,
    Playlist(String),
    Album(String),
    Artist(String),
    ArtistLikedSongs(String),
    /// Every release of an artist with its songs, by the artist's id.
    Discography(String),
    Show(String),
    /// Spotify's radio seeded by a song, playlist, album, or artist, by the
    /// seed's URI.
    Radio(String),
    Queue,
    Settings,
}

impl Page {
    /// The page as a short text for the saved session; `decode` reads it back.
    pub fn encode(&self) -> String {
        match self {
            Page::Home => "home".into(),
            Page::TopSongs => "top-songs".into(),
            Page::NewReleases => "new-releases".into(),
            Page::Search => "search".into(),
            Page::LikedSongs => "liked".into(),
            Page::Albums => "albums".into(),
            Page::Artists => "artists".into(),
            Page::Podcasts => "podcasts".into(),
            Page::Episodes => "episodes".into(),
            Page::Playlist(id) => format!("playlist:{id}"),
            Page::Album(id) => format!("album:{id}"),
            Page::Artist(id) => format!("artist:{id}"),
            Page::ArtistLikedSongs(id) => format!("artist-liked:{id}"),
            Page::Discography(id) => format!("discography:{id}"),
            Page::Show(id) => format!("show:{id}"),
            Page::Radio(seed) => format!("radio:{seed}"),
            Page::Queue => "queue".into(),
            Page::Settings => "settings".into(),
        }
    }

    /// Reads a page saved by `encode`. Text it does not know gives `None`.
    pub fn decode(text: &str) -> Option<Self> {
        Some(match text {
            "home" => Page::Home,
            "top-songs" => Page::TopSongs,
            "new-releases" => Page::NewReleases,
            "search" => Page::Search,
            "liked" => Page::LikedSongs,
            "albums" => Page::Albums,
            "artists" => Page::Artists,
            "podcasts" => Page::Podcasts,
            "episodes" => Page::Episodes,
            "queue" => Page::Queue,
            "settings" => Page::Settings,
            other => {
                let (kind, id) = other.split_once(':')?;
                match kind {
                    "playlist" => Page::Playlist(id.into()),
                    "album" => Page::Album(id.into()),
                    "artist" => Page::Artist(id.into()),
                    "artist-liked" => Page::ArtistLikedSongs(id.into()),
                    "discography" => Page::Discography(id.into()),
                    "show" => Page::Show(id.into()),
                    "radio" if crate::util::station_uri(id).is_some() => Page::Radio(id.into()),
                    _ => return None,
                }
            }
        })
    }

    /// Opens whatever a Spotify URI points at.
    pub fn from_uri(uri: &str) -> Option<Self> {
        let mut parts = uri.split(':');
        let _ = parts.next()?;
        let kind = parts.next()?;
        let id = parts.next()?.to_string();
        Some(match kind {
            "playlist" => Page::Playlist(id),
            "album" => Page::Album(id),
            "artist" => Page::Artist(id),
            "show" => Page::Show(id),
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum QueueTab {
    #[default]
    Queue,
    Recents,
}

impl QueueTab {
    pub fn encode(self) -> &'static str {
        match self {
            Self::Queue => "queue",
            Self::Recents => "recents",
        }
    }

    pub fn decode(text: &str) -> Option<Self> {
        match text {
            "queue" => Some(Self::Queue),
            "recents" => Some(Self::Recents),
            // Backward compatibility with the old tab name.
            "recently_played" => Some(Self::Recents),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Loadable<T> {
    #[default]
    NotLoaded,
    Loading,
    Loaded(T),
    Failed(String),
}

impl<T> Loadable<T> {
    pub fn get(&self) -> Option<&T> {
        match self {
            Loadable::Loaded(value) => Some(value),
            _ => None,
        }
    }

    pub fn get_mut(&mut self) -> Option<&mut T> {
        match self {
            Loadable::Loaded(value) => Some(value),
            _ => None,
        }
    }

    pub fn is_loading(&self) -> bool {
        matches!(self, Loadable::Loading)
    }

    pub fn needs_load(&self) -> bool {
        matches!(self, Loadable::NotLoaded | Loadable::Failed(_))
    }

    pub fn from_result<E: std::fmt::Display>(result: Result<T, E>) -> Self {
        match result {
            Ok(value) => Loadable::Loaded(value),
            Err(error) => Loadable::Failed(error.to_string()),
        }
    }

    /// Keeps an already loaded value when a refresh fails.
    pub fn refresh<E: std::fmt::Display>(&mut self, result: Result<T, E>) {
        if result.is_ok() || self.get().is_none() {
            *self = Self::from_result(result);
        }
    }
}

/// An offset-paginated list that loads on demand as the user scrolls.
#[derive(Clone, Debug)]
pub struct PagedList<T> {
    pub items: Vec<T>,
    /// Spotify offset of the first item. Nonzero for a directly opened page.
    pub base_offset: u32,
    pub windows: std::collections::BTreeMap<u32, Vec<T>>,
    pub window_request: Option<u32>,
    pub total: Option<u32>,
    pub next_offset: Option<u32>,
    pub loading: bool,
    pub error: Option<String>,
    pub loaded_once: bool,
    pub revision: u64,
}

impl<T> Default for PagedList<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            base_offset: 0,
            windows: Default::default(),
            window_request: None,
            total: None,
            next_offset: Some(0),
            loading: false,
            error: None,
            loaded_once: false,
            revision: 0,
        }
    }
}

impl<T> PagedList<T> {
    /// Select a cached window, or reserve a direct request for the visible row.
    /// Adjacent windows merge on arrival, so a viewport can cross page edges.
    pub fn window_at(&mut self, position: u32, size: u32) -> Option<u32> {
        if self.loading
            || self.error.is_some()
            || size == 0
            || self.total.is_none_or(|total| position >= total)
            || (self.base_offset..self.base_offset.saturating_add(self.items.len() as u32))
                .contains(&position)
        {
            return None;
        }
        let cached = self
            .windows
            .range(..=position)
            .next_back()
            .filter(|(start, items)| position < start.saturating_add(items.len() as u32))
            .map(|(start, _)| *start);
        if let Some(start) = cached {
            self.save_window();
            self.items = self.windows.remove(&start).unwrap();
            self.base_offset = start;
            self.loaded_once = true;
            self.join_windows();
            self.revision = self.revision.wrapping_add(1);
            return None;
        }
        let offset = position / size * size;
        let end = self.base_offset.saturating_add(self.items.len() as u32);
        // Adjacent reads extend the visible window; only a distant jump swaps it.
        if offset > end || offset.saturating_add(size) < self.base_offset {
            self.save_window();
            self.base_offset = offset;
            self.loaded_once = false;
            self.next_offset = Some(offset);
            self.revision = self.revision.wrapping_add(1);
        }
        self.window_request = Some(offset);
        self.loading = true;
        Some(offset)
    }

    fn save_window(&mut self) {
        if !self.items.is_empty() {
            self.windows
                .insert(self.base_offset, std::mem::take(&mut self.items));
        }
    }

    /// Edits or refreshes invalidate other windows' server positions.
    pub fn clear_windows(&mut self) {
        self.windows.clear();
        self.window_request = None;
    }

    /// The loaded row at `position`, in the items or in a parked window.
    pub fn at(&self, position: u32) -> Option<&T> {
        let within = |start: u32, items: &'_ Vec<T>| {
            position
                .checked_sub(start)
                .is_some_and(|index| (index as usize) < items.len())
        };
        if within(self.base_offset, &self.items) {
            return self.items.get((position - self.base_offset) as usize);
        }
        let (start, items) = self.windows.range(..=position).next_back()?;
        items.get((position - start) as usize)
    }

    /// Every loaded row, the parked windows' after the items.
    pub fn loaded(&self) -> impl Iterator<Item = &T> {
        self.items.iter().chain(self.windows.values().flatten())
    }

    /// Parks a page beside the items instead of moving them to it, for a
    /// list whose items stay the rows from the top. The page wins over rows
    /// already parked there.
    pub fn park(&mut self, offset: u32, items: Vec<T>) {
        if items.is_empty() {
            return;
        }
        let mut parked = Self {
            items,
            base_offset: offset,
            windows: std::mem::take(&mut self.windows),
            ..Default::default()
        };
        parked.join_windows();
        self.windows = parked.windows;
        self.windows.insert(parked.base_offset, parked.items);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Merges the windows that reach the items into them.
    pub fn join_windows(&mut self) {
        // The incoming page wins overlaps; retain cached rows on either side.
        loop {
            let end = self.base_offset.saturating_add(self.items.len() as u32);
            let adjacent = self
                .windows
                .iter()
                .find(|(start, items)| {
                    **start <= end && start.saturating_add(items.len() as u32) >= self.base_offset
                })
                .map(|(start, _)| *start);
            let Some(start) = adjacent else {
                break;
            };
            let mut other = self.windows.remove(&start).unwrap();
            let other_end = start.saturating_add(other.len() as u32);
            if start < self.base_offset {
                let tail = if other_end > end {
                    other.split_off((end - start) as usize)
                } else {
                    Vec::new()
                };
                other.truncate((self.base_offset - start) as usize);
                other.append(&mut self.items);
                other.extend(tail);
                self.items = other;
                self.base_offset = start;
            } else if other_end > end {
                self.items
                    .extend(other.into_iter().skip((end - start) as usize));
            }
        }
        self.next_offset = Some(self.base_offset.saturating_add(self.items.len() as u32))
            .filter(|end| self.total.is_some_and(|total| *end < total));
    }

    pub fn reset(&mut self) {
        *self = Self {
            revision: self.revision.wrapping_add(1),
            ..Default::default()
        };
    }

    pub fn can_load_more(&self) -> bool {
        !self.loading && (self.window_request.is_some() || self.next_offset.is_some())
    }

    pub fn is_complete(&self) -> bool {
        self.loaded_once && self.base_offset == 0 && self.next_offset.is_none()
    }

    pub fn absorb(&mut self, offset: u32, page: Page_<T>) {
        let window = self.window_request.take().is_some();
        let next_offset = page.next_offset();
        if window {
            if self.total.is_some_and(|total| total != page.total) {
                self.clear_windows();
                self.items.clear();
            } else {
                self.save_window();
            }
            self.base_offset = offset;
            self.items = page.items;
        } else {
            if offset == 0 {
                self.clear_windows();
                self.items.clear();
                self.base_offset = 0;
            } else if !self.loaded_once {
                self.items.clear();
                self.base_offset = offset;
            }
            let relative = offset.saturating_sub(self.base_offset) as usize;
            if relative < self.items.len() {
                self.items.truncate(relative);
            }
            self.items.extend(page.items);
        }
        self.total = Some(page.total);
        self.next_offset = next_offset;
        if window || !self.windows.is_empty() {
            self.join_windows();
        }
        self.loading = false;
        self.error = None;
        self.loaded_once = true;
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn retain<F>(&mut self, f: F)
    where
        F: FnMut(&T) -> bool,
    {
        self.items.retain(f);
        self.revision = self.revision.wrapping_add(1);
    }

    /// Moves `len` items from `from` to before `to`, both counted before
    /// the move, as Spotify's playlist reorder does.
    pub fn reorder(&mut self, from: usize, len: usize, to: usize) {
        let end = from.saturating_add(len);
        if end <= self.items.len() && to <= self.items.len() && (to <= from || to >= end) {
            let moved: Vec<T> = self.items.drain(from..end).collect();
            let insert_at = if to >= end { to - len } else { to };
            self.items.splice(insert_at..insert_at, moved);
            self.revision = self.revision.wrapping_add(1);
        }
    }

    /// Adopt a disk prefix without replacing a distant viewport or its request.
    pub fn adopt_cached_prefix(&mut self, items: Vec<T>, total: u32, next_offset: Option<u32>) {
        if self.base_offset == 0 && self.window_request.is_none() {
            self.restore_cached(items, total, next_offset);
        } else {
            if self.base_offset == 0 {
                self.items = items;
                self.next_offset = next_offset;
                self.loaded_once = true;
            } else {
                self.windows.insert(0, items);
            }
            self.total = Some(total);
            self.revision = self.revision.wrapping_add(1);
        }
    }

    pub fn restore_cached(&mut self, items: Vec<T>, total: u32, next_offset: Option<u32>) {
        self.clear_windows();
        self.items = items;
        self.base_offset = 0;
        self.total = Some(total);
        self.next_offset = next_offset;
        self.loading = false;
        self.loaded_once = true;
        self.error = None;
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn fail(&mut self, error: String) {
        self.loading = false;
        self.error = Some(error);
        self.loaded_once = true;
    }

    pub fn reset_at(&mut self, offset: u32) {
        self.reset();
        self.base_offset = offset;
        self.next_offset = Some(offset);
    }
}

type Page_<T> = crate::api::models::Page<T>;

/// The reorders that bring the playlist rows at `rows` together before the
/// row at `to`, in their playlist order, as Spotify's own apps move a
/// selection. Each run of consecutive rows is one range, and a run already
/// beside the others stays put, so a block of rows is one request and a
/// drop on its own edges is none. Each move counts positions in the list
/// as the moves before it leave it.
pub fn range_moves(rows: &[u32], to: u32) -> Vec<RangeMove> {
    let mut rows = rows.to_vec();
    rows.sort_unstable();
    rows.dedup();
    let mut runs: Vec<(u32, u32)> = Vec::new();
    for row in rows {
        match runs.last_mut() {
            Some((start, length)) if *start + *length == row => *length += 1,
            _ => runs.push((row, 1)),
        }
    }
    // The block grows from the run the slot falls inside, or from the
    // empty slot: runs above it join its top, nearest first, and runs
    // below it join its bottom. Neither moves a row the other has to find.
    let (mut top, mut bottom) = runs
        .iter()
        .find(|(start, length)| *start < to && to < start + length)
        .map_or((to, to), |(start, length)| (*start, start + length));
    let above = runs
        .iter()
        .rev()
        .filter(|(start, length)| start + length <= to);
    let below = runs.iter().filter(|(start, _)| *start >= to);
    let mut moves = Vec::new();
    for &(start, length) in above {
        if start + length != top {
            moves.push(RangeMove {
                start,
                length,
                before: top,
            });
        }
        top -= length;
    }
    for &(start, length) in below {
        if start != bottom {
            moves.push(RangeMove {
                start,
                length,
                before: bottom,
            });
        }
        bottom += length;
    }
    moves
}

/// Selected track-table rows for batch actions.
///
/// Selection belongs to one page and clears when sorting, filtering, or paging
/// changes the row order.
#[derive(Clone, Debug, Default)]
pub struct RowSelection {
    pub rows: std::collections::BTreeSet<usize>,
    /// Row used as the anchor for shift-click ranges.
    pub anchor: Option<usize>,
}

/// Selection behavior for a row click.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RowPick {
    /// Select only this row.
    Only,
    /// Toggle this row.
    Toggle,
    /// Everything from the anchor to here.
    Range,
}

/// A cursor-paginated list (followed artists).
#[derive(Clone, Debug)]
pub struct CursorList<T> {
    pub items: Vec<T>,
    pub after: Option<String>,
    pub loading: bool,
    pub error: Option<String>,
    pub loaded_once: bool,
    pub complete: bool,
}

impl<T> Default for CursorList<T> {
    fn default() -> Self {
        Self {
            items: Vec::new(),
            after: None,
            loading: false,
            error: None,
            loaded_once: false,
            complete: false,
        }
    }
}

impl<T> CursorList<T> {
    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn can_load_more(&self) -> bool {
        !self.loading && !self.complete
    }
}

#[derive(Default)]
pub struct Library {
    pub playlists: Loadable<Vec<Playlist>>,
    pub playlists_next: Option<u32>,
    /// Which load of the playlists the pages on their way belong to. Every
    /// load from the top takes a new one, so a page asked for by an earlier
    /// load is not taken into the new list, even at the same offset.
    pub playlists_generation: u64,
    /// The later playlist page on its way, so a second answer for a page
    /// already taken adds nothing.
    pub playlists_asked: Option<u32>,
    /// When the load on its way began, or `None` when none is.
    pub playlists_loading_since: Option<Instant>,
    /// The pages of a reload while the previous list stays shown. The new
    /// list replaces it whole once its last page arrives, so the sidebar
    /// never shrinks to the first page and grows back.
    pub playlists_incoming: Option<Vec<Playlist>>,
    /// Playlists created or removed here, held over loads that may not
    /// show the change yet.
    pub playlists_edits: Vec<PlaylistEdit>,
    /// When a load that Spotify turned away is asked for again.
    pub playlists_retry_at: Option<Instant>,
    /// The list shown is whole: every page of one load, or a restored
    /// cache. Only a whole list is saved for the next start.
    pub playlists_whole: bool,
    /// The latest load was asked for with the playback session up. Before
    /// it, a personal app answers alone and leaves out Spotify's own
    /// playlists, so the list is read again once the session comes (#1500).
    pub playlists_over_session: bool,
    pub liked: PagedList<SavedTrack>,
    pub albums: PagedList<SavedAlbum>,
    pub artists: CursorList<Artist>,
    pub shows: PagedList<SavedShow>,
    pub episodes: PagedList<SavedEpisode>,
    pub filter: String,
}

/// A playlist created or removed here, shown that way whatever a load that
/// began before Spotify confirmed it says.
#[derive(Clone, Debug)]
pub struct PlaylistEdit {
    pub uri: String,
    /// The playlist to list, or `None` when it was removed.
    pub added: Option<Playlist>,
    /// The first load that can tell of the change: one asked for after
    /// Spotify confirmed it. `None` while it is unconfirmed.
    pub settled_by: Option<u64>,
}

/// Time range for top tracks affinity rankings.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub enum TopPeriod {
    #[default]
    ShortTerm,
    MediumTerm,
    LongTerm,
}

impl TopPeriod {
    pub const ALL: [TopPeriod; 3] = [Self::ShortTerm, Self::MediumTerm, Self::LongTerm];

    pub fn as_spotify(self) -> &'static str {
        match self {
            Self::ShortTerm => "short_term",
            Self::MediumTerm => "medium_term",
            Self::LongTerm => "long_term",
        }
    }

    pub fn index(self) -> usize {
        match self {
            Self::ShortTerm => 0,
            Self::MediumTerm => 1,
            Self::LongTerm => 2,
        }
    }

    pub fn from_index(index: usize) -> Self {
        match index {
            1 => Self::MediumTerm,
            2 => Self::LongTerm,
            _ => Self::ShortTerm,
        }
    }

    pub fn label(self, locale: crate::i18n::Locale) -> std::borrow::Cow<'static, str> {
        use crate::i18n::gettext;
        match self {
            Self::ShortTerm => gettext(locale, "Last 4 weeks"),
            Self::MediumTerm => gettext(locale, "Last 6 months"),
            Self::LongTerm => gettext(locale, "Past year"),
        }
    }

    pub fn subtitle(self, locale: crate::i18n::Locale) -> std::borrow::Cow<'static, str> {
        use crate::i18n::gettext;
        match self {
            Self::ShortTerm => gettext(
                locale,
                "Calculated from your listening over approximately the last 4 weeks.",
            ),
            Self::MediumTerm => gettext(
                locale,
                "Calculated from your listening over approximately the last 6 months.",
            ),
            Self::LongTerm => gettext(
                locale,
                "Calculated from several years of listening history.",
            ),
        }
    }
}

#[derive(Default)]
pub struct HomeData {
    pub recently_played: Loadable<Vec<PlayHistory>>,
    pub top_artists: Loadable<Vec<Artist>>,
    /// Active period selected for top songs.
    pub top_period: TopPeriod,
    /// Whether the user has chosen a period during this session, preventing
    /// late cache restoration from overriding their selection.
    pub top_period_selected: bool,
    /// The 20-track preview shown on Home for the active period.
    pub top_tracks: Loadable<Vec<Track>>,
    /// Cached 20-track previews for each period.
    pub top_tracks_by_period: [Loadable<Vec<Track>>; 3],
    /// Generations for each period's Home top tracks requests.
    pub top_tracks_generations: [u64; 3],
    /// The separately loaded, complete ranking shown by the Top Songs page for the active period.
    pub top_songs: Loadable<Vec<Track>>,
    /// Cached complete rankings for each period.
    pub top_songs_by_period: [Loadable<Vec<Track>>; 3],
    pub top_songs_loading: bool,
    pub top_songs_complete: bool,
    pub top_songs_by_period_loading: [bool; 3],
    pub top_songs_by_period_complete: [bool; 3],
    pub recommendations: Loadable<Vec<Track>>,
    pub made_for_you: Loadable<Vec<Playlist>>,
    /// Whether the displayed cards came from the personalized session route.
    pub made_for_you_personalized: bool,
    /// Independent request serial: playback readiness can supersede a fallback.
    pub made_for_you_generation: u64,
    /// One outstanding shelf answer counts toward the Home refresh.
    pub made_for_you_loading: bool,
    /// Whether playback was ready when the current shelf request began.
    pub made_for_you_session_requested: bool,
    pub top_mixes: Loadable<Vec<Playlist>>,
    /// The latest releases from followed artists, newest first.
    pub new_releases: Loadable<Vec<Album>>,
    pub new_releases_generation: u64,
    /// One outstanding New releases answer counts toward the Home refresh.
    pub new_releases_loading: bool,
    /// The songs of `new_releases`, for the New releases page, and the
    /// releases they were read for.
    pub new_release_tracks: Loadable<Vec<Track>>,
    pub new_release_tracks_for: Vec<String>,
    pub new_release_tracks_generation: u64,
    /// Saved podcasts with their newest episodes, in library order, for the
    /// podcast shelf. A refresh replaces them only once it answers.
    pub podcasts: Vec<(Show, Vec<Episode>)>,
    /// The Home generation whose podcast episodes were last asked for.
    pub podcasts_generation: u64,
    /// When the podcast episodes were last asked for, and for which shows:
    /// an automatic refresh within the hour leaves them as they are.
    pub podcasts_asked: Option<(Instant, Vec<String>)>,
    pub generation: u64,
    pub top_songs_generation: u64,
    pub top_songs_generations: [u64; 3],
    pub requested: bool,
    pub loaded_at: Option<Instant>,
    /// Answers the current refresh still waits for.
    pub awaiting: usize,
    /// An answer of the current refresh failed, so the shelves may show
    /// older, cached rows: the network coming back reads them again.
    pub refresh_failed: bool,
    /// Spotify answered for the podcasts, or there are none to ask about,
    /// so a late cache does not bring back what it showed before.
    pub podcasts_answered: bool,
}

/// What the top bar's spinner says the app is waiting for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackgroundActivity {
    /// The playlist list or Home is being read again behind what it shows.
    Library,
    /// A check for a newer release.
    Updates,
    /// Any other request to Spotify.
    Spotify,
}

/// What Home last showed for one account, shown at the next start while
/// Home is read again.
#[derive(Clone, Debug, Default, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct HomeSnapshot {
    /// `None` for a shelf Spotify had not answered for, so it loads again
    /// at the next start instead of showing as empty.
    pub recently_played: Option<Vec<PlayHistory>>,
    pub top_artists: Option<Vec<Artist>>,
    /// Last 4 weeks top tracks preview (retained for backward compatibility).
    pub top_tracks: Option<Vec<Track>>,
    /// Last 6 months top tracks preview.
    pub top_tracks_medium: Option<Vec<Track>>,
    /// Past year top tracks preview.
    pub top_tracks_long: Option<Vec<Track>>,
    /// Active period selected for top songs.
    pub top_period: TopPeriod,
    /// The ordered shelf and its origin, retained across restarts.
    pub made_for_you: Option<Vec<Playlist>>,
    pub made_for_you_personalized: bool,
    pub top_mixes: Option<Vec<Playlist>>,
    pub new_releases: Option<Vec<Album>>,
    /// Legacy search shelves, read for compatibility with older cache files.
    #[serde(skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub discover: std::collections::BTreeMap<String, Vec<Playlist>>,
    pub podcasts: Vec<(Show, Vec<Episode>)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SearchFilter {
    #[default]
    All,
    Songs,
    Artists,
    Albums,
    Playlists,
    Podcasts,
    Episodes,
}

impl SearchFilter {
    pub const ALL: [SearchFilter; 7] = [
        Self::All,
        Self::Songs,
        Self::Artists,
        Self::Albums,
        Self::Playlists,
        Self::Podcasts,
        Self::Episodes,
    ];

    pub fn label(self, locale: crate::i18n::Locale) -> std::borrow::Cow<'static, str> {
        use crate::i18n::{gettext, pgettext};
        match self {
            Self::All => pgettext(locale, "filter", "All"),
            Self::Songs => gettext(locale, "Songs"),
            Self::Artists => gettext(locale, "Artists"),
            Self::Albums => gettext(locale, "Albums"),
            Self::Playlists => gettext(locale, "Playlists"),
            Self::Podcasts => gettext(locale, "Podcasts"),
            Self::Episodes => gettext(locale, "Episodes"),
        }
    }

    /// The kind of result the filter shows, as the search request's `type`
    /// names it. All shows a few of each, and loads no more.
    pub fn kind(self) -> Option<&'static str> {
        match self {
            Self::All => None,
            Self::Songs => Some("track"),
            Self::Artists => Some("artist"),
            Self::Albums => Some("album"),
            Self::Playlists => Some("playlist"),
            Self::Podcasts => Some("show"),
            Self::Episodes => Some("episode"),
        }
    }
}

#[derive(Default)]
pub struct SearchState {
    pub query: String,
    pub committed: String,
    pub serial: u64,
    pub results: Loadable<SearchResults>,
    pub results_serial: u64,
    pub playlists: Option<(u64, crate::api::models::Page<Playlist>)>,
    pub catalogue_pending: bool,
    pub playlists_pending: bool,
    /// The kind and offset of a further page of results being loaded.
    pub more: Option<(&'static str, u32)>,
    pub error: Option<String>,
    pub filter: SearchFilter,
    pub typed_at: Option<Instant>,
    /// Counts runs of typing in the search field. A run ends when the field
    /// is emptied, its selected text is typed over, or the query is
    /// submitted.
    pub edit_run: u64,
    /// The run the committed query came from, and whether it is still being
    /// typed. None for a recent search or a link.
    pub committed_run: Option<(u64, bool)>,
    /// The Recent searches entry a run recorded. A pause while typing commits
    /// a prefix; the next query of the same run replaces it.
    pub typed_entry: Option<(u64, String)>,
    pub focus_requested: bool,
}

#[derive(Default)]
pub struct PlaylistPage {
    pub generation: u64,
    /// Generation that produced the rows, which may lag during refresh.
    pub items_generation: u64,
    pub playlist: Loadable<Playlist>,
    pub items: PagedList<PlaylistItem>,
    pub filter: String,
    /// Contributor IDs from loaded pages and a sample of the final page.
    pub contributors: std::collections::BTreeSet<String>,
    /// Whether contributors were sampled from the final page.
    pub tail_checked: bool,
    /// Whether this generation's disk cache read has finished.
    pub cache_checked: bool,
    /// The generation whose disk cache read was asked for. Pages are made
    /// sure of on every frame, so one read per generation keeps a page whose
    /// songs never arrive from reading the disk, and logging, each frame.
    pub cache_requested: Option<u64>,
    /// The Spotify offset through which this snapshot is saved on disk.
    pub cache_saved_through: Option<u32>,
    pub cache_saved_total: Option<u32>,
    /// Number of rows in that checkpoint. Spotify offsets may skip positions.
    pub cache_saved_rows: usize,
    /// Identifies an in-flight checkpoint across generation resets until it completes.
    /// One checkpoint at a time lets failed appends be retried safely.
    pub cache_write_pending: Option<PlaylistCachePending>,
    /// False when existing rows may have changed since the saved checkpoint.
    pub cache_append_valid: bool,
    /// End of the prefix restored for this generation. An initial response
    /// below it is stale and must not replace the longer cached prefix.
    pub cache_restored_through: Option<u32>,
    /// Items read from disk, waiting for the live snapshot to confirm.
    pub pending_cache: Option<PlaylistCache>,
    /// Songs added here that may sit beyond the loaded prefix. They are known
    /// members immediately, even before Spotify's next read catches up.
    pub local_additions: std::collections::BTreeSet<String>,
    /// Snapshot returned by the latest successful write. A lagging metadata
    /// read must not replace it with the snapshot from before that write.
    pub optimistic_snapshot: Option<String>,
    /// Writes still awaiting a result. Keep their optimistic rows in memory
    /// even when navigation moves beyond the usual page-cache limit.
    pub pending_writes: usize,
    /// A manual refresh waiting for pending writes and their snapshot to be
    /// confirmed before requesting replacement rows.
    pub refresh_after_write: bool,
    /// Number of metadata reads made while Spotify still reported the
    /// pre-write snapshot.
    pub snapshot_rechecks: u8,
    /// When to read the metadata again while Spotify still reports the
    /// pre-write snapshot.
    pub snapshot_recheck_at: Option<Instant>,
    /// When the header was last asked for or answered, to notice that the
    /// playlist changed on Spotify while its page stays open.
    pub header_checked_at: Option<Instant>,
    /// The header on its way was asked for to notice such a change.
    pub header_check: bool,
    /// The header was asked for before the playback session was up. A
    /// personal app cannot read Spotify's own playlists, so a read that
    /// failed then is asked again once the session is ready (#1643).
    pub header_without_session: bool,
    /// The same for the rows last asked for, by where they start: either
    /// read can fail on its own.
    pub items_without_session: Option<u32>,
    /// Number of times the Web API was asked for a cover the playlist's
    /// header lacked, since the last write here.
    pub cover_reads: u8,
    /// When to ask the Web API for that cover again.
    pub cover_read_at: Option<Instant>,
}

/// A contiguous playlist prefix on disk, valid for exactly one snapshot.
#[derive(Clone, Debug)]
pub struct PlaylistCache {
    pub snapshot: String,
    pub items: Vec<PlaylistItem>,
    pub total: u32,
    pub next_offset: Option<u32>,
    /// The on-disk prefix can accept new blocks without a full rewrite.
    pub appendable: bool,
}

pub struct PlaylistCachePending {
    pub generation: u64,
    pub snapshot: String,
    pub through: u32,
    pub rows: usize,
    pub total: u32,
    pub replacing: bool,
}

#[derive(Default)]
pub struct AlbumPage {
    pub generation: u64,
    pub album: Loadable<Album>,
    pub prerelease: Option<crate::prerelease::Prerelease>,
    pub tracks: PagedList<Track>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum DiscographyFilter {
    #[default]
    All,
    Albums,
    Singles,
    Compilations,
    AppearsOn,
}

impl DiscographyFilter {
    pub const ALL: [DiscographyFilter; 5] = [
        Self::All,
        Self::Albums,
        Self::Singles,
        Self::Compilations,
        Self::AppearsOn,
    ];

    pub fn label(self, locale: crate::i18n::Locale) -> std::borrow::Cow<'static, str> {
        use crate::i18n::{gettext, pgettext};
        match self {
            Self::All => pgettext(locale, "filter", "All"),
            Self::Albums => gettext(locale, "Albums"),
            Self::Singles => gettext(locale, "Singles & EPs"),
            Self::Compilations => gettext(locale, "Compilations"),
            Self::AppearsOn => gettext(locale, "Appears On"),
        }
    }

    pub fn groups(self) -> &'static str {
        match self {
            Self::All => "album,single,compilation",
            Self::Albums => "album",
            Self::Singles => "single",
            Self::Compilations => "compilation",
            Self::AppearsOn => "appears_on",
        }
    }
}

#[derive(Default)]
pub struct ArtistPage {
    pub artist: Loadable<Artist>,
    pub top_tracks: Loadable<Vec<Track>>,
    /// The pending or failed read can be retried once the session is ready.
    pub top_tracks_without_session: bool,
    /// Identity of the current request, allocated outside the page.
    pub top_tracks_generation: u64,
    pub albums: HashMap<String, PagedList<Album>>,
    pub related: Loadable<Vec<Artist>>,
    pub filter: DiscographyFilter,
    pub show_all_top: bool,
}

/// What the discography page knows of one release's songs.
#[derive(Debug)]
pub enum ReleaseTracks {
    /// Asked for from the Web API, a page of 50 at a time. Pages arrive in
    /// album order, and the songs show only once every page has, so a play
    /// never starts from half a release. `next` is the offset of the page on
    /// its way, and `asked` when it was asked for: an answer that has not
    /// come long after is taken as lost, and the release is asked for again.
    Loading {
        songs: Vec<Track>,
        next: u32,
        asked: Instant,
    },
    /// Asked for over the playback session together with the other releases
    /// of batch `batch`, at `asked`. The songs arrive whole, in one answer
    /// for the batch; one that has not come long after is taken as lost, and
    /// the releases are asked for again.
    Batched {
        batch: u64,
        asked: Instant,
    },
    Loaded(Vec<Track>),
    Failed(String),
}

impl ReleaseTracks {
    /// The songs, once all of them are loaded.
    pub fn songs(&self) -> Option<&[Track]> {
        match self {
            Self::Loaded(songs) => Some(songs),
            _ => None,
        }
    }

    /// Loaded or given up on: a play waits for neither.
    pub fn resolved(&self) -> bool {
        !matches!(self, Self::Loading { .. } | Self::Batched { .. })
    }

    /// The session batch the release was asked for in, while its answer is
    /// on its way.
    pub fn batch(&self) -> Option<u64> {
        match self {
            Self::Batched { batch, .. } => Some(*batch),
            _ => None,
        }
    }
}

/// Each release's songs by album id, read as a map, with a revision that
/// moves whenever any of them changes, so the page lays its lines out
/// again then and not on every repaint.
#[derive(Debug, Default)]
pub struct ReleaseSongLists {
    lists: HashMap<String, ReleaseTracks>,
    revision: u64,
}

impl std::ops::Deref for ReleaseSongLists {
    type Target = HashMap<String, ReleaseTracks>;

    fn deref(&self) -> &Self::Target {
        &self.lists
    }
}

impl ReleaseSongLists {
    pub fn revision(&self) -> u64 {
        self.revision
    }

    fn changed(&mut self) {
        self.revision = self.revision.wrapping_add(1);
    }

    pub fn insert(&mut self, album_id: String, tracks: ReleaseTracks) -> Option<ReleaseTracks> {
        self.changed();
        self.lists.insert(album_id, tracks)
    }

    /// Drops a release's songs, which counts as a change.
    pub fn remove(&mut self, album_id: &str) -> Option<ReleaseTracks> {
        let removed = self.lists.remove(album_id);
        if removed.is_some() {
            self.changed();
        }
        removed
    }

    /// A release's songs to change in place, which counts as a change.
    pub fn get_mut(&mut self, album_id: &str) -> Option<&mut ReleaseTracks> {
        let tracks = self.lists.get_mut(album_id)?;
        self.revision = self.revision.wrapping_add(1);
        Some(tracks)
    }

    /// Keeps the song lists `keep` allows. A pass that lets none go, as the
    /// regular look for lost answers mostly is, changes nothing.
    pub fn retain(&mut self, mut keep: impl FnMut(&String, &ReleaseTracks) -> bool) {
        let before = self.lists.len();
        self.lists.retain(|album_id, tracks| keep(album_id, tracks));
        if self.lists.len() != before {
            self.changed();
        }
    }

    /// Drops every release's songs, which counts as a change when there were
    /// any.
    pub fn clear(&mut self) {
        if !self.lists.is_empty() {
            self.lists.clear();
            self.changed();
        }
    }

    #[cfg(test)]
    pub(crate) fn values_mut(&mut self) -> impl Iterator<Item = &mut ReleaseTracks> {
        self.changed();
        self.lists.values_mut()
    }
}

/// An artist's discography page: every release in the chosen filter, each
/// with its songs, newest or oldest first.
#[derive(Debug)]
pub struct DiscographyPage {
    /// Identifies this page's requests. A reloaded or recreated page ignores
    /// the answers that were on their way to the one it replaced.
    pub generation: u64,
    /// The artist when the page was made, or as Spotify described them for
    /// a page opened without the artist page, kept should that page be let
    /// go while this one stays.
    pub artist: Option<Artist>,
    pub filter: DiscographyFilter,
    pub newest_first: bool,
    /// Every release of each filter, by [`DiscographyFilter::groups`]. A list
    /// loads all of its pages, since only the whole list can be ordered.
    pub releases: HashMap<String, PagedList<Album>>,
    /// Each release's songs by album id, shared by the filters.
    pub tracks: ReleaseSongLists,
    /// Why song lists stopped loading for every release, such as a rate
    /// limit; cleared by Retry.
    pub halted: Option<String>,
    /// The first and last releases on screen, by their place in the order
    /// shown. Song lists load from there.
    pub in_view: Option<(usize, usize)>,
    /// The artist has been asked for, to name a page opened without it.
    pub artist_requested: bool,
    /// Releases the playback session listed no songs for, or fewer than
    /// they have, as when Spotify no longer has them or withholds them.
    /// Their songs come from the Web API, which says whether the release is
    /// gone and keeps each song's place, for as long as the page lasts.
    pub web_api_only: HashSet<String>,
    /// The number of the last session batch of song lists this page sent.
    batches: u64,
    /// The current filter's order, kept by [`Self::keep_order`] for as long
    /// as the list, the filter and the order stay as they were.
    order: Option<ReleaseOrder>,
}

/// A release list's order, as places in its `items`, and what it was
/// worked out for.
#[derive(Debug)]
struct ReleaseOrder {
    filter: DiscographyFilter,
    newest_first: bool,
    revision: u64,
    /// Guards a list replaced whole by one whose revision happens to match.
    len: usize,
    places: Vec<usize>,
}

impl ReleaseOrder {
    /// Whether this order was made for the same filter, direction and releases,
    /// so it can be kept.
    fn fits(&self, filter: DiscographyFilter, newest_first: bool, list: &PagedList<Album>) -> bool {
        self.filter == filter
            && self.newest_first == newest_first
            && self.revision == list.revision
            && self.len == list.items.len()
    }
}

impl DiscographyPage {
    pub fn new(generation: u64, artist: Option<Artist>, filter: DiscographyFilter) -> Self {
        Self {
            generation,
            artist,
            filter,
            newest_first: true,
            releases: HashMap::new(),
            tracks: ReleaseSongLists::default(),
            halted: None,
            in_view: None,
            artist_requested: false,
            web_api_only: HashSet::new(),
            batches: 0,
            order: None,
        }
    }

    /// A number for the next session batch of song lists, unique within
    /// this page; the first is 1. The page's generation tells pages apart.
    pub fn new_batch(&mut self) -> u64 {
        self.batches = self.batches.wrapping_add(1);
        self.batches
    }

    /// The current filter's release list, when it has been asked for.
    pub fn list(&self) -> Option<&PagedList<Album>> {
        self.releases.get(self.filter.groups())
    }

    /// The current filter's releases in the order the page shows them: by
    /// release date, newest or oldest first, with unknown dates last and
    /// releases of the same date in Spotify's order.
    pub fn ordered(&self) -> Vec<&Album> {
        self.ordered_as(self.filter, self.newest_first)
    }

    /// The releases as a given filter and order show them, which a play
    /// keeps from its click should the user change either while it waits.
    pub fn ordered_as(&self, filter: DiscographyFilter, newest_first: bool) -> Vec<&Album> {
        let Some(list) = self.releases.get(filter.groups()) else {
            return Vec::new();
        };
        match &self.order {
            Some(order) if order.fits(filter, newest_first, list) => order
                .places
                .iter()
                .filter_map(|&place| list.items.get(place))
                .collect(),
            _ => release_places(list, newest_first)
                .into_iter()
                .map(|place| &list.items[place])
                .collect(),
        }
    }

    /// Keeps the order the page shows for the reads that follow, working it
    /// out again only when the list, the filter or the order has changed, so
    /// a long discography is sorted when it changes rather than on every
    /// repaint.
    pub fn keep_order(&mut self) {
        let Some(list) = self.releases.get(self.filter.groups()) else {
            self.order = None;
            return;
        };
        if self
            .order
            .as_ref()
            .is_some_and(|order| order.fits(self.filter, self.newest_first, list))
        {
            return;
        }
        self.order = Some(ReleaseOrder {
            filter: self.filter,
            newest_first: self.newest_first,
            revision: list.revision,
            len: list.items.len(),
            places: release_places(list, self.newest_first),
        });
    }

    /// Whether the order kept fits the list, the filter and the order as
    /// they are now.
    #[cfg(test)]
    pub(crate) fn order_kept(&self) -> bool {
        self.order
            .as_ref()
            .zip(self.list())
            .is_some_and(|(order, list)| order.fits(self.filter, self.newest_first, list))
    }

    /// The album a release id names, from whichever filter's list holds it.
    pub fn release(&self, album_id: &str) -> Option<&Album> {
        self.releases
            .values()
            .flat_map(|list| &list.items)
            .find(|album| album.id == album_id)
    }
}

/// A release date as (year, month, day), with 0 for a part Spotify leaves
/// out: dates come as `2024-03-15`, `2024-03` or `2024`. A year of `0000`
/// is no date, so such a release sorts with the undated ones.
pub fn release_date_key(date: &str) -> Option<(u16, u8, u8)> {
    let mut parts = date.trim().split('-');
    let year = parts.next()?.parse::<u16>().ok().filter(|&year| year > 0)?;
    let month = match parts.next() {
        Some(month) => month.parse().ok()?,
        None => 0,
    };
    let day = match parts.next() {
        Some(day) => day.parse().ok()?,
        None => 0,
    };
    Some((year, month, day))
}

/// The places of a list's releases in the order the page shows them. Each
/// date is read once, and a stable sort keeps Spotify's order within a day.
fn release_places(list: &PagedList<Album>, newest_first: bool) -> Vec<usize> {
    let dates: Vec<Option<(u16, u8, u8)>> = list
        .items
        .iter()
        .map(|album| album.release_date.as_deref().and_then(release_date_key))
        .collect();
    let mut places: Vec<usize> = (0..dates.len()).collect();
    places.sort_by(|&a, &b| release_order(dates[a], dates[b], newest_first));
    places
}

/// Orders two release dates, newest or oldest first. An undated release goes
/// after every dated one.
fn release_order(
    a: Option<(u16, u8, u8)>,
    b: Option<(u16, u8, u8)>,
    newest_first: bool,
) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    match (a, b) {
        (Some(a), Some(b)) if newest_first => b.cmp(&a),
        (Some(a), Some(b)) => a.cmp(&b),
        (Some(_), None) => Ordering::Less,
        (None, Some(_)) => Ordering::Greater,
        (None, None) => Ordering::Equal,
    }
}

/// A radio page: the songs Spotify mixed for its seed, which are the songs
/// its Play button plays.
#[derive(Default)]
pub struct RadioPage {
    pub songs: Loadable<Vec<Track>>,
    /// The name and artwork known when the page opened, kept should the
    /// seed's own details be let go while the page stays.
    pub name: Option<String>,
    pub images: Vec<crate::api::models::Image>,
    /// Identifies the request whose answer may fill `songs`.
    pub generation: u64,
    /// A new mix is on its way; the songs shown stay until it arrives.
    pub refreshing: bool,
}

#[derive(Default)]
pub struct ShowPage {
    pub show: Loadable<Show>,
    pub episodes: PagedList<Episode>,
}

/// A table's sort, chosen by clicking a column heading.
#[derive(Clone, Copy, Debug, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct TableSort {
    pub column: SortColumn,
    pub ascending: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
pub enum SortColumn {
    Title,
    /// Reached from the Title heading after Title Z–A.
    Artist,
    Album,
    Added,
    Duration,
    AddedBy,
    /// Spotify's play count, where the list shows one.
    Plays,
    /// The list's own order, for playing it reversed from the # heading.
    Index,
}

/// Playback and action context for a track row.
#[derive(Clone, Debug, PartialEq)]
pub enum RowContext {
    /// A Spotify context (playlist, album) that can be played from an offset.
    Context {
        uri: String,
        /// The playlist id when the user owns it, enabling removal.
        editable_playlist: Option<(String, Option<String>)>,
    },
    /// A loose list of tracks, played as a queue of URIs.
    Uris(Arc<[String]>),
    /// A Next up row. Playing it consumes that row and all rows before it.
    Queue,
    /// A song on an artist's discography page, which plays the page from
    /// it to the end. The row's index is its place in the release.
    Discography { artist_id: String, album_id: String },
    /// A sorted or filtered context view that plays the displayed rows.
    View {
        uris: Arc<[String]>,
        context_uri: String,
        /// The playlist id when the user can edit it, enabling removal.
        /// Screen positions no longer match server positions, so moves
        /// stay disabled; removal is URI-based and safe.
        editable_playlist: Option<(String, Option<String>)>,
    },
}

/// Track data held during a drag.
#[derive(Clone, Debug)]
pub struct DragTrack {
    pub title: String,
    /// Cover art for the drag preview.
    pub image: Option<String>,
    /// Full row data, so dropping can update an open playlist immediately.
    /// A picked table row carries the whole selection in table order.
    pub items: Vec<PlayableItem>,
    /// Source playlist ID and row index for moves within an editable playlist.
    pub from: Option<(String, u32)>,
    /// The editable playlist the rows were dragged from, however many there
    /// are, with each row's position in it in the order of `items` (none
    /// when the table does not know them). Several rows have no `from`:
    /// dropped back between their own playlist's rows they move with these,
    /// and they must never add copies of themselves (#669).
    pub source_playlist: Option<(String, Vec<u32>)>,
    /// The row was dragged out of the queue, from either section. Its song
    /// is queued already, so dropping it back on the queue moves it when
    /// `from` says it can move, and never queues a second copy.
    pub from_queue: bool,
}

#[derive(Clone, Debug)]
pub struct DragAlbum {
    pub uri: String,
    pub title: String,
    pub image: Option<String>,
}

#[derive(Clone, Debug)]
pub enum AlbumAddTarget {
    Playlist {
        id: String,
        name: String,
        position: Option<u32>,
    },
    LikedSongs,
}

/// Where the playing songs come from, as the queue's header names it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlayingFrom {
    pub name: String,
    /// The page that opens on click, when there is one.
    pub page: Option<Page>,
}

/// Sidebar entry held during a drag.
#[derive(Clone, Debug)]
pub struct DragEntry {
    pub uri: String,
    pub title: String,
    pub image: Option<String>,
}

#[derive(Clone, Debug)]
pub enum Dialog {
    /// A page's header cover, enlarged. Clicking anywhere or Esc closes it.
    CoverArt {
        /// The largest artwork Spotify has.
        url: String,
        /// The header's own artwork, already loaded, shown until `url` is.
        shown: Option<String>,
        title: String,
    },
    CreatePlaylist {
        name: String,
        public: bool,
        add_uris: Vec<String>,
    },
    EditPlaylist {
        cover: crate::playlist_cover::Draft,
        id: String,
        name: String,
        description: String,
        /// `None` while nothing has said whether the playlist is public;
        /// left untouched on save unless the switch is used.
        public: Option<bool>,
    },
    ConfirmDeletePlaylist {
        id: String,
        name: String,
        owned: bool,
    },
    ConfirmPlaylistDuplicates {
        playlist_id: String,
        playlist_name: String,
        items: Vec<PlayableItem>,
        position: Option<u32>,
        duplicate_uris: Vec<String>,
        /// Only a complete membership answer makes skipping safe.
        duplicate_check_complete: bool,
    },
    Shortcuts,
    /// The Go to palette: places to go, the account's playlists, and recent
    /// searches, filtered by what is typed into its field.
    Palette,
    /// The signed-in account is not Premium, so nothing will play.
    PremiumNeeded,
    /// Introduce personal Spotify apps to eligible listeners once.
    PersonalAppIntro,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Error,
}

#[derive(Clone, Debug)]
pub struct Toast {
    pub message: String,
    pub kind: ToastKind,
    pub created: Instant,
}

/// What part of a track's lyrics the view last positioned itself for, so it
/// scrolls only when playback moves on or following is reset.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LyricsPosition {
    /// Timed lyrics: the active line index, or `None` before the first line.
    Line(Option<usize>),
    /// Untimed lyrics: the playback position and track length last followed.
    Clock { position_ms: u32, duration_ms: u32 },
}

/// Actions emitted while drawing and applied afterward to avoid borrow conflicts.
#[derive(Clone, Debug)]
pub enum Action {
    Open(Page),
    /// Opens the radio of a song shown in a list, after caching the row's
    /// song so the page has its name and cover (#644).
    OpenSongRadio {
        uri: String,
        track: Box<Track>,
    },
    /// Extracts a page's tint while its library row is hovered.
    PrepareTint(String),
    OpenUri(String),
    /// A Spotify link from outside the app: its page opens and the window
    /// comes forward, once the account is signed in.
    OpenLink(String),
    Back,
    Forward,
    PlayContext {
        uri: String,
        offset_uri: Option<String>,
        offset_index: Option<u32>,
    },
    /// Search one kind of thing and play the best match, as
    /// `spotifast play-search` asks. Queued like the other play actions so
    /// it takes precedence in the order it was asked for.
    PlaySearch {
        kind: String,
        query: String,
    },
    /// The match a play-search found, played only if nothing has taken
    /// precedence since: a newer play queued in the same frame as the
    /// answer must still win.
    PlaySearchMatch {
        uri: String,
        serial: u64,
    },
    /// Play one episode, from `resume_ms` when the row, card or button
    /// that asked showed it as started.
    PlayEpisode {
        uri: String,
        resume_ms: Option<u32>,
    },
    PlayUris {
        uris: Vec<String>,
        index: u32,
    },
    PlayFromRow {
        context: RowContext,
        uri: String,
        index: u32,
    },
    ShufflePlay(String),
    SetSleepTimer(Option<u64>),
    SleepAtTrackEnd,
    TogglePlay,
    Next,
    Previous,
    Seek(u32),
    SeekBy(i64),
    SetVolume(u8),
    /// Preview volume locally during a drag; send it to Spotify on release.
    PreviewVolume(u8),
    VolumeBy(i8),
    ToggleMute,
    ToggleShuffle,
    CycleRepeat,
    SetShuffle(bool),
    SetRepeat(crate::player::RepeatMode),
    AddToQueue {
        uri: String,
        label: String,
    },
    ToggleSaved(String),
    /// Queue several songs in order and show one notification.
    QueueMany {
        songs: Vec<(String, String)>,
    },
    /// Put songs first in the manual queue, in order, only on this computer.
    PlayNext {
        items: Vec<PlayableItem>,
    },
    /// Move a row within the manually queued "Playing next" section, from a
    /// drag dropped back on the queue. Only applied while the local player
    /// is the active target; see [`crate::app::App::queue_locally_reorderable`].
    MoveInQueue {
        from: usize,
        to: usize,
    },
    /// Insert dragged songs into "Playing next" at a position, instead of
    /// always appending like `QueueMany`. Falls back to appending when the
    /// local player is not the active target.
    InsertInQueue {
        items: Vec<PlayableItem>,
        position: usize,
    },
    /// Take rows out of the manually queued "Playing next" section, each
    /// named by its index in the queue and the song it holds there. Only
    /// applied while the local player is the active target; see
    /// [`crate::app::App::queue_locally_reorderable`].
    RemoveFromQueue {
        rows: Vec<(usize, String)>,
    },
    /// Set saved state for several songs explicitly.
    SetSavedMany {
        uris: Vec<String>,
        saved: bool,
    },
    AddToPlaylist {
        playlist_id: String,
        playlist_name: String,
        items: Vec<PlayableItem>,
    },
    AddAlbumToTarget {
        album: DragAlbum,
        target: AlbumAddTarget,
    },
    /// Copy dragged songs into an open playlist at an absolute position.
    InsertInPlaylist {
        playlist_id: String,
        position: u32,
        items: Vec<PlayableItem>,
    },
    ConfirmAddToPlaylist {
        playlist_id: String,
        playlist_name: String,
        items: Vec<PlayableItem>,
        position: Option<u32>,
    },
    SkipPlaylistDuplicates {
        playlist_id: String,
        playlist_name: String,
        items: Vec<PlayableItem>,
        position: Option<u32>,
        duplicate_uris: Vec<String>,
    },
    /// Done in the heart's checklist, for all its playlists at once: `item`
    /// goes into each of `add` (id and name) and out of each of `remove`.
    /// Playlists that may hold it already ask in turn, one after another.
    UpdatePlaylists {
        item: Box<PlayableItem>,
        add: Vec<(String, String)>,
        remove: Vec<String>,
    },
    RemoveFromPlaylist {
        playlist_id: String,
        uris: Vec<String>,
        /// The picked rows' server positions, one for each of `uris`, when
        /// the view knows them; empty otherwise. With them, a song the list
        /// holds more than once loses only the picked copies.
        positions: Vec<u32>,
    },
    /// Move the rows at these playlist positions, together and in playlist
    /// order, to before the row at `to`.
    MoveInPlaylist {
        playlist_id: String,
        rows: Vec<u32>,
        to: u32,
    },
    ShowDialog(Dialog),
    CloseDialog,
    CreatePlaylist {
        name: String,
        public: bool,
        add_uris: Vec<String>,
    },
    ChoosePlaylistCover(String),
    UploadPlaylistCover(String),
    UpdatePlaylist {
        id: String,
        name: String,
        description: String,
        public: Option<bool>,
    },
    DeletePlaylist(String),
    Transfer(String),
    /// Send the account to a receiver found on the local network.
    ActivateReceiver(Box<crate::zeroconf::Receiver>),
    RefreshDevices,
    /// List this computer's audio outputs for the device picker.
    ListOutputDevices,
    /// Start Spotifast when the person logs in, this way, or not at all.
    SetStartWithComputer(Option<fastframe_autostart::Start>),
    /// Play through this output, by name; `None` is the system default.
    SetAudioDevice(Option<String>),
    /// Empty Next up of its queued songs, keeping the context's own.
    ClearQueue,
    /// Save the current and upcoming queue as a playlist.
    SaveQueueAsPlaylist,
    /// Save a radio page's songs to a new playlist, by the seed's URI.
    SaveRadio(String),
    /// Find out which playlists hold a song, for the heart's checklist.
    FindInPlaylists(String),
    /// Hide a song in one of Spotify's playlists, or show it again (#779).
    SetHiddenInPlaylist {
        playlist_uri: String,
        track_uri: String,
        hidden: bool,
    },
    RefreshQueue,
    CopyLink(String),
    /// Copy plain text, such as a song title or its artists.
    CopyText(String),
    /// Copy picked songs' links, one per line, and remember the songs so a
    /// paste of the same links can show their rows at once.
    CopySongs(Vec<PlayableItem>),
    /// Append the Spotify song links in pasted text to an editable playlist.
    PasteSongs {
        playlist_id: String,
        text: String,
    },
    /// Open a web page in the browser.
    OpenUrl(String),
    /// Read page metadata after drawing, with the existing per-URI retry guard.
    RequestPlayCounts(String),
    SetPrereleaseSaved {
        uri: String,
        saved: bool,
    },
    OpenInSpotify(String),
    Search(String),
    /// The search field was emptied or its selection typed over, so the
    /// next query starts a new run of typing.
    EndSearchRun,
    ForgetSearch(String),
    SetSearchFilter(SearchFilter),
    SetTopPeriod(TopPeriod),
    FocusSearch,
    LoadMore(Page),
    LoadWindow {
        page: Page,
        position: u32,
    },
    RetryWindow(Page),
    LoadMoreRecents,
    ReloadRecents,
    SetQueueTab(QueueTab),
    LoadMoreArtistAlbums(String),
    SetDiscographyFilter {
        artist_id: String,
        filter: DiscographyFilter,
    },
    /// Open the artist's discography page on the filter the artist page
    /// shows.
    OpenDiscography {
        artist_id: String,
        filter: DiscographyFilter,
    },
    /// Choose the releases the discography page shows.
    SetDiscographyPageFilter {
        artist_id: String,
        filter: DiscographyFilter,
    },
    /// Order the discography page's releases newest or oldest first.
    SetDiscographyOrder {
        artist_id: String,
        newest_first: bool,
    },
    /// Play the discography page from a release to the end of the page:
    /// from the song at `start` (its place in the release and its URI), or
    /// from the release's first playable song.
    PlayDiscography {
        artist_id: String,
        album_id: String,
        start: Option<(u32, String)>,
    },
    /// Try a discography page again: one release's songs, or, with no
    /// release, the release list and every song list that stopped loading.
    RetryDiscography {
        artist_id: String,
        album_id: Option<String>,
    },
    /// The releases on a discography page's screen changed, by their places
    /// in the order shown: their songs load first.
    DiscographyInView {
        artist_id: String,
        first: usize,
        last: usize,
    },
    ToggleShowAllTop(String),
    Reload(Page),
    SignIn,
    CancelSignIn,
    SignOut,
    /// Add, replace, or remove the optional personal Web API app.
    ConfigurePersonalWebApp,
    OpenPersonalAppSetup,
    /// The listener closed the "Spotify is being slow" banner.
    CloseSlowBanner,
    /// The listener closed the banner saying Spotify refused a song's
    /// audio key.
    CloseAudioKeyBanner,
    /// Opens the device picker, to play on a device that fetches its own
    /// audio. Unlike [`Action::ToggleDevicesPopup`] it never closes it.
    PlayOnAnotherDevice,
    ToggleSidebar,
    ToggleQueuePanel,
    ToggleLyricsPanel,
    /// Show or hide what friends are listening to, in the right panel.
    ToggleFriendsPanel,
    SetLyricsFullscreen(bool),
    LyricsLineShown(LyricsPosition),
    FollowLyrics,
    PauseLyricsFollow,
    RetryLyrics,
    ToggleDevicesPopup,
    /// Ask GitHub for the latest release and report the result to the user.
    CheckForUpdates,
    ShowUpdate,
    DownloadUpdate,
    InstallUpdate,
    SettingsChanged,
    SetTheme(crate::settings::ThemeChoice),
    /// Draw the interface in this language from the next frame on.
    SetLanguage(crate::settings::LanguageChoice),
    OpenThemesFolder,
    SetCustomTheme(String),
    /// Follow system shows this palette file (or Spotifast's own with
    /// `None`) while the system is in this appearance.
    SetPairTheme(fastframe_theme::Base, Option<String>),
    ReloadThemes,
    SetLibraryByYou(bool),
    SetLibrarySort {
        shelf: crate::settings::LibraryShelf,
        sort: crate::settings::LibrarySort,
    },
    SetLibraryGrid(bool),
    ToggleLibraryFolder(String),
    ArrangeLibrary {
        pinned: Vec<String>,
        /// A drag outside the pin block selects this local playlist order.
        playlist_order: Option<Vec<String>>,
    },
    SetSoloist(bool),
    RetrySoloist,
    StartSoloistSetup,
    EnableSoloist,
    LeaveSoloistSetup,
    FinishSoloistSetup,
    UseBuiltInPlayer,
    RestartEngine,
    /// Rebuild the HTTP client with the proxy in settings. Local playback
    /// restarts only when its HTTP proxy changed.
    ApplyProxy,
    ProxyEdited,
    EnablePlayback,
    ShowWindow,
    HideWindow,
    ClearArtCache,
    ClearAudioCache,
    /// Clear local play history.
    ClearPlayHistory,
    /// Open or close the Winamp window.
    ToggleWinampWindow,
    /// The pointer or a key on a view of a Windows Media Player skin.
    WmpInput {
        view: u32,
        input: crate::skin::wmp::runtime::Input,
        modifiers: crate::skin::wmp::runtime::Modifiers,
    },
    /// Select a skin, or the built-in skin for `None`.
    SetSkin(Option<String>),
    /// Install and select a skin file.
    InstallSkin(std::path::PathBuf),
    /// Screen pixels per skin pixel in the Winamp window.
    SetSkinScale(u8),
    ToggleWinampOnTop,
    SetWinampTaskbar(bool),
    /// Windows: draw Spotifast's own title bar instead of the standard one.
    SetCustomTitlebar(bool),
    OpenSkinsFolder,
    /// Pick the folder a playlist's local files play from.
    ChooseLocalFilesFolder,
    /// Stop playing local files.
    ForgetLocalFilesFolder,
    OpenLocalFilesFolder,
    /// Pick a different skin each time the mini player opens.
    SetRandomSkin(bool),
    /// Cycle bars, scope, and off.
    CycleVisualiser,
    /// A click on the player bar's empty space: spectrum, waveform, off.
    CyclePlayerBarVis,
    /// Set the visualizer mode directly.
    SetVisualiser(crate::settings::VisMode),
    /// Open or close the playlist window under the mini player.
    ToggleWinampPlaylist,
    /// The playlist window's height, in skin pixels.
    SetPlaylistHeight(u32),
    /// Open or close the equalizer window under the mini player.
    ToggleWinampEq,
    /// Switch the equalizer's effect on the sound on or off.
    ToggleEq,
    SetEqBand(usize, f32),
    SetEqPreamp(f32),
    /// One of Winamp's presets, by its place in the list.
    ApplyEqPreset(usize),
    /// A preset saved here, by name: its preamp and bands.
    ApplyUserEqPreset(String),
    /// Save the preamp and bands as a preset of this name, replacing one
    /// already saved under it.
    SaveEqPreset(String),
    /// Forget a saved preset, by name.
    DeleteEqPreset(String),
    /// The balance, -1 all left to 1 all right.
    SetBalance(f32),
    ToggleMono,
    /// Roll the playlist window up to its title bar, or down again.
    ToggleWinampPlaylistShade,
    /// Roll the equalizer window up to its title bar, or down again.
    ToggleWinampEqShade,
    /// Close the window the way its close button does: into the tray when
    /// that is on, out of the app otherwise.
    CloseWindow,
    /// Roll the main window up to its title bar, or down again.
    ToggleWinampShade,
    /// Open or close the MilkDrop window.
    ToggleWinampMilkdrop,
    /// Move the MilkDrop picture in the skinned window on or back a preset.
    MilkdropEffect(i32),
    /// Take the skinned MilkDrop window to full screen, in the plain window.
    MilkdropFullscreen,
    /// MilkDrop alone in the window, from full screen lyrics.
    EnterImmersive,
    /// Full screen lyrics back as they were.
    LeaveImmersive,
    /// Puts MilkDrop behind full screen lyrics, or the cover's art back.
    ToggleLyricsMilkdrop,
    /// The size of the picture in the skinned MilkDrop window, in points.
    SetMilkdropPanel(u32),
    /// How long each MilkDrop preset plays, in seconds.
    SetMilkdropSeconds(u32),
    SetMilkdropScale(u32),
    /// How many frames a second the MilkDrop window draws; 0 is uncapped.
    SetMilkdropFps(u32),
    OpenMilkdropFolder,
    /// Fetch one of projectM's preset packs into the folder, by its place
    /// in the list.
    DownloadMilkdropPack(usize),
    Quit,
}

#[cfg(test)]
mod finite_scroll_tests {
    use super::*;

    fn page(offset: u32, count: u32, total: u32) -> Page_<u32> {
        Page_ {
            items: (offset..offset + count).collect(),
            offset,
            limit: count,
            total,
            next: (offset + count < total).then(|| "next".into()),
        }
    }

    #[test]
    fn a_failed_backward_window_can_retry_from_the_end() {
        let mut list = PagedList::default();
        list.absorb(950, page(950, 50, 1000));
        assert_eq!(list.next_offset, None);
        assert_eq!(list.window_at(920, 50), Some(900));
        list.fail("Offline".into());
        assert!(list.can_load_more());
        assert_eq!(list.window_request, Some(900));
    }

    #[test]
    fn late_cache_preserves_an_adjacent_request_and_its_cached_tail() {
        let mut list = PagedList::default();
        list.absorb(0, page(0, 50, 1000));
        list.window_at(60, 50);
        list.adopt_cached_prefix((0..500).collect(), 1000, Some(500));
        assert!(list.loading);
        list.absorb(50, page(50, 50, 1000));
        assert_eq!(list.items.len(), 500);
        assert_eq!(list.items[60], 60);
    }

    #[test]
    fn catalog_pages_keep_rows_when_nulls_shorten_a_page() {
        let mut list = PagedList::default();
        list.absorb(0, page(0, 49, 100));
        list.absorb(50, page(50, 50, 100));
        assert_eq!(list.base_offset, 0);
        assert_eq!(list.items.len(), 99);
        assert_eq!(list.items[0], 0);
    }

    #[test]
    fn distant_windows_keep_the_total_and_return_without_a_request() {
        let mut list = PagedList::default();
        list.absorb(0, page(0, 50, 1000));
        assert_eq!(list.window_at(720, 50), Some(700));
        assert_eq!(list.total, Some(1000));
        list.absorb(700, page(700, 50, 1000));
        assert_eq!(list.items[20], 720);
        assert_eq!(list.window_at(10, 50), None);
        assert_eq!(list.base_offset, 0);
        assert_eq!(list.items[10], 10);
        assert_eq!(list.window_at(720, 50), None);
        assert_eq!(list.base_offset, 700);
    }

    #[test]
    fn adjacent_windows_join_in_both_directions() {
        let mut list = PagedList::default();
        list.absorb(0, page(0, 50, 200));
        assert_eq!(list.window_at(55, 50), Some(50));
        list.absorb(50, page(50, 50, 200));
        assert_eq!(list.base_offset, 0);
        assert_eq!(list.items, (0..100).collect::<Vec<_>>());
        assert_eq!(list.window_at(155, 50), Some(150));
        list.absorb(150, page(150, 50, 200));
        assert!(!list.is_complete());
        assert_eq!(list.window_at(120, 50), Some(100));
        list.absorb(100, page(100, 50, 200));
        assert_eq!(list.items, (0..200).collect::<Vec<_>>());
        assert!(list.is_complete());
    }

    #[test]
    fn overlapping_initial_album_page_is_replaced_by_the_full_window() {
        let mut list = PagedList::default();
        list.absorb(0, page(0, 20, 200));
        assert_eq!(list.window_at(25, 50), Some(0));
        list.absorb(0, page(0, 50, 200));
        assert!(
            list.windows.is_empty(),
            "superseded prefix must not stay cached"
        );
    }

    #[test]
    fn filling_a_partial_window_keeps_existing_rows_visible() {
        let mut list = PagedList::default();
        list.absorb(0, page(0, 49, 1000));
        assert_eq!(list.window_at(49, 50), Some(0));
        assert_eq!(list.items, (0..49).collect::<Vec<_>>());
        list.absorb(0, page(0, 50, 1000));
        assert_eq!(list.items, (0..50).collect::<Vec<_>>());
    }

    #[test]
    fn overlapping_windows_keep_server_positions_after_an_edit() {
        let mut list = PagedList::default();
        list.absorb(701, page(701, 50, 1000));
        assert_eq!(list.window_at(700, 50), Some(700));
        assert_eq!(
            list.items[0], 701,
            "loaded songs stay visible during the request"
        );
        list.absorb(700, page(700, 50, 1000));
        assert_eq!(list.base_offset, 700);
        assert_eq!(list.items, (700..751).collect::<Vec<_>>());
    }

    #[test]
    fn failed_window_does_not_retry_every_frame() {
        let mut list = PagedList::default();
        list.absorb(0, page(0, 50, 200));
        assert_eq!(list.window_at(150, 50), Some(150));
        assert_eq!(list.window_at(150, 50), None);
        list.fail("offline".into());
        assert_eq!(list.window_at(150, 50), None);
    }
}

#[cfg(test)]
mod range_move_tests {
    use super::*;

    /// #646: every pick of rows in a short list, dropped at every slot,
    /// ends as one block in playlist order where it was dropped, with the
    /// other rows in their own order, and no run moves more than once.
    #[test]
    fn picked_rows_land_together_at_the_slot() {
        for len in 0..=7u32 {
            for mask in 0u32..(1 << len) {
                let rows: Vec<u32> = (0..len).filter(|row| mask & (1 << row) != 0).collect();
                let runs = rows
                    .windows(2)
                    .filter(|pair| pair[1] != pair[0] + 1)
                    .count()
                    + usize::from(!rows.is_empty());
                for to in 0..=len {
                    let mut list = PagedList {
                        items: (0..len).collect::<Vec<u32>>(),
                        ..Default::default()
                    };
                    let moves = range_moves(&rows, to);
                    for moved in &moves {
                        let revision = list.revision;
                        list.reorder(
                            moved.start as usize,
                            moved.length as usize,
                            moved.before as usize,
                        );
                        assert_ne!(list.revision, revision, "{moved:?} does not fit");
                    }
                    let (above, below): (Vec<u32>, Vec<u32>) = (0..len)
                        .filter(|row| !rows.contains(row))
                        .partition(|row| *row < to);
                    let expected: Vec<u32> = above
                        .into_iter()
                        .chain(rows.iter().copied())
                        .chain(below)
                        .collect();
                    assert_eq!(list.items, expected, "{rows:?} dropped before {to}");
                    assert!(moves.len() <= runs, "{rows:?} before {to}: {moves:?}");
                }
            }
        }
    }

    #[test]
    fn a_block_moves_once_and_not_at_all_onto_its_own_edges() {
        let block = |start, before| RangeMove {
            start,
            length: 3,
            before,
        };
        // Picked in any order, the rows go in playlist order.
        assert_eq!(range_moves(&[5, 3, 4], 0), [block(3, 0)]);
        assert_eq!(range_moves(&[5, 3, 4], 9), [block(3, 9)]);
        for to in 3..=6 {
            assert_eq!(range_moves(&[5, 3, 4], to), [], "dropped before {to}");
        }
        // One row is the single move the menu and a lone drag always sent.
        let row = |start, before| RangeMove {
            start,
            length: 1,
            before,
        };
        assert_eq!(range_moves(&[5], 2), [row(5, 2)]);
        assert_eq!(range_moves(&[5], 8), [row(5, 8)]);
        assert_eq!(range_moves(&[5], 5), []);
        assert_eq!(range_moves(&[5], 6), []);
        // Rows above the slot join it nearest first, rows below in order,
        // and a run already beside the block stays put.
        assert_eq!(range_moves(&[1, 3], 6), [row(3, 6), row(1, 5)]);
        assert_eq!(range_moves(&[1, 4, 5, 8], 4), [row(1, 4), row(8, 6)]);
    }
}

#[cfg(test)]
mod discography_tests {
    use super::*;

    fn release(id: &str, date: Option<&str>) -> Album {
        Album {
            id: id.into(),
            uri: format!("spotify:album:{id}"),
            name: id.into(),
            release_date: date.map(str::to_string),
            ..Album::default()
        }
    }

    /// Releases as one page of Spotify's answer.
    fn answer(releases: Vec<Album>) -> Page_<Album> {
        let total = releases.len() as u32;
        Page_ {
            items: releases,
            offset: 0,
            limit: 50,
            total,
            next: None,
        }
    }

    fn page_with(releases: Vec<Album>) -> DiscographyPage {
        let mut page = DiscographyPage::new(1, None, DiscographyFilter::All);
        let mut list = PagedList::default();
        list.absorb(0, answer(releases));
        page.releases
            .insert(DiscographyFilter::All.groups().to_string(), list);
        page
    }

    fn ids(page: &DiscographyPage) -> Vec<&str> {
        page.ordered()
            .into_iter()
            .map(|album| album.id.as_str())
            .collect()
    }

    #[test]
    fn release_dates_of_every_precision_have_a_key() {
        assert_eq!(release_date_key("2024-03-15"), Some((2024, 3, 15)));
        assert_eq!(release_date_key("2024-03"), Some((2024, 3, 0)));
        assert_eq!(release_date_key("2024"), Some((2024, 0, 0)));
        assert_eq!(release_date_key(""), None);
        assert_eq!(release_date_key("soon"), None);
        assert_eq!(release_date_key("2024-xx"), None);
        assert_eq!(release_date_key("0000"), None);
        assert_eq!(release_date_key("0000-00-00"), None);
    }

    #[test]
    fn releases_show_newest_first_across_the_groups_spotify_returns_apart() {
        // Spotify lists albums before singles, so a newer single can come
        // after an older album; the page orders the whole list by date.
        let page = page_with(vec![
            release("album-2019", Some("2019-05-01")),
            release("album-2022", Some("2022-01-20")),
            release("single-2024", Some("2024-06-07")),
            release("single-2020", Some("2020-02")),
        ]);
        assert_eq!(
            ids(&page),
            ["single-2024", "album-2022", "single-2020", "album-2019"]
        );
    }

    #[test]
    fn oldest_first_reverses_the_dates_but_not_spotify_order_within_a_day() {
        let mut page = page_with(vec![
            release("b", Some("2021-04-09")),
            release("a", Some("2021-04-09")),
            release("new", Some("2023")),
            release("old", Some("1999-12-31")),
        ]);
        assert_eq!(ids(&page), ["new", "b", "a", "old"]);
        page.newest_first = false;
        assert_eq!(ids(&page), ["old", "b", "a", "new"]);
    }

    #[test]
    fn releases_without_a_date_come_last_in_both_orders() {
        let mut page = page_with(vec![
            release("undated", None),
            release("zero-year", Some("0000")),
            release("dated", Some("2010")),
            release("garbled", Some("unknown")),
        ]);
        assert_eq!(ids(&page), ["dated", "undated", "zero-year", "garbled"]);
        page.newest_first = false;
        assert_eq!(ids(&page), ["dated", "undated", "zero-year", "garbled"]);
    }

    #[test]
    fn same_named_releases_all_stay() {
        let page = page_with(vec![
            release("explicit", Some("2020-01-01")),
            Album {
                name: "explicit".into(),
                ..release("clean", Some("2020-01-01"))
            },
        ]);
        assert_eq!(ids(&page), ["explicit", "clean"]);
    }

    #[test]
    fn a_page_without_the_filter_list_shows_nothing() {
        let mut page = page_with(vec![release("a", Some("2020"))]);
        page.filter = DiscographyFilter::Singles;
        assert!(page.ordered().is_empty());
        assert!(page.list().is_none());
    }

    #[test]
    fn a_kept_order_is_read_until_the_releases_or_the_order_change() {
        let mut page = page_with(vec![
            release("old", Some("2019")),
            release("new", Some("2024")),
            release("undated", None),
        ]);
        page.keep_order();
        assert_eq!(ids(&page), ["new", "old", "undated"]);
        // Nothing changed, so the order kept is what reads see and what a
        // second keep leaves alone, rather than a fresh sort.
        page.order.as_mut().unwrap().places.reverse();
        page.keep_order();
        assert_eq!(ids(&page), ["undated", "old", "new"]);
        // A turned order is seen at once, before it is kept.
        page.newest_first = false;
        assert_eq!(ids(&page), ["old", "new", "undated"]);
        page.keep_order();
        assert_eq!(ids(&page), ["old", "new", "undated"]);
        let list = page
            .releases
            .get_mut(DiscographyFilter::All.groups())
            .unwrap();
        list.absorb(
            0,
            Page_ {
                items: vec![
                    release("old", Some("2019")),
                    release("new", Some("2024")),
                    release("undated", None),
                    release("later", Some("2026")),
                ],
                offset: 0,
                limit: 50,
                total: 4,
                next: None,
            },
        );
        assert_eq!(ids(&page), ["old", "new", "later", "undated"]);
        page.keep_order();
        assert_eq!(ids(&page), ["old", "new", "later", "undated"]);
        // As many releases, dated otherwise: the list's revision alone says
        // the kept order no longer fits.
        page.releases
            .get_mut(DiscographyFilter::All.groups())
            .unwrap()
            .absorb(
                0,
                answer(vec![
                    release("old", Some("2025")),
                    release("new", Some("2024")),
                    release("undated", None),
                    release("later", Some("2026")),
                ]),
            );
        assert_eq!(ids(&page), ["new", "old", "later", "undated"]);
        page.keep_order();
        assert_eq!(ids(&page), ["new", "old", "later", "undated"]);
        page.releases
            .get_mut(DiscographyFilter::All.groups())
            .unwrap()
            .retain(|album| album.id != "new");
        assert_eq!(ids(&page), ["old", "later", "undated"]);
        page.filter = DiscographyFilter::Singles;
        assert!(page.ordered().is_empty());
        page.keep_order();
        assert!(page.order.is_none());
    }

    /// Two filters' lists can match in length and revision, so the order
    /// kept for one is never read for the other.
    #[test]
    fn a_kept_order_is_read_only_for_its_own_filter() {
        let mut page = page_with(vec![
            release("old", Some("2019")),
            release("new", Some("2024")),
        ]);
        let mut albums = PagedList::default();
        albums.absorb(
            0,
            answer(vec![
                release("newer", Some("2024")),
                release("older", Some("2019")),
            ]),
        );
        page.releases
            .insert(DiscographyFilter::Albums.groups().to_string(), albums);
        page.keep_order();
        assert_eq!(ids(&page), ["new", "old"]);
        page.filter = DiscographyFilter::Albums;
        assert!(!page.order_kept());
        assert_eq!(ids(&page), ["newer", "older"]);
        page.keep_order();
        assert!(page.order_kept());
        assert_eq!(ids(&page), ["newer", "older"]);
    }

    /// The page lays its lines out again whenever a release's songs change,
    /// and only then: the regular look for lost answers mostly lets none go.
    #[test]
    fn the_song_lists_revision_moves_only_when_they_change() {
        let mut lists = ReleaseSongLists::default();
        let mut last = lists.revision();
        let mut moved = |lists: &ReleaseSongLists| {
            let now = lists.revision();
            std::mem::replace(&mut last, now) != now
        };
        lists.insert("a".into(), ReleaseTracks::Loaded(Vec::new()));
        assert!(moved(&lists), "a release's songs came");
        lists.retain(|_, tracks| tracks.resolved());
        assert!(!moved(&lists), "nothing let go");
        assert!(lists.remove("b").is_none());
        assert!(!moved(&lists), "nothing to remove");
        lists.clear();
        assert!(moved(&lists), "every list let go");
        lists.clear();
        assert!(!moved(&lists), "nothing left to let go");
        lists.insert(
            "a".into(),
            ReleaseTracks::Loading {
                songs: Vec::new(),
                next: 0,
                asked: Instant::now(),
            },
        );
        moved(&lists);
        assert!(lists.get_mut("a").is_some());
        assert!(moved(&lists), "changed in place");
        lists.retain(|_, tracks| tracks.resolved());
        assert!(moved(&lists), "a list let go");
        assert!(lists.is_empty());
    }

    /// A release asked for in a session batch is waited for as one being
    /// read from the Web API, and knows its batch; each page numbers its
    /// batches from 1.
    #[test]
    fn a_release_in_a_session_batch_waits_like_one_being_read() {
        let batched = ReleaseTracks::Batched {
            batch: 3,
            asked: Instant::now(),
        };
        assert!(!batched.resolved());
        assert!(batched.songs().is_none());
        assert_eq!(batched.batch(), Some(3));
        let loading = ReleaseTracks::Loading {
            songs: Vec::new(),
            next: 0,
            asked: Instant::now(),
        };
        assert_eq!(loading.batch(), None);
        assert_eq!(ReleaseTracks::Loaded(Vec::new()).batch(), None);
        let mut page = DiscographyPage::new(1, None, DiscographyFilter::All);
        assert_eq!(page.new_batch(), 1);
        assert_eq!(page.new_batch(), 2);
    }

    #[test]
    fn the_discography_page_round_trips_through_its_encoding() {
        let page = Page::Discography("4tZwfgrHOc3mvqYlEYSvVi".into());
        assert_eq!(page.encode(), "discography:4tZwfgrHOc3mvqYlEYSvVi");
        assert_eq!(Page::decode(&page.encode()), Some(page));
    }
}
