//! Account-scoped Liked Songs metadata and optimistic edits.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::api::models::{Page, SavedTrack, Track};
use crate::model::PagedList;

const VERSION: u32 = 1;
const FRESH_SECONDS: i64 = 15 * 60;
/// How many songs one Liked Songs request returns.
pub const PAGE_SIZE: u32 = 50;

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Cache {
    version: u32,
    pub account_id: String,
    items: Vec<SavedTrack>,
    total: u32,
    next_offset: Option<u32>,
    refreshed_at: i64,
    changes: BTreeMap<String, Change>,
}

impl Cache {
    pub fn valid_for(&self, account: &str) -> bool {
        self.version == VERSION
            && self.account_id == account
            && self.items.len() <= self.total as usize
            && match self.next_offset {
                Some(offset) => offset == self.items.len() as u32 && offset < self.total,
                None => self.items.len() == self.total as usize,
            }
            && self
                .changes
                .iter()
                .all(|(uri, change)| change.confirmed && uri == &change.item.track.uri)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Change {
    saved: bool,
    item: SavedTrack,
    confirmed: bool,
    /// Only a refresh started after the write can retire its optimistic state.
    #[serde(skip)]
    confirmed_generation: u64,
    /// Whether `item.added_at` was supplied by a Spotify server row.
    #[serde(default)]
    server_origin: bool,
}

struct Refresh {
    rows: PagedList<SavedTrack>,
    through: usize,
    /// Only compare the first page with the rows held, see `start_check`.
    check: bool,
}

/// How the rows held compare with Spotify's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Standing {
    /// Read or checked since they were restored, or recent enough.
    #[default]
    Current,
    /// Restored from an older cache and not compared yet.
    Unchecked,
    /// Spotify's list has changed in a way only reading it again settles.
    Changed,
}

/// What the last [`LikedSongs::sync_view`] made of the view. While nothing
/// but new pages at the end of the server rows has happened since, the next
/// sync appends those pages instead of rebuilding every row, which made
/// loading a large library quadratic.
struct Synced {
    server_len: usize,
    view_revision: u64,
    view_len: usize,
    /// The view's revision after the last full rebuild: every revision from
    /// it to `view_revision` is a prefix of the view.
    run_start: u64,
    /// Whether each change added a row (true) or removed one (false), in
    /// order, for recounting the total.
    counted: Vec<bool>,
}

/// How the edits not yet in the server rows move the rows shown.
#[derive(Default)]
struct Shift {
    /// Songs shown above the first server row.
    added: u32,
    /// Server positions of the rows hidden, in order.
    removed: Vec<u32>,
}

impl Shift {
    /// Where the server row at `position` shows.
    fn shown(&self, position: u32) -> u32 {
        let hidden = self.removed.partition_point(|removed| *removed < position);
        position + self.added - hidden as u32
    }

    /// The server position of the row shown at `position`; `None` for a
    /// song the server rows do not hold yet.
    fn server(&self, position: u32) -> Option<u32> {
        let mut position = position.checked_sub(self.added)?;
        for removed in &self.removed {
            if *removed > position {
                break;
            }
            position += 1;
        }
        Some(position)
    }
}

/// The rows as shown: the server's with the edits made here.
struct Shown {
    items: Vec<SavedTrack>,
    windows: BTreeMap<u32, Vec<SavedTrack>>,
    total: u32,
    counted: Vec<bool>,
    shift: Shift,
}

/// Liked Songs: the rows from the top, which the cache, sorting, filtering
/// and Soloist read, and the pages further down that were scrolled to, in
/// `server.windows`, until the rows from the top reach them.
#[derive(Default)]
pub struct LikedSongs {
    pub generation: u64,
    pub cache_checked: bool,
    pub cache_loading: bool,
    server: PagedList<SavedTrack>,
    refresh: Option<Refresh>,
    changes: BTreeMap<String, Change>,
    refreshed_at: i64,
    saved_through: Option<u32>,
    synced: Option<Synced>,
    shift: Shift,
    /// The list changed since the windows were read. Their rows stay shown,
    /// but each page is read again once it is on screen, and none joins the
    /// rows from the top.
    windows_stale: bool,
    /// The window pages read since the windows were last known to be right.
    windows_read: BTreeSet<u32>,
    moved: bool,
    standing: Standing,
    /// Each new like is dated after this, so likes made together keep their order.
    last_like: jiff::Timestamp,
}

impl LikedSongs {
    pub fn restore(&mut self, cache: Cache) {
        self.synced = None;
        self.forget_windows();
        self.server
            .restore_cached(cache.items, cache.total, cache.next_offset);
        self.refreshed_at = if cache.changes.is_empty() {
            cache.refreshed_at
        } else {
            0
        };
        for (uri, change) in cache.changes {
            self.changes.entry(uri).or_insert(change);
        }
        self.saved_through = Some(self.server.next_offset.unwrap_or(cache.total));
        self.standing = if self.fresh(jiff::Timestamp::now().as_second()) {
            Standing::Current
        } else {
            Standing::Unchecked
        };
    }

    /// Whether the rows held are Spotify's, as far as they go.
    pub fn current(&self) -> bool {
        self.standing == Standing::Current
    }

    /// Whether a check found a change that needs a refresh.
    pub fn changed(&self) -> bool {
        self.standing == Standing::Changed
    }

    pub fn fresh(&self, now: i64) -> bool {
        self.server.loaded_once
            && (0..FRESH_SECONDS).contains(&now.saturating_sub(self.refreshed_at))
    }

    pub fn refreshing(&self) -> bool {
        self.refresh.is_some()
    }

    /// Whether a cache read or page request is on its way right now.
    pub fn request_pending(&self) -> bool {
        self.cache_loading
            || self
                .refresh
                .as_ref()
                .is_some_and(|refresh| refresh.rows.loading)
            || self.server.loading
    }

    /// Drops an unfinished refresh, keeping the rows already loaded.
    pub fn cancel_refresh(&mut self) {
        self.refresh = None;
    }

    fn forget_windows(&mut self) {
        self.server.clear_windows();
        self.windows_read.clear();
        self.windows_stale = false;
    }

    pub fn start_refresh(&mut self, generation: u64) {
        self.generation = generation;
        // An answer to an earlier request no longer counts.
        self.server.loading = false;
        self.server.window_request = None;
        self.refresh = Some(Refresh {
            rows: PagedList::default(),
            through: self.server.items.len().max(50),
            check: false,
        });
    }

    /// Starts reading the first page alone, to learn whether the rows held
    /// are still Spotify's, without the request for every fifty of them a
    /// refresh makes. With no rows held, the page becomes the first of them.
    pub fn start_check(&mut self, generation: u64) {
        self.start_refresh(generation);
        if let Some(refresh) = &mut self.refresh {
            refresh.through = 1;
            refresh.check = true;
        }
    }

    pub fn checking(&self) -> bool {
        self.refresh.as_ref().is_some_and(|refresh| refresh.check)
    }

