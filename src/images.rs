//! Album art: fetched once, kept on disk, and drawn from a copy scaled to
//! the pixels each cover covers. A local file's cover is read from the file
//! itself (see [`crate::local_tags`]).

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use egui::load::{
    Bytes, BytesLoadResult, BytesLoader, BytesPoll, ImageLoadResult, ImageLoader, ImagePoll,
    LoadError, SizeHint,
};
use sha1::{Digest, Sha1};

use crate::http::Http;

/// Maximum artwork bytes held in memory.
///
/// Time-based eviction does not work here: after creating a texture, egui no
/// longer requests its source bytes. Visible images were therefore evicted and
/// reloaded every two and a half minutes (#129).
///
/// Size-based eviction keeps visible images stable.
///
/// It counts the textures of painted covers, which are on the GPU, and the
/// encoded bytes of covers still waiting to be painted. A card's cover is
/// scaled to the 192 or so pixels it covers and holds about 200 KB, so a page
/// of cards stays well inside it.
const HELD_BYTES: usize = 64 * 1024 * 1024;
const MAX_ART_BYTES: usize = 8 * 1024 * 1024;

/// How long another copy of the same artwork goes on being painted without
/// a copy of a cover before that copy is let go: a panel being resized leaves
/// a copy behind at each step. It is measured from the artwork's latest
/// paint, not the clock, so copies painted together stay together however
/// long the window then sits idle.
const SUPERSEDED: Duration = Duration::from_secs(5);

/// How covers are sampled. Each is scaled to the pixels it covers before it
/// reaches the GPU, but sizes come in steps and a cover can be drawn smaller
/// for a moment, from a larger copy standing in while its own is made; a
/// plain linear filter then skips texels, so edges stair-step and fine detail
/// turns to grain. Mipmaps let the GPU read a prefiltered level instead.
/// Every painter of a cover must use these same options: egui keys its
/// textures by URI and options, so a second set would upload the cover twice.
pub const COVER_TEXTURE: egui::TextureOptions =
    egui::TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));

/// A cover's GPU texture, RGBA, with its mipmap chain adding a third of the
/// base level. Once the texture exists the decoded image is let go (see
/// [`forget_decoded`]), so this is all a painted cover holds.
fn texture_bytes(width: usize, height: usize) -> usize {
    width
        .saturating_mul(height)
        .saturating_mul(4)
        .saturating_mul(4)
        / 3
}

/// The side, in pixels, of the copy of a cover drawn `pixels` wide: the next
/// step of 32 up, so a panel being resized makes a few copies rather than one
/// per pixel.
pub fn cover_pixels(pixels: f32) -> u32 {
    let pixels = pixels.ceil().max(1.0) as u32;
    pixels.div_ceil(32) * 32
}

/// The URI of `url`'s artwork scaled to `pixels` on its longer side. The
/// suffix is a URL fragment, so it never reaches the server; [`CoverScaler`]
/// answers for it.
pub fn scaled_uri(url: &str, pixels: u32) -> String {
    format!("{url}{SCALED}{pixels}")
}

const SCALED: &str = "#spotifast-px=";

/// The artwork URL and pixel size in a [`scaled_uri`].
fn parse_scaled(uri: &str) -> Option<(&str, u32)> {
    let (url, pixels) = uri.rsplit_once(SCALED)?;
    let pixels = pixels.parse().ok().filter(|pixels| *pixels > 0)?;
    is_art(url).then_some((url, pixels))
}

/// Lets go of the decoded copy of `url` that egui's image loaders keep in
/// system memory after its texture is on the GPU. egui keeps the texture,
/// and asks for the image again only if it needs another texture of it;
/// the bytes then come back from the disk cache, off the UI thread.
///
/// Only the image loaders forget: egui's own `reduce_texture_memory` would
/// also forget the bytes loader's entry, and with it the size the artwork
/// budget evicts by, leaving the texture held for good.
pub fn forget_decoded(ctx: &egui::Context, url: &str) {
    for loader in ctx.loaders().image.lock().iter() {
        loader.forget(url);
    }
}

/// What this loader answers for: artwork fetched over the network, and the
/// cover embedded in a local file. egui offers it every URI, and any other
/// belongs to another loader.
fn is_art(uri: &str) -> bool {
    uri.starts_with("https://")
        || uri.starts_with("http://")
        || uri.starts_with(crate::local_tags::ART_SCHEME)
}

enum Entry {
    Pending,
    Ready {
        bytes: Option<Arc<[u8]>>,
        last_used: Instant,
        /// The source bytes still held.
        retained: usize,
    },
    Failed(String),
}

/// A copy of an artwork on the GPU: the video memory it holds, and when it
/// was last painted.
struct PaintedCopy {
    bytes: usize,
    painted: Instant,
}

struct Inner {
    entries: Mutex<HashMap<String, Entry>>,
    /// The scaled copies of each artwork on the GPU, by artwork URL and
    /// copy URI. Kept apart from `entries`, which drops an artwork's entry
    /// to reload its bytes, so a texture is never forgotten while it is
    /// still held.
    textures: Mutex<HashMap<String, HashMap<String, PaintedCopy>>>,
    /// How many times each artwork has been discarded. A load or cache
    /// write started before a discard sees the count move and leaves memory
    /// and disk alone, so it cannot put the discarded bytes back.
    discards: Mutex<HashMap<String, u64>>,
    http: Http,
    runtime: tokio::runtime::Handle,
    cache_dir: PathBuf,
    /// Local files found to hold no cover, so they are not read again.
    coverless: Mutex<HashSet<String>>,
}

#[derive(Clone)]
pub struct ArtLoader {
    inner: Arc<Inner>,
}

impl ArtLoader {
    pub fn new(http: impl Into<Http>, runtime: tokio::runtime::Handle, cache_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&cache_dir);
        Self {
            inner: Arc::new(Inner {
                entries: Mutex::new(HashMap::new()),
                textures: Mutex::new(HashMap::new()),
                discards: Mutex::new(HashMap::new()),
                http: http.into(),
                runtime,
                cache_dir,
                coverless: Mutex::new(HashSet::new()),
            }),
        }
    }

    /// The image loader that scales this loader's artwork for painting.
    pub fn scaler(&self) -> CoverScaler {
        CoverScaler::new(self.inner.runtime.clone())
    }

    /// Bytes for `url`, from memory, disk, or the network.
    pub async fn fetch(&self, url: &str) -> Result<Arc<[u8]>, String> {
        self.inner.fetch(url).await
    }

    /// Whether `url` names a local file already read and found to hold no
    /// cover, so the placeholder shows without asking again.
    pub fn is_coverless(&self, url: &str) -> bool {
        self.inner
            .coverless
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .contains(url)
    }

    /// Whether artwork has finished loading from disk or the network.
    pub fn is_ready(&self, url: &str) -> bool {
        matches!(
            self.inner
                .entries
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(url),
            Some(Entry::Ready { .. })
        )
    }

    /// Whether artwork has finished loading or failed to, or is not art
    /// this loader fetches, so covers further down the list may be asked for.
    pub fn is_settled(&self, url: &str) -> bool {
        !is_art(url)
            || self.is_coverless(url)
            || matches!(
                self.inner
                    .entries
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get(url),
                Some(Entry::Ready { .. } | Entry::Failed(_))
            )
    }

    /// Marks artwork as visible so size-based eviction keeps it stable.
    pub fn touch(&self, url: &str) {
        if let Some(Entry::Ready { last_used, .. }) = self
            .inner
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(url)
        {
            *last_used = Instant::now();
        }
    }

    /// Evicts failed entries, copies of a cover no longer painted at their
    /// size, and the oldest artwork above the memory limit, with every
    /// scaled copy of it on the GPU.
    pub fn evict(&self, ctx: &egui::Context) {
        let superseded = superseded(
            &mut self
                .inner
                .textures
                .lock()
                .unwrap_or_else(|p| p.into_inner()),
        );
        for uri in superseded {
            ctx.forget_image(&uri);
        }
        let letting_go: Vec<String> = {
            let entries = self.inner.entries.lock().unwrap_or_else(|p| p.into_inner());
            let textures = self
                .inner
                .textures
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let mut failed: Vec<String> = Vec::new();
            let mut held: Vec<(String, Instant, usize)> = Vec::new();
            for (url, entry) in entries.iter() {
                let scaled: usize = textures
                    .get(url)
                    .map_or(0, |copies| copies.values().map(|copy| copy.bytes).sum());
                match entry {
                    // Forget failures so a later request can retry.
                    Entry::Failed(_) => failed.push(url.clone()),
                    Entry::Ready {
                        last_used,
                        retained,
                        ..
                    } => {
                        held.push((url.clone(), *last_used, *retained + scaled));
                    }
                    Entry::Pending => {}
                }
            }
            failed.extend(over_budget(held, HELD_BYTES));
            failed
        };
        for url in letting_go {
            let copies = self
                .inner
                .textures
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&url);
            for uri in copies.into_iter().flat_map(HashMap::into_keys) {
                ctx.forget_image(&uri);
            }
            ctx.forget_image(&url);
            self.forget(&url);
        }
    }

    /// The disk-cache file holding `url`'s artwork, once it has been fetched.
    ///
    /// The cache is written atomically (a `.part` file, then a rename), so a
    /// file that is here at all holds a complete, successful response. The
    /// desktop media controls hand this path to the platform instead of the
    /// remote URL: macOS loads cover art itself, synchronously, inside a
    /// callback that cannot report a failure.
    pub fn cached_file(&self, url: &str) -> Option<PathBuf> {
        let path = self.inner.cache_path(url);
        std::fs::metadata(&path)
            .is_ok_and(|meta| meta.is_file() && meta.len() > 0)
            .then_some(path)
    }

    /// Starts the download for `url` while nothing is drawing it, so the
    /// media controls have a file to hand the platform, and answers whether
    /// this call is what started it.
    ///
    /// Artwork already held, already on its way, or addressed by a scheme
    /// this loader does not answer for is left alone.
    pub fn prefetch(&self, ctx: &egui::Context, url: &str) -> bool {
        if !is_art(url) {
            return false;
        }
        let mut entries = self.inner.entries.lock().unwrap_or_else(|p| p.into_inner());
        if entries.contains_key(url) {
            return false;
        }
        entries.insert(url.to_string(), Entry::Pending);
        drop(entries);
        self.inner.start(ctx, url.to_string());
        true
    }

    /// Forgets `url`'s artwork in memory and on disk, so the next request
    /// downloads it again: for bytes that turned out not to decode. An entry
    /// whose bytes are already gone, its copies on the GPU, stays, so the
    /// copies are still counted against the budget.
    pub fn discard(&self, url: &str) {
        let mut discards = self
            .inner
            .discards
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        *discards.entry(url.to_string()).or_default() += 1;
        let mut entries = self.inner.entries.lock().unwrap_or_else(|p| p.into_inner());
        if !matches!(entries.get(url), Some(Entry::Ready { bytes: None, .. })) {
            entries.remove(url);
        }
        drop(entries);
        let _ = std::fs::remove_file(self.inner.cache_path(url));
    }

    /// The colours of `url`'s cover, as [`art_palette`] reads them. Bytes
    /// that do not decode are discarded first, so the next read downloads
    /// the cover again rather than reading the same bytes.
    pub async fn palette(&self, url: &str) -> Result<Vec<[u8; 3]>, String> {
        let bytes = self.fetch(url).await?;
        let (art, url) = (self.clone(), url.to_string());
        tokio::task::spawn_blocking(move || {
            let palette = art_palette(&bytes);
            if palette.is_err() {
                art.discard(&url);
            }
            palette
        })
        .await
        .unwrap_or_else(|error| Err(error.to_string()))
    }

    /// Drops the held source bytes once egui has made a texture. The disk
    /// cache remains for later reloads. Answers whether any bytes were still
    /// held, which is true once per load: the frame the texture first
    /// appeared.
    pub fn release_bytes(&self, url: &str) -> bool {
        self.inner.drop_bytes(url)
    }

    /// Records that the copy at `uri` of `url`'s artwork was painted, and
    /// answers whether this is the first time: the frame egui made its
    /// texture, and its decoded copy can be let go of. Covers are painted
    /// every frame, so a copy already known costs no allocation.
    pub fn note_texture(&self, url: &str, uri: &str, width: usize, height: usize) -> bool {
        let now = Instant::now();
        let mut textures = self
            .inner
            .textures
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if let Some(copy) = textures.get_mut(url).and_then(|copies| copies.get_mut(uri)) {
            copy.painted = now;
            return false;
        }
        textures.entry(url.to_string()).or_default().insert(
            uri.to_string(),
            PaintedCopy {
                bytes: texture_bytes(width, height),
                painted: now,
            },
        );
        true
    }

    /// Forgets which copies are on the GPU, for a new window whose egui
    /// holds none of them yet: each is then let go of as it is made again.
    pub fn forget_textures(&self) {
        self.inner
            .textures
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }

    /// The copy of `url`'s artwork already on the GPU that best stands in
    /// for one `pixels` wide, while that one is made: a cover changing size,
    /// or one whose bytes are coming back from the disk for another size,
    /// shows its last picture instead of the placeholder.
    pub fn nearest_copy(&self, url: &str, pixels: u32) -> Option<String> {
        let textures = self
            .inner
            .textures
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        nearest(textures.get(url)?.keys().map(String::as_str), pixels).map(str::to_string)
    }

    /// Whether a copy of `url`'s artwork is on the GPU.
    pub fn has_copy(&self, url: &str) -> bool {
        self.inner
            .textures
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(url)
            .is_some_and(|copies| !copies.is_empty())
    }

    pub fn clear_disk_cache(&self) -> std::io::Result<u64> {
        let mut removed = 0;
        for entry in std::fs::read_dir(&self.inner.cache_dir)? {
            let entry = entry?;
            if entry.file_type()?.is_file() {
                removed += entry.metadata().map(|m| m.len()).unwrap_or(0);
                let _ = std::fs::remove_file(entry.path());
            }
        }
        Ok(removed)
    }
}

