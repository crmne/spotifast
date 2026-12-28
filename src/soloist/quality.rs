use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::borrow::Cow;
use std::path::{Path, PathBuf};

pub const LEVELS: [u8; 4] = [2, 3, 4, 5];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Prefs {
    pub quality: Option<u8>,
    pub normalize: bool,
}

impl Default for Prefs {
    fn default() -> Self {
        Self {
            quality: None,
            normalize: true,
        }
    }
}

impl Prefs {
    fn entries(&self) -> [(&'static str, Option<String>); 3] {
        let quality = self
            .quality
            .filter(|level| LEVELS.contains(level))
            .map(|level| level.to_string());
        [
            ("audio.play_bitrate_enumeration", quality.clone()),
            ("audio.play_bitrate_non_metered_enumeration", quality),
            ("audio.normalize_v2", Some(self.normalize.to_string())),
        ]
    }
}

pub fn apply(data: &Path, prefs: &Prefs) {
    let settings = data.join("settings");
    if std::fs::create_dir_all(&settings).is_err() {
        return;
    }
    let users = std::fs::read_dir(settings.join("Users"))
        .into_iter()
        .flatten()
        .flatten()
        .map(|user| user.path().join("prefs"))
        .filter(|path| path.is_file());
    for path in std::iter::once(settings.join("prefs")).chain(users) {
        let text = match std::fs::read_to_string(&path) {
            Ok(text) => text,
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => String::new(),
            Err(_) => continue,
        };
        let updated = with_prefs(&text, prefs);
        if updated == text {
            continue;
        }
        let staged = path.with_extension("spotifast");
        if let Err(error) =
            std::fs::write(&staged, updated).and_then(|()| std::fs::rename(&staged, &path))
        {
            log::warn!("Couldn't write Soloist's playback preferences: {error}");
        }
    }
}

fn with_prefs(text: &str, prefs: &Prefs) -> String {
    let entries = prefs.entries();
    let owned = |line: &str| {
        entries.iter().any(|(key, _)| {
            line.strip_prefix(key)
                .is_some_and(|rest| rest.starts_with('='))
        })
    };
    let mut kept: String = text
        .lines()
        .filter(|line| !owned(line))
        .flat_map(|line| [line, "\n"])
        .collect();
    for (key, value) in &entries {
        if let Some(value) = value {
            kept.push_str(&format!("{key}={value}\n"));
        }
    }
    kept
}

/// What Spotifast last stored with Spotify for its Soloist device, kept
/// beside Soloist's data so a choice is sent once: one made later in a
/// Spotify app's device menu then stays.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Stored {
    device: String,
    quality: Option<u8>,
    normalize: bool,
}

/// A change to the playback settings Spotify keeps on its servers for a
/// Connect device. Soloist reads them instead of its preference file once
/// Spotify has moved an account to them (#1630).
pub struct DeviceSettings {
    path: PathBuf,
    next: Stored,
    fields: Vec<Value>,
}

impl DeviceSettings {
    /// What `prefs` changes for `device`, or `None` when nothing does: the
    /// choices are the ones stored last, or the defaults with none stored.
    pub fn changed(data: &Path, device: &str, prefs: &Prefs) -> Option<Self> {
        let path = data.join("device-settings.json");
        let default = Prefs::default();
        let last = std::fs::read(&path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Stored>(&bytes).ok())
            .filter(|stored| stored.device == device)
            .unwrap_or_else(|| Stored {
                device: device.to_owned(),
                quality: default.quality,
                normalize: default.normalize,
            });
        let next = Stored {
            device: device.to_owned(),
            quality: prefs.quality.filter(|level| LEVELS.contains(level)),
            normalize: prefs.normalize,
        };
        let mut fields = Vec::new();
        if next.quality != last.quality {
            // The preference levels, but for lossless, which is 6 here. 0 is
            // what Spotify answers for a device without a choice.
            let level = match next.quality {
                None => 0,
                Some(5) => 6,
                Some(level) => level,
            };
            fields.push(json!({"id": "AUDIO_QUALITY", "value": {"int_value": level}}));
        }
        if next.normalize != last.normalize {
            fields.push(json!({"id": "NORMALIZE", "value": {"bool_value": next.normalize}}));
        }
        (!fields.is_empty()).then_some(Self { path, next, fields })
    }

