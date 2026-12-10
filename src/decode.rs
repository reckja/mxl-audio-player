//! Reading audio files: WAV (16, 24, 32 bit and float) with the `hound` crate,
//! FLAC, MP3, AAC (also in .m4a), Ogg Vorbis with `symphonia`. Files that are not 48 kHz
//! are converted when they are loaded (`resample`), so the show never resamples live.

use std::path::Path;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::MediaSourceStream;
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::resample;

/// File name extensions the library accepts (lower case).
pub const EXTENSIONS: &[&str] = &["wav", "flac", "mp3", "aac", "m4a", "mp4", "ogg", "oga"];

pub fn is_audio(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| EXTENSIONS.contains(&e.to_ascii_lowercase().as_str()))
}

fn is_wav(path: &Path) -> bool {
    path.extension()
        .is_some_and(|e| e.eq_ignore_ascii_case("wav"))
}

/// What a file holds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    pub channels: usize,
    /// Sample rate of the file.
    pub sample_rate: u32,
    /// Frames in the file (at its own rate).
    pub frames: u64,
}

impl Info {
    /// Frames after conversion to 48 kHz: what cues and ranges count in.
    pub fn frames_48k(&self) -> u64 {
        resample::out_frames(self.frames, self.sample_rate)
    }
}

type InfoCache =
    std::collections::HashMap<(std::path::PathBuf, u64, Option<std::time::SystemTime>), Info>;

/// Channels, rate and length without decoding when the container says so.
/// Track names from the iXML chunk of a (Broadcast) WAV, indexed by channel (empty string when a
/// channel has no name). Best effort: any problem gives an empty list.
pub fn track_names(path: &Path) -> Vec<String> {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut head = [0u8; 12];
    if f.read_exact(&mut head).is_err() || &head[0..4] != b"RIFF" || &head[8..12] != b"WAVE" {
        return Vec::new();
    }
    loop {
        let mut h = [0u8; 8];
        if f.read_exact(&mut h).is_err() {
            return Vec::new();
        }
        let size = u64::from(u32::from_le_bytes([h[4], h[5], h[6], h[7]]));
        if &h[0..4] == b"iXML" {
            if size > 4 << 20 {
                return Vec::new();
            }
            let mut buf = vec![0u8; size as usize];
            if f.read_exact(&mut buf).is_err() {
                return Vec::new();
            }
            return ixml_track_names(&String::from_utf8_lossy(&buf));
        }
        if f.seek(SeekFrom::Current((size + (size & 1)) as i64))
            .is_err()
        {
            return Vec::new();
        }
    }
}

fn ixml_track_names(xml: &str) -> Vec<String> {
    fn tag<'a>(s: &'a str, name: &str) -> Option<&'a str> {
        let a = s.find(&format!("<{name}>"))? + name.len() + 2;
        let b = s[a..].find(&format!("</{name}>"))? + a;
        Some(s[a..b].trim())
    }
    let mut names: Vec<String> = Vec::new();
    let mut rest = xml;
    while let Some(a) = rest.find("<TRACK>") {
        let Some(len) = rest[a..].find("</TRACK>") else {
            break;
        };
        let t = &rest[a..a + len];
        if let (Some(i), Some(n)) = (tag(t, "INTERLEAVE_INDEX"), tag(t, "NAME")) {
            if let Ok(i) = i.parse::<usize>() {
                if (1..=64).contains(&i) {
                    if names.len() < i {
                        names.resize(i, String::new());
                    }
                    names[i - 1] = n.to_string();
                }
            }
        }
        rest = &rest[a + len..];
    }
    names
}

