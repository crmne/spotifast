//! The artist map behind the Connections page: artists as blobs, joined
//! when Spotify lists one among the other's "Fans also like".
//!
//! That list is Spotify's own ranking of listener overlap. It carries an
//! order and no numbers, so a link's strength comes from the rank alone, and
//! from whether both artists list each other; nothing here counts listeners.
//!
//! This module holds the graph, its layout, and what is still to be read. It
//! neither draws (`ui::artist_map`) nor asks Spotify (`app::artist_map`).

use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};

use egui::{Rect, Vec2, vec2};

use crate::api::models::Artist;

/// The most artists one map shows. Growing past it lets go of the oldest
/// ones nobody opened.
pub const MAX_ARTISTS: usize = 40;
/// The most related-artist reads on their way at once, over every map.
pub const MAX_REQUESTS: usize = 4;
/// Artists around the one the map opens on.
const FIRST_RING: usize = 12;
/// Artists each further one adds.
const BRANCH: usize = 7;
/// Related-artist lists kept in memory for the run.
const MAX_LISTS: usize = 150;
/// Maps kept as they were left, for Back and Forward.
const MAX_MAPS: usize = 4;
/// Failed reads after which the links between shown artists are let be; an
/// artist the listener chooses is still read.
const LINK_FAILURES: usize = 3;
/// How long blobs take to reach their new places.
const GLIDE: Duration = Duration::from_millis(450);

/// Zoom the listener can reach.
pub const ZOOM_RANGE: std::ops::RangeInclusive<f32> = 0.25..=2.5;
/// The least zoom the map picks by itself; past it, it follows the selected
/// artist instead of shrinking until nobody can read the names.
const FOLLOW_ZOOM: f32 = 0.5;
const FIT_ZOOM: f32 = 1.15;

/// Room kept for a name under its blob, at a zoom of one.
const LABEL_HALF_WIDTH: f32 = 54.0;
const LABEL_HEIGHT: f32 = 26.0;
const GAP: f32 = 8.0;

/// Where the listener looks: the point of the map in the middle of the
/// canvas, and how large the map is drawn.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct View {
    pub center: Vec2,
    pub zoom: f32,
}

impl View {
    fn toward(self, to: View, t: f32) -> View {
        View {
            center: self.center + (to.center - self.center) * t,
            zoom: self.zoom + (to.zoom - self.zoom) * t,
        }
    }

    /// Zooms by `factor`, keeping the point `at`, measured from the middle
    /// of the canvas, where it is.
    pub fn zoomed(self, factor: f32, at: Vec2) -> View {
        let zoom = (self.zoom * factor).clamp(*ZOOM_RANGE.start(), *ZOOM_RANGE.end());
        View {
            center: self.center + at / self.zoom - at / zoom,
            zoom,
        }
    }
}

/// What the listener does on the map. `from` is the view on screen, which a
/// moving view starts from.
#[derive(Clone, Debug, PartialEq)]
pub enum MapAction {
    /// Chooses an artist and reads their connections.
    Select { id: String, from: View },
    /// Chooses the artist chosen before this one.
    Previous { from: View },
    /// Looks elsewhere; `None` lets the map frame itself again.
    Look {
        to: Option<View>,
        glide_from: Option<View>,
    },
    /// Holds a blob at a place while it is dragged.
    Move { id: String, to: Vec2 },
    /// Lets go of a dragged blob: it stays, and the others make room.
    Drop { id: String },
}

pub struct Blob {
    pub artist: Artist,
    /// Its own connections were asked for by the listener.
    pub expanded: bool,
    /// Spotify's list for it, strongest first, once read.
    related: Option<Arc<[Artist]>>,
    /// The artist whose connections brought it here.
    parent: Option<String>,
    /// Which growth of the map added it.
    batch: u32,
    /// Put here by the listener, so the layout leaves it.
    held: bool,
    place: Vec2,
    /// Where it was drawn when the blobs last began to move.
    from: Vec2,
    /// Appears with the current movement.
    fresh: bool,
}

impl Blob {
    fn new(artist: Artist, place: Vec2, from: Vec2, batch: u32) -> Self {
        Self {
            artist,
            expanded: false,
            related: None,
            parent: None,
            batch,
            held: false,
            place,
            from,
            fresh: true,
        }
    }
}

/// Two shown artists, by their place in [`Map::blobs`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Link {
    pub a: usize,
    pub b: usize,
    /// Over 0 and up to 1, from how high each lists the other.
    pub strength: f32,
}

pub struct Map {
    root: String,
    selected: String,
    /// Artists chosen before the selected one, the latest last.
    trail: Vec<String>,
    blobs: Vec<Blob>,
    links: Vec<Link>,
    /// Links were found since the blobs were last arranged.
    unarranged: bool,
    batch: u32,
    moved: Option<Instant>,
    view: Option<View>,
    glide: Option<(View, Instant)>,
}

/// What the page can show of a map.
#[derive(Debug, PartialEq)]
pub enum Status<'a> {
    Loading,
    Failed(&'a str),
    /// Spotify lists nobody for the artist.
    Empty,
    Ready,
}

impl Map {
    fn new(root: Artist) -> Self {
        let id = root.id.clone();
        let mut blob = Blob::new(root, Vec2::ZERO, Vec2::ZERO, 0);
        blob.expanded = true;
        Self {
            selected: id.clone(),
            root: id,
            trail: Vec::new(),
            blobs: vec![blob],
            links: Vec::new(),
            unarranged: false,
            batch: 0,
            moved: None,
            view: None,
            glide: None,
        }
    }

