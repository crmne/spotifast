//! Made-up music for looking at the interface without an account, as the
//! desktop's demo mode. A soft synthesized arpeggio goes through the real
//! equalizer, analyser and audio output.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use librespot_playback::SAMPLE_RATE;
use serde_json::{Value, json};

use crate::backend::emit;
use crate::eq::{Processor, SharedEq};
use crate::host::host;
use crate::items::{Item, Link};
use crate::vis::AudioTap;

const ARTISTS: [&str; 8] = [
    "Paper Lanterns",
    "Nova Harbor",
    "The Quiet Engines",
    "Mara Voss",
    "Glass Orchard",
    "Kilo Sunday",
    "Low Tide Radio",
    "Ines & the Static",
];
const ALBUMS: [&str; 10] = [
    "Midnight Ferry",
    "Soft Machinery",
    "Postcards Home",
    "Bright Hours",
    "Slow Satellite",
    "Northern Rooms",
    "Copper Sky",
    "Little Weather",
    "Afterimage",
    "Summer, Briefly",
];
const SONGS: [&str; 16] = [
    "Streetlight Hymn",
    "Carry the Water",
    "Blue Hour",
    "Every Window Open",
    "Halfway to June",
    "Tin Roof",
    "Signal Fires",
    "Undertow",
    "Borrowed Light",
    "The Long Way Round",
    "Paper Boats",
    "Ghost Notes",
    "Wide Awake Country",
    "Velvet Static",
    "Hold the Line Softly",
    "A Very Long Song Title That Has to Be Cut Off Somewhere Sensible",
];
const LISTS: [&str; 12] = [
    "Morning Coffee",
    "Deep Focus",
    "Road Trip 2026",
    "Rainy Window",
    "Kitchen Dancing",
    "Late Night Drive",
    "Sunday Reset",
    "Gym, Unfortunately",
    "Discover Weekly",
    "Dinner Guests",
    "Old Favourites",
    "Songs for Later",
];
const LYRICS: [&str; 12] = [
    "The streetlights hum a quiet tune",
    "And all the windows lean to hear",
    "We walked the harbour under June",
    "With nothing much to lose, my dear",
    "So carry the water, carry the flame",
    "Carry the sound of your own name",
    "The ferry turns, the night is wide",
    "A radio drifts across the tide",
    "And if the morning comes too soon",
    "We'll fold it up and call it noon",
    "So carry the water, carry the flame",
    "And nobody has to be the same",
];

struct Player {
    queue: Vec<Item>,
    index: usize,
    frames: u64,
    playing: bool,
    shuffle: bool,
    repeat: String,
    saved: Vec<String>,
    sequence: u64,
}

pub struct Demo {
    player: Mutex<Player>,
}

fn art(seed: usize) -> Option<String> {
    Some(format!("demo://{seed}"))
}

fn song(index: usize) -> Item {
    let (artist, album) = (index % ARTISTS.len(), index % ALBUMS.len());
    Item {
        kind: "track",
        uri: format!("spotify:track:demo{index}"),
        title: SONGS[index % SONGS.len()].into(),
        subtitle: ARTISTS[artist].into(),
        image: art(album),
        image_large: art(album),
        duration_ms: 48_000 + (index as u32 * 7_919) % 180_000,
        explicit: index % 5 == 3,
        playable: true,
        artists: vec![Link {
            name: ARTISTS[artist].into(),
            uri: format!("spotify:artist:demo{artist}"),
        }],
        album: Some(Link {
            name: ALBUMS[album].into(),
            uri: format!("spotify:album:demo{album}"),
        }),
        ..Item::default()
    }
}

fn card(kind: &'static str, index: usize) -> Item {
    let (title, subtitle): (&str, String) = match kind {
        "album" => (
            ALBUMS[index % ALBUMS.len()],
            format!("{} · 2026", ARTISTS[index % 8]),
        ),
        "artist" => (ARTISTS[index % ARTISTS.len()], "Artist".into()),
        _ => (LISTS[index % LISTS.len()], "Demo".into()),
    };
    Item {
        kind,
        uri: format!("spotify:{kind}:demo{index}"),
        title: title.into(),
        subtitle,
        image: art(index + if kind == "playlist" { 20 } else { 0 }),
        image_large: art(index + if kind == "playlist" { 20 } else { 0 }),
        playable: true,
        count: 40,
        ..Item::default()
    }
}

fn cards(kind: &'static str, count: usize) -> Vec<Item> {
    (0..count).map(|index| card(kind, index)).collect()
}

fn songs(from: usize, count: usize) -> Vec<Item> {
    (from..from + count).map(song).collect()
}

fn index_of(uri: &str) -> usize {
    let digits = uri.rsplit("demo").next().unwrap_or_default();
    digits.parse().unwrap_or_default()
}

