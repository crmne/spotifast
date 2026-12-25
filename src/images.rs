//! Album art: fetched once, kept on disk, decoded by egui on demand.
//!
//! [`ArtLoader`] plugs into egui's image pipeline as a bytes loader for
//! `http(s)` URIs, so every view simply asks for `ui.image(url)`. The first
//! request for a URL starts a background download (or a disk-cache read);
//! until it lands egui shows a placeholder. Past a budget the covers that
//! were on screen longest ago are let go, so a long browsing session does not
//! accumulate textures without bound.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use egui::load::{Bytes, BytesLoadResult, BytesLoader, BytesPoll, LoadError};
use sha1::{Digest, Sha1};

/// How much artwork to hold, counted as egui holds it: decoded, and once more
/// as a texture. Several full pages of covers fit, so nothing on screen is ever
/// thrown away and fetched back.
const HELD_BYTES: usize = 128 * 1024 * 1024;
const MAX_ART_BYTES: usize = 8 * 1024 * 1024;
enum Entry {
    Pending,
    Ready {
        bytes: Arc<[u8]>,
        /// When it was last on screen.
        last_used: Instant,
        /// What it takes up in all.
        held: usize,
    },
    Failed(String),
}

struct Inner {
    entries: Mutex<HashMap<String, Entry>>,
    http: reqwest::Client,
    runtime: tokio::runtime::Handle,
    cache_dir: PathBuf,
}

#[derive(Clone)]
pub struct ArtLoader {
    inner: Arc<Inner>,
}

impl ArtLoader {
    pub fn new(http: reqwest::Client, runtime: tokio::runtime::Handle, cache_dir: PathBuf) -> Self {
        let _ = std::fs::create_dir_all(&cache_dir);
        Self {
            inner: Arc::new(Inner {
                entries: Mutex::new(HashMap::new()),
                http,
                runtime,
                cache_dir,
            }),
        }
    }

    /// Bytes for `url`, from memory, disk, or the network.
    pub async fn fetch(&self, url: &str) -> Result<Arc<[u8]>, String> {
        self.inner.fetch(url).await
    }

    /// Lets go of the artwork seen longest ago once there is more than
    /// [`HELD_BYTES`] of it, and of failures, so they are tried again.
    pub fn evict(&self, ctx: &egui::Context) {
        let mut letting_go = Vec::new();
        {
            let entries = self.inner.entries.lock().unwrap_or_else(|p| p.into_inner());
            let mut ready = Vec::new();
            for (url, entry) in entries.iter() {
                match entry {
                    Entry::Ready {
                        last_used, held, ..
                    } => ready.push((url.clone(), *last_used, *held)),
                    Entry::Failed(_) => letting_go.push(url.clone()),
                    Entry::Pending => {}
                }
            }
            letting_go.extend(over_budget(ready, HELD_BYTES));
        }
        for url in letting_go {
            ctx.forget_image(&url);
        }
    }