    pub fn blobs(&self) -> &[Blob] {
        &self.blobs
    }

    pub fn links(&self) -> &[Link] {
        &self.links
    }

    pub fn index(&self, id: &str) -> Option<usize> {
        self.blobs.iter().position(|blob| blob.artist.id == id)
    }

    /// The artist the listener chose last, the map's own to begin with.
    pub fn selected(&self) -> &Blob {
        self.index(&self.selected)
            .map_or(&self.blobs[0], |index| &self.blobs[index])
    }

    pub fn is_root(&self, index: usize) -> bool {
        self.blobs[index].artist.id == self.root
    }

    pub fn has_previous(&self) -> bool {
        self.trail.iter().any(|id| self.index(id).is_some())
    }

    /// How many shown artists this one is linked to.
    pub fn degree(&self, index: usize) -> usize {
        self.links
            .iter()
            .filter(|link| link.a == index || link.b == index)
            .count()
    }

    pub fn radius(&self, index: usize) -> f32 {
        if self.is_root(index) {
            46.0
        } else if self.blobs[index].expanded {
            38.0
        } else {
            30.0
        }
    }

    /// How far the blobs are on their way, eased, from 0 to 1.
    fn progress(&self, now: Instant) -> f32 {
        self.moved.map_or(1.0, |since| eased(since, now))
    }

    /// Whether anything still moves, so the page needs another frame.
    pub fn moving(&self, now: Instant) -> bool {
        self.progress(now) < 1.0 || self.glide.is_some_and(|(_, since)| eased(since, now) < 1.0)
    }

    /// Where a blob is drawn now, and how much of its full size it has.
    pub fn shown(&self, index: usize, now: Instant) -> (Vec2, f32) {
        let blob = &self.blobs[index];
        let t = self.progress(now);
        (
            blob.from + (blob.place - blob.from) * t,
            if blob.fresh { t } else { 1.0 },
        )
    }

    /// The room a blob and its name take at a zoom of one.
    fn footprint(&self, index: usize, at: Vec2) -> Rect {
        let radius = self.radius(index);
        let half = radius.max(LABEL_HALF_WIDTH);
        Rect::from_min_max(
            (at - vec2(half, radius)).to_pos2(),
            (at + vec2(half, radius + LABEL_HEIGHT)).to_pos2(),
        )
    }

    /// The room every blob takes together.
    fn bounds(&self, now: Instant) -> Rect {
        (0..self.blobs.len())
            .map(|index| self.footprint(index, self.shown(index, now).0))
            .reduce(Rect::union)
            .unwrap_or(Rect::ZERO)
            .expand(16.0)
    }

    /// The view that shows every blob in a canvas of `size`.
    pub fn whole(&self, size: Vec2, now: Instant) -> View {
        let bounds = self.bounds(now);
        let zoom = (size.x / bounds.width())
            .min(size.y / bounds.height())
            .clamp(*ZOOM_RANGE.start(), FIT_ZOOM);
        View {
            center: bounds.center().to_vec2(),
            zoom,
        }
    }

    /// The view the map frames itself with when the listener has not: all of
    /// it while its names stay readable, and the chosen artist after that.
    pub fn framed(&self, size: Vec2, now: Instant) -> View {
        let whole = self.whole(size, now);
        if whole.zoom >= FOLLOW_ZOOM {
            return whole;
        }
        let selected = self.index(&self.selected).unwrap_or(0);
        let at = self.shown(selected, now).0;
        // No further out than the map goes, where there would be nothing.
        let bounds = self.bounds(now);
        let half = size / FOLLOW_ZOOM / 2.0;
        let within = |at: f32, low: f32, high: f32, half: f32| {
            if high - low <= half * 2.0 {
                (low + high) / 2.0
            } else {
                at.clamp(low + half, high - half)
            }
        };
        View {
            center: vec2(
                within(at.x, bounds.left(), bounds.right(), half.x),
                within(at.y, bounds.top(), bounds.bottom(), half.y),
            ),
            zoom: FOLLOW_ZOOM,
        }
    }

    /// Where to look now in a canvas of `size`.
    pub fn view(&self, size: Vec2, now: Instant) -> View {
        let to = self.view.unwrap_or_else(|| self.framed(size, now));
        match self.glide {
            Some((from, since)) => from.toward(to, eased(since, now)),
            None => to,
        }
    }

    /// Starts a movement from where everything is drawn now.
    fn begin_move(&mut self, now: Instant) {
        let shown: Vec<Vec2> = (0..self.blobs.len())
            .map(|index| self.shown(index, now).0)
            .collect();
        for (blob, from) in self.blobs.iter_mut().zip(shown) {
            blob.from = from;
            blob.fresh = false;
        }
        self.moved = Some(now);
    }