    pub fn request(&self) -> Value {
        json!({
            "device_descriptor": {"device_id": self.next.device},
            "field": self.fields,
        })
    }

    /// Remembers that Spotify took the change.
    pub fn stored(self) -> std::io::Result<()> {
        fastframe_file::write_private(&self.path, serde_json::to_vec(&self.next)?)
    }
}

/// The quality of the delivered stream as Soloist 2.1 names it on its
/// WebSocket API. Spotify's `playback_state` message adds nothing else about
/// the stream, so Spotifast shows this and infers no codec, bitrate or
/// sample rate from it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Tier {
    Low,
    Normal,
    High,
    VeryHigh,
    Lossless,
}

impl Tier {
    /// The tier Soloist names a stream with, or `None` for `unknown` and
    /// for anything this version of Spotifast does not know.
    fn parse(text: &str) -> Option<Self> {
        match text {
            "low" => Some(Self::Low),
            "normal" => Some(Self::Normal),
            "high" => Some(Self::High),
            "very_high" => Some(Self::VeryHigh),
            "lossless" => Some(Self::Lossless),
            _ => None,
        }
    }

    /// Spotify's own name for the tier, as its apps and Spotifast's Soloist
    /// settings call it.
    pub fn name(&self, locale: crate::i18n::Locale) -> Cow<'static, str> {
        use crate::i18n::gettext;
        match self {
            Self::Low => gettext(locale, "Low"),
            Self::Normal => gettext(locale, "Normal"),
            Self::High => gettext(locale, "High"),
            Self::VeryHigh => gettext(locale, "Very high"),
            Self::Lossless => gettext(locale, "Lossless"),
        }
    }
}

/// Whether this Soloist build reports `audio_quality` on its WebSocket API.
/// Spotify added it in Soloist 2.1; older builds report the delivered format
/// only in their verbose log, and Spotifast keeps reading that. An
/// unreadable version keeps the log too.
pub fn reports_quality(version: &str) -> bool {
    let mut parts = version.split('.').map(str::parse::<u32>);
    match (parts.next(), parts.next()) {
        (Some(Ok(major)), Some(Ok(minor))) => (major, minor) >= (2, 1),
        _ => false,
    }
}