    /// Whether `page`, the first one, shows the rows held to be Spotify's
    /// but for songs liked since, which then join the top. New songs go to
    /// the top and lost ones change the total, so when the total grew by
    /// exactly the songs above the rows held, nothing else moved.
    fn adopt_first_page(&mut self, page: &Page<SavedTrack>) -> bool {
        let added = self
            .server
            .total
            .and_then(|total| page.total.checked_sub(total))
            .map(|added| added as usize);
        let Some(added) = added.filter(|added| {
            self.changes.is_empty()
                && self.server.base_offset == 0
                && (*added < page.items.len() || page.total == 0)
        }) else {
            return false;
        };
        let known = &page.items[added.min(page.items.len())..];
        if self.server.items.len() < known.len()
            || known
                .iter()
                .zip(&self.server.items)
                .any(|(new, held)| new.track.uri != held.track.uri)
        {
            return false;
        }
        if added > 0 || self.windows_stale {
            self.forget_windows();
        }
        if added > 0 {
            self.server
                .items
                .splice(0..0, page.items[..added].iter().cloned());
            self.server.total = Some(page.total);
            if let Some(next) = &mut self.server.next_offset {
                *next += added as u32;
            }
            self.saved_through = None;
        }
        true
    }

    pub fn request_offset(&mut self) -> Option<u32> {
        if !self.cache_checked {
            return None;
        }
        let rows = self
            .refresh
            .as_mut()
            .map(|r| &mut r.rows)
            .unwrap_or(&mut self.server);
        if !rows.can_load_more() {
            return None;
        }
        let offset = rows.next_offset?;
        rows.loading = true;
        rows.window_request = None;
        Some(offset)
    }

    /// The server page to read for the row shown at `position`, if it needs
    /// reading.
    fn page_wanted(&self, position: u32) -> Option<u32> {
        let position = self.shift.server(position)?;
        let through = self.server.next_offset?;
        let page = position / PAGE_SIZE * PAGE_SIZE;
        (position >= through
            && self.server.total.is_some_and(|total| position < total)
            && !self.windows_read.contains(&page)
            && (self.windows_stale || self.server.at(position).is_none()))
        .then_some(page)
    }

    /// Whether the row shown at `position` has to be read: it is not loaded,
    /// or it may have moved since it was.
    pub fn wants_row(&self, position: u32) -> bool {
        self.page_wanted(position).is_some()
    }

    /// Reserves the request for the page holding the row shown at
    /// `position`. The page after the rows from the top extends them; one
    /// further down is read on its own, so a jump costs one request.
    pub fn request_window(&mut self, position: u32) -> Option<u32> {
        if !self.cache_checked
            || self.request_pending()
            || self.refresh.is_some()
            || self.server.error.is_some()
        {
            return None;
        }
        let page = self.page_wanted(position)?;
        if self.server.next_offset.is_some_and(|next| page <= next) {
            return self.request_offset();
        }
        self.server.window_request = Some(page);
        self.server.loading = true;
        Some(page)
    }

    /// Asks again for the page that failed. `None` when that needs a new
    /// refresh instead.
    pub fn retry(&mut self, now: i64) -> Option<u32> {
        self.server.error = None;
        if let Some(page) = self.server.window_request {
            self.server.loading = true;
            return Some(page);
        }
        if !self.fresh(now) {
            return None;
        }
        self.request_offset()
    }

    /// Whether a page further down told of a change made elsewhere, so the
    /// rows from the top need a refresh too. Tells it once.
    pub fn take_moved(&mut self) -> bool {
        std::mem::take(&mut self.moved)
    }

    /// Keeps the windows of the list a refresh replaced. `before` is that
    /// list as it was shown.
    fn keep_windows(&mut self, old: PagedList<SavedTrack>, before: Shown) {
        let total = self.server.total.unwrap_or(0);
        let same = |items: &[SavedTrack], count: Option<u32>| {
            let top = |items: &[SavedTrack]| -> Vec<String> {
                items
                    .iter()
                    .take(PAGE_SIZE as usize)
                    .map(|item| item.track.uri.clone())
                    .collect()
            };
            count == Some(total) && top(items) == top(&self.server.items)
        };
        // New songs go to the top and lost ones change the total, so with
        // both unchanged every row is where it was.
        let unchanged = same(&old.items, old.total);
        let as_shown = same(&before.items, Some(before.total));
        if unchanged {
            self.server.windows = old.windows;
        } else {
            self.windows_read.clear();
            // Spotify now has the edits made here: its rows are those shown.
            self.windows_stale |= !as_shown;
            let moved = i64::from(total) - i64::from(before.total);
            self.server.windows = before
                .windows
                .into_iter()
                .filter_map(|(start, items)| {
                    Some((u32::try_from(i64::from(start) + moved).ok()?, items))
                })
                .collect();
        }
        if !self.windows_stale {
            self.server.join_windows();
            return;
        }
        let through = self.server.next_offset.unwrap_or(total);
        self.server.windows = std::mem::take(&mut self.server.windows)
            .into_iter()
            .filter_map(|(start, mut items)| {
                let covered = through.saturating_sub(start) as usize;
                (covered < items.len()).then(|| (start.max(through), items.split_off(covered)))
            })
            .collect();
    }

    /// Keep the last usable rows until a refreshed prefix is equally useful.
    /// Returns whether another refresh page is needed immediately.
    pub fn absorb(&mut self, offset: u32, page: Page<SavedTrack>, now: i64) -> bool {
        if self.checking() && self.server.total.is_some() {
            self.refresh = None;
            self.synced = None;
            self.server.error = None;
            if self.adopt_first_page(&page) {
                self.refreshed_at = now;
                self.standing = Standing::Current;
            } else {
                self.refreshed_at = 0;
                self.standing = Standing::Changed;
            }
            return false;
        }
        if let Some(refresh) = &mut self.refresh {
            refresh.rows.absorb(offset, page);
            if refresh.rows.items.len() < refresh.through && refresh.rows.next_offset.is_some() {
                return true;
            }
            let before = (!self.server.windows.is_empty()).then(|| self.shown());
            let rows = self.refresh.take().expect("refresh exists").rows;
            let old = std::mem::replace(&mut self.server, rows);
            self.synced = None;
            self.refreshed_at = now;
            self.standing = Standing::Current;
            self.saved_through = None;
            let complete = self.server.is_complete();
            let contiguous_prefix = self.server.base_offset == 0;
            let oldest_loaded_ts = if contiguous_prefix {
                self.server.items.last().and_then(track_timestamp)
            } else {
                None
            };
            self.changes.retain(|uri, change| {
                let server_item = self.server.items.iter().find(|item| &item.track.uri == uri);
                let change_ts = track_timestamp(&change.item);
                let retired = change.confirmed
                    && change.confirmed_generation < self.generation
                    && if change.saved {
                        server_item.is_some()
                    } else if let Some(server_track) = server_item {
                        match (track_timestamp(server_track), change_ts) {
                            (Some(server_ts), Some(change_ts)) => server_ts > change_ts,
                            _ => false,
                        }
                    } else {
                        complete
                            || (change.server_origin
                                && match (change_ts, oldest_loaded_ts) {
                                    (Some(change_ts), Some(oldest_ts)) => change_ts > oldest_ts,
                                    _ => false,
                                })
                    };
                !retired
            });
            match before {
                Some(before) => self.keep_windows(old, before),
                None => self.forget_windows(),
            }
        } else if self.server.window_request == Some(offset) {
            self.synced = None;
            if self.server.total != Some(page.total) {
                // An edit made here refreshes the list on its own.
                self.moved = self.changes.is_empty();
                self.windows_stale = true;
                self.windows_read.clear();
            }
            self.server.window_request = None;
            self.server.total = Some(page.total);
            self.server.loading = false;
            self.server.error = None;
            self.windows_read.insert(offset);
            self.server.park(offset, page.items);
            if !self.windows_stale {
                self.server.join_windows();
            }
        } else {
            if self.windows_stale || self.server.total != Some(page.total) {
                if !self.server.windows.is_empty() {
                    self.synced = None;
                }
                self.forget_windows();
            }
            let windows = self.server.windows.len();
            // A page at the end of the loaded rows leaves those rows as they
            // were; any other page may replace them.
            let appends = self.server.loaded_once
                && offset != 0
                && offset as usize == self.server.items.len()
                && self.server.base_offset == 0
                && self.server.window_request.is_none();
            self.server.absorb(offset, page);
            // One that reached a window took its rows in too.
            if !appends || self.server.windows.len() != windows {
                self.synced = None;
            }
        }
        false
    }