    /// Adds the strongest artists of `id`'s list that are not shown yet,
    /// around it.
    fn expand(&mut self, id: &str, now: Instant) {
        let Some(at) = self.index(id) else { return };
        let Some(related) = self.blobs[at].related.clone() else {
            return;
        };
        let first = self.blobs.len() == 1;
        let shown: HashSet<&str> = self
            .blobs
            .iter()
            .map(|blob| blob.artist.id.as_str())
            .collect();
        let mut taken = HashSet::new();
        let new: Vec<(usize, Artist)> = related
            .iter()
            .enumerate()
            .filter(|(_, artist)| {
                !artist.id.is_empty()
                    && !shown.contains(artist.id.as_str())
                    && taken.insert(artist.id.as_str())
            })
            .take(if first { FIRST_RING } else { BRANCH })
            .map(|(rank, artist)| (rank, artist.clone()))
            .collect();
        self.begin_move(now);
        self.make_room(new.len(), id);
        let Some(at) = self.index(id) else { return };
        self.batch += 1;
        let (center, origin) = (self.blobs[at].place, self.blobs[at].from);
        // New ones open away from the map's middle, and all around the
        // artist it began with.
        let outward = if self.is_root(at) || center.length() < 1.0 {
            None
        } else {
            Some(center.angle())
        };
        let count = new.len() as f32;
        for (order, (rank, artist)) in new.into_iter().enumerate() {
            let order = order as f32;
            let angle = match outward {
                None => -std::f32::consts::FRAC_PI_2 + order * std::f32::consts::TAU / count,
                Some(middle) => middle + ((order + 0.5) / count - 0.5) * 3.6,
            };
            let place = center + Vec2::angled(angle) * ideal_length(rank_weight(rank) / 2.0);
            self.blobs.push(Blob {
                parent: Some(id.to_string()),
                ..Blob::new(artist, place, origin, self.batch)
            });
        }
        self.unarranged = true;
    }

    /// Lets go of the oldest artists until `new` more fit, first those whose
    /// connections nobody opened. The map's own, the chosen one and `keep`
    /// stay.
    fn make_room(&mut self, new: usize, keep: &str) {
        while self.blobs.len() + new > MAX_ARTISTS {
            let oldest = self
                .blobs
                .iter()
                .enumerate()
                .filter(|(_, blob)| {
                    let id = blob.artist.id.as_str();
                    id != self.root && id != self.selected && id != keep
                })
                // The weakest of a batch, which came last in it, goes first.
                .min_by_key(|(index, blob)| (blob.expanded, blob.batch, std::cmp::Reverse(*index)))
                .map(|(index, _)| index);
            let Some(oldest) = oldest else { return };
            self.blobs.remove(oldest);
        }
    }

    /// Joins every two shown artists of which one lists the other.
    fn relink(&mut self) {
        let index: HashMap<&str, usize> = self
            .blobs
            .iter()
            .enumerate()
            .map(|(index, blob)| (blob.artist.id.as_str(), index))
            .collect();
        let mut found: HashMap<(usize, usize), f32> = HashMap::new();
        for (from, blob) in self.blobs.iter().enumerate() {
            let mut seen = HashSet::new();
            for (rank, artist) in blob.related.iter().flat_map(|list| list.iter()).enumerate() {
                if let Some(&to) = index.get(artist.id.as_str())
                    && to != from
                    && seen.insert(to)
                {
                    *found.entry((from.min(to), from.max(to))).or_default() +=
                        rank_weight(rank) / 2.0;
                }
            }
        }
        let mut links: Vec<Link> = found
            .into_iter()
            .map(|((a, b), strength)| Link { a, b, strength })
            .collect();
        links.sort_by_key(|link| (link.a, link.b));
        if links != self.links {
            self.links = links;
            self.unarranged = true;
        }
    }

    /// Finds every blob its place: around the artist that brought it, nearer
    /// the stronger the link, by those it is linked to besides, and none over
    /// another. It runs to its end here and always ends the same way, so the
    /// page only has to glide there and then rest.
    fn arrange(&mut self) {
        const STEPS: usize = 240;
        self.unarranged = false;
        let count = self.blobs.len();
        // Similar artists nearly all list each other. Pulling on those links
        // as hard would ball them up beside the artist they belong around.
        let brought = |child: usize, by: usize| {
            self.blobs[child].parent.as_deref() == Some(self.blobs[by].artist.id.as_str())
        };
        let springs: Vec<(Link, f32)> = self
            .links
            .iter()
            .map(|link| {
                let own = brought(link.a, link.b) || brought(link.b, link.a);
                (*link, if own { 0.2 } else { 0.006 * link.strength })
            })
            .collect();
        for step in 0..STEPS {
            let heat = 1.0 - step as f32 / STEPS as f32;
            let mut push = vec![Vec2::ZERO; count];
            for a in 0..count {
                for b in a + 1..count {
                    let apart = apart(self.blobs[a].place - self.blobs[b].place, a, b);
                    // Falls off fast: it spreads neighbours without blowing
                    // the whole map apart.
                    let force = apart * (60_000.0 / apart.length().max(20.0).powi(3));
                    push[a] += force;
                    push[b] -= force;
                }
            }
            for (link, stiffness) in &springs {
                let apart = apart(
                    self.blobs[link.a].place - self.blobs[link.b].place,
                    link.a,
                    link.b,
                );
                let length = apart.length();
                let pull = apart / length * (length - ideal_length(link.strength)) * *stiffness;
                push[link.a] -= pull;
                push[link.b] += pull;
            }
            for (index, push) in push.into_iter().enumerate() {
                let root = self.is_root(index);
                let blob = &mut self.blobs[index];
                if root || blob.held {
                    continue;
                }
                let push = push - blob.place * 0.004;
                // Artists already on the map give way less, so it keeps its
                // shape while it grows.
                let reach = if blob.fresh { 18.0 } else { 5.0 } * heat;
                let length = push.length();
                blob.place += if length > reach {
                    push * (reach / length)
                } else {
                    push
                };
            }
        }
        self.separate();
    }