/// Takes out of `textures` the copies of a cover last painted more than
/// [`SUPERSEDED`] before another copy of it, and answers their URIs. A cover
/// with a single copy is left to the memory budget.
fn superseded(textures: &mut HashMap<String, HashMap<String, PaintedCopy>>) -> Vec<String> {
    let mut letting_go = Vec::new();
    for copies in textures.values_mut() {
        let Some(latest) = copies.values().map(|copy| copy.painted).max() else {
            continue;
        };
        copies.retain(|uri, copy| {
            let keep = latest.duration_since(copy.painted) < SUPERSEDED;
            if !keep {
                letting_go.push(uri.clone());
            }
            keep
        });
    }
    letting_go
}

/// Of the scaled copies at `uris`, the smallest at least `pixels` wide, so
/// no detail is missing, or else the largest there is.
fn nearest<'a>(uris: impl Iterator<Item = &'a str>, pixels: u32) -> Option<&'a str> {
    uris.filter_map(|uri| Some((parse_scaled(uri)?.1, uri)))
        .min_by_key(|&(size, _)| {
            if size >= pixels {
                (false, size)
            } else {
                (true, u32::MAX - size)
            }
        })
        .map(|(_, uri)| uri)
}

/// Which artwork to let go of so that what is kept fits `budget`,
/// oldest first.
///
/// "Oldest" is when egui last needed the bytes, which for a picture it
/// has already made a texture of is when it first loaded. That makes
/// this a rough order rather than a true reading of what is on screen,
/// which is why the budget is generous: being roughly right about which
/// to drop only matters once there is far more artwork than any window
/// is showing.
fn over_budget(mut held: Vec<(String, Instant, usize)>, budget: usize) -> Vec<String> {
    let mut total: usize = held.iter().map(|(_, _, bytes)| bytes).sum();
    if total <= budget {
        return Vec::new();
    }
    held.sort_by_key(|(_, last_used, _)| *last_used);
    let mut letting_go = Vec::new();
    for (url, _, bytes) in held {
        if total <= budget {
            break;
        }
        total = total.saturating_sub(bytes);
        letting_go.push(url);
    }
    letting_go
}

impl Inner {
    fn cache_path(&self, url: &str) -> PathBuf {
        let digest = Sha1::digest(url.as_bytes());
        let mut name = String::with_capacity(40);
        for byte in digest {
            use std::fmt::Write;
            let _ = write!(name, "{byte:02x}");
        }
        self.cache_dir.join(name)
    }

    async fn fetch(self: &Arc<Self>, url: &str) -> Result<Arc<[u8]>, String> {
        if let Some(Entry::Ready {
            bytes: Some(bytes), ..
        }) = self
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(url)
        {
            return Ok(Arc::clone(bytes));
        }
        let path = self.cache_path(url);
        if let Some(file) = crate::local_tags::art_path(url) {
            return self.read_local(url, file, path).await;
        }
        let cached = tokio::task::spawn_blocking({
            let path = path.clone();
            move || std::fs::read(path).ok()
        })
        .await
        .ok()
        .flatten();
        let bytes: Arc<[u8]> = match cached {
            Some(bytes) if !bytes.is_empty() => Arc::from(bytes),
            _ => {
                // Read before asking: a discard while the request is out may
                // be of the same bad bytes this response brings.
                let discarded = self.discarded(url);
                let mut response = self
                    .http
                    .client()?
                    .get(url)
                    .send()
                    .await
                    .map_err(|error| error.to_string())?;
                if !response.status().is_success() {
                    return Err(format!("artwork request failed: {}", response.status()));
                }
                // Refuse oversized artwork as it arrives, not once it is all
                // in memory.
                if response
                    .content_length()
                    .is_some_and(|length| length > MAX_ART_BYTES as u64)
                {
                    return Err("artwork is too large".to_string());
                }
                let mut bytes = Vec::new();
                while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
                    if bytes.len() + chunk.len() > MAX_ART_BYTES {
                        return Err("artwork is too large".to_string());
                    }
                    bytes.extend_from_slice(&chunk);
                }
                // The loader and file worker share one immutable payload.
                let bytes: Arc<[u8]> = Arc::from(bytes.as_ref());
                let inner = Arc::clone(self);
                let url = url.to_string();
                let payload = Arc::clone(&bytes);
                self.runtime
                    .spawn_blocking(move || inner.write_cache(&url, &payload, discarded));
                bytes
            }
        };
        Ok(bytes)
    }

    /// The cover embedded in the local file `file`, read afresh each time
    /// so a changed cover shows, and copied to the disk cache at `cache`
    /// for the desktop media controls, which want a picture file.
    async fn read_local(
        &self,
        url: &str,
        file: PathBuf,
        cache: PathBuf,
    ) -> Result<Arc<[u8]>, String> {
        let picture = tokio::task::spawn_blocking(move || crate::local_tags::picture(&file))
            .await
            .ok()
            .flatten()
            .filter(|bytes| !bytes.is_empty() && bytes.len() <= MAX_ART_BYTES);
        let Some(picture) = picture else {
            self.coverless
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(url.to_string());
            return Err("the local file holds no cover".to_string());
        };
        let bytes: Arc<[u8]> = Arc::from(picture);
        let payload = Arc::clone(&bytes);
        self.runtime.spawn_blocking(move || {
            let temporary = cache.with_extension("part");
            if std::fs::write(&temporary, &payload).is_ok() {
                let _ = std::fs::rename(&temporary, &cache);
            }
        });
        Ok(bytes)
    }

    fn start(self: &Arc<Self>, ctx: &egui::Context, url: String) {
        let loader = Arc::clone(self);
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            // Read here, not on the UI thread: a discard holds this lock
            // while it deletes the cache file. One that finished before
            // this read has deleted it, so the load cannot bring it back.
            let discarded = loader.discarded(&url);
            let result = loader.fetch(&url).await;
            let entry = match result {
                Ok(bytes) => Entry::Ready {
                    retained: bytes.len(),
                    bytes: Some(bytes),
                    last_used: Instant::now(),
                },
                Err(error) => Entry::Failed(error),
            };
            loader.settle(url, entry, discarded);
            ctx.request_repaint();
        });
    }

    /// Records how a load ended, unless its artwork was discarded after
    /// `discarded` was read: then the load may hold the bytes that were
    /// found not to decode, and the next request starts afresh.
    fn settle(&self, url: String, entry: Entry, discarded: u64) {
        // Held through the insertion, so a discard cannot slip in between.
        let discards = self.discards.lock().unwrap_or_else(|p| p.into_inner());
        if discards.get(&url).copied().unwrap_or(0) == discarded {
            self.entries
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(url, entry);
        }
    }

    /// How many times `url`'s artwork has been discarded so far.
    fn discarded(&self, url: &str) -> u64 {
        self.discards
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(url)
            .copied()
            .unwrap_or(0)
    }

    /// Writes downloaded artwork to the disk cache, a temporary file of its
    /// own renamed into place, unless it was discarded after `discarded` was
    /// read: then the bytes were found not to decode and must not come back.
    fn write_cache(&self, url: &str, payload: &[u8], discarded: u64) {
        if let Some(temporary) = self.stage_cache(url, payload) {
            self.publish_cache(url, &temporary, discarded);
        }
    }

    /// Writes `payload` to a temporary file beside `url`'s cache file, one
    /// no other write shares, so a write found stale never removes or
    /// replaces another's bytes.
    fn stage_cache(&self, url: &str, payload: &[u8]) -> Option<PathBuf> {
        static WRITES: AtomicU64 = AtomicU64::new(0);
        let write = WRITES.fetch_add(1, Ordering::Relaxed);
        let temporary = self
            .cache_path(url)
            .with_extension(format!("{}-{write}.part", std::process::id()));
        if std::fs::write(&temporary, payload).is_ok() {
            Some(temporary)
        } else {
            let _ = std::fs::remove_file(&temporary);
            None
        }
    }

    /// Renames `temporary` into place as `url`'s cache file unless the
    /// artwork was discarded after `discarded` was read. A stale write, or
    /// one that cannot replace the cache file, removes its own file.
    fn publish_cache(&self, url: &str, temporary: &Path, discarded: u64) {
        let discards = self.discards.lock().unwrap_or_else(|p| p.into_inner());
        if discards.get(url).copied().unwrap_or(0) != discarded
            || std::fs::rename(temporary, self.cache_path(url)).is_err()
        {
            let _ = std::fs::remove_file(temporary);
        }
    }

    fn drop_bytes(&self, url: &str) -> bool {
        if let Some(Entry::Ready {
            bytes, retained, ..
        }) = self
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get_mut(url)
            && let Some(held) = bytes.take()
        {
            *retained = retained.saturating_sub(held.len());
            return true;
        }
        false
    }
}

impl BytesLoader for ArtLoader {
    fn id(&self) -> &'static str {
        "spotifast::ArtLoader"
    }

    fn load(&self, ctx: &egui::Context, uri: &str) -> BytesLoadResult {
        if !is_art(uri) {
            return Err(LoadError::NotSupported);
        }
        let mut entries = self.inner.entries.lock().unwrap_or_else(|p| p.into_inner());
        match entries.get_mut(uri) {
            Some(Entry::Ready {
                bytes: Some(bytes),
                last_used,
                ..
            }) => {
                *last_used = Instant::now();
                Ok(BytesPoll::Ready {
                    size: None,
                    bytes: Bytes::Shared(Arc::clone(bytes)),
                    mime: None,
                })
            }
            Some(Entry::Ready {
                bytes: None,
                last_used,
                ..
            }) => {
                *last_used = Instant::now();
                entries.insert(uri.to_string(), Entry::Pending);
                drop(entries);
                self.inner.start(ctx, uri.to_string());
                Ok(BytesPoll::Pending { size: None })
            }
            Some(Entry::Pending) => Ok(BytesPoll::Pending { size: None }),
            Some(Entry::Failed(error)) => Err(LoadError::Loading(error.clone())),
            None => {
                entries.insert(uri.to_string(), Entry::Pending);
                drop(entries);
                self.inner.start(ctx, uri.to_string());
                Ok(BytesPoll::Pending { size: None })
            }
        }
    }

    fn forget(&self, uri: &str) {
        self.inner
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(uri);
    }

    fn forget_all(&self) {
        self.inner
            .textures
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
        self.inner
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clear();
    }

    fn byte_size(&self) -> usize {
        self.inner
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .map(|entry| match entry {
                Entry::Ready {
                    bytes: Some(bytes), ..
                } => bytes.len(),
                _ => 0,
            })
            .sum()
    }
}

/// The most colours [`art_palette`] reads from one cover.
const PALETTE_COLOURS: usize = 4;
/// The share of a cover a colour must hold, by the weight that favours vivid
/// mid-tones, to join its palette, so a few stray pixels colour nothing.
const PALETTE_SHARE: f32 = 0.06;
/// How far round the colour wheel two palette colours must be apart, as a
/// fraction of a turn.
const PALETTE_HUE_GAP: f32 = 1.0 / 12.0;

/// The colours that represent an album cover, at most four,
/// for the player bar's visualizer to sweep across. The first is the cover's
/// accent, suitable for tinting a dark or light surface: the most common
/// saturated hue, with its lightness pulled into a range that still reads as
/// a background. The rest are the cover's other hues, the most common first,
/// each far enough round the colour wheel from the ones before to tell apart;
/// its greys count as one colour. Empty for a cover with no colour to
/// give; an error when the bytes do not decode, so the cover can be
/// downloaded again.
pub fn art_palette(bytes: &[u8]) -> Result<Vec<[u8; 3]>, String> {
    let decoded =
        decode(bytes).map_err(|error| format!("the cover's bytes do not decode: {error}"))?;
    let Some(buckets) = art_buckets(&decoded) else {
        return Ok(Vec::new());
    };
    let total = buckets.iter().map(|(weight, _)| weight).sum::<u64>() as f32;
    // Each bucket joins the first group whose colour it cannot be told from,
    // so a hue spread over many nearby buckets is weighed as one.
    let mut groups: Vec<(u64, [u8; 3])> = Vec::new();
    for (weight, colour) in buckets {
        match groups
            .iter_mut()
            .find(|(_, group)| !distinct_colours(*group, colour))
        {
            Some(group) => group.0 += weight,
            None => groups.push((weight, colour)),
        }
    }
    // The accent leads whatever its group weighs: it is the colour the
    // interface is tinted with, and the visualizer's bass when it is a hue.
    groups[1..].sort_by_key(|(weight, _)| std::cmp::Reverse(*weight));
    let accent = groups[0].1;
    Ok(std::iter::once(accent)
        .chain(
            groups[1..]
                .iter()
                .filter(|(weight, _)| *weight as f32 >= total * PALETTE_SHARE)
                .map(|(_, colour)| *colour),
        )
        .take(PALETTE_COLOURS)
        .collect())
}

/// Whether `rgb` shows a hue rather than a grey: saturated enough, and light
/// enough that its hue shows.
pub fn has_hue([r, g, b]: [u8; 3]) -> bool {
    let (max, min) = (r.max(g).max(b) as f32, r.min(g).min(b) as f32);
    max >= 48.0 && (max - min) / max >= 0.2
}

/// Whether a palette can tell two colours apart: two hues far enough round
/// the colour wheel, or a hue and a grey. Two greys are one colour, as the
/// visualizer would draw them.
fn distinct_colours(a: [u8; 3], b: [u8; 3]) -> bool {
    match (has_hue(a), has_hue(b)) {
        (true, true) => {
            let turn = (hue(a) - hue(b)).abs();
            turn.min(1.0 - turn) >= PALETTE_HUE_GAP
        }
        (false, false) => false,
        _ => true,
    }
}

/// `rgb`'s place on the colour wheel, as a fraction of a turn from red.
fn hue(rgb: [u8; 3]) -> f32 {
    egui::ecolor::Hsva::from_srgb(rgb).h
}