impl Demo {
    pub fn start(tap: Arc<AudioTap>, eq: SharedEq) -> Arc<Self> {
        let demo = Arc::new(Self {
            player: Mutex::new(Player {
                queue: songs(0, 20),
                index: 0,
                frames: 0,
                playing: false,
                shuffle: false,
                repeat: "off".into(),
                saved: vec![song(0).uri],
                sequence: 1,
            }),
        });
        let player = Arc::clone(&demo);
        std::thread::spawn(move || player.run(&tap, eq));
        demo
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Player> {
        self.player.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Plays the synthesizer, or waits while paused.
    fn run(&self, tap: &AudioTap, eq: SharedEq) {
        const FRAMES: usize = 882;
        let mut eq = Processor::new(eq);
        let mut out = Vec::new();
        let mut sounding = false;
        loop {
            let (playing, index, at, ended) = {
                let mut player = self.lock();
                let length = player.queue[player.index].duration_ms as u64;
                let ended =
                    player.playing && player.frames * 1000 / u64::from(SAMPLE_RATE) >= length;
                if ended {
                    if player.repeat != "track" {
                        player.index = (player.index + 1) % player.queue.len();
                    }
                    player.frames = 0;
                    player.sequence += 1;
                }
                let at = player.frames;
                if player.playing {
                    player.frames += FRAMES as u64;
                }
                (player.playing, player.index, at, ended)
            };
            if ended {
                self.changed();
            }
            let Some(host) = host() else { return };
            if playing != sounding {
                sounding = playing;
                if playing {
                    host.audio_play()
                } else {
                    host.audio_pause()
                }
            }
            if !playing {
                tap.clear();
                std::thread::sleep(Duration::from_millis(50));
                continue;
            }
            let mut samples = synth(index, at, FRAMES);
            eq.process(&mut samples);
            tap.push(&samples, 1.0);
            crate::sink::render(&samples, 1.0, 1.0, &mut out);
            if !host.audio_write(&out) {
                std::thread::sleep(Duration::from_millis(20));
            }
        }
    }

    fn state(&self) -> Value {
        let player = self.lock();
        json!({
            "track": player.queue[player.index],
            "playing": player.playing,
            "loading": false,
            "stopped": false,
            "positionMs": player.frames * 1000 / u64::from(SAMPLE_RATE),
            "volume": 100,
            "shuffle": player.shuffle,
            "repeat": player.repeat,
            "error": null,
            "trackSequence": player.sequence,
        })
    }

    fn changed(&self) {
        emit("state", self.state());
        emit("queue", Value::Null);
    }

    pub fn dispatch(&self, method: &str, args: &Value) -> Result<Value> {
        let uri = args["uri"].as_str().unwrap_or_default();
        Ok(match method {
            "throttled" => json!(false),
            "hello" => {
                self.changed();
                Value::Null
            }
            "details" => {
                let uris = args["uris"].as_array().into_iter().flatten();
                uris.filter_map(|uri| uri.as_str())
                    .map(|uri| json!(song(index_of(uri))))
                    .collect()
            }
            "home" => json!(match args["section"].as_str().unwrap_or_default() {
                "recent" => songs(3, 12),
                "topTracks" => songs(20, 12),
                "topArtists" => cards("artist", 8),
                _ => cards("playlist", 12),
            }),
            "library" => {
                let items = match args["kind"].as_str().unwrap_or_default() {
                    "songs" => songs(args["offset"].as_u64().unwrap_or(0) as usize, 50),
                    "albums" => cards("album", 10),
                    "artists" => cards("artist", 8),
                    _ => cards("playlist", 12),
                };
                let paged = args["kind"] == "songs" && args["offset"].as_u64().unwrap_or(0) == 0;
                json!({
                    "total": if args["kind"] == "songs" { 100 } else { items.len() },
                    "items": items,
                    "next": paged.then_some(50),
                    "uri": "spotify:user:demo:collection",
                })
            }
            "open" => {
                let index = index_of(uri);
                let header = match crate::util::uri_kind(uri) {
                    Some("album") => card("album", index),
                    Some("artist") => card("artist", index),
                    _ => card("playlist", index),
                };
                let count = if header.kind == "playlist" { 40 } else { 10 };
                let shelves = if header.kind == "artist" {
                    json!([
                        {"id": "albums", "items": cards("album", 6)},
                        {"id": "singles", "items": cards("album", 10)[6..]},
                        {"id": "related", "items": cards("artist", 8)},
                    ])
                } else {
                    json!([])
                };
                json!({
                    "header": header, "items": songs(index, count), "total": count,
                    "next": null, "shelves": shelves,
                })
            }
            "radio" => json!({"uri": uri, "items": songs(index_of(uri), 30)}),
            "search" => json!([
                {"id": "songs", "items": songs(5, 10)},
                {"id": "artists", "items": cards("artist", 5)},
                {"id": "albums", "items": cards("album", 7)},
                {"id": "playlists", "items": cards("playlist", 6)},
            ]),
            "queue" => {
                let player = self.lock();
                let next = player.queue.iter().enumerate().skip(player.index + 1);
                let rows = next
                    .enumerate()
                    .map(|(index, (_, item))| json!({"index": index, "item": item}));
                json!({"context": "", "rows": rows.collect::<Vec<_>>()})
            }
            "lyrics" => json!({
                "synced": true, "instrumental": false, "source": "Demo",
                "lines": (0..LYRICS.len() * 5).map(|line| json!({
                    "at": 2_000 + line * 3_500, "text": LYRICS[line % LYRICS.len()],
                })).collect::<Vec<_>>(),
            }),
            "saved" => {
                let player = self.lock();
                let uris = args["uris"].as_array().into_iter().flatten();
                uris.map(|uri| player.saved.iter().any(|saved| uri == saved))
                    .collect()
            }
            "save" => {
                let saved = args["saved"].as_bool().unwrap_or(true);
                let mut player = self.lock();
                player.saved.retain(|other| other != uri);
                if saved {
                    player.saved.push(uri.to_owned());
                }
                json!(saved)
            }
            "play" => {
                let uris = args["uris"].as_array().cloned().unwrap_or_default();
                let mut queue: Vec<Item> = uris
                    .iter()
                    .filter_map(|uri| uri.as_str())
                    .map(|uri| song(index_of(uri)))
                    .collect();
                if queue.is_empty() {
                    queue = songs(index_of(args["context"].as_str().unwrap_or_default()), 40);
                }
                let shuffled = args["trueShuffle"] == true;
                if shuffled {
                    use rand::seq::SliceRandom;
                    queue.shuffle(&mut rand::rng());
                }
                let offset = args["offsetUri"].as_str();
                let index = queue
                    .iter()
                    .position(|item| Some(item.uri.as_str()) == offset);
                {
                    let mut player = self.lock();
                    player.index = index.unwrap_or(0);
                    player.queue = queue;
                    player.frames = 0;
                    player.playing = true;
                    player.sequence += 1;
                }
                self.changed();
                Value::Null
            }
            "command" => {
                self.command(args)?;
                self.changed();
                Value::Null
            }
            "configure" | "pairStop" | "setupStop" | "signOut" | "signOutWeb" => Value::Null,
            "qrStart" => json!({
                "url": "https://spotify.com/pair?code=ABCDEF",
                "address": "spotify.com/pair", "code": "ABCDEF",
            }),
            "pairStart" => json!({"name": "Spotifast TV"}),
            "setupStart" => json!({
                "url": "http://192.168.0.20:8989/?k=123456",
                "address": "192.168.0.20:8989", "code": "123456",
            }),
            "devices" => json!([
                {"id": "tv", "name": "This TV", "type": "TV", "is_active": true},
                {"id": "kitchen", "name": "Kitchen speaker", "type": "Speaker", "is_active": false},
            ]),
            _ => bail!("not in the demo"),
        })
    }

    fn command(&self, args: &Value) -> Result<()> {
        let value = &args["value"];
        let mut player = self.lock();
        let length = player.queue.len();
        match args["name"].as_str().context("no command")? {
            "toggle" => player.playing = !player.playing,
            "next" => {
                player.index =
                    (player.index + value.as_u64().unwrap_or(1).max(1) as usize) % length;
                player.frames = 0;
                player.sequence += 1;
            }
            "previous" => {
                player.index = (player.index + length - 1) % length;
                player.frames = 0;
                player.sequence += 1;
            }
            "seek" => {
                player.frames = value.as_u64().unwrap_or_default() * u64::from(SAMPLE_RATE) / 1000;
            }
            "shuffle" => player.shuffle = value.as_bool().unwrap_or_default(),
            "repeat" => player.repeat = value.as_str().unwrap_or("off").into(),
            "enqueue" => {
                let mut item = song(index_of(value.as_str().unwrap_or_default()));
                item.queued = true;
                let at = player.index + 1;
                player.queue.insert(at, item);
            }
            "unqueue" => {
                let at = player.index + 1 + args["index"].as_u64().unwrap_or_default() as usize;
                if at < length {
                    player.queue.remove(at);
                }
            }
            "clearQueue" => player.queue.retain(|item| !item.queued),
            _ => {}
        }
        // Removing rows never leaves the playing one behind.
        player.index = player.index.min(player.queue.len() - 1);
        Ok(())
    }
}

/// Plucked sine notes over a slow bass, different for each song.
fn synth(song: usize, at: u64, frames: usize) -> Vec<f64> {
    const SCALE: [f64; 5] = [1.0, 1.125, 1.25, 1.5, 1.6667];
    let rate = f64::from(SAMPLE_RATE);
    let root = 196.0 * (1.0 + (song % 7) as f64 * 0.06);
    let mut out = Vec::with_capacity(frames * 2);
    for frame in at..at + frames as u64 {
        let time = frame as f64 / rate;
        let beat = time / 0.24;
        let (step, phase) = (beat as usize, beat.fract());
        let note = root * SCALE[(step * 3 + song) % 5] * if step % 4 == 3 { 2.0 } else { 1.0 };
        let pluck = (-phase * 5.0).exp() * (phase * 60.0).min(1.0);
        let tone = (time * note * std::f64::consts::TAU).sin()
            + 0.35 * (time * note * 2.0 * std::f64::consts::TAU).sin()
            + 0.15 * (time * note * 5.0 * std::f64::consts::TAU).sin();
        let bass = (time * root / 2.0 * std::f64::consts::TAU).sin();
        let value = 0.16 * tone * pluck + 0.10 * bass;
        out.push(value);
        out.push(value);
    }
    out
}