    /// Moves blobs apart until none covers another or its name.
    fn separate(&mut self) {
        const ROUNDS: usize = 200;
        let count = self.blobs.len();
        // Who gives way: the map's own artist never, one put somewhere by
        // hand only to that.
        let weight = |map: &Map, index: usize| {
            if map.is_root(index) {
                0
            } else if map.blobs[index].held {
                1
            } else {
                2
            }
        };
        for _ in 0..ROUNDS {
            let mut clear = true;
            for a in 0..count {
                for b in a + 1..count {
                    let Some(shift) = self.overlap(a, b) else {
                        continue;
                    };
                    clear = false;
                    let (for_a, for_b) = match weight(self, a).cmp(&weight(self, b)) {
                        std::cmp::Ordering::Less => (0.0, 1.0),
                        std::cmp::Ordering::Equal => (0.5, 0.5),
                        std::cmp::Ordering::Greater => (1.0, 0.0),
                    };
                    self.blobs[a].place += shift * for_a;
                    self.blobs[b].place -= shift * for_b;
                }
            }
            if clear {
                return;
            }
        }
        // Blobs wedged between ones that may not move take the nearest free
        // spot instead.
        let mut order: Vec<usize> = (0..count).collect();
        order.sort_by_key(|&index| weight(self, index));
        for position in 1..count {
            let index = order[position];
            let start = self.blobs[index].place;
            let mut turn = 0.0_f32;
            while order[..position]
                .iter()
                .any(|&other| self.overlap(index, other).is_some())
            {
                turn += 0.5;
                self.blobs[index].place = start + Vec2::angled(turn) * turn * 8.0;
            }
        }
    }

    /// The shift that takes blob `a` off blob `b`, when one covers the other.
    fn overlap(&self, a: usize, b: usize) -> Option<Vec2> {
        let (at_a, at_b) = (self.blobs[a].place, self.blobs[b].place);
        let room_a = self.footprint(a, at_a).expand(GAP / 2.0);
        let room_b = self.footprint(b, at_b).expand(GAP / 2.0);
        let both = room_a.intersect(room_b);
        if both.width() <= 0.01 || both.height() <= 0.01 {
            return None;
        }
        let toward = apart(at_a - at_b, a, b);
        // A hair further, or rounding could leave them touching for ever.
        Some(if both.width() < both.height() {
            vec2((both.width() + 0.1).copysign(toward.x), 0.0)
        } else {
            vec2(0.0, (both.height() + 0.1).copysign(toward.y))
        })
    }
}

/// The way from one blob to another; two in the same spot get one that
/// depends only on which they are.
fn apart(between: Vec2, a: usize, b: usize) -> Vec2 {
    if between.length_sq() > 0.01 {
        between
    } else {
        Vec2::angled((a * 7 + b * 3) as f32)
    }
}

fn eased(since: Instant, now: Instant) -> f32 {
    let t = now.saturating_duration_since(since).as_secs_f32() / GLIDE.as_secs_f32();
    1.0 - (1.0 - t.min(1.0)).powi(3)
}

/// What a place in Spotify's list says: 1 at the top, falling to 0.3 at the
/// twentieth, the last one Spotify usually gives.
fn rank_weight(rank: usize) -> f32 {
    1.0 - 0.7 * (rank as f32 / 19.0).min(1.0)
}

fn ideal_length(strength: f32) -> f32 {
    250.0 - 110.0 * strength
}

struct List {
    artists: Arc<[Artist]>,
    used: u64,
}

/// Every open map, and the related-artist lists read for them this run.
#[derive(Default)]
pub struct ArtistMaps {
    /// The latest first.
    maps: Vec<Map>,
    lists: HashMap<String, List>,
    /// Why a list could not be read, until the listener tries again.
    failed: HashMap<String, String>,
    in_flight: HashSet<String>,
    uses: u64,
}

impl ArtistMaps {
    pub fn map(&self, root: &str) -> Option<&Map> {
        self.maps.iter().find(|map| map.root == root)
    }

    fn map_mut(&mut self, root: &str) -> Option<&mut Map> {
        self.maps.iter_mut().find(|map| map.root == root)
    }

    /// Opens the map around an artist, as it was left if it is still here.
    pub fn open(&mut self, artist: Artist) {
        let at = self.maps.iter().position(|map| map.root == artist.id);
        let mut map = at.map_or_else(|| Map::new(artist.clone()), |at| self.maps.remove(at));
        if map.blobs[0].artist.name.is_empty() {
            map.blobs[0].artist = artist;
        }
        self.maps.insert(0, map);
        self.maps.truncate(MAX_MAPS);
    }

    /// Takes the answer to a read. It is kept for whichever map wants it;
    /// only [`Self::sync`] changes a map, and only the one on screen, so an
    /// answer for a map the listener left moves nothing.
    pub fn answer(&mut self, id: &str, result: Result<Vec<Artist>, String>) {
        let asked = self.in_flight.remove(id);
        match result {
            Ok(artists) => self.remember(id, artists),
            Err(error) if asked => {
                self.failed.insert(id.to_string(), error);
            }
            // The artist page's own read, which that page reports.
            Err(_) => {}
        }
    }

    fn remember(&mut self, id: &str, artists: Vec<Artist>) {
        self.failed.remove(id);
        self.uses += 1;
        self.lists.insert(
            id.to_string(),
            List {
                artists: artists.into(),
                used: self.uses,
            },
        );
        while self.lists.len() > MAX_LISTS {
            let oldest = self
                .lists
                .iter()
                .min_by_key(|(_, list)| list.used)
                .map(|(id, _)| id.clone());
            let Some(oldest) = oldest else { break };
            self.lists.remove(&oldest);
        }
    }