    pub fn fail(&mut self, error: String) {
        self.refresh = None;
        self.server.fail(error);
    }

    pub fn change(&mut self, uri: String, saved: bool, track: Track) {
        self.synced = None;
        let (item, server_origin) = self
            .server
            .loaded()
            .find(|item| item.track.uri == uri)
            .map(|item| (item.clone(), true))
            .or_else(|| {
                // A song liked again is a new like, with a date of its own.
                self.changes
                    .get(&uri)
                    .filter(|change| change.saved || !saved)
                    .map(|change| (change.item.clone(), change.server_origin))
            })
            .unwrap_or_else(|| {
                let mut added_at = jiff::Timestamp::now();
                if saved {
                    added_at = added_at.max(self.last_like + std::time::Duration::from_nanos(1));
                    self.last_like = added_at;
                }
                (
                    SavedTrack {
                        added_at: Some(added_at.to_string()),
                        track,
                    },
                    false,
                )
            });
        self.changes.insert(
            uri,
            Change {
                saved,
                item,
                confirmed: false,
                confirmed_generation: self.generation,
                server_origin,
            },
        );
    }

    pub fn confirm(&mut self, uri: &str, saved: bool, success: bool) {
        self.synced = None;
        if let Some(change) = self.changes.get_mut(uri)
            && change.saved == saved
        {
            change.saved = if success { saved } else { !saved };
            change.confirmed = true;
            change.confirmed_generation = self.generation;
        }
    }

    pub fn intent(&self, uri: &str) -> Option<bool> {
        self.changes.get(uri).map(|change| change.saved)
    }

    pub fn update_track(&mut self, track: &Track) -> bool {
        if let Some(change) = self.changes.get_mut(&track.uri) {
            self.synced = None;
            change.item.track = track.clone();
            return true;
        }
        false
    }

    pub fn has_confirmed_changes(&self) -> bool {
        self.changes.values().any(|change| change.confirmed)
    }

    pub fn intents(&self) -> Vec<(String, bool)> {
        self.changes
            .iter()
            .map(|(uri, change)| (uri.clone(), change.saved))
            .collect()
    }

    /// Demo fixtures and already loaded UI data can seed the same model.
    pub fn seed(&mut self, view: &PagedList<SavedTrack>) {
        if !self.server.loaded_once && view.loaded_once {
            self.synced = None;
            self.forget_windows();
            self.server = view.clone();
        }
    }

    pub fn sync_view(&mut self, view: &mut PagedList<SavedTrack>) {
        if !self.append_to_view(view) {
            self.rebuild_view(view);
        }
        view.next_offset = self.server.next_offset;
        view.loading = self.cache_loading || self.refresh.is_some() || self.server.loading;
        view.loaded_once = self.server.loaded_once || !self.changes.is_empty();
        view.error = self.server.error.clone();
    }

    /// Adds the server rows that arrived since the last sync to the end of
    /// the view, when that is all that changed and no change concerns them.
    fn append_to_view(&mut self, view: &mut PagedList<SavedTrack>) -> bool {
        let Some(synced) = &mut self.synced else {
            return false;
        };
        let Some(tail) = self.server.items.get(synced.server_len..) else {
            return false;
        };
        if synced.view_revision != view.revision
            || synced.view_len != view.items.len()
            || tail
                .iter()
                .any(|item| self.changes.contains_key(&item.track.uri))
        {
            return false;
        }
        let total = count(self.server.total.unwrap_or(0), &synced.counted);
        if !tail.is_empty() || view.total != Some(total) {
            view.revision = view.revision.wrapping_add(1);
            view.items.extend_from_slice(tail);
            view.total = Some(total);
        }
        synced.server_len = self.server.items.len();
        synced.view_revision = view.revision;
        synced.view_len = view.items.len();
        true
    }

    /// The server rows with the edits made here: new songs above them, and
    /// songs unliked left out.
    fn shown(&self) -> Shown {
        let mut additions = Vec::new();
        let mut counted = Vec::new();
        let mut removed = Vec::new();
        for (uri, change) in &self.changes {
            let holds = |items: &[SavedTrack]| items.iter().position(|x| &x.track.uri == uri);
            let position = holds(&self.server.items).or_else(|| {
                self.server
                    .windows
                    .iter()
                    .find_map(|(start, items)| Some(*start as usize + holds(items)?))
            });
            match (change.saved, position) {
                (true, None) => {
                    additions.push(change.item.clone());
                    counted.push(true);
                }
                (false, Some(position)) => {
                    removed.push(position as u32);
                    counted.push(false);
                }
                _ => {}
            }
        }
        removed.sort_unstable();
        additions.sort_by_cached_key(|item| std::cmp::Reverse(track_timestamp(item)));
        let shift = Shift {
            added: additions.len() as u32,
            removed,
        };
        let kept = |start: u32, items: &[SavedTrack]| {
            let mut kept = items.to_vec();
            for removed in shift.removed.iter().rev() {
                if let Some(index) = removed.checked_sub(start)
                    && (index as usize) < kept.len()
                {
                    kept.remove(index as usize);
                }
            }
            kept
        };
        let mut items = kept(0, &self.server.items);
        items.splice(0..0, additions);
        let windows = self
            .server
            .windows
            .iter()
            .map(|(start, items)| (shift.shown(*start), kept(*start, items)))
            .filter(|(_, items)| !items.is_empty())
            .collect();
        Shown {
            items,
            windows,
            total: count(self.server.total.unwrap_or(0), &counted),
            counted,
            shift,
        }
    }

    fn rebuild_view(&mut self, view: &mut PagedList<SavedTrack>) {
        let shown = self.shown();
        self.shift = shown.shift;
        if view.items != shown.items
            || view.windows != shown.windows
            || view.total != Some(shown.total)
        {
            view.revision = view.revision.wrapping_add(1);
            view.items = shown.items;
            view.windows = shown.windows;
            view.total = Some(shown.total);
        }
        self.synced = Some(Synced {
            server_len: self.server.items.len(),
            view_revision: view.revision,
            view_len: view.items.len(),
            run_start: view.revision,
            counted: shown.counted,
        });
    }