/// The stream a Soloist 2.1 `playback_state` message reports, or `None` when
/// it names no known quality tier. Only what Spotify states here is kept:
/// the tier, and for lossless the source bit depth. A bit depth beside a
/// lossy tier contradicts the API and is not shown.
pub fn from_playback_state(message: &Value) -> Option<Stream> {
    let quality = &message["audio_quality"];
    let tier = quality["tier"].as_str().and_then(Tier::parse)?;
    let source_bit_depth = (tier == Tier::Lossless)
        .then(|| quality["source_bit_depth"].as_u64())
        .flatten()
        .and_then(|bits| u8::try_from(bits).ok());
    Some(Stream {
        uri: message["item"]["uri"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        tier: Some(tier),
        source_bit_depth,
        ..Stream::default()
    })
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Stream {
    pub uri: String,
    pub codec: String,
    pub bitrate: u32,
    pub average_bitrate: u32,
    pub sample_rate: u32,
    pub sample_format: String,
    pub output: String,
    pub normalization: String,
    pub gain_db: Option<f32>,
    /// The quality tier from Soloist 2.1's WebSocket API. The log path,
    /// which names the codec and bitrates instead, leaves this `None`.
    pub tier: Option<Tier>,
    /// The lossless source bit depth from the same report.
    pub source_bit_depth: Option<u8>,
}

impl Stream {
    pub fn lossless(&self) -> bool {
        self.tier == Some(Tier::Lossless) || matches!(self.codec.as_str(), "flac" | "alac")
    }

    pub fn codec_name(&self) -> String {
        match self.codec.as_str() {
            "vorbis" => "Vorbis".into(),
            "opus" => "Opus".into(),
            other => other.to_ascii_uppercase(),
        }
    }

    pub fn khz(&self) -> String {
        khz(self.sample_rate)
    }

    pub fn kbps(&self) -> u32 {
        let bits = if self.average_bitrate > 0 {
            self.average_bitrate
        } else {
            self.bitrate
        };
        (bits + 500) / 1000
    }

    pub fn bit_depth(&self) -> Option<u8> {
        if let Some(tier) = self.tier {
            // The API names the source bit depth of a lossless stream and
            // nothing for the rest; Spotifast does not infer the rest.
            return (tier == Tier::Lossless)
                .then_some(self.source_bit_depth)
                .flatten();
        }
        if !self.lossless() {
            return None;
        }
        let raw_16_bit = u64::from(self.sample_rate) * 16 * 2;
        if raw_16_bit > 0 && u64::from(self.average_bitrate) > raw_16_bit {
            return Some(24);
        }
        match self.bitrate {
            TIER_24_BIT => Some(24),
            TIER_16_BIT => Some(16),
            _ => None,
        }
    }

    pub fn label(&self, locale: crate::i18n::Locale) -> String {
        if let Some(tier) = self.tier {
            // bit_depth only names bits for a lossless tier.
            return match self.bit_depth() {
                Some(bits) => format!("{} {bits}-bit", tier.name(locale)),
                None => tier.name(locale).into_owned(),
            };
        }
        match self.bit_depth() {
            Some(bits) => format!("{} {bits}/{}", self.codec_name(), self.khz()),
            None if self.lossless() || self.kbps() == 0 => {
                format!("{} {}", self.codec_name(), self.khz())
            }
            None => format!("{} {}", self.codec_name(), self.kbps()),
        }
    }
}

const TIER_16_BIT: u32 = 700_000;
const TIER_24_BIT: u32 = 1_400_000;

fn khz(hz: u32) -> String {
    let khz = format!("{:.1}", hz as f64 / 1000.0);
    if let Some(whole) = khz.strip_suffix(".0") {
        return whole.to_owned();
    }
    khz
}

#[derive(Default)]
pub struct Reader {
    pending: Stream,
    decoding: bool,
}

impl Reader {
    pub fn line(&mut self, line: &str) -> Option<Stream> {
        let field = |key: &str| line.split_once(key).map(|(_, value)| value.trim());
        if let Some(uri) = field("track_uri: ") {
            self.pending = Stream {
                uri: uri.to_owned(),
                ..Stream::default()
            };
            self.decoding = false;
        } else if let Some(mode) = field("normalization: ") {
            self.pending.normalization = mode.to_ascii_lowercase();
        } else if let Some(gain) = field("GainCalculator with loudness: ") {
            self.pending.gain_db = gain
                .split("dB")
                .next()
                .and_then(|db| db.trim().parse().ok());
        } else if let Some(rate) = field("average bitrate: ") {
            self.pending.average_bitrate = number(rate).unwrap_or(0);
        } else if let Some((_, format)) = line
            .split_once("AudioRendererImpl")
            .and_then(|(_, rest)| rest.split_once("format ["))
        {
            self.pending.output = format.split(']').next().unwrap_or_default().to_owned();
        } else if let Some(codec) = field("codec: ") {
            self.pending.codec = codec.to_ascii_lowercase();
            self.pending.bitrate = 0;
            self.pending.sample_rate = 0;
            self.pending.sample_format.clear();
            self.decoding = true;
        } else if self.decoding {
            if let Some(rate) = field("sample rate: ") {
                self.pending.sample_rate = number(rate)?;
                return Some(self.pending.clone());
            } else if let Some(format) = field("sample format: ") {
                self.pending.sample_format = format.to_owned();
                self.decoding = false;
                return Some(self.pending.clone());
            } else if let Some(rate) = field("bitrate: ") {
                self.pending.bitrate = number(rate).unwrap_or(0);
            }
        }
        None
    }
}

fn number(text: &str) -> Option<u32> {
    text.split_whitespace().next()?.parse().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::i18n::Locale;

    #[test]
    fn verbose_output_names_each_opened_file() {
        let mut reader = Reader::default();
        let lines = [
            "    track_uri: spotify:track:a",
            "    normalization: track",
            "FileStreamer file average bitrate: 160000",
            "    codec: vorbis",
            "    bitrate: 160000 bits/s",
            "    sample rate: 44100 Hz",
            "    track_uri: spotify:track:b",
            "    normalization: album",
            "AudioRendererImpl 0000017A942C3950 format [32-bit-float-pcm, 44100 Hz] driver [stream type default]",
            "Create GainCalculator with loudness: -5.038745dB, true peak: -5.038745dB, is_speech: false",
            "FileStreamer file average bitrate: 1655066",
            "    codec: flac",
            "    bitrate: 1400000 bits/s",
            "    sample rate: 44100 Hz",
            "    sample format: 32-bit-float-pcm",
        ];
        let streams: Vec<_> = lines.iter().filter_map(|line| reader.line(line)).collect();
        assert_eq!(streams.len(), 3);
        assert_eq!(streams[0].uri, "spotify:track:a");
        assert_eq!(streams[0].label(Locale::English), "Vorbis 160");
        assert!(!streams[0].lossless());
        let flac = &streams[2];
        assert_eq!(flac.uri, "spotify:track:b");
        assert_eq!(flac.bit_depth(), Some(24));
        assert_eq!(flac.label(Locale::English), "FLAC 24/44.1");
        assert_eq!(flac.output, "32-bit-float-pcm, 44100 Hz");
        assert_eq!(flac.sample_format, "32-bit-float-pcm");
        assert_eq!(flac.gain_db, Some(-5.038745));
        assert_eq!(flac.normalization, "album");
        assert!(flac.lossless());
        // The log path never claims a tier: the API names those instead.
        assert_eq!(flac.tier, None);
    }

    /// The `playback_state` example from Spotify's Soloist WebSocket docs,
    /// and the limits of what it states: Spotifast keeps the tier and the
    /// lossless bit depth and invents no codec, bitrate or sample rate.
    #[test]
    fn the_api_reports_only_the_tier_and_lossless_bit_depth() {
        let state = json!({
            "type": "playback_state",
            "status": "playing",
            "audio_quality": {"tier": "lossless", "source_bit_depth": 24},
            "item": {"uri": "spotify:track:2JRo0gjbX4GrCqBYdRohoo", "entity_type": "track"},
        });
        let stream = from_playback_state(&state).expect("the documented snapshot");
        assert_eq!(stream.uri, "spotify:track:2JRo0gjbX4GrCqBYdRohoo");
        assert_eq!(stream.tier, Some(Tier::Lossless));
        assert!(stream.lossless());
        assert_eq!(stream.bit_depth(), Some(24));
        assert_eq!(stream.label(Locale::English), "Lossless 24-bit");
        assert_eq!(stream.kbps(), 0, "the API names no bitrate");
        assert_eq!(stream.sample_rate, 0, "the API names no sample rate");
        assert!(stream.codec.is_empty(), "the API names no codec");

        let lossy = json!({
            "audio_quality": {"tier": "very_high", "source_bit_depth": null},
            "item": {"uri": "spotify:track:b"},
        });
        let stream = from_playback_state(&lossy).expect("a lossy tier");
        assert_eq!(stream.tier, Some(Tier::VeryHigh));
        assert!(!stream.lossless());
        assert_eq!(stream.bit_depth(), None);
        assert_eq!(stream.label(Locale::English), "Very high");

        for tier in ["low", "normal", "high"] {
            let stream = from_playback_state(&json!({"audio_quality": {"tier": tier}}))
                .unwrap_or_else(|| panic!("{tier} is a documented tier"));
            assert!(!stream.lossless());
        }
        assert_eq!(
            from_playback_state(&json!({"audio_quality": {"tier": "low"}}))
                .unwrap()
                .label(Locale::English),
            "Low"
        );
        assert_eq!(
            from_playback_state(&json!({"audio_quality": {"tier": "normal"}}))
                .unwrap()
                .label(Locale::English),
            "Normal"
        );
        assert_eq!(
            from_playback_state(&json!({"audio_quality": {"tier": "high"}}))
                .unwrap()
                .label(Locale::English),
            "High"
        );
        // Lossless without a bit depth yet: only the tier shows.
        let depthless = json!({"audio_quality": {"tier": "lossless", "source_bit_depth": null}});
        let stream = from_playback_state(&depthless).expect("lossless without a depth");
        assert_eq!(stream.bit_depth(), None);
        assert_eq!(stream.label(Locale::English), "Lossless");
        // `unknown`, an unfamiliar tier and a missing report say nothing.
        for message in [
            json!({"audio_quality": {"tier": "unknown"}}),
            json!({"audio_quality": {"tier": "medium"}}),
            json!({}),
        ] {
            assert!(from_playback_state(&message).is_none(), "{message:?}");
        }
        // A bit depth beside a lossy tier contradicts the API.
        let odd = json!({"audio_quality": {"tier": "high", "source_bit_depth": 16}});
        assert_eq!(
            from_playback_state(&odd).expect("a lossy tier").bit_depth(),
            None
        );
        // No entity in the message leaves the stream without a uri, as a
        // log stream opened before its track_uri line.
        let no_item = json!({"audio_quality": {"tier": "normal"}});
        assert!(
            from_playback_state(&no_item)
                .expect("a tier")
                .uri
                .is_empty()
        );
    }

    #[test]
    fn only_soloist_2_1_and_newer_report_quality_on_the_api() {
        for version in ["2.1", "2.1.0.5", "2.2", "2.10.3.1", "3.0.0.0"] {
            assert!(reports_quality(version), "{version} reports quality");
        }
        // An unreadable version keeps the log path.
        for version in [
            "1.3",
            "1.3.10.42",
            "2.0.99.9",
            "2",
            "",
            "soloist-git-abc123",
        ] {
            assert!(!reports_quality(version), "{version} keeps the log");
        }
    }

    #[test]
    fn prefs_replace_only_their_own_keys() {
        let text = "app.locale=\"en\"\naudio.play_bitrate_enumeration=2\naudio.gapless_migrated_to_ps=true\n";
        let lossless = Prefs {
            quality: Some(5),
            normalize: false,
        };
        let written = with_prefs(text, &lossless);
        assert!(written.starts_with("app.locale=\"en\"\naudio.gapless_migrated_to_ps=true\n"));
        assert!(written.contains("audio.play_bitrate_enumeration=5\n"));
        assert!(written.contains("audio.play_bitrate_non_metered_enumeration=5\n"));
        assert!(written.contains("audio.normalize_v2=false\n"));
        assert_eq!(with_prefs(&written, &lossless), written);
        let default = with_prefs(&written, &Prefs::default());
        assert!(!default.contains("play_bitrate"));
        assert!(default.contains("audio.normalize_v2=true\n"));
    }

    #[test]
    fn a_changed_choice_is_stored_with_spotify_once() {
        let data = std::env::temp_dir().join(format!("soloist-device-{}", rand::random::<u64>()));
        std::fs::create_dir_all(&data).unwrap();
        let prefs = |quality, normalize| Prefs { quality, normalize };
        let fields = |device: &str, wanted: Prefs| {
            DeviceSettings::changed(&data, device, &wanted).map(|change| {
                let request = change.request();
                assert_eq!(request["device_descriptor"]["device_id"], device);
                change.stored().unwrap();
                request["field"].clone()
            })
        };
        // The defaults leave what a Spotify app may have set alone.
        assert_eq!(fields("own", Prefs::default()), None);
        let quality = |level: u8| json!({"id": "AUDIO_QUALITY", "value": {"int_value": level}});
        let normalize = |on: bool| json!({"id": "NORMALIZE", "value": {"bool_value": on}});
        assert_eq!(
            fields("own", prefs(Some(5), true)),
            Some(json!([quality(6)]))
        );
        assert_eq!(fields("own", prefs(Some(5), true)), None);
        assert_eq!(
            fields("own", prefs(Some(4), false)),
            Some(json!([quality(4), normalize(false)]))
        );
        assert_eq!(
            fields("own", Prefs::default()),
            Some(json!([quality(0), normalize(true)]))
        );
        // Another device, as after a new installation, starts afresh.
        assert_eq!(
            fields("other", prefs(Some(2), true)),
            Some(json!([quality(2)]))
        );
        // One Spotify did not take is tried again.
        for _ in 0..2 {
            assert!(DeviceSettings::changed(&data, "other", &prefs(Some(3), true)).is_some());
        }
        std::fs::remove_dir_all(data).unwrap();
    }
}