    /// Brings the map on screen up to date with what is known, and answers
    /// which artists' lists to ask for next. `links` allows the reads that
    /// only find links between shown artists.
    pub fn sync(&mut self, root: &str, links: bool, now: Instant) -> Vec<String> {
        let Some(at) = self.maps.iter().position(|map| map.root == root) else {
            return Vec::new();
        };
        let map = &mut self.maps[at];
        let mut opened = Vec::new();
        for blob in &mut map.blobs {
            if blob.related.is_none()
                && let Some(list) = self.lists.get_mut(&blob.artist.id)
            {
                self.uses += 1;
                list.used = self.uses;
                blob.related = Some(Arc::clone(&list.artists));
                if blob.expanded {
                    opened.push(blob.artist.id.clone());
                }
            }
        }
        for id in opened {
            map.expand(&id, now);
        }
        // Lists already here serve the artists just added.
        for blob in &mut map.blobs {
            if blob.related.is_none()
                && let Some(list) = self.lists.get(&blob.artist.id)
            {
                blob.related = Some(Arc::clone(&list.artists));
            }
        }
        map.relink();

        let links = links && self.failed.len() < LINK_FAILURES;
        let unread = |expanded: bool| {
            map.blobs
                .iter()
                .filter(move |blob| blob.related.is_none() && blob.expanded == expanded)
                .map(|blob| &blob.artist.id)
                .filter(|id| !self.failed.contains_key(*id))
        };
        let wanted: Vec<String> = unread(true)
            .chain(unread(false).filter(|_| links))
            .filter(|id| !self.in_flight.contains(*id))
            .take(MAX_REQUESTS.saturating_sub(self.in_flight.len()))
            .cloned()
            .collect();
        self.in_flight.extend(wanted.iter().cloned());

        // New artists are arranged at once. Links that trickle in between
        // artists already shown wait for the last of them, so the map moves
        // once rather than with every answer.
        let waiting = map
            .blobs
            .iter()
            .any(|blob| self.in_flight.contains(&blob.artist.id));
        if map.unarranged {
            let grown = map.blobs.iter().any(|blob| blob.fresh) && map.moved == Some(now);
            if grown {
                map.arrange();
                map.unarranged = waiting;
            } else if !waiting {
                map.begin_move(now);
                map.arrange();
            }
        }
        wanted
    }

    /// Forgets failures, so the next [`Self::sync`] asks again.
    pub fn retry(&mut self) {
        self.failed.clear();
    }

    pub fn status(&self, root: &str) -> Status<'_> {
        let Some(map) = self.map(root) else {
            return Status::Loading;
        };
        if map.blobs.len() > 1 {
            return Status::Ready;
        }
        match (&map.blobs[0].related, self.failed.get(root)) {
            (Some(_), _) => Status::Empty,
            (None, Some(error)) => Status::Failed(error),
            (None, None) => Status::Loading,
        }
    }

    /// Whether the connections of an artist the listener chose are on their
    /// way.
    pub fn is_reading(&self, blob: &Blob) -> bool {
        blob.expanded && blob.related.is_none() && !self.failed.contains_key(&blob.artist.id)
    }

    /// Why the connections of an artist the listener chose are missing.
    pub fn failure(&self, blob: &Blob) -> Option<&str> {
        (blob.expanded && blob.related.is_none())
            .then(|| self.failed.get(&blob.artist.id).map(String::as_str))
            .flatten()
    }

    /// Applies what the listener did on the map around `root`.
    pub fn act(&mut self, root: &str, action: MapAction, now: Instant) {
        if let MapAction::Select { id, .. } = &action {
            // Choosing an artist again is a try again.
            self.failed.remove(id);
        }
        let Some(map) = self.map_mut(root) else {
            return;
        };
        match action {
            MapAction::Select { id, from } => {
                let Some(at) = map.index(&id) else { return };
                if map.selected != id {
                    let left = std::mem::replace(&mut map.selected, id);
                    map.trail.push(left);
                }
                map.look_at(at, from, now);
                let blob = &mut map.blobs[at];
                if !blob.expanded {
                    blob.expanded = true;
                    if blob.related.is_some() {
                        let id = blob.artist.id.clone();
                        map.expand(&id, now);
                    }
                }
            }
            MapAction::Previous { from } => {
                while let Some(id) = map.trail.pop() {
                    if let Some(at) = map.index(&id) {
                        map.selected = id;
                        map.look_at(at, from, now);
                        break;
                    }
                }
            }
            MapAction::Look { to, glide_from } => {
                map.view = to;
                map.glide = glide_from.map(|from| (from, now));
            }
            MapAction::Move { id, to } => {
                if let Some(at) = map.index(&id) {
                    // The others finish where they were going.
                    if map.moved.is_some_and(|since| eased(since, now) >= 1.0) {
                        map.moved = None;
                    }
                    let blob = &mut map.blobs[at];
                    blob.place = to;
                    blob.from = to;
                    blob.held = true;
                }
            }
            MapAction::Drop { id } => {
                if map.index(&id).is_some() {
                    map.begin_move(now);
                    map.separate();
                }
            }
        }
    }
}