    /// Whether the view at `revision` is the view as it is now but for pages
    /// appended to its items, so rows made from it can be kept.
    pub fn view_extends(&self, view: &PagedList<SavedTrack>, revision: u64) -> bool {
        self.synced.as_ref().is_some_and(|synced| {
            synced.view_revision == view.revision
                && synced.view_len == view.items.len()
                && revision.wrapping_sub(synced.run_start)
                    <= view.revision.wrapping_sub(synced.run_start)
        })
    }

    pub fn checkpoint(&mut self, account_id: String, force: bool) -> Option<Cache> {
        if !self.server.loaded_once || self.server.error.is_some() || self.refresh.is_some() {
            return None;
        }
        let total = self.server.total?;
        let through = self.server.next_offset.unwrap_or(total);
        if !force
            && self.saved_through.is_some_and(|previous| {
                through == previous
                    || (self.server.next_offset.is_some() && through.saturating_sub(previous) < 500)
            })
        {
            return None;
        }
        self.saved_through = Some(through);
        Some(Cache {
            version: VERSION,
            account_id,
            items: self.server.items.clone(),
            total,
            next_offset: self.server.next_offset,
            refreshed_at: self.refreshed_at,
            changes: self
                .changes
                .iter()
                .filter(|(_, change)| change.confirmed)
                .map(|(uri, change)| (uri.clone(), change.clone()))
                .collect(),
        })
    }
}

/// The server total with each change's row added or removed, in order.
fn count(total: u32, counted: &[bool]) -> u32 {
    counted.iter().fold(total, |total, &added| {
        if added {
            total.saturating_add(1)
        } else {
            total.saturating_sub(1)
        }
    })
}

fn track_timestamp(track: &SavedTrack) -> Option<jiff::Timestamp> {
    track.added_at.as_deref()?.parse().ok()
}

pub async fn read(path: &std::path::Path, account: &str) -> Option<Cache> {
    let bytes = tokio::fs::read(path).await.ok()?;
    let cache: Cache = serde_json::from_slice(&bytes).ok()?;
    cache.valid_for(account).then_some(cache)
}

/// Replaces the cache whole, on a file worker: the write waits for the disk.
pub async fn write(path: &std::path::Path, cache: &Cache) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(cache).map_err(std::io::Error::other)?;
    let path = path.to_owned();
    tokio::task::spawn_blocking(move || fastframe_file::write(&path, bytes))
        .await
        .map_err(std::io::Error::other)?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(n: u32) -> SavedTrack {
        SavedTrack {
            track: Track {
                uri: format!("spotify:track:{n}"),
                name: format!("Song {n}"),
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn page(offset: u32, count: u32, total: u32) -> Page<SavedTrack> {
        Page {
            offset,
            limit: count,
            total,
            next: (offset + count < total).then(|| "next".into()),
            items: (offset..offset + count).map(item).collect(),
        }
    }

    fn loaded(count: u32, total: u32) -> LikedSongs {
        let mut songs = LikedSongs {
            cache_checked: true,
            ..Default::default()
        };
        songs.start_refresh(1);
        songs.absorb(0, page(0, count, total), 10_000);
        songs
    }

    /// Rows from an old cache, as an artist's page finds them.
    fn restored(count: u32, total: u32) -> LikedSongs {
        let mut original = loaded(count, total);
        let cache = original.checkpoint("me".into(), true).unwrap();
        let mut songs = LikedSongs {
            cache_checked: true,
            ..Default::default()
        };
        songs.restore(cache);
        assert!(!songs.current(), "an old cache is not known to be right");
        songs
    }

    #[test]
    fn a_check_confirms_a_whole_library_with_one_page() {
        let mut songs = restored(14_000, 14_000);
        songs.start_check(2);
        assert_eq!(songs.request_offset(), Some(0));
        assert!(!songs.absorb(0, page(0, 50, 14_000), 20_000));
        assert!(!songs.refreshing());
        assert!(songs.current());
        assert!(songs.fresh(20_001));
        assert_eq!(songs.server.items.len(), 14_000);
        assert_eq!(songs.request_offset(), None, "nothing is left to read");
    }

    #[test]
    fn a_check_takes_in_songs_liked_since() {
        let mut songs = restored(1_000, 14_000);
        songs.start_check(2);
        let mut first = page(0, 50, 14_002);
        first.items.truncate(48);
        first.items.insert(0, item(90_001));
        first.items.insert(0, item(90_002));
        assert!(!songs.absorb(0, first, 20_000));
        assert!(songs.current());
        let uris: Vec<_> = songs.server.items[..3]
            .iter()
            .map(|item| item.track.uri.as_str())
            .collect();
        assert_eq!(
            uris,
            [
                "spotify:track:90002",
                "spotify:track:90001",
                "spotify:track:0"
            ]
        );
        assert_eq!(songs.server.items.len(), 1_002);
        assert_eq!(songs.server.total, Some(14_002));
        assert_eq!(songs.request_offset(), Some(1_002));
    }

    /// A song unliked elsewhere may sit anywhere, so the rows stay but are
    /// not taken for Spotify's until a refresh has read them again.
    #[test]
    fn a_check_that_finds_a_song_gone_asks_for_a_refresh() {
        let one_gone = || page(0, 50, 199);
        // One was unliked and another liked: the same total.
        let swapped = || {
            let mut first = page(0, 50, 200);
            first.items.pop();
            first.items.insert(0, item(90_001));
            first
        };
        for first in [one_gone(), swapped()] {
            let mut songs = restored(200, 200);
            songs.start_check(2);
            assert!(!songs.absorb(0, first, 20_000));
            assert!(songs.changed());
            assert!(!songs.current());
            assert!(!songs.fresh(20_001));
            assert_eq!(songs.server.items.len(), 200);
            songs.start_refresh(3);
            for offset in [0, 50, 100, 150] {
                songs.absorb(offset, page(offset, 50, 200), 30_000);
            }
            assert!(songs.current());
        }
    }

    #[test]
    fn warm_restart_restores_ten_thousand_rows_without_refetching_fresh_pages() {
        let mut original = loaded(10_000, 10_000);
        let cache = original.checkpoint("alice".into(), false).unwrap();
        let encoded = serde_json::to_vec(&cache).unwrap();
        let mut restored = LikedSongs {
            cache_checked: true,
            ..Default::default()
        };
        restored.restore(serde_json::from_slice(&encoded).unwrap());
        let mut view = PagedList::default();
        restored.sync_view(&mut view);
        assert_eq!(view.items.len(), 10_000);
        assert!(view.is_complete());
        assert!(restored.fresh(10_001));
        assert_eq!(restored.request_offset(), None);
        assert!(!restored.fresh(10_901));
        assert!(!restored.fresh(9_999));
    }

    #[test]
    fn partial_restart_resumes_from_its_server_offset() {
        let mut original = loaded(500, 10_000);
        let cache = original.checkpoint("alice".into(), false).unwrap();
        let mut restored = LikedSongs {
            cache_checked: true,
            ..Default::default()
        };
        restored.restore(cache);
        assert_eq!(restored.request_offset(), Some(500));
        assert_eq!(restored.request_offset(), None, "only one page in flight");
        restored.absorb(500, page(500, 50, 10_000), 10_001);
        let mut view = PagedList::default();
        restored.sync_view(&mut view);
        assert_eq!(view.items.len(), 550);
        assert_eq!(view.next_offset, Some(550));
        assert!(!view.is_complete());
    }

    #[test]
    fn a_refresh_keeps_the_old_prefix_until_its_replacement_is_complete() {
        let mut songs = loaded(100, 100);
        let mut view = PagedList::default();
        songs.sync_view(&mut view);
        let original = view.items.clone();
        let revision = view.revision;
        songs.start_refresh(2);
        let mut first = page(0, 50, 100);
        first.items[0].track.name = "Updated".into();
        assert!(songs.absorb(0, first, 20_000));
        songs.sync_view(&mut view);
        assert_eq!(view.items, original);
        assert_eq!(
            view.revision, revision,
            "unchanged visible rows retain their table revision"
        );
        assert!(!songs.absorb(50, page(50, 50, 100), 20_000));
        songs.sync_view(&mut view);
        assert_eq!(view.items.len(), 100);
        assert_eq!(view.items[0].track.name, "Updated");
    }

    #[test]
    fn failed_refresh_keeps_the_last_good_prefix_and_checkpoint() {
        let mut songs = loaded(100, 100);
        let mut view = PagedList::default();
        songs.sync_view(&mut view);
        let original = view.items.clone();
        songs.start_refresh(2);
        songs.absorb(0, page(0, 50, 100), 20_000);
        songs.fail("Spotify is unavailable".into());
        songs.sync_view(&mut view);
        assert_eq!(view.items, original);
        assert!(view.error.is_some());
        assert!(!view.loading);
        assert!(songs.checkpoint("alice".into(), true).is_none());
    }

    #[test]
    fn late_refresh_cannot_hide_a_like_or_resurrect_an_unlike() {
        let mut songs = loaded(100, 100);
        songs.start_refresh(2);
        songs.change(item(999).track.uri, true, item(999).track);
        songs.change(item(0).track.uri, false, item(0).track);
        songs.confirm(&item(999).track.uri, true, true);
        songs.confirm(&item(0).track.uri, false, true);
        songs.absorb(0, page(0, 100, 100), 20_000);
        let mut view = PagedList::default();
        songs.sync_view(&mut view);
        assert_eq!(view.items[0].track.uri, item(999).track.uri);
        assert!(!view.items.iter().any(|x| x.track.uri == item(0).track.uri));
        assert_eq!(view.items.len(), 100);
        let cache = songs.checkpoint("alice".into(), true).unwrap();
        assert_eq!(cache.changes.len(), 2);
        let mut restored = LikedSongs::default();
        restored.restore(cache);
        restored.sync_view(&mut view);
        assert_eq!(view.items[0].track.uri, item(999).track.uri);
        assert!(
            !restored.fresh(20_001),
            "unreconciled edits trigger a refresh on restart"
        );
        songs.start_refresh(3);
        let mut answer = page(0, 100, 100);
        answer.items.remove(0);
        answer.items.insert(0, item(999));
        songs.absorb(0, answer, 20_002);
        assert!(
            songs.changes.is_empty(),
            "a later confirming refresh retires the overrides"
        );
    }

    #[test]
    fn unconfirmed_writes_are_not_persisted_and_failed_writes_restore_the_row() {
        let mut songs = loaded(50, 50);
        songs.change(item(0).track.uri, false, item(0).track);
        let cache = songs.checkpoint("alice".into(), true).unwrap();
        assert!(cache.changes.is_empty());
        let mut view = PagedList::default();
        songs.sync_view(&mut view);
        assert_eq!(view.items.len(), 49);
        songs.confirm(&item(0).track.uri, false, false);
        songs.sync_view(&mut view);
        assert_eq!(view.items.len(), 50);
        assert_eq!(view.items[0].track.uri, item(0).track.uri);
    }

    #[test]
    fn new_likes_follow_added_time_instead_of_uri_order() {
        let mut songs = loaded(50, 50);
        songs.change(item(999).track.uri, true, item(999).track);
        songs.change(item(888).track.uri, true, item(888).track);
        songs
            .changes
            .get_mut(&item(999).track.uri)
            .unwrap()
            .item
            .added_at = Some("2026-09-09T10:00:00Z".into());
        songs
            .changes
            .get_mut(&item(888).track.uri)
            .unwrap()
            .item
            .added_at = Some("2026-09-09T10:00:01Z".into());
        let mut view = PagedList::default();
        songs.sync_view(&mut view);
        assert_eq!(view.items[0].track.uri, item(888).track.uri);
        assert_eq!(view.items[1].track.uri, item(999).track.uri);
        assert_eq!(view.items[2].track.uri, item(0).track.uri);
    }

    #[test]
    fn new_likes_compare_times_and_leave_unreadable_dates_last() {
        let mut songs = loaded(50, 50);
        for (n, added_at) in [
            (100, None),
            (101, Some("not-a-valid-date")),
            (102, Some("2026-09-09T10:00:01.12Z")),
            (103, Some("2026-09-09T10:00:01.123Z")),
            (104, Some("2026-09-09T10:00:01Z")),
        ] {
            let uri = item(n).track.uri;
            songs.change(uri.clone(), true, item(n).track);
            songs.changes.get_mut(&uri).unwrap().item.added_at = added_at.map(Into::into);
        }
        let mut view = PagedList::default();
        songs.sync_view(&mut view);
        assert_eq!(
            view.items[..5]
                .iter()
                .map(|item| item.track.uri.as_str())
                .collect::<Vec<_>>(),
            [103, 102, 104, 100, 101].map(|n| format!("spotify:track:{n}"))
        );
    }

    #[test]
    fn songs_liked_in_the_same_instant_show_the_last_one_first() {
        let mut songs = loaded(50, 50);
        // Ahead of the clock, so only the last like can date the next one.
        let last = jiff::Timestamp::now() + std::time::Duration::from_secs(3600);
        songs.last_like = last;
        for n in [102, 100, 101] {
            songs.change(item(n).track.uri, true, item(n).track);
        }
        let mut view = PagedList::default();
        songs.sync_view(&mut view);
        let shown: Vec<_> = view.items[..3]
            .iter()
            .map(|item| (item.track.uri.clone(), track_timestamp(item)))
            .collect();
        assert_eq!(
            shown,
            [(101, 3), (100, 2), (102, 1)].map(|(n, later)| (
                item(n).track.uri,
                Some(last + std::time::Duration::from_nanos(later))
            ))
        );
    }

    #[test]
    fn a_song_liked_again_shows_above_those_liked_before_it() {
        for liked_first in [false, true] {
            let mut songs = loaded(50, 500);
            for (n, saved) in [(900, liked_first), (901, true), (900, false), (900, true)] {
                songs.change(item(n).track.uri, saved, item(n).track);
            }
            let mut view = PagedList::default();
            songs.sync_view(&mut view);
            assert_eq!(view.items[0].track.uri, item(900).track.uri);
            assert_eq!(view.items[1].track.uri, item(901).track.uri);
        }
    }

    #[test]
    fn an_unlike_after_the_clock_stepped_back_gives_way_to_a_later_like_elsewhere() {
        let mut songs = loaded(50, 500);
        let now = jiff::Timestamp::now();
        songs.last_like = now + std::time::Duration::from_secs(3600);
        songs.change(item(999).track.uri, false, item(999).track);
        songs.confirm(&item(999).track.uri, false, true);

        songs.start_refresh(2);
        let mut answer = page(0, 50, 500);
        let liked_elsewhere = now + std::time::Duration::from_secs(60);
        answer.items[0] = item_with_date(999, &liked_elsewhere.to_string());
        songs.absorb(0, answer, 20_000);

        let mut view = PagedList::default();
        songs.sync_view(&mut view);
        assert_eq!(view.items[0].track.uri, item(999).track.uri);
    }

    /// Syncs, then checks the view against a rebuild from scratch, so the
    /// shortcut for appended pages can never show other rows than a full
    /// sync would.
    fn sync_and_compare(songs: &mut LikedSongs, view: &mut PagedList<SavedTrack>) {
        songs.sync_view(view);
        let held = songs.synced.take();
        let mut rebuilt = PagedList::default();
        songs.rebuild_view(&mut rebuilt);
        songs.synced = held;
        assert_eq!(view.items, rebuilt.items);
        assert_eq!(view.total, rebuilt.total);
    }

    #[test]
    fn appended_pages_show_what_a_full_sync_shows() {
        let mut songs = loaded(50, 400);
        let mut view = PagedList::default();
        sync_and_compare(&mut songs, &mut view);
        let revision = view.revision;
        songs.absorb(50, page(50, 50, 400), 10_000);
        sync_and_compare(&mut songs, &mut view);
        assert_eq!(view.items.len(), 100);
        assert_ne!(view.revision, revision, "new rows are a new revision");
        let revision = view.revision;
        sync_and_compare(&mut songs, &mut view);
        assert_eq!(view.revision, revision, "nothing new, nothing redrawn");
        // A like and an unlike while pages are still arriving, one of them
        // for a song in a page that has not come yet.
        songs.change(item(999).track.uri, true, item(999).track);
        songs.change(item(10).track.uri, false, item(10).track);
        songs.change(item(170).track.uri, false, item(170).track);
        sync_and_compare(&mut songs, &mut view);
        songs.absorb(100, page(100, 50, 400), 10_000);
        sync_and_compare(&mut songs, &mut view);
        songs.absorb(150, page(150, 50, 400), 10_000);
        sync_and_compare(&mut songs, &mut view);
        assert!(
            !view
                .items
                .iter()
                .any(|row| row.track.uri == item(170).track.uri)
        );
        songs.confirm(&item(10).track.uri, false, true);
        songs.absorb(200, page(200, 50, 400), 10_000);
        sync_and_compare(&mut songs, &mut view);
        // Rows dropped from the view by something else are not built on.
        view.retain(|row| row.track.uri != item(60).track.uri);
        songs.absorb(250, page(250, 50, 400), 10_000);
        sync_and_compare(&mut songs, &mut view);
        // A page that is not the next one replaces rows instead of adding.
        songs.absorb(0, page(0, 50, 380), 10_000);
        sync_and_compare(&mut songs, &mut view);
        assert_eq!(view.items.len(), 50);
        songs.absorb(50, page(50, 50, 380), 10_000);
        sync_and_compare(&mut songs, &mut view);
        assert_eq!(view.total, Some(380));
    }

    /// Ten thousand songs, the first page and the one at 5000 loaded.
    fn scrolled_to_the_middle() -> (LikedSongs, PagedList<SavedTrack>) {
        let mut songs = loaded(50, 10_000);
        let mut view = PagedList::default();
        songs.sync_view(&mut view);
        assert_eq!(songs.request_window(5_010), Some(5_000));
        assert_eq!(songs.request_window(7_000), None, "one page in flight");
        songs.absorb(5_000, page(5_000, 50, 10_000), 10_001);
        songs.sync_view(&mut view);
        (songs, view)
    }

    fn uri_at(view: &PagedList<SavedTrack>, position: u32) -> Option<&str> {
        view.at(position).map(|item| item.track.uri.as_str())
    }

    #[test]
    fn a_jump_reads_one_page_and_keeps_the_rows_from_the_top() {
        let (mut songs, view) = scrolled_to_the_middle();
        assert_eq!(view.items.len(), 50);
        assert_eq!(view.total, Some(10_000));
        assert_eq!(uri_at(&view, 5_049), Some("spotify:track:5049"));
        assert_eq!(uri_at(&view, 5_050), None);
        assert!(!songs.wants_row(5_010));
        assert!(!songs.wants_row(10));
        assert!(songs.wants_row(5_050));
        assert!(!songs.wants_row(10_000), "past the end");
        let cache = songs.checkpoint("alice".into(), true).unwrap();
        assert!(cache.valid_for("alice"), "the cache holds the top alone");
        assert_eq!(cache.items.len(), 50);
        assert_eq!(
            songs.request_window(60),
            Some(50),
            "the next page extends the rows from the top"
        );
        songs.absorb(50, page(50, 50, 10_000), 10_002);
        assert_eq!(songs.server.items.len(), 100);
        assert_eq!(songs.request_offset(), Some(100));
    }

    #[test]
    fn rows_from_the_top_take_in_the_pages_they_reach() {
        let mut songs = loaded(50, 300);
        let mut view = PagedList::default();
        sync_and_compare(&mut songs, &mut view);
        for offset in [200, 150] {
            assert_eq!(songs.request_window(offset + 5), Some(offset));
            songs.absorb(offset, page(offset, 50, 300), 10_000);
            sync_and_compare(&mut songs, &mut view);
        }
        // Appended below, the pages further down stay where they are.
        let revision = view.revision;
        assert_eq!(songs.request_offset(), Some(50));
        songs.absorb(50, page(50, 50, 300), 10_000);
        sync_and_compare(&mut songs, &mut view);
        assert!(songs.view_extends(&view, revision));
        let revision = view.revision;
        assert_eq!(songs.request_offset(), Some(100));
        songs.absorb(100, page(100, 50, 300), 10_000);
        sync_and_compare(&mut songs, &mut view);
        assert!(!songs.view_extends(&view, revision));
        assert_eq!(view.items.len(), 250);
        assert!(view.windows.is_empty());
        assert_eq!(songs.request_offset(), Some(250), "150 to 249 are held");
        songs.absorb(250, page(250, 50, 300), 10_000);
        sync_and_compare(&mut songs, &mut view);
        assert!(view.is_complete());
        assert_eq!(view.items, page(0, 300, 300).items);
    }

    #[test]
    fn edits_move_the_pages_further_down_with_the_rest() {
        let (mut songs, mut view) = scrolled_to_the_middle();
        songs.change(item(99_999).track.uri, true, item(99_999).track);
        songs.change(item(3).track.uri, false, item(3).track);
        songs.change(item(5_020).track.uri, false, item(5_020).track);
        songs.sync_view(&mut view);
        assert_eq!(view.total, Some(9_999));
        // One added above and one lost above: the same place.
        assert_eq!(uri_at(&view, 5_019), Some("spotify:track:5019"));
        assert_eq!(uri_at(&view, 5_020), Some("spotify:track:5021"));
        assert_eq!(uri_at(&view, 5_048), Some("spotify:track:5049"));
        assert_eq!(uri_at(&view, 5_049), None);
        assert_eq!(songs.request_window(5_049), Some(5_050));
        songs.absorb(5_050, page(5_050, 50, 10_000), 10_002);
        songs.sync_view(&mut view);
        assert_eq!(uri_at(&view, 5_049), Some("spotify:track:5050"));

        // The refresh that has the edits keeps every row where it shows.
        for (n, saved) in [(99_999, true), (3, false), (5_020, false)] {
            songs.confirm(&item(n).track.uri, saved, true);
        }
        let shown: Vec<_> = (4_990..5_110)
            .map(|at| uri_at(&view, at).map(String::from))
            .collect();
        songs.start_refresh(2);
        let mut answer = page(0, 51, 9_999);
        answer.items.remove(3);
        answer.items.insert(0, item(99_999));
        answer.items.truncate(50);
        answer.limit = 50;
        assert!(!songs.absorb(0, answer, 20_000));
        songs.sync_view(&mut view);
        let after: Vec<_> = (4_990..5_110)
            .map(|at| uri_at(&view, at).map(String::from))
            .collect();
        assert_eq!(after, shown);
        assert!(!songs.wants_row(5_030), "nothing is read again");
        assert!(songs.wants_row(5_099), "the page's lost last row is");
    }

    #[test]
    fn a_change_made_elsewhere_reads_the_shown_page_again_without_dropping_it() {
        let (mut songs, mut view) = scrolled_to_the_middle();
        songs.start_refresh(2);
        let mut answer = page(0, 50, 10_001);
        answer.items.pop();
        answer.items.insert(0, item(77_777));
        songs.absorb(0, answer, 20_000);
        songs.sync_view(&mut view);
        assert_eq!(uri_at(&view, 5_011), Some("spotify:track:5010"));
        assert!(songs.wants_row(5_011));
        assert_eq!(songs.request_window(5_011), Some(5_000));
        let mut answer = page(5_000, 50, 10_001);
        answer.items = (4_999..5_049).map(item).collect();
        songs.absorb(5_000, answer, 20_001);
        songs.sync_view(&mut view);
        assert_eq!(uri_at(&view, 5_011), Some("spotify:track:5010"));
        assert!(!songs.wants_row(5_011));
        // Rows not read again never join the ones kept in the cache.
        assert_eq!(songs.request_offset(), Some(50));
        songs.absorb(50, page(50, 50, 10_001), 20_002);
        songs.sync_view(&mut view);
        assert!(view.windows.is_empty());
        assert_eq!(songs.server.items.len(), 100);
    }

    #[test]
    fn a_page_with_another_total_asks_for_one_refresh() {
        let (mut songs, mut view) = scrolled_to_the_middle();
        assert_eq!(songs.request_window(8_000), Some(8_000));
        songs.absorb(8_000, page(8_000, 50, 9_999), 10_002);
        songs.sync_view(&mut view);
        assert!(songs.take_moved());
        assert!(!songs.take_moved());
        assert_eq!(view.total, Some(9_999));
        assert!(songs.wants_row(5_010), "read before the change");
        assert!(!songs.wants_row(8_010));
        songs.start_refresh(2);
        songs.absorb(0, page(0, 50, 9_999), 10_003);
        assert!(songs.wants_row(5_010));
        assert!(!songs.wants_row(8_010));
    }

    #[test]
    fn a_failed_page_is_asked_for_again_where_it_failed() {
        let (mut songs, mut view) = scrolled_to_the_middle();
        assert_eq!(songs.request_window(6_020), Some(6_000));
        songs.fail("rate limited".into());
        songs.sync_view(&mut view);
        assert_eq!(uri_at(&view, 5_010), Some("spotify:track:5010"));
        assert_eq!(songs.request_window(6_020), None, "it waits for Retry");
        assert_eq!(songs.retry(10_002), Some(6_000));
        songs.absorb(6_000, page(6_000, 50, 10_000), 10_003);
        songs.sync_view(&mut view);
        assert_eq!(uri_at(&view, 6_020), Some("spotify:track:6020"));
        // A page with fewer songs than places is not asked for forever.
        assert_eq!(songs.request_window(7_000), Some(7_000));
        let mut short = page(7_000, 50, 10_000);
        short.items.pop();
        songs.absorb(7_000, short, 10_004);
        songs.sync_view(&mut view);
        assert_eq!(songs.request_window(7_049), None);
    }

    #[tokio::test]
    async fn corrupt_wrong_account_and_interrupted_cache_writes_are_harmless() {
        let root =
            std::env::temp_dir().join(format!("spotifast-liked-cache-{}", std::process::id()));
        let _ = tokio::fs::remove_dir_all(&root).await;
        let path = root.join("liked.json");
        let mut songs = loaded(50, 100);
        let cache = songs.checkpoint("alice".into(), true).unwrap();
        write(&path, &cache).await.unwrap();
        assert!(read(&path, "alice").await.is_some());
        assert!(read(&path, "bob").await.is_none());
        // What an interrupted write leaves behind, under this version's
        // temporary name and an older one's, is never read as the cache and
        // does not stand in the next write's way.
        for stale in [
            path.with_extension("json.tmp"),
            root.join(".liked.json.1.0.tmp"),
        ] {
            tokio::fs::write(stale, b"{\"half").await.unwrap();
        }
        assert!(
            read(&path, "alice").await.is_some(),
            "interrupted replacement preserves previous data"
        );
        write(&path, &cache).await.unwrap();
        assert!(read(&path, "alice").await.is_some());
        tokio::fs::write(&path, b"broken JSON").await.unwrap();
        assert!(read(&path, "alice").await.is_none());
        tokio::fs::remove_dir_all(root).await.unwrap();
    }

    #[test]
    fn incompatible_or_incoherent_records_are_cache_misses() {
        let mut songs = loaded(50, 100);
        let cache = songs.checkpoint("alice".into(), true).unwrap();
        assert!(cache.valid_for("alice"));
        let mut broken = cache.clone();
        broken.version += 1;
        assert!(!broken.valid_for("alice"));
        let mut broken = cache.clone();
        broken.next_offset = None;
        assert!(!broken.valid_for("alice"));
        let mut broken = cache;
        broken.next_offset = Some(75);
        assert!(!broken.valid_for("alice"));
    }

    fn item_with_date(n: u32, added_at: &str) -> SavedTrack {
        SavedTrack {
            added_at: Some(added_at.into()),
            track: Track {
                uri: format!("spotify:track:{n}"),
                name: format!("Song {n}"),
                ..Default::default()
            },
        }
    }

    #[test]
    fn cross_device_relike_with_newer_timestamp_retires_unlike_override() {
        let mut songs = LikedSongs {
            cache_checked: true,
            ..Default::default()
        };
        songs.start_refresh(1);
        let mut first_page = page(0, 50, 500);
        first_page.items[0] = item_with_date(0, "2026-09-01T10:00:00Z");
        songs.absorb(0, first_page, 10_000);

        songs.change(item(0).track.uri, false, item(0).track);
        songs.confirm(&item(0).track.uri, false, true);
        assert_eq!(songs.changes.len(), 1);

        // A refresh starts (generation 2).
        songs.start_refresh(2);
        // Spotify returns item(0) with a newer timestamp (re-liked on another device).
        let mut refreshed_page = page(0, 50, 500);
        refreshed_page.items[0] = item_with_date(0, "2026-10-15T12:00:00Z");
        songs.absorb(0, refreshed_page, 20_000);

        assert!(
            songs.changes.is_empty(),
            "newer server timestamp retires the unlike override"
        );
        let mut view = PagedList::default();
        songs.sync_view(&mut view);
        assert_eq!(view.items[0].track.uri, item(0).track.uri);
    }

    #[test]
    fn lagging_server_with_equal_or_older_timestamp_retains_unlike_override() {
        let mut songs = LikedSongs {
            cache_checked: true,
            ..Default::default()
        };
        songs.start_refresh(1);
        let mut first_page = page(0, 50, 500);
        first_page.items[0] = item_with_date(0, "2026-09-01T10:00:00Z");
        songs.absorb(0, first_page, 10_000);

        songs.change(item(0).track.uri, false, item(0).track);
        songs.confirm(&item(0).track.uri, false, true);

        // Spotify lags on DELETE and returns the same timestamp.
        songs.start_refresh(2);
        let mut lagging_page = page(0, 50, 500);
        lagging_page.items[0] = item_with_date(0, "2026-09-01T10:00:00Z");
        songs.absorb(0, lagging_page, 20_000);

        assert_eq!(
            songs.changes.len(),
            1,
            "equal timestamp preserves the override against server lag"
        );
        let mut view = PagedList::default();
        songs.sync_view(&mut view);
        assert!(
            !view.items.iter().any(|x| x.track.uri == item(0).track.uri),
            "unliked track remains suppressed in the view"
        );
    }

    #[test]
    fn missing_or_invalid_timestamps_retain_unlike_override() {
        let mut songs = LikedSongs {
            cache_checked: true,
            ..Default::default()
        };
        songs.start_refresh(1);
        let mut first_page = page(0, 50, 500);
        first_page.items[0] = item_with_date(0, "2026-09-01T10:00:00Z");
        songs.absorb(0, first_page, 10_000);

        songs.change(item(0).track.uri, false, item(0).track);
        songs.confirm(&item(0).track.uri, false, true);

        // Server returns track with invalid timestamp string.
        songs.start_refresh(2);
        let mut invalid_page = page(0, 50, 500);
        invalid_page.items[0].added_at = Some("not-a-valid-date".into());
        songs.absorb(0, invalid_page, 20_000);
        assert_eq!(songs.changes.len(), 1, "invalid timestamp retains override");

        // Server returns track with missing timestamp.
        songs.start_refresh(3);
        let mut missing_page = page(0, 50, 500);
        missing_page.items[0].added_at = None;
        songs.absorb(0, missing_page, 20_000);
        assert_eq!(songs.changes.len(), 1, "missing timestamp retains override");
    }

    #[test]
    fn partial_library_absent_track_retired_when_newer_than_oldest_loaded() {
        let mut songs = LikedSongs {
            cache_checked: true,
            ..Default::default()
        };
        songs.start_refresh(1);
        let mut first_page = page(0, 50, 500);
        first_page.items[0] = item_with_date(0, "2026-08-01T00:00:00Z");
        first_page.items[49] = item_with_date(49, "2026-05-01T00:00:00Z");
        songs.absorb(0, first_page, 10_000);

        songs.change(item(0).track.uri, false, item(0).track);
        songs.confirm(&item(0).track.uri, false, true);

        // Refresh completes and the 50 items do not contain item(0).
        // Since item(0) was 2026-08-01 and the last item is 2026-05-01,
        // it cannot be on later pages.
        songs.start_refresh(2);
        let mut next_page = page(0, 50, 500);
        for (i, it) in next_page.items.iter_mut().enumerate() {
            it.added_at = Some(format!("2026-07-{:02}T00:00:00Z", 29 - (i % 28)));
        }
        next_page.items[0] = item_with_date(999, "2026-07-30T00:00:00Z");
        next_page.items[49] = item_with_date(49, "2026-05-01T00:00:00Z");
        songs.absorb(0, next_page, 20_000);

        assert!(
            songs.changes.is_empty(),
            "deletion confirmed because track is absent from range newer than oldest loaded"
        );
    }

    #[test]
    fn partial_library_absent_track_retained_on_boundary_or_older() {
        let mut songs = LikedSongs {
            cache_checked: true,
            ..Default::default()
        };
        songs.start_refresh(1);
        let mut first_page = page(0, 50, 500);
        first_page.items[0] = item_with_date(0, "2026-05-01T00:00:00Z");
        first_page.items[49] = item_with_date(49, "2026-05-01T00:00:00Z");
        songs.absorb(0, first_page, 10_000);

        songs.change(item(0).track.uri, false, item(0).track);
        songs.confirm(&item(0).track.uri, false, true);

        // Refresh completes without item(0), but oldest is equal (boundary tie) or newer.
        songs.start_refresh(2);
        let mut next_page = page(0, 50, 500);
        for it in next_page.items.iter_mut() {
            it.added_at = Some("2026-05-01T00:00:00Z".into());
        }
        next_page.items[0] = item_with_date(999, "2026-05-01T00:00:00Z");
        songs.absorb(0, next_page, 20_000);

        assert_eq!(
            songs.changes.len(),
            1,
            "boundary tie must preserve override because item may be on next page"
        );
    }

    #[test]
    fn generation_safety_unconfirmed_and_concurrent_writes_preserved() {
        let mut songs = LikedSongs {
            cache_checked: true,
            ..Default::default()
        };
        songs.start_refresh(1);
        songs.absorb(0, page(0, 50, 500), 10_000);

        // Change 1: created during refresh generation 2, unconfirmed.
        songs.start_refresh(2);
        songs.change(item(10).track.uri, false, item(10).track);

        // Change 2: confirmed during generation 2 (confirmed_generation == 2).
        songs.change(item(20).track.uri, false, item(20).track);
        songs.confirm(&item(20).track.uri, false, true);

        let mut next_page = page(0, 50, 500);
        next_page.items.remove(10);
        next_page.items.remove(19);
        songs.absorb(0, next_page, 20_000);

        assert_eq!(
            songs.changes.len(),
            2,
            "both unconfirmed and concurrently confirmed changes are preserved"
        );
    }

    #[test]
    fn unloaded_track_unlike_with_placeholder_timestamp_is_not_retired_by_prefix() {
        let mut songs = LikedSongs {
            cache_checked: true,
            ..Default::default()
        };
        songs.start_refresh(1);
        let mut first_page = page(0, 50, 500);
        first_page.items[0] = item_with_date(0, "2026-08-01T00:00:00Z");
        first_page.items[49] = item_with_date(49, "2026-05-01T00:00:00Z");
        songs.absorb(0, first_page, 10_000);

        // Track 999 is unliked when not in server.items (placeholder timestamp).
        songs.change(item(999).track.uri, false, item(999).track);
        songs.confirm(&item(999).track.uri, false, true);

        // Refresh completes for page 0 without track 999.
        songs.start_refresh(2);
        let mut next_page = page(0, 50, 500);
        next_page.items[0] = item_with_date(0, "2026-08-01T00:00:00Z");
        next_page.items[49] = item_with_date(49, "2026-05-01T00:00:00Z");
        songs.absorb(0, next_page, 20_000);

        assert_eq!(
            songs.changes.len(),
            1,
            "placeholder timestamp must not authorize partial-prefix deletion inference"
        );
    }
}