/// A cover's colours, heaviest first: its pixels in buckets of nearby
/// colours, each weighed toward vivid mid-tones so black borders and white
/// text lose, with the bucket's average colour.
fn art_buckets(decoded: &image::DynamicImage) -> Option<Vec<(u64, [u8; 3])>> {
    let small = decoded.thumbnail(48, 48).to_rgb8();
    let mut buckets: HashMap<(u8, u8, u8), (u64, [u64; 3])> = HashMap::new();
    for pixel in small.pixels() {
        let [r, g, b] = pixel.0;
        let (max, min) = (r.max(g).max(b) as f32, r.min(g).min(b) as f32);
        let saturation = if max == 0.0 { 0.0 } else { (max - min) / max };
        let lightness = (max + min) / 510.0;
        // Weight toward vivid mid-tones so black borders and white text lose.
        let weight = (1.0 + saturation * 6.0) * (1.0 - (lightness - 0.5).abs() * 1.4).max(0.05);
        let weight = (weight * 100.0) as u64;
        let key = (r >> 4, g >> 4, b >> 4);
        let bucket = buckets.entry(key).or_insert((0, [0, 0, 0]));
        bucket.0 += weight;
        bucket.1[0] += r as u64 * weight;
        bucket.1[1] += g as u64 * weight;
        bucket.1[2] += b as u64 * weight;
    }
    let mut buckets: Vec<_> = buckets
        .into_iter()
        .filter(|(_, (weight, _))| *weight > 0)
        .collect();
    // The key settles ties, so a cover always gives the same colours.
    buckets.sort_by(|(a_key, (a, _)), (b_key, (b, _))| b.cmp(a).then(a_key.cmp(b_key)));
    let buckets: Vec<_> = buckets
        .into_iter()
        .map(|(_, (weight, sum))| (weight, sum.map(|channel| (channel / weight) as u8)))
        .collect();
    (!buckets.is_empty()).then_some(buckets)
}

/// Blur applied to the full-window lyrics backdrop.
const LYRICS_BLUR: f32 = 9.0;

/// Blur applied to a library thumbnail standing in for a cover.
///
/// Softening happens at the same bounded size as the backdrop, so this is
/// weaker than the backdrop's radius: the thumbnail already carries little
/// detail, and a heavier blur smears it into flat colour.
const COVER_BLUR: f32 = 1.5;

/// Softened covers held at once, for library artwork seen recently.
const HELD_COVERS: usize = 64;

#[derive(Default)]
pub struct LyricsBackdrop {
    uri: Option<String>,
    requested: bool,
    retry_at: Option<Instant>,
    pending: Option<std::sync::mpsc::Receiver<Result<Option<egui::ColorImage>, String>>>,
    texture: Option<egui::TextureHandle>,
    /// Whether `texture` has no see-through pixel.
    opaque: bool,
    /// The picture `texture` fades in over, and when that began.
    fading: Option<(egui::TextureHandle, Instant)>,
    /// The frame `texture` was last called on.
    drawn: u64,
    /// Whether the awaited picture swaps at once: its song came on while
    /// the backdrop was not drawn, so nobody saw the change.
    unseen: bool,
}

/// How long a new song's backdrop takes to cover the previous one, in seconds.
const BACKDROP_FADE: f32 = 0.5;

/// How long a backdrop whose artwork failed to download waits to ask again.
const BACKDROP_RETRY: Duration = Duration::from_secs(3);

impl LyricsBackdrop {
    /// The blurred backdrop for `uri`.
    ///
    /// The artwork is fetched here, from the disk cache or the network,
    /// rather than read from the bytes the image loader holds: a cover
    /// painted on the same screen releases those bytes as soon as its
    /// texture exists, and a backdrop waiting on them could wait forever.
    /// Until the new song's backdrop is ready the previous one stays, so a
    /// change of song never flashes black.
    ///
    /// It then fades in over the previous one, see `fading_from`. A picture
    /// that arrives during a fade waits for its end, so a skip never jumps.
    pub fn texture(
        &mut self,
        ctx: &egui::Context,
        loader: &ArtLoader,
        uri: Option<&str>,
    ) -> Option<&egui::TextureHandle> {
        let frame = ctx.cumulative_frame_nr();
        let away = self.drawn + 1 < frame;
        self.drawn = frame;
        if away {
            self.fading = None;
        }
        if self.uri.as_deref() != uri {
            *self = Self {
                uri: uri.map(str::to_owned),
                texture: self.texture.take().filter(|_| uri.is_some()),
                opaque: self.opaque,
                fading: self.fading.take().filter(|_| uri.is_some()),
                drawn: frame,
                unseen: away,
                ..Default::default()
            };
        }
        let uri = uri?;
        if self.fade_progress(ctx).is_none() {
            self.fading = None;
        }
        let due = self.retry_at.is_none_or(|at| Instant::now() >= at);
        if !self.requested && due && is_art(uri) {
            self.requested = true;
            self.retry_at = None;
            let (tx, rx) = std::sync::mpsc::channel();
            self.pending = Some(rx);
            let ctx = ctx.clone();
            let inner = Arc::clone(&loader.inner);
            let url = uri.to_string();
            loader.inner.runtime.spawn(async move {
                let result = match inner.fetch(&url).await {
                    Ok(bytes) => inner
                        .runtime
                        .spawn_blocking(move || blurred_background(&bytes, LYRICS_BLUR))
                        .await
                        .map_err(|error| error.to_string()),
                    Err(error) => Err(error),
                };
                let _ = tx.send(result);
                ctx.request_repaint();
            });
        }
        if self.fading.is_none()
            && let Some(receiver) = &self.pending
        {
            match receiver.try_recv() {
                Ok(Ok(image)) => {
                    let previous = self.texture.take().filter(|_| self.opaque);
                    self.opaque = image
                        .as_ref()
                        .is_some_and(|image| image.pixels().iter().all(|pixel| pixel.a() == 255));
                    self.texture = image.map(|image| {
                        ctx.load_texture("lyrics-backdrop", image, egui::TextureOptions::LINEAR)
                    });
                    // A see-through picture on either side swaps at once:
                    // the black over it cannot fade without a flash.
                    let fades = self.opaque && !self.unseen;
                    if fades && crate::motion::seconds(ctx, BACKDROP_FADE) > 0.0 {
                        self.fading = previous.map(|previous| (previous, Instant::now()));
                    }
                    self.pending = None;
                }
                Ok(Err(_)) | Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.pending = None;
                    self.requested = false;
                    self.retry_at = Some(Instant::now() + BACKDROP_RETRY);
                    ctx.request_repaint_after(BACKDROP_RETRY);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
            }
        }
        if self.fading.is_some() {
            ctx.request_repaint();
        }
        self.texture.as_ref()
    }

    /// The previous song's backdrop while the newest one fades in over it,
    /// and how far that has come, eased, from 0 to 1. `None` at rest.
    pub fn fading_from(&self, ctx: &egui::Context) -> Option<(&egui::TextureHandle, f32)> {
        let progress = self.fade_progress(ctx)?;
        let (previous, _) = self.fading.as_ref()?;
        Some((previous, 1.0 - (1.0 - progress).powi(3)))
    }

    /// Ends a running fade and lets the previous picture go, for when the
    /// backdrop is no longer drawn.
    pub fn end_fade(&mut self) {
        self.fading = None;
    }

    /// How much of the running fade's time has passed, `None` once it ended.
    fn fade_progress(&self, ctx: &egui::Context) -> Option<f32> {
        let (_, started) = self.fading.as_ref()?;
        let elapsed = started.elapsed().as_secs_f32();
        let length = crate::motion::seconds(ctx, BACKDROP_FADE);
        (elapsed < length).then(|| elapsed / length)
    }

    /// Whether the backdrop last handed out fills its whole picture. A
    /// cover with see-through parts, as a local file can carry, shows
    /// whatever is painted behind it through them.
    pub fn is_opaque(&self) -> bool {
        self.opaque
    }
}

/// Softened artwork for covers that are still loading, one entry per URL.
///
/// A library row's small thumbnail is already on screen when its page opens,
/// so enlarging it blurred stands in for the cover until the full artwork
/// arrives. Blurring happens off the UI thread and the result is kept, so a
/// cover that is opened, left, and opened again shows softened art at once.
struct SoftenedCover {
    texture: egui::TextureHandle,
    last_used: Instant,
}

/// A softened cover, `None` when the artwork could not be decoded, or why it
/// could not be read for now.
type SoftenedResult = (String, Result<Option<egui::ColorImage>, String>);

pub struct SoftenedCovers {
    textures: HashMap<String, SoftenedCover>,
    pending: HashSet<String>,
    failed: HashSet<String>,
    /// Artwork that could not be read, and when to ask for it again.
    retry_at: HashMap<String, Instant>,
    ready_tx: std::sync::mpsc::Sender<SoftenedResult>,
    ready_rx: std::sync::mpsc::Receiver<SoftenedResult>,
}

impl Default for SoftenedCovers {
    fn default() -> Self {
        let (ready_tx, ready_rx) = std::sync::mpsc::channel();
        Self {
            textures: HashMap::new(),
            pending: HashSet::new(),
            failed: HashSet::new(),
            retry_at: HashMap::new(),
            ready_tx,
            ready_rx,
        }
    }
}

impl SoftenedCovers {
    fn receive_ready(&mut self, ctx: &egui::Context) {
        while let Ok((ready_uri, result)) = self.ready_rx.try_recv() {
            self.pending.remove(&ready_uri);
            let image = match result {
                Ok(image) => image,
                Err(_) => {
                    self.retry_at
                        .insert(ready_uri, Instant::now() + BACKDROP_RETRY);
                    ctx.request_repaint_after(BACKDROP_RETRY);
                    continue;
                }
            };
            if let Some(image) = image {
                if self.textures.len() >= HELD_COVERS
                    && let Some(oldest) = self
                        .textures
                        .iter()
                        .min_by_key(|(_, cover)| cover.last_used)
                        .map(|(uri, _)| uri.clone())
                {
                    self.textures.remove(&oldest);
                }
                let texture =
                    ctx.load_texture("softened-cover", image, egui::TextureOptions::LINEAR);
                self.textures.insert(
                    ready_uri,
                    SoftenedCover {
                        texture,
                        last_used: Instant::now(),
                    },
                );
            } else {
                self.failed.insert(ready_uri);
            }
        }
    }

    /// The softened cover for `uri`, blurring it in the background the first
    /// time it is asked for.
    pub fn texture(
        &mut self,
        ctx: &egui::Context,
        loader: &ArtLoader,
        uri: &str,
    ) -> Option<egui::TextureHandle> {
        self.receive_ready(ctx);
        if let Some(cover) = self.textures.get_mut(uri) {
            cover.last_used = Instant::now();
            return Some(cover.texture.clone());
        }
        if self.failed.contains(uri)
            || self.pending.contains(uri)
            || self.pending.len() >= HELD_COVERS
            || self
                .retry_at
                .get(uri)
                .is_some_and(|at| Instant::now() < *at)
        {
            return None;
        }
        if !is_art(uri) {
            self.failed.insert(uri.to_string());
            return None;
        }
        // Read from the disk cache, or the network, rather than from egui's
        // decoded image: painted covers let that go once their texture
        // exists, and their encoded bytes along with it.
        self.retry_at.remove(uri);
        self.pending.insert(uri.to_string());
        let ready_tx = self.ready_tx.clone();
        let ready_uri = uri.to_string();
        let ctx = ctx.clone();
        let inner = Arc::clone(&loader.inner);
        loader.inner.runtime.spawn(async move {
            let result = match inner.fetch(&ready_uri).await {
                Ok(bytes) => inner
                    .runtime
                    .spawn_blocking(move || blurred_background(&bytes, COVER_BLUR))
                    .await
                    .map_err(|error| error.to_string()),
                Err(error) => Err(error),
            };
            let _ = ready_tx.send((ready_uri, result));
            ctx.request_repaint();
        });
        None
    }
}

fn blurred_background(bytes: &[u8], sigma: f32) -> Option<egui::ColorImage> {
    Some(blurred_image(decode(bytes).ok()?, sigma))
}

fn blurred_image(image: image::DynamicImage, sigma: f32) -> egui::ColorImage {
    let image = image.thumbnail(256, 256).blur(sigma).to_rgba8();
    egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    )
}

/// Decodes artwork, within the same bounds as every other decode here.
fn decode(bytes: &[u8]) -> Result<image::DynamicImage, String> {
    if bytes.len() > MAX_ART_BYTES {
        return Err("artwork is too large".to_string());
    }
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|error| error.to_string())?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(8192);
    limits.max_image_height = Some(8192);
    limits.max_alloc = Some(64 * 1024 * 1024);
    reader.limits(limits);
    reader.decode().map_err(|error| error.to_string())
}

/// `image` scaled so its longer side is `pixels`, with a Lanczos filter:
/// every source pixel counts towards the result, so fine detail such as a
/// logo stays sharp instead of breaking up. Artwork already that small or
/// smaller is left as it is rather than enlarged.
///
/// A large reduction first averages the artwork down to twice the size
/// wanted, which is cheap: Lanczos then weighs a few source pixels for each
/// pixel rather than dozens, for the same picture.
fn scaled(image: image::DynamicImage, pixels: u32) -> egui::ColorImage {
    let longer = image.width().max(image.height());
    let image = if longer > pixels {
        let scale = pixels as f32 / longer as f32;
        let width = ((image.width() as f32 * scale).round() as u32).max(1);
        let height = ((image.height() as f32 * scale).round() as u32).max(1);
        let image = if longer > pixels * 2 {
            image.thumbnail(width * 2, height * 2)
        } else {
            image
        };
        // Through DynamicImage, whose resize is compiled in the image crate
        // and so optimised even in a development build of this one.
        image
            .resize_exact(width, height, image::imageops::FilterType::Lanczos3)
            .to_rgba8()
    } else {
        image.to_rgba8()
    };
    egui::ColorImage::from_rgba_unmultiplied(
        [image.width() as usize, image.height() as usize],
        image.as_raw(),
    )
}