pub fn info(path: &Path) -> Result<Info, String> {
    if is_wav(path) {
        let r = hound::WavReader::open(path).map_err(|e| e.to_string())?;
        let spec = r.spec();
        return Ok(Info {
            channels: usize::from(spec.channels),
            sample_rate: spec.sample_rate,
            frames: u64::from(r.duration()),
        });
    }
    // Lossy files carry encoder padding that the container does not always tell about, so
    // their length is what decoding gives (the same number the loaded clip has). Remembered per
    // file, because the library listing asks again and again.
    let key = std::fs::metadata(path)
        .ok()
        .map(|m| (path.to_path_buf(), m.len(), m.modified().ok()));
    static CACHE: std::sync::LazyLock<std::sync::Mutex<InfoCache>> =
        std::sync::LazyLock::new(Default::default);
    if let Some(k) = &key {
        if let Some(i) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(k) {
            return Ok(i.clone());
        }
    }
    let (channels, sample_rate, data) = decode_native(path)?;
    let i = Info {
        channels,
        sample_rate,
        frames: (data.len() / channels.max(1)) as u64,
    };
    if let Some(k) = key {
        CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(k, i.clone());
    }
    Ok(i)
}

type Opened = (
    Box<dyn symphonia::core::formats::FormatReader>,
    u32,
    symphonia::core::codecs::CodecParameters,
);

fn open(path: &Path) -> Result<Opened, String> {
    let file = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mss = MediaSourceStream::new(Box::new(file), Default::default());
    let mut hint = Hint::new();
    if let Some(ext) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(ext);
    }
    let probed = symphonia::default::get_probe()
        .format(
            &hint,
            mss,
            &FormatOptions {
                enable_gapless: true,
                ..FormatOptions::default()
            },
            &MetadataOptions::default(),
        )
        .map_err(|e| format!("not a readable audio file: {e}"))?;
    let format = probed.format;
    let track = format
        .tracks()
        .iter()
        .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
        .ok_or("no audio track")?;
    let (id, params) = (track.id, track.codec_params.clone());
    Ok((format, id, params))
}

/// Decode everything at the file's own rate: (channels, rate, interleaved samples).
fn decode_native(path: &Path) -> Result<(usize, u32, Vec<f32>), String> {
    if is_wav(path) {
        return wav(path);
    }
    let (mut format, track_id, params) = open(path)?;
    let mut decoder = symphonia::default::get_codecs()
        .make(&params, &DecoderOptions::default())
        .map_err(|e| format!("format not supported: {e}"))?;
    let mut data: Vec<f32> = Vec::new();
    let (mut channels, mut rate) = (0usize, 0u32);
    let mut buf: Option<SampleBuffer<f32>> = None;
    loop {
        let packet = match format.next_packet() {
            Ok(p) => p,
            Err(SymError::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(SymError::ResetRequired) => break,
            Err(e) => return Err(e.to_string()),
        };
        if packet.track_id() != track_id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                channels = spec.channels.count();
                rate = spec.rate;
                let b = buf.get_or_insert_with(|| {
                    SampleBuffer::<f32>::new(decoded.capacity() as u64, spec)
                });
                b.copy_interleaved_ref(decoded);
                data.extend_from_slice(b.samples());
            }
            Err(SymError::DecodeError(_)) => continue, // a damaged packet: skip it, keep the rest
            Err(e) => return Err(e.to_string()),
        }
    }
    if channels == 0 || data.is_empty() {
        return Err("the file holds no audio".into());
    }
    Ok((channels, rate, data))
}

fn wav(path: &Path) -> Result<(usize, u32, Vec<f32>), String> {
    let mut reader = hound::WavReader::open(path).map_err(|e| e.to_string())?;
    let spec = reader.spec();
    let data: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Float, 32) => reader
            .samples::<f32>()
            .collect::<Result<_, _>>()
            .map_err(|e| e.to_string())?,
        (hound::SampleFormat::Int, bits @ (16 | 24 | 32)) => {
            let scale = 1.0 / (1u64 << (bits - 1)) as f32;
            reader
                .samples::<i32>()
                .map(|s| s.map(|v| v as f32 * scale))
                .collect::<Result<_, _>>()
                .map_err(|e| e.to_string())?
        }
        (f, b) => return Err(format!("WAV format {f:?}/{b} bit not supported")),
    };
    Ok((usize::from(spec.channels), spec.sample_rate, data))
}