impl Map {
    /// Follows a newly chosen artist from the view on screen.
    fn look_at(&mut self, at: usize, from: View, now: Instant) {
        if let Some(view) = &mut self.view {
            view.center = self.blobs[at].place;
        }
        self.glide = Some((from, now));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn artist(id: &str) -> Artist {
        Artist {
            id: id.into(),
            name: id.to_uppercase(),
            uri: format!("spotify:artist:{id}"),
            ..Artist::default()
        }
    }

    fn list(ids: &[&str]) -> Vec<Artist> {
        ids.iter().map(|id| artist(id)).collect()
    }

    fn numbered(prefix: &str, count: usize) -> Vec<Artist> {
        (0..count)
            .map(|index| artist(&format!("{prefix}{index}")))
            .collect()
    }

    const FROM: View = View {
        center: Vec2::ZERO,
        zoom: 1.0,
    };

    fn select(id: &str) -> MapAction {
        MapAction::Select {
            id: id.into(),
            from: FROM,
        }
    }

    fn link<'a>(map: &'a Map, a: &str, b: &str) -> Option<&'a Link> {
        let (a, b) = (map.index(a)?, map.index(b)?);
        map.links
            .iter()
            .find(|link| (link.a, link.b) == (a.min(b), a.max(b)))
    }

    fn assert_nothing_covered(map: &Map) {
        for a in 0..map.blobs.len() {
            for b in a + 1..map.blobs.len() {
                let (room_a, room_b) = (
                    map.footprint(a, map.blobs[a].place),
                    map.footprint(b, map.blobs[b].place),
                );
                assert!(
                    !room_a.shrink(0.5).intersects(room_b.shrink(0.5)),
                    "{} at {room_a:?} covers {} at {room_b:?}",
                    map.blobs[a].artist.id,
                    map.blobs[b].artist.id
                );
            }
        }
    }

    #[test]
    fn a_map_opens_with_the_strongest_artists_and_no_strangers() {
        let mut maps = ArtistMaps::default();
        let now = Instant::now();
        maps.open(artist("a"));
        assert_eq!(maps.status("a"), Status::Loading);
        assert_eq!(maps.sync("a", true, now), ["a"]);
        // Asked once, however often the page is drawn meanwhile.
        assert!(maps.sync("a", true, now).is_empty());

        let mut related = numbered("b", 20);
        // Spotify naming an artist twice, or the artist itself, adds nobody.
        related.insert(1, artist("b0"));
        related.insert(0, artist("a"));
        maps.answer("a", Ok(related));
        maps.sync("a", false, now);
        assert_eq!(maps.status("a"), Status::Ready);
        let map = maps.map("a").unwrap();
        let shown: Vec<_> = map.blobs.iter().map(|b| b.artist.id.clone()).collect();
        let mut expected = vec!["a".to_string()];
        expected.extend((0..FIRST_RING).map(|index| format!("b{index}")));
        assert_eq!(shown, expected);
        assert_eq!(map.links.len(), FIRST_RING);
        assert_nothing_covered(map);
    }

    #[test]
    fn links_follow_rank_and_grow_when_both_list_each_other() {
        let mut maps = ArtistMaps::default();
        let now = Instant::now();
        maps.open(artist("a"));
        maps.answer("a", Ok(list(&["b", "c", "d"])));
        maps.sync("a", true, now);
        let one_way = link(maps.map("a").unwrap(), "a", "b").unwrap().strength;
        assert!(one_way > link(maps.map("a").unwrap(), "a", "c").unwrap().strength);
        assert!(link(maps.map("a").unwrap(), "b", "c").is_none());

        maps.answer("b", Ok(list(&["a", "c", "stranger"])));
        maps.sync("a", true, now);
        let map = maps.map("a").unwrap();
        assert!(link(map, "a", "b").unwrap().strength > one_way);
        assert!((link(map, "a", "b").unwrap().strength - 1.0).abs() < 0.001);
        // Two shown artists are joined though neither is the map's own.
        assert!(link(map, "b", "c").is_some());
        // Reading links never adds an artist nobody asked for.
        assert!(map.index("stranger").is_none());
    }

    #[test]
    fn choosing_an_artist_opens_their_connections_and_previous_goes_back() {
        let mut maps = ArtistMaps::default();
        let now = Instant::now();
        maps.open(artist("a"));
        maps.answer("a", Ok(list(&["b", "c"])));
        maps.sync("a", false, now);
        assert!(!maps.map("a").unwrap().has_previous());

        maps.act("a", select("b"), now);
        let map = maps.map("a").unwrap();
        assert_eq!(map.selected().artist.id, "b");
        assert!(maps.is_reading(map.selected()));
        assert_eq!(maps.sync("a", false, now), ["b"]);
        maps.answer("b", Ok(list(&["c", "d", "e"])));
        maps.sync("a", false, now);
        let map = maps.map("a").unwrap();
        assert!(map.index("d").is_some() && map.index("e").is_some());
        assert_eq!(map.blobs.len(), 5, "c was shown already");
        assert!(!maps.is_reading(map.selected()));
        assert_nothing_covered(map);

        // One whose list is known already opens without another read.
        maps.act("a", select("a"), now);
        assert!(maps.sync("a", false, now).is_empty());
        maps.act("a", MapAction::Previous { from: FROM }, now);
        assert_eq!(maps.map("a").unwrap().selected().artist.id, "b");
        maps.act("a", MapAction::Previous { from: FROM }, now);
        let map = maps.map("a").unwrap();
        assert_eq!(map.selected().artist.id, "a");
        assert!(!map.has_previous());
    }

    #[test]
    fn a_late_answer_leaves_every_map_but_the_one_on_screen_alone() {
        let mut maps = ArtistMaps::default();
        let now = Instant::now();
        maps.open(artist("a"));
        maps.answer("a", Ok(list(&["b"])));
        maps.sync("a", false, now);
        maps.act("a", select("b"), now);
        assert_eq!(maps.sync("a", false, now), ["b"]);

        // The listener leaves for another map before the answer arrives.
        maps.open(artist("z"));
        assert_eq!(maps.sync("z", false, now), ["z"]);
        maps.answer("b", Ok(list(&["c"])));
        maps.sync("z", false, now);
        assert_eq!(maps.map("z").unwrap().blobs.len(), 1);
        assert_eq!(maps.map("a").unwrap().blobs.len(), 2);

        // Back there, the answer is used and not asked for again.
        maps.open(artist("a"));
        assert!(maps.sync("a", false, now).is_empty());
        assert!(maps.map("a").unwrap().index("c").is_some());
    }

    #[test]
    fn reads_are_capped_and_links_wait_for_the_chosen_artist() {
        let mut maps = ArtistMaps::default();
        let now = Instant::now();
        maps.open(artist("a"));
        maps.answer("a", Ok(numbered("b", 20)));
        // Without the session only what the listener opened is read.
        assert!(maps.sync("a", false, now).is_empty());
        let mut asked = maps.sync("a", true, now);
        assert_eq!(asked.len(), MAX_REQUESTS);
        assert!(maps.sync("a", true, now).is_empty());

        // The next free slot goes to the artist just chosen.
        maps.act("a", select("b11"), now);
        maps.answer(&asked.remove(0), Ok(Vec::new()));
        assert_eq!(maps.sync("a", true, now), ["b11"]);
        let mut reads = MAX_REQUESTS + 1;
        asked.push("b11".into());
        while let Some(id) = asked.pop() {
            maps.answer(&id, Ok(Vec::new()));
            let more = maps.sync("a", true, now);
            reads += more.len();
            asked.extend(more);
            assert!(maps.in_flight.len() <= MAX_REQUESTS);
        }
        assert_eq!(reads, FIRST_RING, "each shown artist once");
    }

    #[test]
    fn failures_are_shown_stop_the_extra_reads_and_can_be_retried() {
        let mut maps = ArtistMaps::default();
        let now = Instant::now();
        maps.open(artist("a"));
        maps.sync("a", true, now);
        maps.answer("a", Err("offline".into()));
        assert!(maps.sync("a", true, now).is_empty());
        assert_eq!(maps.status("a"), Status::Failed("offline"));
        maps.retry();
        assert_eq!(maps.status("a"), Status::Loading);
        assert_eq!(maps.sync("a", true, now), ["a"]);

        maps.answer("a", Ok(numbered("b", 12)));
        for id in maps.sync("a", true, now) {
            maps.answer(&id, Err("no".into()));
        }
        assert!(
            maps.sync("a", true, now).is_empty(),
            "a source that keeps failing is let be"
        );
        // An artist the listener chooses is read all the same.
        maps.act("a", select("b0"), now);
        assert_eq!(maps.sync("a", true, now), ["b0"]);
        maps.answer("b0", Err("still no".into()));
        maps.sync("a", true, now);
        let map = maps.map("a").unwrap();
        assert_eq!(maps.failure(map.selected()), Some("still no"));

        // Another page's failed read is not this map's.
        maps.answer("elsewhere", Err("no".into()));
        assert!(!maps.failed.contains_key("elsewhere"));
    }

    #[test]
    fn an_artist_without_similar_ones_is_empty_not_loading() {
        let mut maps = ArtistMaps::default();
        maps.open(artist("a"));
        maps.answer("a", Ok(Vec::new()));
        maps.sync("a", true, Instant::now());
        assert_eq!(maps.status("a"), Status::Empty);
    }

    #[test]
    fn a_map_stays_small_and_keeps_its_root_and_the_chosen_artist() {
        let mut maps = ArtistMaps::default();
        let now = Instant::now();
        maps.open(artist("r"));
        maps.answer("r", Ok(numbered("r", 20)));
        maps.sync("r", false, now);
        let mut chosen = "r0".to_string();
        for step in 0..12 {
            maps.act("r", select(&chosen), now);
            maps.answer(&chosen, Ok(numbered(&format!("s{step}x"), 20)));
            maps.sync("r", false, now);
            let map = maps.map("r").unwrap();
            assert!(map.blobs.len() <= MAX_ARTISTS);
            assert!(map.index("r").is_some());
            assert_eq!(map.selected().artist.id, chosen);
            assert!(map.degree(map.index(&chosen).unwrap()) >= BRANCH);
            assert_nothing_covered(map);
            chosen = format!("s{step}x0");
        }
        assert_eq!(maps.map("r").unwrap().blobs.len(), MAX_ARTISTS);
    }

    #[test]
    fn the_layout_repeats_itself_and_comes_to_rest() {
        let now = Instant::now();
        let build = || {
            let mut maps = ArtistMaps::default();
            maps.open(artist("a"));
            maps.answer("a", Ok(numbered("b", 12)));
            maps.answer("b0", Ok(list(&["b1", "b2", "a", "c", "d"])));
            maps.sync("a", false, now);
            maps
        };
        let (one, two) = (build(), build());
        let places = |maps: &ArtistMaps| {
            let map = maps.map("a").unwrap();
            map.blobs.iter().map(|blob| blob.place).collect::<Vec<_>>()
        };
        assert_eq!(places(&one), places(&two));

        let map = one.map("a").unwrap();
        assert!(map.moving(now + GLIDE / 2));
        assert!(!map.moving(now + GLIDE), "it asks for no frame at rest");
        assert_eq!(map.shown(1, now + GLIDE), (map.blobs[1].place, 1.0));
        // New blobs grow out of the artist they belong to.
        assert_eq!(map.shown(1, now), (Vec2::ZERO, 0.0));
    }

    #[test]
    fn trickling_links_move_the_map_once() {
        let mut maps = ArtistMaps::default();
        let start = Instant::now();
        maps.open(artist("a"));
        maps.answer("a", Ok(list(&["b", "c", "d"])));
        let mut asked = maps.sync("a", true, start);
        assert_eq!(asked.len(), 3);
        let later = start + GLIDE * 2;
        while asked.len() > 1 {
            maps.answer(&asked.remove(0), Ok(list(&["c", "d", "b"])));
            maps.sync("a", true, later);
            assert!(!maps.map("a").unwrap().moving(later));
        }
        maps.answer(&asked.remove(0), Ok(list(&["b"])));
        maps.sync("a", true, later);
        assert!(maps.map("a").unwrap().moving(later));
        assert!(!maps.map("a").unwrap().moving(later + GLIDE));
    }

    #[test]
    fn a_dragged_blob_stays_put_and_the_others_make_room() {
        let mut maps = ArtistMaps::default();
        let now = Instant::now();
        maps.open(artist("a"));
        maps.answer("a", Ok(numbered("b", 12)));
        maps.sync("a", false, now);
        let map = maps.map("a").unwrap();
        let onto = map.blobs[map.index("b5").unwrap()].place;
        let later = now + GLIDE;
        maps.act(
            "a",
            MapAction::Move {
                id: "b0".into(),
                to: onto,
            },
            later,
        );
        let map = maps.map("a").unwrap();
        assert_eq!(map.shown(map.index("b0").unwrap(), later).0, onto);
        assert!(!map.moving(later));
        maps.act("a", MapAction::Drop { id: "b0".into() }, later);
        let map = maps.map("a").unwrap();
        assert_eq!(map.blobs[map.index("b0").unwrap()].place, onto);
        assert_nothing_covered(map);

        // On top of the map's own artist it gives way itself.
        maps.act(
            "a",
            MapAction::Move {
                id: "b0".into(),
                to: Vec2::ZERO,
            },
            later,
        );
        maps.act("a", MapAction::Drop { id: "b0".into() }, later);
        let map = maps.map("a").unwrap();
        assert_eq!(map.blobs[0].place, Vec2::ZERO);
        assert_nothing_covered(map);
    }

    #[test]
    fn blobs_wedged_between_held_ones_still_find_room() {
        let mut maps = ArtistMaps::default();
        let now = Instant::now();
        maps.open(artist("a"));
        maps.answer("a", Ok(numbered("b", 12)));
        maps.sync("a", false, now);
        for index in 0..12 {
            maps.act(
                "a",
                MapAction::Move {
                    id: format!("b{index}"),
                    to: vec2(index as f32, 1.0),
                },
                now,
            );
        }
        maps.act("a", MapAction::Drop { id: "b0".into() }, now);
        assert_nothing_covered(maps.map("a").unwrap());
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer() {
        let view = View {
            center: vec2(40.0, -10.0),
            zoom: 0.8,
        };
        let at = vec2(120.0, 70.0);
        let zoomed = view.zoomed(1.5, at);
        let point = |view: View| view.center + at / view.zoom;
        assert!((point(view) - point(zoomed)).length() < 0.01);
        assert_eq!(view.zoomed(100.0, at).zoom, *ZOOM_RANGE.end());
        assert_eq!(view.zoomed(0.001, at).zoom, *ZOOM_RANGE.start());
    }

    #[test]
    fn the_map_frames_itself_and_follows_the_chosen_artist_when_large() {
        let mut maps = ArtistMaps::default();
        let now = Instant::now();
        maps.open(artist("a"));
        maps.answer("a", Ok(numbered("b", 12)));
        maps.sync("a", false, now);
        let rest = now + GLIDE;
        let map = maps.map("a").unwrap();
        let size = vec2(900.0, 640.0);
        let view = map.view(size, rest);
        for index in 0..map.blobs.len() {
            let at = (map.blobs[index].place - view.center) * view.zoom;
            assert!(at.x.abs() < size.x / 2.0 && at.y.abs() < size.y / 2.0);
        }
        // Too small for all of it: names stay readable, the artist in sight
        // and none of the canvas past the map's edge.
        let size_small = vec2(200.0, 160.0);
        let small = map.view(size_small, rest);
        assert_eq!(small.zoom, FOLLOW_ZOOM);
        assert_eq!(small.center, Vec2::ZERO);
        let outermost = (1..map.blobs.len())
            .max_by(|a, b| map.blobs[*a].place.x.total_cmp(&map.blobs[*b].place.x))
            .unwrap();
        let edge = map.bounds(rest).right();
        let id = map.blobs[outermost].artist.id.clone();
        maps.act("a", select(&id), rest);
        let view_small = maps.map("a").unwrap().framed(size_small, rest);
        assert!(view_small.center.x + size_small.x / view_small.zoom / 2.0 <= edge + 0.01);
        maps.act("a", MapAction::Previous { from: FROM }, rest);
        let rest = rest + GLIDE;
        // The listener's own view wins until they let go of it.
        let mine = View {
            center: vec2(5.0, 5.0),
            zoom: 2.0,
        };
        let look = |to| MapAction::Look {
            to,
            glide_from: None,
        };
        maps.act("a", look(Some(mine)), rest);
        assert_eq!(maps.map("a").unwrap().view(size, rest), mine);
        maps.act("a", look(None), rest);
        assert_eq!(maps.map("a").unwrap().view(size, rest), view);
    }

    #[test]
    fn memory_stays_bounded() {
        let mut maps = ArtistMaps::default();
        for index in 0..MAX_LISTS + 30 {
            maps.answer(&format!("x{index}"), Ok(list(&["y"])));
        }
        assert_eq!(maps.lists.len(), MAX_LISTS);
        assert!(!maps.lists.contains_key("x0"));
        for index in 0..MAX_MAPS + 3 {
            maps.open(artist(&format!("m{index}")));
        }
        assert_eq!(maps.maps.len(), MAX_MAPS);
        assert!(maps.map("m0").is_none());
    }
}