/// How many covers are scaled at once. Each takes a core while it lasts. A
/// fast scroll asks for dozens in a moment, and scaling them all at once
/// left the interface and the rest of the machine short of cores.
const SCALING_AT_ONCE: usize = 2;

/// How long a copy waits its turn after it was last asked for. A cover
/// scrolled past before its turn came is not made at all, and one made after
/// it was scrolled past is let go of rather than held.
const SCALING_STALE: Duration = Duration::from_millis(500);

/// A copy of a cover in the scaler: waiting its turn, with the artwork's
/// bytes and when a frame last asked for it, being made, or made, with when
/// it was made or last asked for. egui asks for a made copy once, to make
/// its texture, and the painter then lets it go; one nobody asks for is a
/// cover that left the screen while it was made.
enum Slot {
    Waiting {
        asked: Instant,
        bytes: Bytes,
        pixels: u32,
    },
    Working,
    Ready {
        result: Result<Arc<egui::ColorImage>, String>,
        asked: Instant,
    },
}

#[derive(Default)]
struct Scaling {
    slots: HashMap<String, Slot>,
    /// Threads making copies now, at most [`SCALING_AT_ONCE`].
    workers: usize,
}

/// Makes the copy of a cover that egui uploads: the artwork from
/// [`ArtLoader`], decoded and scaled to the pixels it is drawn at, off the
/// UI thread. The GPU then holds a texture of that size, not of the source,
/// and a 300 pixel source drawn at 60 pixels keeps the detail a 64 pixel
/// rendition from Spotify loses to its compression.
///
/// A few copies are made at a time, those asked for most recently first.
pub struct CoverScaler {
    runtime: tokio::runtime::Handle,
    state: Arc<Mutex<Scaling>>,
}

impl CoverScaler {
    pub fn new(runtime: tokio::runtime::Handle) -> Self {
        Self {
            runtime,
            state: Arc::default(),
        }
    }
}

/// Makes the waiting copies, the most recently asked for first, until none
/// is left, and drops those nobody has asked for lately.
fn scale_waiting(state: &Mutex<Scaling>, ctx: &egui::Context) {
    loop {
        let (uri, bytes, pixels) = {
            let mut state = state.lock().unwrap_or_else(|p| p.into_inner());
            let now = Instant::now();
            let before = state.slots.len();
            state.slots.retain(|_, slot| match slot {
                Slot::Waiting { asked, .. } => now.duration_since(*asked) < SCALING_STALE,
                _ => true,
            });
            if state.slots.len() < before {
                // A cover still on screen is asked for again on the next
                // frame, and waits its turn once more.
                ctx.request_repaint();
            }
            let next = state
                .slots
                .iter()
                .filter_map(|(uri, slot)| match slot {
                    Slot::Waiting { asked, .. } => Some((*asked, uri)),
                    _ => None,
                })
                .max_by_key(|(asked, _)| *asked)
                .map(|(_, uri)| uri.clone());
            let Some(uri) = next else {
                state.workers -= 1;
                return;
            };
            match state.slots.insert(uri.clone(), Slot::Working) {
                Some(Slot::Waiting { bytes, pixels, .. }) => (uri, bytes, pixels),
                _ => unreachable!("the copy chosen was waiting"),
            }
        };
        // A copy that cannot be made is an error, never a copy that stays
        // pending for good.
        let result = std::panic::catch_unwind(|| {
            decode(&bytes).map(|image| Arc::new(scaled(image, pixels)))
        })
        .unwrap_or_else(|_| Err("the cover could not be scaled".to_string()));
        let mut state = state.lock().unwrap_or_else(|p| p.into_inner());
        // A copy forgotten while it was being made stays forgotten.
        if let Some(slot @ Slot::Working) = state.slots.get_mut(&uri) {
            *slot = Slot::Ready {
                result,
                asked: Instant::now(),
            };
            drop(state);
            ctx.request_repaint();
        }
    }
}

impl ImageLoader for CoverScaler {
    fn id(&self) -> &str {
        "spotifast::CoverScaler"
    }

    fn load(&self, ctx: &egui::Context, uri: &str, _: SizeHint) -> ImageLoadResult {
        let Some((url, pixels)) = parse_scaled(uri) else {
            return Err(LoadError::NotSupported);
        };
        match self
            .state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .slots
            .get_mut(uri)
        {
            Some(Slot::Ready { result, asked }) => {
                *asked = Instant::now();
                return match result {
                    Ok(image) => Ok(ImagePoll::Ready {
                        image: Arc::clone(image),
                    }),
                    Err(error) => Err(LoadError::Loading(error.clone())),
                };
            }
            Some(Slot::Waiting { asked, .. }) => {
                *asked = Instant::now();
                return Ok(ImagePoll::Pending { size: None });
            }
            Some(Slot::Working) => return Ok(ImagePoll::Pending { size: None }),
            None => {}
        }
        let bytes = match ctx.try_load_bytes(url)? {
            BytesPoll::Pending { .. } => return Ok(ImagePoll::Pending { size: None }),
            BytesPoll::Ready { bytes, .. } => bytes,
        };
        let mut state = self.state.lock().unwrap_or_else(|p| p.into_inner());
        state.slots.insert(
            uri.to_string(),
            Slot::Waiting {
                asked: Instant::now(),
                bytes,
                pixels,
            },
        );
        if state.workers < SCALING_AT_ONCE {
            state.workers += 1;
            drop(state);
            let state = Arc::clone(&self.state);
            let ctx = ctx.clone();
            self.runtime
                .spawn_blocking(move || scale_waiting(&state, &ctx));
        }
        Ok(ImagePoll::Pending { size: None })
    }

    fn forget(&self, uri: &str) {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .slots
            .remove(uri);
    }

    fn forget_all(&self) {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .slots
            .clear();
    }

    fn byte_size(&self) -> usize {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .slots
            .values()
            .map(|slot| match slot {
                Slot::Ready {
                    result: Ok(image), ..
                } => image.pixels().len() * 4,
                _ => 0,
            })
            .sum()
    }

    fn has_pending(&self) -> bool {
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .slots
            .values()
            .any(|slot| !matches!(slot, Slot::Ready { .. }))
    }