/// Decode a file to interleaved 48 kHz samples: (channels, samples).
pub fn decode(path: &Path) -> Result<(usize, Vec<f32>), String> {
    let (channels, rate, data) = decode_native(path)?;
    Ok((channels, resample::to_48k(&data, channels, rate)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(name: &str) -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/data")
            .join(name)
    }

    /// Frequency by zero crossings of the first channel.
    fn freq(ch: usize, data: &[f32]) -> f64 {
        let mono: Vec<f32> = data.iter().step_by(ch).copied().collect();
        let a = 4_800.min(mono.len() / 4);
        let seg = &mono[a..mono.len() - a];
        let crossings = seg.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        crossings as f64 * 48_000.0 / seg.len() as f64
    }

    #[test]
    fn every_format_decodes_to_48k_with_the_right_pitch_and_length() {
        for (name, ch, rate) in [
            ("sine_44k.mp3", 2, 44_100),
            ("sine_44k.m4a", 2, 44_100),
            ("sine_44k.flac", 2, 44_100),
            ("sine_32k_mono.ogg", 1, 32_000),
        ] {
            let p = fixture(name);
            let i = info(&p).unwrap();
            assert_eq!((i.channels, i.sample_rate), (ch, rate), "{name}");
            let (c, data) = decode(&p).unwrap();
            assert_eq!(c, ch, "{name}");
            let frames = data.len() / c;
            // one second, give or take the encoder's padding
            assert!(
                (47_000..=50_500).contains(&frames),
                "{name}: {frames} frames"
            );
            assert_eq!(
                i.frames_48k(),
                frames as u64,
                "{name}: the listing and the clip agree"
            );
            let f = freq(c, &data);
            assert!((f - 440.0).abs() < 4.0, "{name}: {f} Hz");
            let peak = data.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!(peak > 0.05 && peak < 1.2, "{name}: peak {peak}");
        }
    }

    #[test]
    fn a_wav_at_another_rate_is_converted_and_listed_with_its_48k_length() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.wav");
        let spec = hound::WavSpec {
            channels: 1,
            sample_rate: 96_000,
            bits_per_sample: 16,
            sample_format: hound::SampleFormat::Int,
        };
        let mut w = hound::WavWriter::create(&p, spec).unwrap();
        for i in 0..96_000 {
            w.write_sample(
                (f64::from(i) * 2.0 * std::f64::consts::PI * 1000.0 / 96_000.0)
                    .sin()
                    .mul_add(8000.0, 0.0) as i16,
            )
            .unwrap();
        }
        w.finalize().unwrap();
        let i = info(&p).unwrap();
        assert_eq!(
            (i.sample_rate, i.frames, i.frames_48k()),
            (96_000, 96_000, 48_000)
        );
        let (_, data) = decode(&p).unwrap();
        assert_eq!(data.len(), 48_000);
    }

    #[test]
    fn rubbish_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.mp3");
        std::fs::write(&p, b"this is not audio at all, only text").unwrap();
        assert!(info(&p).is_err());
        assert!(decode(&p).is_err());
        assert!(!is_audio(Path::new("a.txt")) && is_audio(Path::new("A.FLAC")));
    }

    #[test]
    fn ixml_track_names_are_read_by_interleave_index() {
        let xml = "<BWFXML><TRACK_LIST><TRACK_COUNT>2</TRACK_COUNT><TRACK><CHANNEL_INDEX>1</CHANNEL_INDEX><INTERLEAVE_INDEX>1</INTERLEAVE_INDEX><NAME>L</NAME></TRACK><TRACK><CHANNEL_INDEX>2</CHANNEL_INDEX><INTERLEAVE_INDEX>3</INTERLEAVE_INDEX><NAME>Click</NAME></TRACK></TRACK_LIST></BWFXML>";
        assert_eq!(ixml_track_names(xml), vec!["L", "", "Click"]);
    }
}
