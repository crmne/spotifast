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
}

impl Stream {
    pub fn lossless(&self) -> bool {
        matches!(self.codec.as_str(), "flac" | "alac")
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

    pub fn label(&self) -> String {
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
        assert_eq!(streams[0].label(), "Vorbis 160");
        assert!(!streams[0].lossless());
        let flac = &streams[2];
        assert_eq!(flac.uri, "spotify:track:b");
        assert_eq!(flac.bit_depth(), Some(24));
        assert_eq!(flac.label(), "FLAC 24/44.1");
        assert_eq!(flac.output, "32-bit-float-pcm, 44100 Hz");
        assert_eq!(flac.sample_format, "32-bit-float-pcm");
        assert_eq!(flac.gain_db, Some(-5.038745));
        assert_eq!(flac.normalization, "album");
        assert!(flac.lossless());
    }
}