    fn end_pass(&self, _: u64) {
        let now = Instant::now();
        self.state
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .slots
            .retain(|_, slot| match slot {
                Slot::Ready { asked, .. } => now.duration_since(*asked) < SCALING_STALE,
                _ => true,
            });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    async fn serve_artwork(status: &str, bytes: Vec<u8>) -> (String, tokio::task::JoinHandle<()>) {
        serve_artwork_sized(status, bytes, true).await
    }

    /// Without a declared length the body runs until the connection closes.
    async fn serve_artwork_sized(
        status: &str,
        bytes: Vec<u8>,
        declare_length: bool,
    ) -> (String, tokio::task::JoinHandle<()>) {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/cover", listener.local_addr().unwrap());
        let length = if declare_length {
            format!("Content-Length: {}\r\n", bytes.len())
        } else {
            String::new()
        };
        let header = format!("HTTP/1.1 {status}\r\n{length}Connection: close\r\n\r\n");
        let server = tokio::spawn(async move {
            tokio::time::timeout(Duration::from_secs(10), async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(socket.read_u8().await.unwrap());
                    assert!(request.len() < 8192);
                }
                socket.write_all(header.as_bytes()).await.unwrap();
                // A client that refuses the body hangs up partway through.
                let _ = socket.write_all(&bytes).await;
            })
            .await
            .expect("the owned artwork request completes");
        });
        (url, server)
    }

    fn artwork_test_runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap()
    }

    fn artwork_test_loader(runtime: &tokio::runtime::Runtime, dir: PathBuf) -> ArtLoader {
        ArtLoader::new(
            crate::http::plain_builder()
                .no_proxy()
                .timeout(Duration::from_secs(10))
                .build()
                .unwrap(),
            runtime.handle().clone(),
            dir,
        )
    }

    /// The temporary files cache writes left in `dir`.
    fn temporaries(dir: &std::path::Path) -> Vec<PathBuf> {
        std::fs::read_dir(dir)
            .map(|entries| {
                entries
                    .filter_map(|entry| entry.ok().map(|entry| entry.path()))
                    .filter(|path| {
                        path.extension()
                            .is_some_and(|extension| extension == "part")
                    })
                    .collect()
            })
            .unwrap_or_default()
    }

    async fn wait_for_artwork_file(path: &std::path::Path, expected: &[u8]) {
        tokio::time::timeout(Duration::from_secs(10), async {
            loop {
                if tokio::fs::read(path)
                    .await
                    .is_ok_and(|bytes| bytes == expected)
                {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("the background writer completes while its runtime is alive");
    }

    #[test]
    fn downloaded_artwork_survives_caller_drop_and_reloads_without_network() {
        let dir =
            std::env::temp_dir().join(format!("spotifast-art-roundtrip-{}", std::process::id()));
        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let expected: Vec<u8> = (0..256 * 1024).map(|index| (index % 251) as u8).collect();
        let url = runtime.block_on(async {
            let (url, server) = serve_artwork("200 OK", expected.clone()).await;
            let bytes = loader.fetch(&url).await.expect("downloaded artwork");
            assert_eq!(&*bytes, expected.as_slice());
            drop(bytes);
            server.await.unwrap();
            wait_for_artwork_file(&loader.inner.cache_path(&url), &expected).await;
            url
        });
        let path = loader.inner.cache_path(&url);
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        assert_eq!(std::fs::read(&path).unwrap(), expected);
        assert!(temporaries(&dir).is_empty());

        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        // The server is gone. A new loader must recover the original bytes
        // from the completed cache, without requesting the URL again.
        assert_eq!(&*runtime.block_on(loader.fetch(&url)).unwrap(), expected);
        assert_eq!(loader.cached_file(&url), Some(path));
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn artwork_cache_write_failure_keeps_download_usable() {
        let dir = std::env::temp_dir().join(format!(
            "spotifast-art-write-failure-{}",
            std::process::id()
        ));
        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let (bytes, path, url) = runtime.block_on(async {
            let (url, server) = serve_artwork("200 OK", b"complete artwork".to_vec()).await;
            let path = loader.inner.cache_path(&url);
            // A directory cannot be replaced by a file, even by an admin.
            std::fs::create_dir(&path).unwrap();
            let bytes = loader
                .fetch(&url)
                .await
                .expect("display does not depend on caching");
            server.await.unwrap();
            (bytes, path, url)
        });
        // The same write again, here, so its end is known.
        loader
            .inner
            .write_cache(&url, b"complete artwork", loader.inner.discarded(&url));
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        assert_eq!(&*bytes, b"complete artwork");
        assert!(
            path.is_dir(),
            "the failed replacement preserves the old path"
        );
        assert!(temporaries(&dir).is_empty(), "nor leaves its temporary");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn rejected_artwork_responses_do_not_create_cache_files() {
        let dir =
            std::env::temp_dir().join(format!("spotifast-art-rejected-{}", std::process::id()));
        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        runtime.block_on(async {
            for (status, body, declare_length, message) in [
                (
                    "404 Not Found",
                    Vec::new(),
                    true,
                    "artwork request failed: 404",
                ),
                (
                    "200 OK",
                    vec![1; MAX_ART_BYTES + 1],
                    true,
                    "artwork is too large",
                ),
                (
                    "200 OK",
                    vec![1; MAX_ART_BYTES + 1],
                    false,
                    "artwork is too large",
                ),
            ] {
                let (url, server) = serve_artwork_sized(status, body, declare_length).await;
                let error = loader.fetch(&url).await.unwrap_err();
                assert!(error.starts_with(message), "{error}");
                server.await.unwrap();
            }
        });
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 0);
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn cached_png(loader: &ArtLoader, uri: &str, rgb: [u8; 3]) {
        let mut encoded = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(64, 64, image::Rgb(rgb))
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(loader.inner.cache_path(uri), encoded.into_inner()).unwrap();
    }

    /// Calls `texture` until `ready` accepts its answer, as frames would.
    fn backdrop_frames(
        runtime: &tokio::runtime::Runtime,
        backdrop: &mut LyricsBackdrop,
        ctx: &egui::Context,
        loader: &ArtLoader,
        uri: Option<&str>,
        mut each_frame: impl FnMut(),
        ready: impl Fn(Option<&egui::TextureHandle>) -> bool,
    ) {
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    each_frame();
                    if ready(backdrop.texture(ctx, loader, uri)) {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("the backdrop settles");
        });
    }

    /// #561: a cover painted beside the backdrop releases the loader's bytes
    /// every frame once its texture exists. The backdrop must still appear.
    #[test]
    fn lyrics_backdrop_appears_while_a_cover_releases_the_same_artwork() {
        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("spotifast-backdrop-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        let uri = "https://i.scdn.co/image/backdrop";
        cached_png(&loader, uri, [200, 40, 40]);
        loader.inner.entries.lock().unwrap().insert(
            uri.into(),
            Entry::Ready {
                retained: 0,
                bytes: None,
                last_used: Instant::now(),
            },
        );
        let mut backdrop = LyricsBackdrop::default();
        backdrop_frames(
            &runtime,
            &mut backdrop,
            &ctx,
            &loader,
            Some(uri),
            || {
                loader.release_bytes(uri);
            },
            |texture| texture.is_some(),
        );
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A new song keeps the old backdrop until its own is ready, a failed
    /// download is asked for again, and no song clears the backdrop.
    #[test]
    fn lyrics_backdrop_holds_the_previous_song_and_retries_failures() {
        let runtime = artwork_test_runtime();
        let dir =
            std::env::temp_dir().join(format!("spotifast-backdrop-retry-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        let first = "https://i.scdn.co/image/first";
        // Nothing listens here, so the first attempt at this song fails.
        let second = "http://127.0.0.1:9/second";
        cached_png(&loader, first, [200, 40, 40]);
        let mut backdrop = LyricsBackdrop::default();
        backdrop_frames(
            &runtime,
            &mut backdrop,
            &ctx,
            &loader,
            Some(first),
            || {},
            |t| t.is_some(),
        );
        let shown = backdrop.texture.as_ref().unwrap().id();

        backdrop_frames(
            &runtime,
            &mut backdrop,
            &ctx,
            &loader,
            Some(second),
            || {},
            |t| {
                assert_eq!(t.map(|t| t.id()), Some(shown), "the old backdrop stays");
                true
            },
        );
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                while backdrop.retry_at.is_none() {
                    backdrop.texture(&ctx, &loader, Some(second));
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("the failed download is noticed");
        });
        assert_eq!(backdrop.texture.as_ref().map(|t| t.id()), Some(shown));

        cached_png(&loader, second, [40, 40, 200]);
        backdrop.retry_at = Some(Instant::now());
        backdrop_frames(
            &runtime,
            &mut backdrop,
            &ctx,
            &loader,
            Some(second),
            || {},
            |t| t.is_some_and(|t| t.id() != shown),
        );

        assert!(backdrop.texture(&ctx, &loader, None).is_none());
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// A cover with see-through parts shows the window through them, so the
    /// backdrop says whether its picture is whole. The answer goes with the
    /// picture on screen: while the next song's artwork fails to arrive, it
    /// is still the one for the previous song's.
    #[test]
    fn lyrics_backdrop_tells_a_see_through_cover_from_a_whole_one() {
        let runtime = artwork_test_runtime();
        let dir =
            std::env::temp_dir().join(format!("spotifast-backdrop-holes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        let holed = "https://i.scdn.co/image/holed";
        let whole = "https://i.scdn.co/image/whole";
        // Nothing listens here, so this song's artwork never arrives.
        let missing = "http://127.0.0.1:9/missing";
        let image = image::RgbaImage::from_fn(64, 64, |x, _| {
            if x < 32 {
                image::Rgba([40, 40, 200, 255])
            } else {
                image::Rgba([40, 40, 200, 0])
            }
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        std::fs::write(loader.inner.cache_path(holed), bytes.into_inner()).unwrap();
        cached_png(&loader, whole, [200, 40, 40]);
        let mut backdrop = LyricsBackdrop::default();
        backdrop_frames(
            &runtime,
            &mut backdrop,
            &ctx,
            &loader,
            Some(holed),
            || {},
            |t| t.is_some(),
        );
        assert!(!backdrop.is_opaque(), "half of it is see-through");
        let shown = backdrop.texture.as_ref().unwrap().id();

        backdrop_frames(
            &runtime,
            &mut backdrop,
            &ctx,
            &loader,
            Some(whole),
            || {},
            |t| t.is_some_and(|t| t.id() != shown),
        );
        assert!(backdrop.is_opaque(), "an RGB cover is whole");
        let shown = backdrop.texture.as_ref().unwrap().id();

        let held = backdrop
            .texture(&ctx, &loader, Some(missing))
            .map(|t| t.id());
        assert_eq!(held, Some(shown), "the old backdrop stays");
        assert!(backdrop.is_opaque(), "and it is still whole");
        std::fs::remove_dir_all(dir).unwrap();
    }

    const FIRST: &str = "https://i.scdn.co/image/fade-first";
    const SECOND: &str = "https://i.scdn.co/image/fade-second";
    const THIRD: &str = "https://i.scdn.co/image/fade-third";

    /// Three songs' artwork in the disk cache, to change between.
    struct Fades {
        runtime: tokio::runtime::Runtime,
        dir: PathBuf,
        loader: ArtLoader,
        ctx: egui::Context,
        backdrop: LyricsBackdrop,
    }

    impl Fades {
        fn new(name: &str) -> Self {
            let runtime = artwork_test_runtime();
            let dir = std::env::temp_dir()
                .join(format!("spotifast-backdrop-{name}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            let loader = artwork_test_loader(&runtime, dir.clone());
            cached_png(&loader, FIRST, [200, 40, 40]);
            cached_png(&loader, SECOND, [40, 40, 200]);
            cached_png(&loader, THIRD, [40, 200, 40]);
            Self {
                runtime,
                dir,
                loader,
                ctx: egui::Context::default(),
                backdrop: LyricsBackdrop::default(),
            }
        }

        /// Draws `uri` until a picture other than the one shown takes over.
        fn change_to(&mut self, uri: &str) -> egui::TextureId {
            let shown = self.backdrop.texture.as_ref().map(|t| t.id());
            backdrop_frames(
                &self.runtime,
                &mut self.backdrop,
                &self.ctx,
                &self.loader,
                Some(uri),
                || {},
                |t| t.is_some_and(|t| Some(t.id()) != shown),
            );
            self.backdrop.texture.as_ref().unwrap().id()
        }

        fn draw(&mut self, uri: Option<&str>) -> Option<egui::TextureId> {
            self.backdrop
                .texture(&self.ctx, &self.loader, uri)
                .map(|t| t.id())
        }

        /// Whether every frame asks for another. A few are drawn, since the
        /// artwork's own wake-up may still arrive in the first ones.
        fn repaints(&mut self, uri: &str) -> bool {
            let ctx = self.ctx.clone();
            (0..200).all(|_| {
                std::thread::sleep(Duration::from_millis(1));
                let mut output = ctx.run_ui(Default::default(), |_ui| {
                    self.draw(Some(uri));
                });
                output.textures_delta.clear();
                output.viewport_output[&egui::ViewportId::ROOT].repaint_delay == Duration::ZERO
            })
        }

        /// Moves the start of the running fade. One that begins in the
        /// future stays at its start however slow the machine is.
        fn fade_began(&mut self, began: Instant) {
            self.backdrop.fading.as_mut().expect("a fade runs").1 = began;
        }

        fn end_fade(&mut self) {
            self.fade_began(Instant::now() - Duration::from_secs(1));
        }

        fn hold_fade(&mut self) {
            self.fade_began(Instant::now() + Duration::from_secs(60));
        }

        fn fading_from(&self) -> Option<(egui::TextureId, f32)> {
            self.backdrop
                .fading_from(&self.ctx)
                .map(|(texture, progress)| (texture.id(), progress))
        }
    }

    impl Drop for Fades {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    /// The previous picture is held for the fade only, and the app repaints
    /// for the fade only.
    #[test]
    fn lyrics_backdrop_fades_from_the_previous_song_and_then_drops_it() {
        let mut fades = Fades::new("fade");
        let first = fades.change_to(FIRST);
        assert!(fades.backdrop.fading.is_none(), "the first does not fade");

        let second = fades.change_to(SECOND);
        fades.hold_fade();
        assert_eq!(fades.fading_from(), Some((first, 0.0)));
        assert!(fades.repaints(SECOND), "a fade keeps drawing");

        fades.end_fade();
        assert_eq!(fades.fading_from(), None);
        assert!(!fades.repaints(SECOND), "nothing moves any more");
        assert_eq!(fades.draw(Some(SECOND)), Some(second));
        assert!(
            fades.backdrop.fading.is_none(),
            "the old picture is dropped"
        );
        let textures = fades.ctx.tex_manager();
        assert!(
            textures.read().meta(first).is_none(),
            "and its memory freed"
        );
    }

    /// A skip during a fade leaves it running, and the next picture waits
    /// for its end before it fades in itself.
    #[test]
    fn lyrics_backdrop_finishes_a_fade_before_the_next_song() {
        let mut fades = Fades::new("fade-skip");
        let first = fades.change_to(FIRST);
        let second = fades.change_to(SECOND);
        fades.hold_fade();

        assert_eq!(fades.draw(Some(THIRD)), Some(second));
        // Put the finished picture in the channel, so it is surely there.
        let (tx, rx) = std::sync::mpsc::channel();
        let image = egui::ColorImage::filled([4, 4], egui::Color32::GREEN);
        tx.send(Ok(Some(image))).unwrap();
        fades.backdrop.pending = Some(rx);
        assert_eq!(fades.draw(Some(THIRD)), Some(second), "it waits");
        assert_eq!(fades.fading_from(), Some((first, 0.0)), "the fade goes on");

        fades.end_fade();
        let third = fades.draw(Some(THIRD)).unwrap();
        assert_ne!(third, second);
        fades.hold_fade();
        assert_eq!(fades.fading_from(), Some((second, 0.0)));

        assert_eq!(fades.draw(None), None);
        assert!(fades.backdrop.fading.is_none(), "no song clears the fade");
    }

    /// Leaving in the middle of a fade lets the previous picture go, and
    /// keeps the newest.
    #[test]
    fn lyrics_backdrop_lets_the_previous_song_go_when_no_longer_drawn() {
        let mut fades = Fades::new("left");
        let first = fades.change_to(FIRST);
        let second = fades.change_to(SECOND);
        fades.hold_fade();
        let textures = fades.ctx.tex_manager();
        assert!(textures.read().meta(first).is_some());
        fades.backdrop.end_fade();
        assert!(textures.read().meta(first).is_none());
        assert_eq!(fades.draw(Some(SECOND)), Some(second));
        assert_eq!(fades.fading_from(), None);
    }

    /// A song that came on while full screen was closed does not fade in
    /// over the one from before, but the next one does.
    #[test]
    fn lyrics_backdrop_swaps_at_once_when_opened_on_another_song() {
        let mut fades = Fades::new("opened");
        fades.change_to(FIRST);
        for _ in 0..3 {
            let mut output = fades.ctx.run_ui(Default::default(), |_ui| {});
            output.textures_delta.clear();
        }
        fades.change_to(SECOND);
        assert_eq!(fades.fading_from(), None, "nobody saw it change");
        fades.change_to(THIRD);
        assert!(fades.fading_from().is_some());
    }

    #[test]
    fn lyrics_backdrop_swaps_at_once_with_reduced_motion() {
        let mut fades = Fades::new("fade-reduced");
        crate::motion::apply(&fades.ctx, true);
        fades.change_to(FIRST);
        fades.change_to(SECOND);
        assert!(fades.backdrop.fading.is_none());
        assert_eq!(fades.fading_from(), None);
    }

    /// The black over a see-through picture cannot fade without a flash, so
    /// a change to one or from one is a swap.
    #[test]
    fn lyrics_backdrop_swaps_at_once_around_a_see_through_cover() {
        let mut fades = Fades::new("fade-holes");
        let mut bytes = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(64, 64, image::Rgba([40, 40, 200, 100]))
            .write_to(&mut bytes, image::ImageFormat::Png)
            .unwrap();
        std::fs::write(fades.loader.inner.cache_path(SECOND), bytes.into_inner()).unwrap();

        fades.change_to(FIRST);
        fades.change_to(SECOND);
        assert!(!fades.backdrop.is_opaque());
        assert!(fades.backdrop.fading.is_none(), "whole to see-through");
        fades.change_to(THIRD);
        assert!(fades.backdrop.is_opaque());
        assert!(fades.backdrop.fading.is_none(), "see-through to whole");
    }

    #[test]
    fn blurred_background_rejects_oversized_decode_before_thumbnailing() {
        let image = image::RgbImage::from_pixel(8193, 1, image::Rgb([20, 30, 40]));
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        assert!(blurred_background(bytes.get_ref(), LYRICS_BLUR).is_none());
    }

    fn softened_test_image() -> egui::ColorImage {
        egui::ColorImage::filled([1, 1], egui::Color32::WHITE)
    }

    /// A painted cover keeps only its texture: the encoded bytes and the
    /// decoded image both go, and a softened cover of the same artwork is
    /// still made, from the disk cache.
    #[test]
    fn painted_covers_keep_only_their_texture() {
        let runtime = artwork_test_runtime();
        let dir =
            std::env::temp_dir().join(format!("spotifast-painted-texture-{}", std::process::id()));
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        let uri = "https://i.scdn.co/image/painted";
        cached_png(&loader, uri, [20, 30, 40]);
        let bytes: Arc<[u8]> = std::fs::read(loader.inner.cache_path(uri)).unwrap().into();
        loader.inner.entries.lock().unwrap().insert(
            uri.into(),
            Entry::Ready {
                retained: bytes.len(),
                bytes: Some(bytes),
                last_used: Instant::now(),
            },
        );
        let decoded_bytes = |ctx: &egui::Context| -> usize {
            ctx.loaders()
                .image
                .lock()
                .iter()
                .map(|loader| loader.byte_size())
                .sum()
        };
        let texture_ready = |ctx: &egui::Context| {
            matches!(
                ctx.try_load_texture(uri, COVER_TEXTURE, Default::default()),
                Ok(egui::load::TexturePoll::Ready { .. })
            )
        };
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                while !texture_ready(&ctx) {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                assert!(decoded_bytes(&ctx) > 0, "egui decoded the cover");
                // What painting the cover does on the frame its texture appears.
                assert!(loader.release_bytes(uri));
                forget_decoded(&ctx, uri);
                assert!(!loader.release_bytes(uri), "only the first frame releases");
                assert_eq!(decoded_bytes(&ctx), 0, "the decoded copy is let go");
                assert!(texture_ready(&ctx), "the texture stays");

                let mut covers = SoftenedCovers::default();
                loop {
                    let texture = covers.texture(&ctx, &loader, uri);
                    assert!(
                        matches!(
                            loader.inner.entries.lock().unwrap().get(uri),
                            Some(Entry::Ready { bytes: None, .. })
                        ),
                        "softening must not restart the byte loader"
                    );
                    if let Some(texture) = texture {
                        assert_eq!(texture.resolution(), [256, 256]);
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                assert!(covers.pending.is_empty());
            })
            .await
            .expect("a painted cover is softened from the disk cache");
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    /// Artwork that cannot be read right now, offline say, is asked for
    /// again a little later rather than given up on.
    #[test]
    fn softened_cover_retries_artwork_it_could_not_read() {
        let ctx = egui::Context::default();
        let mut covers = SoftenedCovers::default();
        covers.pending.insert("offline".to_string());
        covers
            .ready_tx
            .send(("offline".to_string(), Err("no network".to_string())))
            .unwrap();
        covers.receive_ready(&ctx);
        assert!(covers.pending.is_empty());
        assert!(!covers.failed.contains("offline"));
        assert!(covers.retry_at.contains_key("offline"));
    }

    #[test]
    fn softened_cover_pending_requests_are_deduplicated() {
        let runtime = artwork_test_runtime();
        let dir =
            std::env::temp_dir().join(format!("spotifast-softened-pending-{}", std::process::id()));
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        let mut covers = SoftenedCovers::default();
        covers.pending.insert("pending".to_string());

        assert!(covers.texture(&ctx, &loader, "pending").is_none());
        assert_eq!(covers.pending.len(), 1);

        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn softened_cover_completion_and_failure_clear_pending_state() {
        let ctx = egui::Context::default();
        let mut covers = SoftenedCovers::default();
        covers.pending.insert("ready".to_string());
        covers.pending.insert("broken".to_string());
        covers
            .ready_tx
            .send(("ready".to_string(), Ok(Some(softened_test_image()))))
            .unwrap();
        covers
            .ready_tx
            .send(("broken".to_string(), Ok(None)))
            .unwrap();

        covers.receive_ready(&ctx);

        assert!(covers.pending.is_empty());
        assert!(covers.textures.contains_key("ready"));
        assert!(covers.failed.contains("broken"));
    }

    #[test]
    fn softened_cover_completion_evicts_the_oldest_texture() {
        let ctx = egui::Context::default();
        let mut covers = SoftenedCovers::default();
        let now = Instant::now();
        for index in 0..HELD_COVERS {
            covers.textures.insert(
                format!("cover-{index}"),
                SoftenedCover {
                    texture: ctx.load_texture(
                        format!("cover-{index}"),
                        softened_test_image(),
                        egui::TextureOptions::LINEAR,
                    ),
                    last_used: now + Duration::from_secs(index as u64),
                },
            );
        }
        covers.pending.insert("fresh".to_string());
        covers
            .ready_tx
            .send(("fresh".to_string(), Ok(Some(softened_test_image()))))
            .unwrap();

        covers.receive_ready(&ctx);

        assert_eq!(covers.textures.len(), HELD_COVERS);
        assert!(!covers.textures.contains_key("cover-0"));
        assert!(covers.textures.contains_key("fresh"));
    }

    #[test]
    fn blurred_background_blurs_edges_and_bounds_texture_size() {
        let image = image::RgbImage::from_fn(640, 320, |x, _| {
            if x < 320 {
                image::Rgb([255, 0, 0])
            } else {
                image::Rgb([0, 0, 255])
            }
        });
        let mut bytes = std::io::Cursor::new(Vec::new());
        image.write_to(&mut bytes, image::ImageFormat::Png).unwrap();
        let background = blurred_background(bytes.get_ref(), LYRICS_BLUR).expect("valid artwork");
        assert_eq!(background.resolution(), [256, 128]);
        let center = background.pixels()[64 * 256 + 128];
        assert!(
            center.r() > 40 && center.b() > 40,
            "the edge must be blurred: {center:?}"
        );
        assert!(
            background.pixels()[0].r() > 240,
            "the cover's colors remain recognizable"
        );
        assert!(blurred_background(b"broken artwork", LYRICS_BLUR).is_none());
    }

    /// The media controls ask for a file rather than a URL, and have to be
    /// told "not yet" rather than handed a path to nothing: macOS loads cover
    /// art itself and dereferences a failed load without checking it, which
    /// takes the whole process with it.
    #[test]
    fn a_cached_file_is_named_only_once_it_is_really_there() {
        let dir = std::env::temp_dir().join(format!("spotifast-art-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime to hand the loader");
        let loader = ArtLoader::new(
            crate::http::plain_client(),
            runtime.handle().clone(),
            dir.clone(),
        );
        let url = "https://i.scdn.co/image/abc";

        assert_eq!(loader.cached_file(url), None, "nothing downloaded yet");

        // A half-written download never appears under its real name -- the
        // cache renames one into place -- but an empty file is not artwork.
        let path = loader.inner.cache_path(url);
        std::fs::write(&path, b"").expect("an empty file");
        assert_eq!(loader.cached_file(url), None, "empty is not artwork");

        std::fs::write(&path, b"\xff\xd8\xff jpeg-ish").expect("a file with bytes");
        assert_eq!(loader.cached_file(url), Some(path));

        let _ = std::fs::remove_dir_all(&dir);
    }

    /// A local file's cover is read from the file, and kept as a file for
    /// the media controls. A file without one is remembered, so its rows
    /// keep the placeholder instead of reading it again (#1001).
    #[test]
    fn a_local_file_cover_is_read_from_the_file() {
        use crate::local_tags::tests::{apic, mp3_with};
        let dir = std::env::temp_dir().join(format!("spotifast-local-art-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.join("cache"));
        let song = dir.join("song.mp3");
        std::fs::write(&song, mp3_with(&[apic(3, b"the cover")])).unwrap();
        let url = crate::local_tags::art_url(&song);
        assert!(is_art(&url));
        let bytes = runtime.block_on(loader.fetch(&url)).unwrap();
        assert_eq!(&bytes[..], b"the cover");
        runtime.block_on(wait_for_artwork_file(
            &loader.inner.cache_path(&url),
            b"the cover",
        ));
        assert!(!loader.is_coverless(&url));

        let bare = dir.join("bare.mp3");
        std::fs::write(&bare, mp3_with(&[])).unwrap();
        let bare_url = crate::local_tags::art_url(&bare);
        assert!(runtime.block_on(loader.fetch(&bare_url)).is_err());
        assert!(loader.is_coverless(&bare_url));
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// Bytes that do not decode are an error, not a cover without a
    /// colour, and discarding them sends the next read to the network.
    #[test]
    fn undecodable_cached_artwork_is_downloaded_again() {
        let dir =
            std::env::temp_dir().join(format!("spotifast-art-undecodable-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let mut good = Vec::new();
        image::RgbImage::from_pixel(8, 8, image::Rgb([20, 120, 200]))
            .write_to(
                &mut std::io::Cursor::new(&mut good),
                image::ImageFormat::Png,
            )
            .unwrap();
        runtime.block_on(async {
            let (url, server) = serve_artwork("200 OK", good.clone()).await;
            let path = loader.inner.cache_path(&url);
            std::fs::create_dir_all(&dir).unwrap();
            std::fs::write(&path, b"not a picture").unwrap();
            let cached = loader.fetch(&url).await.unwrap();
            assert_eq!(&*cached, b"not a picture", "read from the disk cache");
            assert!(
                loader.palette(&url).await.is_err(),
                "an error, not no colour"
            );
            assert_eq!(loader.cached_file(&url), None, "discarded from disk");

            let fresh = loader.fetch(&url).await.unwrap();
            assert_eq!(&*fresh, good.as_slice(), "downloaded again");
            // The server answers once: the colour is read from the cache
            // the download writes, so wait for it to land.
            wait_for_artwork_file(&path, &good).await;
            assert!(
                loader
                    .palette(&url)
                    .await
                    .is_ok_and(|palette| !palette.is_empty())
            );
            server.await.unwrap();
        });
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Two writes of the same artwork under way at once each have their own
    /// temporary file: the one found stale removes only its own, and the
    /// current one lands with its bytes.
    #[test]
    fn a_stale_cache_write_leaves_a_current_ones_alone() {
        let dir =
            std::env::temp_dir().join(format!("spotifast-art-two-writes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let url = "https://i.scdn.co/image/two-writes";
        let stale = loader.inner.discarded(url);
        loader.discard(url);
        let current = loader.inner.discarded(url);
        let good = loader.inner.stage_cache(url, b"a later download").unwrap();
        let bad = loader.inner.stage_cache(url, b"not a picture").unwrap();
        assert_ne!(good, bad, "a temporary file each");
        loader.inner.publish_cache(url, &bad, stale);
        assert!(good.exists(), "the stale write removes only its own");
        loader.inner.publish_cache(url, &good, current);
        assert_eq!(
            std::fs::read(loader.inner.cache_path(url)).unwrap(),
            b"a later download"
        );
        assert!(temporaries(&dir).is_empty());
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A cache write that was under way when its artwork was discarded
    /// does not put the discarded bytes back on disk.
    #[test]
    fn a_write_under_way_does_not_restore_discarded_artwork() {
        let dir =
            std::env::temp_dir().join(format!("spotifast-art-discard-race-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let url = "https://i.scdn.co/image/undecodable";
        let started = loader.inner.discarded(url);
        loader.discard(url);
        loader.inner.write_cache(url, b"not a picture", started);
        assert_eq!(loader.cached_file(url), None, "the discard stands");
        assert!(temporaries(&dir).is_empty());

        let now = loader.inner.discarded(url);
        loader.inner.write_cache(url, b"a later download", now);
        assert!(loader.cached_file(url).is_some(), "a later write lands");
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A download asked for before its artwork was discarded is not written
    /// to the disk cache: it may bring the same bad bytes.
    #[test]
    fn a_download_asked_before_a_discard_is_not_cached() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        let dir = std::env::temp_dir().join(format!(
            "spotifast-art-discard-download-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        // One blocking thread runs the cache write and the check after it in
        // the order they were spawned.
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .max_blocking_threads(1)
            .build()
            .unwrap();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let path = runtime.block_on(async {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}/cover", listener.local_addr().unwrap());
            let (asked, heard) = tokio::sync::oneshot::channel();
            let (answer, go) = tokio::sync::oneshot::channel::<()>();
            let server = tokio::spawn(async move {
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    request.push(socket.read_u8().await.unwrap());
                }
                asked.send(()).unwrap();
                go.await.unwrap();
                let body = b"not a picture";
                let header = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                socket.write_all(header.as_bytes()).await.unwrap();
                socket.write_all(body).await.unwrap();
            });
            let inner = Arc::clone(&loader.inner);
            let download = tokio::spawn({
                let url = url.clone();
                async move { inner.fetch(&url).await }
            });
            heard.await.unwrap();
            loader.discard(&url);
            answer.send(()).unwrap();
            let bytes = download.await.unwrap().unwrap();
            assert_eq!(&*bytes, b"not a picture");
            server.await.unwrap();
            loader.inner.cache_path(&url)
        });
        // Shutting down waits for the blocking cache write the download
        // left behind, so what it did is on disk before it is looked at.
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        assert!(!path.exists(), "the discard stands");
        assert!(temporaries(&dir).is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A load that was under way when its artwork was discarded does not
    /// put the discarded bytes back in memory.
    #[test]
    fn a_load_under_way_does_not_restore_discarded_artwork() {
        let dir =
            std::env::temp_dir().join(format!("spotifast-art-discard-load-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let url = "https://i.scdn.co/image/undecodable";
        let ready = |bytes: &[u8]| Entry::Ready {
            retained: bytes.len(),
            bytes: Some(Arc::from(bytes)),
            last_used: Instant::now(),
        };
        let started = loader.inner.discarded(url);
        loader.discard(url);
        loader
            .inner
            .settle(url.to_string(), ready(b"not a picture"), started);
        assert!(!loader.is_ready(url), "the discard stands");

        let now = loader.inner.discarded(url);
        loader
            .inner
            .settle(url.to_string(), ready(b"a later download"), now);
        assert!(loader.is_ready(url), "a later load lands");
        drop(loader);
        runtime.shutdown_timeout(Duration::from_secs(10));
        let _ = std::fs::remove_dir_all(dir);
    }

    /// Covers further down a list wait for those on screen to settle:
    /// arrived or failed, never still on their way.
    #[test]
    fn artwork_is_settled_once_it_arrives_or_fails() {
        let dir = std::env::temp_dir().join(format!("spotifast-settled-{}", std::process::id()));
        let runtime = artwork_test_runtime();
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        let url = "https://i.scdn.co/image/on-screen";
        assert!(!loader.is_settled(url), "never asked for");
        assert!(loader.prefetch(&ctx, url));
        assert!(!loader.is_settled(url), "still on its way");
        let entry = |state| {
            loader
                .inner
                .entries
                .lock()
                .expect("the entries")
                .insert(url.to_string(), state);
        };
        entry(Entry::Failed("gone".into()));
        assert!(loader.is_settled(url), "failed");
        entry(Entry::Ready {
            bytes: None,
            last_used: Instant::now(),
            retained: 0,
        });
        assert!(loader.is_settled(url), "arrived");
        assert!(
            loader.is_settled("file:///tmp/cover.jpg"),
            "not art this loader fetches"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prefetching_starts_one_download_and_not_another() {
        let dir = std::env::temp_dir().join(format!("spotifast-prefetch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime to hand the loader");
        let loader = ArtLoader::new(
            crate::http::plain_client(),
            runtime.handle().clone(),
            dir.clone(),
        );
        let ctx = egui::Context::default();
        let url = "https://i.scdn.co/image/never-drawn";

        assert!(loader.prefetch(&ctx, url), "nobody has asked for it yet");
        assert!(!loader.prefetch(&ctx, url), "it is already on its way");

        // A scheme the loader does not answer for is refused outright, the
        // same as in `load`, and nothing is remembered about it.
        let local = "file:///tmp/cover.jpg";
        assert!(
            !loader.prefetch(&ctx, local),
            "not a URL this loader fetches"
        );
        assert!(
            !loader
                .inner
                .entries
                .lock()
                .expect("the entries")
                .contains_key(local),
            "a URI it cannot fetch was remembered anyway"
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn the_accent_is_the_dominant_hue() {
        let mut image = image::RgbImage::new(16, 16);
        for (x, _, pixel) in image.enumerate_pixels_mut() {
            *pixel = if x < 12 {
                image::Rgb([20, 120, 200])
            } else {
                image::Rgb([255, 255, 255])
            };
        }
        let mut bytes = Vec::new();
        image
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        let color = art_palette(&bytes).unwrap()[0];
        assert!(
            color[2] > color[0],
            "expected the blue field, got {color:?}"
        );
    }

    fn cover_png(image: &image::RgbImage) -> Vec<u8> {
        let mut bytes = Vec::new();
        image
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Png,
            )
            .unwrap();
        bytes
    }

    /// The visualizer sweeps across a cover's own colours: the accent first,
    /// then each other hue it shows enough of, while a few stray pixels and a
    /// white border colour nothing.
    #[test]
    fn the_palette_holds_each_hue_the_cover_shows() {
        let (blue, red, stray) = ([20, 120, 200], [200, 40, 40], [40, 200, 60]);
        let image = image::RgbImage::from_fn(48, 48, |x, y| {
            image::Rgb(match (x, y) {
                (0..4, _) => [255, 255, 255],
                (47, 47) => stray,
                (4..32, _) => blue,
                _ => red,
            })
        });
        let palette = art_palette(&cover_png(&image)).unwrap();
        assert_eq!(palette.len(), 2, "{palette:?}");
        assert_eq!(hue(palette[0]), hue(blue), "{palette:?}");
        assert_eq!(hue(palette[1]), hue(red), "{palette:?}");
    }

    /// Shades of one hue are one colour, and so are a cover's greys: the
    /// visualizer would draw each the same.
    #[test]
    fn the_palette_counts_shades_of_one_hue_once() {
        let image = image::RgbImage::from_fn(48, 48, |x, _| {
            image::Rgb(match x {
                0..16 => [20, 120, 200],
                16..32 => [60, 150, 220],
                32..40 => [90, 90, 90],
                _ => [200, 200, 200],
            })
        });
        let palette = art_palette(&cover_png(&image)).unwrap();
        assert_eq!(palette.len(), 2, "{palette:?}");
        assert!(has_hue(palette[0]), "{palette:?}");
        assert!(!has_hue(palette[1]), "{palette:?}");
    }

    /// A cover with many hues gives the visualizer at most four.
    #[test]
    fn the_palette_holds_at_most_four_colours() {
        let hues = [
            [220, 40, 40],
            [220, 160, 40],
            [120, 220, 40],
            [40, 220, 200],
            [40, 80, 220],
            [180, 40, 220],
        ];
        let image = image::RgbImage::from_fn(48, 48, |x, _| image::Rgb(hues[x as usize / 8]));
        let palette = art_palette(&cover_png(&image)).unwrap();
        assert_eq!(palette.len(), PALETTE_COLOURS, "{palette:?}");
        assert!(art_palette(b"not an image").is_err());
    }

    /// #813: Spotify's CDN sometimes serves a cover's bytes as WebP: the
    /// same playlist can return a JPEG URL one time and a WebP URL the
    /// next. The decoder behind both the page tint and egui's image loaders
    /// must accept WebP, or every size of that cover shows the placeholder.
    #[test]
    fn webp_cover_bytes_tint_and_decode_through_the_image_loaders() {
        let image = image::RgbImage::from_pixel(16, 16, image::Rgb([20, 120, 200]));
        let mut bytes = Vec::new();
        image
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::WebP,
            )
            .expect("the image crate encodes WebP");
        let color = *art_palette(&bytes)
            .expect("a WebP cover decodes")
            .first()
            .expect("a WebP cover tints the page");
        assert!(
            color[2] > color[0],
            "expected the blue field, got {color:?}"
        );

        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("spotifast-art-webp-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        egui_extras::install_image_loaders(&ctx);
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        let uri = "https://i.scdn.co/image/webp-cover";
        let payload: Arc<[u8]> = bytes.into();
        loader.inner.entries.lock().unwrap().insert(
            uri.into(),
            Entry::Ready {
                retained: payload.len(),
                bytes: Some(payload),
                last_used: Instant::now(),
            },
        );
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    match ctx.try_load_texture(uri, Default::default(), Default::default()) {
                        Ok(egui::load::TexturePoll::Ready { .. }) => break,
                        Ok(egui::load::TexturePoll::Pending { .. }) => {}
                        Err(error) => panic!("the WebP cover failed to decode: {error}"),
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("the WebP cover produces a texture");
        });
        std::fs::remove_dir_all(dir).unwrap();
    }

    fn held(items: &[(&str, u64, usize)]) -> Vec<(String, Instant, usize)> {
        let base = Instant::now();
        items
            .iter()
            .map(|(url, age_secs, bytes)| {
                (
                    (*url).to_string(),
                    base - std::time::Duration::from_secs(*age_secs),
                    *bytes,
                )
            })
            .collect()
    }

    /// Rule: nothing is let go of while it all fits. This is the case
    /// that matters: an evening of listening never reaches the budget,
    /// so no cover ever blinks out and back (#129).
    #[test]
    fn artwork_that_fits_is_all_kept() {
        let art = held(&[("a", 600, 1000), ("b", 300, 1000), ("c", 1, 1000)]);
        assert!(over_budget(art, 10_000).is_empty());
    }

    /// Rule: over the budget, the oldest go first, and only as many as
    /// it takes to fit.
    #[test]
    fn the_oldest_go_until_the_rest_fit() {
        let art = held(&[
            ("oldest", 900, 1000),
            ("middle", 600, 1000),
            ("newest", 1, 1000),
        ]);
        assert_eq!(over_budget(art, 2000), vec!["oldest"]);
    }

    #[test]
    fn enough_go_to_get_under_the_budget() {
        let art = held(&[
            ("oldest", 900, 1000),
            ("middle", 600, 1000),
            ("newest", 1, 1000),
        ]);
        assert_eq!(over_budget(art, 900), vec!["oldest", "middle", "newest"]);
    }

    /// Rule: an empty gallery asks nothing of anyone.
    #[test]
    fn nothing_held_lets_nothing_go() {
        assert!(over_budget(Vec::new(), 0).is_empty());
    }

    fn retained_total(loader: &ArtLoader) -> usize {
        let encoded: usize = loader
            .inner
            .entries
            .lock()
            .expect("lock")
            .values()
            .map(|entry| match entry {
                Entry::Ready { retained, .. } => *retained,
                _ => 0,
            })
            .sum();
        let textures: usize = loader
            .inner
            .textures
            .lock()
            .expect("lock")
            .values()
            .flat_map(HashMap::values)
            .map(|copy| copy.bytes)
            .sum();
        encoded + textures
    }

    #[test]
    fn large_covers_evict_using_texture_sizes() {
        let one = texture_bytes(640, 640);
        assert_eq!(one, 640 * 640 * 4 * 4 / 3);
        let jpeg = 50_000usize;
        let dir = std::env::temp_dir().join(format!(
            "spotifast-art-budget-{}-{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime for eviction");
        let loader = ArtLoader::new(
            crate::http::plain_client(),
            runtime.handle().clone(),
            dir.clone(),
        );
        let now = Instant::now();
        for i in 0..40 {
            let url = format!("https://i.scdn.co/image/{i}");
            loader.inner.entries.lock().expect("lock").insert(
                url,
                Entry::Ready {
                    bytes: Some(Arc::from(vec![0u8; jpeg])),
                    last_used: now - Duration::from_secs(40 - i),
                    retained: jpeg,
                },
            );
        }
        let jpeg_total = retained_total(&loader);
        assert!(
            jpeg_total < HELD_BYTES,
            "JPEG-only covers must still fit the budget: {jpeg_total}"
        );
        for i in 0..40 {
            let url = format!("https://i.scdn.co/image/{i}");
            loader.release_bytes(&url);
            assert!(loader.note_texture(&url, &scaled_uri(&url, 640), 640, 640));
        }
        let before = retained_total(&loader);
        assert_eq!(before, 40 * one);
        assert!(
            before > HELD_BYTES,
            "640×640 cover textures must exceed 64 MiB: {before}"
        );
        let ctx = egui::Context::default();
        loader.evict(&ctx);
        let after = retained_total(&loader);
        assert!(
            after <= HELD_BYTES,
            "eviction must bring retained texture bytes under budget: after={after}"
        );
        assert!(
            after < before,
            "a long scroll of large covers must free memory: before={before} after={after}"
        );
        let entries = loader.inner.entries.lock().expect("lock");
        assert!(
            !entries.contains_key("https://i.scdn.co/image/0"),
            "the oldest scrolled-away cover must go first"
        );
        assert!(
            entries.contains_key("https://i.scdn.co/image/39"),
            "the cover just scrolled into view must stay"
        );
        drop(entries);
        assert!(
            !loader
                .inner
                .textures
                .lock()
                .expect("lock")
                .contains_key("https://i.scdn.co/image/0"),
            "its scaled copies go with it"
        );
        loader.forget_all();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn scaled_cover_uris_round_trip_and_step_by_32_pixels() {
        let url = "https://i.scdn.co/image/ab67";
        let uri = scaled_uri(url, 96);
        assert_eq!(parse_scaled(&uri), Some((url, 96)));
        assert_eq!(parse_scaled(url), None, "the source itself is not scaled");
        assert_eq!(parse_scaled("bytes://cover#spotifast-px=96"), None);
        assert_eq!(cover_pixels(44.0), 64);
        assert_eq!(cover_pixels(64.0), 64);
        assert_eq!(cover_pixels(65.5), 96);
        assert_eq!(cover_pixels(0.0), 32);
    }

    /// A cover is scaled down with a filter that keeps fine detail, and
    /// never up.
    #[test]
    fn covers_are_scaled_down_to_their_pixels_and_never_up() {
        let stripes = image::RgbImage::from_fn(300, 150, |x, _| {
            if x % 2 == 0 {
                image::Rgb([0, 0, 0])
            } else {
                image::Rgb([255, 255, 255])
            }
        });
        let small = scaled(stripes.clone().into(), 60);
        assert_eq!(small.resolution(), [60, 30]);
        // Five stripes to a pixel average out to grey rather than landing on
        // whichever stripe a plain sample would hit.
        let [r, _, _, _] = small.pixels()[15 * 60 + 30].to_srgba_unmultiplied();
        assert!((100..=160).contains(&r), "{r}");
        let same = scaled(stripes.into(), 640);
        assert_eq!(same.resolution(), [300, 150]);
    }

    /// Averaging a large cover down before the Lanczos filter changes the
    /// picture by less than a level or two, on artwork full of fine lines
    /// and edges, and the copy is the size asked for.
    #[test]
    fn a_large_reduction_averages_first_for_the_same_picture() {
        let artwork = image::RgbImage::from_fn(640, 480, |x, y| {
            let line = ((x + 2 * y) / 3) % 7 < 2;
            let edge = x > 320 && y < 200;
            let shade = (x * 255 / 640) as u8;
            match (line, edge) {
                (true, _) => image::Rgb([255, 255, 255]),
                (false, true) => image::Rgb([200, 20, shade]),
                (false, false) => image::Rgb([shade, 60, 90]),
            }
        });
        let averaged = scaled(artwork.clone().into(), 64);
        assert_eq!(averaged.resolution(), [64, 48]);
        let direct = image::DynamicImage::from(artwork)
            .resize_exact(64, 48, image::imageops::FilterType::Lanczos3)
            .to_rgba8();
        let difference: f64 = averaged
            .pixels()
            .iter()
            .zip(direct.pixels())
            .map(|(averaged, direct)| {
                let averaged = averaged.to_srgba_unmultiplied();
                (0..3)
                    .map(|channel| {
                        (f64::from(averaged[channel]) - f64::from(direct[channel])).abs()
                    })
                    .sum::<f64>()
            })
            .sum::<f64>()
            / (64.0 * 48.0 * 3.0);
        assert!(difference < 2.0, "mean difference {difference}");
    }

    /// The same artwork wanted at two sizes, a library row's and a page
    /// header's: the row's copy, painted every frame, must not keep taking
    /// the bytes the header's copy is reloading from the disk, or the
    /// header stays blurry for good.
    #[test]
    fn a_second_size_of_painted_artwork_is_still_made() {
        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("spotifast-two-sizes-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        ctx.add_image_loader(Arc::new(loader.scaler()));
        let url = "https://i.scdn.co/image/two-sizes";
        cached_png(&loader, url, [20, 30, 40]);
        let palette = crate::theme::Palette::dark();
        let small = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(32.0, 32.0));
        let large = egui::Rect::from_min_size(egui::pos2(100.0, 0.0), egui::vec2(64.0, 64.0));
        let made = |ctx: &egui::Context, pixels: u32| {
            let uri = scaled_uri(url, pixels);
            ctx.tex_manager()
                .read()
                .allocated()
                .any(|(_, meta)| meta.name == uri)
        };
        let frame = |ctx: &egui::Context, rects: &[egui::Rect]| {
            let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
                for rect in rects {
                    crate::ui::widgets::paint_cover(
                        ui,
                        &palette,
                        Some(url),
                        *rect,
                        6.0,
                        crate::theme::Icon::Music,
                        Some(&loader),
                    );
                }
            });
            output.textures_delta.clear();
        };
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                while !made(&ctx, 32) {
                    frame(&ctx, &[small]);
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
                while !made(&ctx, 64) {
                    frame(&ctx, &[small, large]);
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("both sizes are made");
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A panel resized from one size to the next leaves the copy at the
    /// old size unpainted; it goes. Two sizes painted together, a row's and
    /// a page header's, both stay, even after the window has sat idle for
    /// minutes, as does a cover's only copy.
    #[test]
    fn copies_no_longer_painted_at_their_size_are_let_go() {
        let now = Instant::now();
        let copy = |ago: u64| PaintedCopy {
            bytes: 1,
            painted: now - Duration::from_secs(ago),
        };
        let resized = "https://i.scdn.co/image/resized";
        let shared = "https://i.scdn.co/image/shared";
        let alone = "https://i.scdn.co/image/alone";
        let idle = "https://i.scdn.co/image/idle";
        let mut textures: HashMap<String, HashMap<String, PaintedCopy>> = HashMap::new();
        textures.insert(
            resized.into(),
            HashMap::from([
                (scaled_uri(resized, 224), copy(30)),
                (scaled_uri(resized, 256), copy(0)),
            ]),
        );
        textures.insert(
            shared.into(),
            HashMap::from([
                (scaled_uri(shared, 64), copy(1)),
                (scaled_uri(shared, 224), copy(0)),
            ]),
        );
        textures.insert(
            alone.into(),
            HashMap::from([(scaled_uri(alone, 64), copy(600))]),
        );
        textures.insert(
            idle.into(),
            HashMap::from([
                (scaled_uri(idle, 64), copy(601)),
                (scaled_uri(idle, 288), copy(600)),
            ]),
        );
        assert_eq!(superseded(&mut textures), [scaled_uri(resized, 224)]);
        assert_eq!(textures[resized].len(), 1);
        assert_eq!(textures[shared].len(), 2);
        assert_eq!(textures[alone].len(), 1);
        assert_eq!(textures[idle].len(), 2, "painted together, then idle");
    }

    /// A new window's egui holds none of the old one's textures, so each
    /// copy counts as new again, and its decoded image is let go of again.
    #[test]
    fn a_new_window_starts_without_copies() {
        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("spotifast-new-window-{}", std::process::id()));
        let loader = artwork_test_loader(&runtime, dir.clone());
        let url = "https://i.scdn.co/image/window";
        let uri = scaled_uri(url, 64);
        assert!(loader.note_texture(url, &uri, 64, 64));
        assert!(!loader.note_texture(url, &uri, 64, 64));
        loader.forget_textures();
        assert!(!loader.has_copy(url));
        assert!(loader.note_texture(url, &uri, 64, 64));
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn the_nearest_copy_has_the_pixels_asked_for_or_is_the_largest() {
        let url = "https://i.scdn.co/image/nearest";
        let copies = [64, 224, 320].map(|pixels| scaled_uri(url, pixels));
        let nearest_to = |pixels| nearest(copies.iter().map(String::as_str), pixels);
        assert_eq!(nearest_to(200), Some(copies[1].as_str()));
        assert_eq!(nearest_to(224), Some(copies[1].as_str()));
        assert_eq!(nearest_to(32), Some(copies[0].as_str()));
        assert_eq!(nearest_to(640), Some(copies[2].as_str()), "none is enough");
        assert_eq!(nearest(std::iter::empty(), 64), None);
    }

    /// The textures `shapes` are painted with, besides the font atlas.
    fn painted_textures(shapes: &[egui::epaint::ClippedShape]) -> Vec<egui::TextureId> {
        shapes
            .iter()
            .filter_map(|clipped| match &clipped.shape {
                egui::Shape::Rect(rect) => rect.brush.as_ref().map(|brush| brush.fill_texture_id),
                egui::Shape::Mesh(mesh) => Some(mesh.texture_id),
                _ => None,
            })
            .filter(|texture| *texture != egui::TextureId::default())
            .collect()
    }

    /// The texture egui made of the copy at `uri`, once it has.
    fn texture_named(ctx: &egui::Context, uri: &str) -> Option<egui::TextureId> {
        ctx.tex_manager()
            .read()
            .allocated()
            .find(|(_, meta)| meta.name == uri)
            .map(|(texture, _)| *texture)
    }

    /// Paints frames until egui has made each of `uris`, painting `paint`.
    fn paint_until_made(
        runtime: &tokio::runtime::Runtime,
        ctx: &egui::Context,
        uris: &[String],
        mut paint: impl FnMut(&mut egui::Ui),
    ) {
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                while uris.iter().any(|uri| texture_named(ctx, uri).is_none()) {
                    let mut output = ctx.run_ui(egui::RawInput::default(), &mut paint);
                    output.textures_delta.clear();
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("the copies are made");
        });
    }

    /// A cover drawn at a new size shows its copy at the old one while the
    /// new copy is made, though the artwork's bytes are coming back from
    /// the disk for it, rather than the placeholder.
    #[test]
    fn a_cover_changing_size_keeps_its_picture_while_the_new_copy_is_made() {
        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("spotifast-resized-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        ctx.add_image_loader(Arc::new(loader.scaler()));
        let url = "https://i.scdn.co/image/resized";
        cached_png(&loader, url, [20, 30, 40]);
        let palette = crate::theme::Palette::dark();
        let at =
            |size: f32| egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(size, size));
        let cover = |ui: &mut egui::Ui, size: f32| {
            crate::ui::widgets::paint_cover(
                ui,
                &palette,
                Some(url),
                at(size),
                6.0,
                crate::theme::Icon::Music,
                Some(&loader),
            );
        };
        let small = scaled_uri(url, 32);
        paint_until_made(&runtime, &ctx, std::slice::from_ref(&small), |ui| {
            cover(ui, 32.0)
        });
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| cover(ui, 64.0));
        output.textures_delta.clear();
        assert!(texture_named(&ctx, &scaled_uri(url, 64)).is_none());
        assert_eq!(
            painted_textures(&output.shapes),
            [texture_named(&ctx, &small).unwrap()],
            "the small copy stands in"
        );
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A new song's cover still being made leaves the last song's showing.
    #[test]
    fn a_new_songs_cover_keeps_the_last_ones_place_until_it_is_made() {
        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("spotifast-next-song-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        ctx.add_image_loader(Arc::new(loader.scaler()));
        let [first, next] = [
            "https://i.scdn.co/image/first",
            "https://i.scdn.co/image/next",
        ];
        cached_png(&loader, first, [20, 30, 40]);
        cached_png(&loader, next, [200, 30, 40]);
        let palette = crate::theme::Palette::dark();
        let rect = egui::Rect::from_min_size(egui::pos2(0.0, 0.0), egui::vec2(56.0, 56.0));
        let cover = |ui: &mut egui::Ui, url: &str| {
            crate::ui::widgets::playing_cover(ui, &palette, &loader, "bar", Some(url), rect, 6.0);
        };
        let shown = scaled_uri(first, 64);
        paint_until_made(&runtime, &ctx, std::slice::from_ref(&shown), |ui| {
            cover(ui, first)
        });
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| cover(ui, next));
        output.textures_delta.clear();
        assert_eq!(
            painted_textures(&output.shapes),
            [texture_named(&ctx, &shown).unwrap()],
            "the last song's cover stays"
        );
        paint_until_made(&runtime, &ctx, &[scaled_uri(next, 64)], |ui| {
            cover(ui, next)
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    fn png(rgb: [u8; 3]) -> Bytes {
        let mut encoded = std::io::Cursor::new(Vec::new());
        image::RgbImage::from_pixel(64, 64, image::Rgb(rgb))
            .write_to(&mut encoded, image::ImageFormat::Png)
            .unwrap();
        Bytes::Shared(Arc::from(encoded.into_inner()))
    }

    /// A fast scroll asks for many copies at once; only a few are made at
    /// a time.
    #[test]
    fn only_a_few_covers_are_scaled_at_once() {
        use egui::load::ImageLoader;
        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("spotifast-at-once-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        let scaler = loader.scaler();
        let uris: Vec<String> = (0..8)
            .map(|index| {
                let url = format!("https://i.scdn.co/image/scroll-{index}");
                cached_png(&loader, &url, [index * 20, 30, 40]);
                scaled_uri(&url, 32)
            })
            .collect();
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    let mut ready = 0;
                    for uri in &uris {
                        if let Ok(ImagePoll::Ready { .. }) =
                            scaler.load(&ctx, uri, SizeHint::default())
                        {
                            ready += 1;
                        }
                    }
                    let (workers, working) = {
                        let state = scaler.state.lock().unwrap();
                        let working = state
                            .slots
                            .values()
                            .filter(|slot| matches!(slot, Slot::Working))
                            .count();
                        (state.workers, working)
                    };
                    assert!(workers <= SCALING_AT_ONCE, "{workers}");
                    assert!(working <= SCALING_AT_ONCE, "{working}");
                    if ready == uris.len() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("every copy is made in the end");
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A cover scrolled past before its turn is dropped rather than made,
    /// while one still asked for is made. Asked for again, the dropped one
    /// is made too.
    #[test]
    fn a_copy_nobody_asks_for_any_more_is_not_made() {
        use egui::load::ImageLoader;
        let runtime = artwork_test_runtime();
        let ctx = egui::Context::default();
        let scaler = CoverScaler::new(runtime.handle().clone());
        let [gone, shown] = [
            scaled_uri("https://i.scdn.co/image/gone", 32),
            scaled_uri("https://i.scdn.co/image/shown", 32),
        ];
        {
            let mut state = scaler.state.lock().unwrap();
            let waiting = |ago: Duration| Slot::Waiting {
                asked: Instant::now() - ago,
                bytes: png([20, 30, 40]),
                pixels: 32,
            };
            state.slots.insert(gone.clone(), waiting(SCALING_STALE * 2));
            state.slots.insert(shown.clone(), waiting(Duration::ZERO));
            state.workers = 1;
        }
        scale_waiting(&scaler.state, &ctx);
        let state = scaler.state.lock().unwrap();
        assert!(!state.slots.contains_key(&gone), "dropped, not made");
        assert!(matches!(
            state.slots.get(&shown),
            Some(Slot::Ready { result: Ok(_), .. })
        ));
        assert_eq!(state.workers, 0, "the worker is done");
        drop(state);

        let dir =
            std::env::temp_dir().join(format!("spotifast-asked-again-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        cached_png(&loader, "https://i.scdn.co/image/gone", [20, 30, 40]);
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                while !matches!(
                    scaler.load(&ctx, &gone, SizeHint::default()),
                    Ok(ImagePoll::Ready { .. })
                ) {
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("asked for again, it is made");
        });
        let _ = std::fs::remove_dir_all(dir);
    }

    /// A copy made after its cover left the screen, which no frame asks
    /// for, is let go of at the end of a pass; one just made, or asked for,
    /// is kept for egui to make its texture.
    #[test]
    fn a_made_copy_nobody_asks_for_is_let_go() {
        use egui::load::ImageLoader;
        let runtime = artwork_test_runtime();
        let scaler = CoverScaler::new(runtime.handle().clone());
        let made = |ago: Duration| Slot::Ready {
            result: Err("made".to_string()),
            asked: Instant::now() - ago,
        };
        let [gone, fresh] = [
            scaled_uri("https://i.scdn.co/image/gone", 32),
            scaled_uri("https://i.scdn.co/image/fresh", 32),
        ];
        {
            let mut state = scaler.state.lock().unwrap();
            state.slots.insert(gone.clone(), made(SCALING_STALE * 2));
            state.slots.insert(fresh.clone(), made(Duration::ZERO));
        }
        scaler.end_pass(1);
        let state = scaler.state.lock().unwrap();
        assert!(!state.slots.contains_key(&gone));
        assert!(state.slots.contains_key(&fresh));
    }

    /// The scaler makes the copy off the UI thread from the artwork
    /// loader's bytes, and holds it only until it is forgotten.
    #[test]
    fn the_scaler_makes_a_copy_from_the_artwork_loader() {
        use egui::load::ImageLoader;
        let runtime = artwork_test_runtime();
        let dir = std::env::temp_dir().join(format!("spotifast-scaler-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let loader = artwork_test_loader(&runtime, dir.clone());
        let ctx = egui::Context::default();
        ctx.add_bytes_loader(Arc::new(loader.clone()));
        let scaler = loader.scaler();
        let url = "https://i.scdn.co/image/scaled";
        cached_png(&loader, url, [20, 30, 40]);
        let uri = scaled_uri(url, 32);
        assert!(matches!(
            scaler.load(&ctx, url, SizeHint::default()),
            Err(LoadError::NotSupported)
        ));
        runtime.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), async {
                loop {
                    match scaler.load(&ctx, &uri, SizeHint::default()) {
                        Ok(ImagePoll::Ready { image }) => {
                            assert_eq!(image.resolution(), [32, 32]);
                            break;
                        }
                        Ok(ImagePoll::Pending { .. }) => {}
                        Err(error) => panic!("{error}"),
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            })
            .await
            .expect("the scaled copy is made");
        });
        assert_eq!(scaler.byte_size(), 32 * 32 * 4);
        scaler.forget(&uri);
        assert_eq!(scaler.byte_size(), 0);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn releasing_bytes_reloads_from_disk_off_the_ui_thread() {
        use egui::load::BytesLoader;
        use std::time::Duration as StdDuration;

        let dir = std::env::temp_dir().join(format!(
            "spotifast-art-reload-{}-{}",
            std::process::id(),
            Instant::now().elapsed().as_nanos()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_all()
            .build()
            .expect("a runtime for disk reload");
        let loader = ArtLoader::new(
            crate::http::plain_client(),
            runtime.handle().clone(),
            dir.clone(),
        );
        let url = "https://i.scdn.co/image/reload";
        let path = loader.inner.cache_path(url);
        std::fs::create_dir_all(path.parent().expect("cache dir")).expect("cache dir");
        std::fs::write(&path, b"\xff\xd8\xff jpeg-ish").expect("cached jpeg");
        loader.inner.entries.lock().expect("lock").insert(
            url.to_string(),
            Entry::Ready {
                bytes: None,
                last_used: Instant::now(),
                retained: 0,
            },
        );
        let ctx = egui::Context::default();
        let first = loader.load(&ctx, url).expect("load");
        assert!(
            matches!(first, BytesPoll::Pending { .. }),
            "disk reload must not block the UI thread"
        );
        let deadline = Instant::now() + StdDuration::from_secs(2);
        loop {
            std::thread::sleep(StdDuration::from_millis(20));
            match loader.load(&ctx, url) {
                Ok(BytesPoll::Ready { .. }) => break,
                Ok(BytesPoll::Pending { .. }) if Instant::now() < deadline => continue,
                _ => panic!("reload did not finish"),
            }
        }
        loader.forget_all();
        assert!(loader.inner.entries.lock().expect("lock").is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