    /// Returns the disk-cache file for `url`, but only after a complete,
    /// non-empty response has been written into place.
    ///
    /// Artwork handed to native media controls must be local: macOS loads
    /// cover art synchronously and cannot report a failed remote request from
    /// that callback. Downloads are written to a temporary file and renamed,
    /// so a real path is also proof that the response finished.
    pub fn cached_file(&self, url: &str) -> Option<PathBuf> {
        let path = self.inner.cache_path(url);
        std::fs::metadata(&path)
            .is_ok_and(|metadata| metadata.is_file() && metadata.len() > 0)
            .then_some(path)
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

/// Which artwork to let go of so the rest fits `budget`, oldest first.
fn over_budget(mut held: Vec<(String, Instant, usize)>, budget: usize) -> Vec<String> {
    let mut total: usize = held.iter().map(|(_, _, size)| size).sum();
    held.sort_by_key(|(_, last_used, _)| *last_used);
    held.into_iter()
        .take_while(|(_, _, size)| {
            let over = total > budget;
            total -= size;
            over
        })
        .map(|(url, ..)| url)
        .collect()
}

/// What a picture takes up while shown: its file, its pixels, and its texture.
/// `None` when it is not a picture. Only the header is read.
fn size_held(bytes: &[u8]) -> Option<usize> {
    let (width, height) = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    Some(bytes.len() + 2 * 4 * width as usize * height as usize)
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
        if let Some(Entry::Ready { bytes, .. }) = self
            .entries
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .get(url)
        {
            return Ok(Arc::clone(bytes));
        }
        let path = self.cache_path(url);
        let cached = tokio::task::spawn_blocking({
            let path = path.clone();
            move || std::fs::read(path).ok()
        })
        .await
        .ok()
        .flatten();
        let bytes: Vec<u8> = match cached {
            // a file that is no picture (a cut-off write, an error page) would
            // otherwise hide its cover for good.
            Some(bytes) if size_held(&bytes).is_some() => bytes,
            _ => {
                let mut response = self
                    .http
                    .get(url)
                    .send()
                    .await
                    .map_err(|error| error.to_string())?;
                if !response.status().is_success() {
                    return Err(format!("artwork request failed: {}", response.status()));
                }
                let mut bytes = Vec::new();
                while let Some(chunk) = response.chunk().await.map_err(|error| error.to_string())? {
                    if bytes.len() + chunk.len() > MAX_ART_BYTES {
                        return Err("artwork is too large".to_string());
                    }
                    bytes.extend_from_slice(&chunk);
                }
                let write_path = path.clone();
                let payload = bytes.clone();
                self.runtime.spawn_blocking(move || {
                    // two loads of one cover must not write the same file.
                    let temporary =
                        write_path.with_extension(format!("{:x}.part", rand::random::<u32>()));
                    if std::fs::write(&temporary, &payload).is_ok() {
                        let _ = std::fs::rename(&temporary, &write_path);
                    }
                });
                bytes
            }
        };
        Ok(Arc::from(bytes))
    }

    fn start(self: &Arc<Self>, ctx: &egui::Context, url: String) {
        let loader = Arc::clone(self);
        let ctx = ctx.clone();
        self.runtime.spawn(async move {
            let entry = match loader.fetch(&url).await {
                Ok(bytes) => Entry::Ready {
                    held: size_held(&bytes).unwrap_or(bytes.len()),
                    bytes,
                    last_used: Instant::now(),
                },
                Err(error) => Entry::Failed(error),
            };
            loader
                .entries
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .insert(url, entry);
            ctx.request_repaint();
        });
    }
}

impl BytesLoader for ArtLoader {
    fn id(&self) -> &'static str {
        "woofer::ArtLoader"
    }

    fn load(&self, ctx: &egui::Context, uri: &str) -> BytesLoadResult {
        if !(uri.starts_with("https://") || uri.starts_with("http://")) {
            return Err(LoadError::NotSupported);
        }
        let mut entries = self.inner.entries.lock().unwrap_or_else(|p| p.into_inner());
        match entries.get_mut(uri) {
            Some(Entry::Ready {
                bytes, last_used, ..
            }) => {
                *last_used = Instant::now();
                Ok(BytesPoll::Ready {
                    size: None,
                    bytes: Bytes::Shared(Arc::clone(bytes)),
                    mime: None,
                })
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
                Entry::Ready { bytes, .. } => bytes.len(),
                _ => 0,
            })
            .sum()
    }
}

/// A colour that represents an album cover, suitable for tinting a dark or
/// light surface: the most common saturated hue, with its lightness pulled
/// into a range that still reads as a background.
pub fn accent_color(bytes: &[u8]) -> Option<[u8; 3]> {
    const HUES: usize = 24;
    let decoded = image::load_from_memory(bytes).ok()?;
    let small = decoded.thumbnail(48, 48).to_rgb8();
    // colour votes by hue, so a little sky outweighs a lot of fog: what is
    // left of a mostly grey cover is still its own colour.
    let mut hues = [[0.0_f32; 4]; HUES];
    let mut plain = [0.0_f32; 4];
    for pixel in small.pixels() {
        let [r, g, b] = pixel.0.map(f32::from);
        let (max, min) = (r.max(g).max(b), r.min(g).min(b));
        let chroma = (max - min) / 255.0;
        let lightness = (max + min) / 510.0;
        let middling = (1.0 - (lightness - 0.5).abs() * 1.4).max(0.05);
        let add = |bin: &mut [f32; 4], weight: f32| {
            for (sum, value) in bin.iter_mut().zip([r, g, b, 1.0]) {
                *sum += value * weight;
            }
        };
        add(&mut plain, middling);
        if chroma < 0.04 {
            continue;
        }
        let sixth = if max == r {
            ((g - b) / (max - min)).rem_euclid(6.0)
        } else if max == g {
            (b - r) / (max - min) + 2.0
        } else {
            (r - g) / (max - min) + 4.0
        };
        let bin = (sixth / 6.0 * HUES as f32) as usize % HUES;
        add(&mut hues[bin], chroma * chroma * middling);
    }
    // neighbouring hues vote together.
    let around = |bin: usize| {
        let mut sum = hues[bin];
        for near in [bin + HUES - 1, bin + 1] {
            for (sum, value) in sum.iter_mut().zip(hues[near % HUES]) {
                *sum += value;
            }
        }
        sum
    };
    let coloured = (0..HUES)
        .map(around)
        .max_by(|a, b| a[3].total_cmp(&b[3]))
        .filter(|sum| sum[3] > plain[3] * 0.0004);
    let [r, g, b, weight] = coloured.unwrap_or(plain);
    (weight > 0.0).then(|| [r, g, b].map(|sum| (sum / weight) as u8))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    /// nothing goes while it all fits, and past that only the oldest do.
    #[test]
    fn the_artwork_seen_longest_ago_goes_first_and_only_past_the_budget() {
        let now = Instant::now();
        let held = || {
            vec![
                ("shown".to_string(), now, 40),
                ("old".to_string(), now - Duration::from_secs(9), 40),
                ("older".to_string(), now - Duration::from_secs(99), 40),
            ]
        };
        assert!(over_budget(held(), 120).is_empty());
        assert_eq!(over_budget(held(), 100), ["older"]);
        assert_eq!(over_budget(held(), 40), ["older", "old"]);
    }

    #[test]
    fn a_picture_is_measured_as_egui_holds_it() {
        let mut png = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(30, 20)
            .write_to(&mut png, image::ImageFormat::Png)
            .unwrap();
        let png = png.into_inner();
        assert_eq!(size_held(&png), Some(png.len() + 2 * 4 * 600));
        assert_eq!(size_held(b"<html>busy</html>"), None);
    }

    /// Native media controls receive a path only once artwork has really
    /// landed. An empty or half-written cache entry is not enough.
    #[test]
    fn a_cached_file_is_named_only_once_it_is_really_there() {
        let dir = std::env::temp_dir().join(format!("woofer-art-cache-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let runtime = tokio::runtime::Builder::new_current_thread()
            .build()
            .expect("a runtime to hand the loader");
        let loader = ArtLoader::new(
            reqwest::Client::new(),
            runtime.handle().clone(),
            dir.clone(),
        );
        let url = "https://i.scdn.co/image/abc";

        assert_eq!(loader.cached_file(url), None, "nothing downloaded yet");

        let path = loader.inner.cache_path(url);
        std::fs::write(&path, b"").expect("an empty file");
        assert_eq!(loader.cached_file(url), None, "empty is not artwork");

        std::fs::write(&path, b"jpeg-ish").expect("a file with bytes");
        assert_eq!(loader.cached_file(url), Some(path));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn accent_color_finds_dominant_hue() {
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
        let color = accent_color(&bytes).unwrap();
        assert!(
            color[2] > color[0],
            "expected the blue field, got {color:?}"
        );
    }
}
