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
/// A RIFF, RF64 or BW64 file: the chunks in order. `visit` gets the id, the offset of the chunk
/// body and its size (64 bit; for RF64 the `ds64` chunk gives the real size of `data`) and
/// returns `true` to stop. Returns the `ds64` data size when there was one.
fn scan_chunks(
    f: &mut std::fs::File,
    mut visit: impl FnMut(&mut std::fs::File, [u8; 4], u64, u64) -> bool,
) -> Option<()> {
    use std::io::{Read, Seek, SeekFrom};
    let len = f.metadata().ok()?.len();
    let mut head = [0u8; 12];
    f.read_exact(&mut head).ok()?;
    let big = match &head[0..4] {
        b"RIFF" => false,
        b"RF64" | b"BW64" => true,
        _ => return None,
    };
    if &head[8..12] != b"WAVE" {
        return None;
    }
    let mut ds64_data: Option<u64> = None;
    let mut table: Vec<([u8; 4], u64)> = Vec::new();
    let mut pos = 12u64;
    while pos + 8 <= len {
        f.seek(SeekFrom::Start(pos)).ok()?;
        let mut h = [0u8; 8];
        f.read_exact(&mut h).ok()?;
        let id = [h[0], h[1], h[2], h[3]];
        let mut size = u64::from(u32::from_le_bytes([h[4], h[5], h[6], h[7]]));
        let body = pos + 8;
        if &id == b"ds64" && big {
            let mut d = vec![0u8; size.min(4096) as usize];
            f.read_exact(&mut d).ok()?;
            if d.len() >= 28 {
                ds64_data = Some(u64::from_le_bytes(d[8..16].try_into().ok()?));
                let n = u32::from_le_bytes(d[24..28].try_into().ok()?) as usize;
                for i in 0..n.min(64) {
                    let o = 28 + i * 12;
                    if d.len() >= o + 12 {
                        table.push((
                            [d[o], d[o + 1], d[o + 2], d[o + 3]],
                            u64::from_le_bytes(d[o + 4..o + 12].try_into().ok()?),
                        ));
                    }
                }
            }
        } else if big && size == 0xFFFF_FFFF {
            if let Some((_, real)) = table.iter().find(|(i, _)| *i == id) {
                size = *real;
            } else if &id == b"data" {
                size = ds64_data.unwrap_or(len.saturating_sub(body));
            }
        }
        // a recorder that did not finish the file: the data chunk ends where the file ends
        if &id == b"data" {
            size = size.min(len.saturating_sub(body));
        }
        if visit(f, id, body, size) {
            return Some(());
        }
        pos = body.checked_add(size)?.checked_add(size & 1)?;
    }
    Some(())
}

fn is_rf64(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 4];
    std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut head))
        .is_ok()
        && (&head == b"RF64" || &head == b"BW64")
}

/// Track names from the iXML chunk of a (Broadcast) WAV, indexed by channel (empty string when a
/// channel has no name). Best effort: any problem gives an empty list. Works for RIFF, RF64
/// and BW64.
pub fn track_names(path: &Path) -> Vec<String> {
    use std::io::Read;
    let Ok(mut f) = std::fs::File::open(path) else {
        return Vec::new();
    };
    let mut names = Vec::new();
    scan_chunks(&mut f, |f, id, _, size| {
        if &id != b"iXML" {
            return false;
        }
        if size <= 4 << 20 {
            let mut buf = vec![0u8; size as usize];
            if f.read_exact(&mut buf).is_ok() {
                names = ixml_track_names(&String::from_utf8_lossy(&buf));
            }
        }
        true
    });
    names
}

/// The speaker mask of a WAVE_FORMAT_EXTENSIBLE file (RIFF, RF64, BW64); `None` when the file does
/// not tell which channel is which.
pub fn channel_mask(path: &Path) -> Option<u32> {
    use std::io::Read;
    if !is_wav(path) {
        return None;
    }
    let mut f = std::fs::File::open(path).ok()?;
    let mut mask = None;
    scan_chunks(&mut f, |f, id, _, size| {
        if &id != b"fmt " {
            return false;
        }
        let mut d = [0u8; 24];
        if size >= 40 && f.read_exact(&mut d).is_ok() && d[..2] == [0xFE, 0xFF] {
            mask = Some(u32::from_le_bytes([d[20], d[21], d[22], d[23]])).filter(|m| *m != 0);
        }
        true
    });
    mask
}

/// The Broadcast WAV `bext` chunk (EBU Tech 3285).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Bext {
    pub description: String,
    pub originator: String,
    pub originator_reference: String,
    /// `YYYY-MM-DD`
    pub origination_date: String,
    /// `HH:MM:SS`
    pub origination_time: String,
    /// Samples since midnight at the file's own rate (the time code of the first sample).
    pub time_reference: u64,
    pub version: u16,
}

/// The `bext` chunk of a WAV, RF64 or BW64 file, when there is one.
pub fn bext(path: &Path) -> Option<Bext> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).ok()?;
    let mut out = None;
    scan_chunks(&mut f, |f, id, _, size| {
        if &id != b"bext" {
            return false;
        }
        if (348..=1 << 20).contains(&size) {
            let mut d = vec![0u8; size as usize];
            if f.read_exact(&mut d).is_ok() {
                let text = |a: usize, b: usize| {
                    let s = &d[a..b];
                    let end = s.iter().position(|c| *c == 0).unwrap_or(s.len());
                    String::from_utf8_lossy(&s[..end]).trim().to_string()
                };
                let lo = u32::from_le_bytes([d[338], d[339], d[340], d[341]]);
                let hi = u32::from_le_bytes([d[342], d[343], d[344], d[345]]);
                out = Some(Bext {
                    description: text(0, 256),
                    originator: text(256, 288),
                    originator_reference: text(288, 320),
                    origination_date: text(320, 330),
                    origination_time: text(330, 338),
                    time_reference: (u64::from(hi) << 32) | u64::from(lo),
                    version: u16::from_le_bytes([d[346], d[347]]),
                });
            }
        }
        true
    });
    out
}

/// A WAV that `hound` cannot open: RF64 or BW64 (data over 4 GB, or a 64-bit header).
struct Rf64 {
    channels: usize,
    rate: u32,
    format: u16,
    bits: u16,
    data_offset: u64,
    data_size: u64,
}

fn rf64_format(path: &Path) -> Result<Rf64, String> {
    use std::io::Read;
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    let mut data: Option<(u64, u64)> = None;
    scan_chunks(&mut f, |f, id, body, size| {
        if &id == b"fmt " && size >= 16 {
            let mut d = vec![0u8; size.min(64) as usize];
            if f.read_exact(&mut d).is_ok() {
                let mut tag = u16::from_le_bytes([d[0], d[1]]);
                if tag == 0xFFFE && d.len() >= 26 {
                    tag = u16::from_le_bytes([d[24], d[25]]);
                }
                fmt = Some((
                    tag,
                    u16::from_le_bytes([d[2], d[3]]),
                    u32::from_le_bytes([d[4], d[5], d[6], d[7]]),
                    u16::from_le_bytes([d[14], d[15]]),
                ));
            }
        } else if &id == b"data" {
            data = Some((body, size));
            return true;
        }
        false
    })
    .ok_or("not a RIFF, RF64 or BW64 WAV file")?;
    let (format, channels, rate, bits) = fmt.ok_or("the WAV file has no fmt chunk")?;
    let (data_offset, data_size) = data.ok_or("the WAV file has no data chunk")?;
    if channels == 0 {
        return Err("the WAV file has no channels".into());
    }
    Ok(Rf64 {
        channels: usize::from(channels),
        rate,
        format,
        bits,
        data_offset,
        data_size,
    })
}

fn rf64_info(path: &Path) -> Result<Info, String> {
    let r = rf64_format(path)?;
    let frame = (usize::from(r.bits) / 8).max(1) * r.channels;
    Ok(Info {
        channels: r.channels,
        sample_rate: r.rate,
        frames: r.data_size / frame as u64,
    })
}

fn rf64_blocks(path: &Path, sink: &mut Sink) -> Result<(usize, u32), String> {
    use std::io::{Read, Seek, SeekFrom};
    let r = rf64_format(path)?;
    let bytes = usize::from(r.bits) / 8;
    let ok = matches!((r.format, r.bits), (1, 16 | 24 | 32) | (3, 32 | 64));
    if !ok {
        return Err(format!(
            "WAV format {}/{} bit not supported",
            r.format, r.bits
        ));
    }
    let frames = r.data_size / (bytes * r.channels) as u64;
    let total = (frames as usize)
        .checked_mul(r.channels)
        .ok_or("the file is too large")?;
    if total == 0 {
        return Err("the file holds no audio".into());
    }
    let mut f = std::fs::File::open(path).map_err(|e| e.to_string())?;
    f.seek(SeekFrom::Start(r.data_offset))
        .map_err(|e| e.to_string())?;
    let mut data: Vec<f32> = Vec::new();
    let mut buf = vec![0u8; (1 << 20) - (1 << 20) % (bytes * r.channels).max(1)];
    let mut left = total * bytes;
    while left > 0 {
        let n = left.min(buf.len());
        f.read_exact(&mut buf[..n]).map_err(|e| e.to_string())?;
        data.clear();
        for c in buf[..n].chunks_exact(bytes) {
            data.push(match (r.format, r.bits) {
                (1, 16) => f32::from(i16::from_le_bytes([c[0], c[1]])) / 32768.0,
                (1, 24) => (i32::from_le_bytes([0, c[0], c[1], c[2]]) >> 8) as f32 / 8_388_608.0,
                (1, _) => i32::from_le_bytes([c[0], c[1], c[2], c[3]]) as f32 / 2_147_483_648.0,
                (_, 32) => f32::from_le_bytes([c[0], c[1], c[2], c[3]]),
                _ => f64::from_le_bytes([c[0], c[1], c[2], c[3], c[4], c[5], c[6], c[7]]) as f32,
            });
        }
        left -= n;
        if !sink(r.channels, &data) {
            break;
        }
    }
    Ok((r.channels, r.rate))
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
    if is_wav(path) && is_rf64(path) {
        return rf64_info(path);
    }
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
    // count only, the samples are not kept
    let mut samples = 0u64;
    let (channels, sample_rate) = native_blocks(path, &mut |_, s| {
        samples += s.len() as u64;
        true
    })?;
    let i = Info {
        channels,
        sample_rate,
        frames: samples / channels.max(1) as u64,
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

/// Gets whole frames (channel count, interleaved samples); `false` stops the decoder.
type Sink<'a> = dyn FnMut(usize, &[f32]) -> bool + 'a;

/// Decode at the file's own rate, block by block: (channels, rate).
fn native_blocks(path: &Path, sink: &mut Sink) -> Result<(usize, u32), String> {
    if is_wav(path) {
        return if is_rf64(path) {
            rf64_blocks(path, sink)
        } else {
            wav_blocks(path, sink)
        };
    }
    let (mut format, track_id, params) = open(path)?;
    let mut decoder = symphonia::default::get_codecs()
        .make(&params, &DecoderOptions::default())
        .map_err(|e| format!("format not supported: {e}"))?;
    let mut empty = true;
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
                empty &= b.samples().is_empty();
                if !sink(channels, b.samples()) {
                    break;
                }
            }
            Err(SymError::DecodeError(_)) => continue, // a damaged packet: skip it, keep the rest
            Err(e) => return Err(e.to_string()),
        }
    }
    if channels == 0 || empty {
        return Err("the file holds no audio".into());
    }
    Ok((channels, rate))
}

fn wav_blocks(path: &Path, sink: &mut Sink) -> Result<(usize, u32), String> {
    /// Frames per block.
    const FRAMES: usize = 4096;
    fn run<S: hound::Sample>(
        samples: impl Iterator<Item = hound::Result<S>>,
        channels: usize,
        to_f32: impl Fn(S) -> f32,
        sink: &mut Sink,
    ) -> Result<(), String> {
        let size = FRAMES * channels;
        let mut block = Vec::with_capacity(size);
        for s in samples {
            block.push(to_f32(s.map_err(|e| e.to_string())?));
            if block.len() == size {
                if !sink(channels, &block) {
                    return Ok(());
                }
                block.clear();
            }
        }
        if !block.is_empty() {
            sink(channels, &block);
        }
        Ok(())
    }
    let mut reader = hound::WavReader::open(path).map_err(|e| e.to_string())?;
    let spec = reader.spec();
    let channels = usize::from(spec.channels);
    match (spec.sample_format, spec.bits_per_sample) {
        (hound::SampleFormat::Float, 32) => {
            run(reader.samples::<f32>(), channels, |v| v, sink)?;
        }
        (hound::SampleFormat::Int, bits @ (16 | 24 | 32)) => {
            let scale = 1.0 / (1u64 << (bits - 1)) as f32;
            run(
                reader.samples::<i32>(),
                channels,
                |v| v as f32 * scale,
                sink,
            )?;
        }
        (f, b) => return Err(format!("WAV format {f:?}/{b} bit not supported")),
    }
    Ok((channels, spec.sample_rate))
}

/// Decode a file to interleaved 48 kHz samples: (channels, samples).
pub fn decode(path: &Path) -> Result<(usize, Vec<f32>), String> {
    // The exact size at once: a growing vector holds up to twice the file while it is copied.
    // Never more than the file can hold (2 bytes per sample), whatever its header says.
    let expected = if is_wav(path) {
        let i = info(path)?;
        let on_disk = std::fs::metadata(path).map_or(0, |m| m.len());
        i.frames.saturating_mul(i.channels as u64).min(on_disk / 2)
    } else {
        0
    };
    let mut data: Vec<f32> = Vec::with_capacity(expected as usize);
    let (channels, rate) = native_blocks(path, &mut |_, s| {
        data.extend_from_slice(s);
        true
    })?;
    if rate == resample::TARGET {
        return Ok((channels, data)); // no second copy
    }
    Ok((channels, resample::to_48k(&data, channels, rate)))
}

/// Decode a file to interleaved 48 kHz samples block by block: the memory needed does not grow with
/// the length of the file. `sink` gets whole frames, the same ones [`decode`] gives, and returns
/// `false` when it has enough. `info` is that of the file.
pub fn stream(
    path: &Path,
    info: &Info,
    mut sink: impl FnMut(&[f32]) -> bool,
) -> Result<(), String> {
    let ch = info.channels;
    let same = |c: usize| c == ch;
    let Some(mut conv) = resample::StreamResampler::new(info.sample_rate, ch) else {
        native_blocks(path, &mut |c, s| same(c) && sink(s))?;
        return Ok(());
    };
    // the converter works in blocks, so the end is pushed out with silence and cut to length
    let mut left = info.frames_48k() as usize * ch;
    let mut out: Vec<f32> = Vec::new();
    let mut feed = |s: &[f32]| {
        out.clear();
        conv.push(s, &mut out);
        let n = out.len().min(left);
        left -= n;
        (n == 0 || sink(&out[..n])) && left > 0
    };
    let mut more = true;
    native_blocks(path, &mut |c, s| {
        more = same(c) && feed(s);
        more
    })?;
    let silence = vec![0.0f32; 4096 * ch];
    for _ in 0..64 {
        if !more || !feed(&silence) {
            break;
        }
    }
    Ok(())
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
    fn the_channel_mask_of_an_extensible_wav_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("x.wav");
        let wav = |tag: u16, mask: u32| {
            let mut b = b"RIFF\0\0\0\0WAVEfmt ".to_vec();
            b.extend(40u32.to_le_bytes());
            for v in [tag, 8] {
                b.extend(v.to_le_bytes());
            }
            b.extend(48_000u32.to_le_bytes());
            b.extend((48_000u32 * 16).to_le_bytes());
            for v in [16u16, 16, 22, 16] {
                b.extend(v.to_le_bytes());
            }
            b.extend(mask.to_le_bytes());
            b.extend([1, 0, 0, 0, 0, 0, 16, 0, 128, 0, 0, 170, 0, 56, 155, 113]);
            b.extend(b"data\x10\0\0\0");
            b.extend([0; 16]);
            b
        };
        std::fs::write(&p, wav(0xFFFE, 0x63F)).unwrap();
        assert_eq!(channel_mask(&p), Some(0x63F));
        assert_eq!(info(&p).unwrap().channels, 8);
        std::fs::write(&p, wav(0xFFFE, 0)).unwrap();
        assert_eq!(channel_mask(&p), None);
        std::fs::write(&p, wav(1, 0x63F)).unwrap();
        assert_eq!(channel_mask(&p), None);
        assert_eq!(channel_mask(&fixture("sine_44k.flac")), None);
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
    fn a_wav_is_decoded_into_exactly_its_own_size() {
        let dir = tempfile::tempdir().unwrap();
        crate::session::tests::wav(dir.path(), "x.wav", 8, 10_001, 0.25);
        let (ch, data) = decode(&dir.path().join("x.wav")).unwrap();
        assert_eq!((ch, data.len()), (8, 80_008));
        assert_eq!(data.capacity(), data.len());
    }

    #[test]
    fn the_stream_gives_the_same_samples_as_the_whole_file() {
        let dir = tempfile::tempdir().unwrap();
        crate::session::tests::wav(dir.path(), "x.wav", 8, 10_001, 0.25);
        let p441 = dir.path().join("y.wav");
        write_rf64(&p441, b"RF64", 44_100, 8, 60_000, false);
        for p in [
            dir.path().join("x.wav"),
            p441,
            fixture("sine_44k.mp3"),
            fixture("sine_44k.flac"),
            fixture("sine_32k_mono.ogg"),
        ] {
            let i = info(&p).unwrap();
            let (_, whole) = decode(&p).unwrap();
            let mut got = Vec::new();
            stream(&p, &i, |s| {
                got.extend_from_slice(s);
                true
            })
            .unwrap();
            assert_eq!(got.len(), whole.len(), "{p:?}");
            let worst = got
                .iter()
                .zip(&whole)
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(worst < 1e-4, "{p:?}: {worst}");
            let mut n = 0;
            stream(&p, &i, |_| {
                n += 1;
                false
            })
            .unwrap();
            assert_eq!(n, 1, "{p:?}: stops when told to");
        }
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

    /// A 16-bit mono RF64 (or BW64) file with `n` frames and an optional `bext` chunk.
    fn write_rf64(path: &Path, magic: &[u8; 4], rate: u32, ch: u16, frames: u32, with_bext: bool) {
        let mut data = Vec::new();
        for i in 0..frames {
            for c in 0..ch {
                data.extend_from_slice(&(((i as i16) % 1000) * (c as i16 + 1)).to_le_bytes());
            }
        }
        let mut fmt = Vec::new();
        fmt.extend_from_slice(&1u16.to_le_bytes());
        fmt.extend_from_slice(&ch.to_le_bytes());
        fmt.extend_from_slice(&rate.to_le_bytes());
        fmt.extend_from_slice(&(rate * u32::from(ch) * 2).to_le_bytes());
        fmt.extend_from_slice(&(ch * 2).to_le_bytes());
        fmt.extend_from_slice(&16u16.to_le_bytes());
        let mut ds64 = Vec::new();
        ds64.extend_from_slice(&0u64.to_le_bytes());
        ds64.extend_from_slice(&(data.len() as u64).to_le_bytes());
        ds64.extend_from_slice(&u64::from(frames).to_le_bytes());
        ds64.extend_from_slice(&0u32.to_le_bytes());
        let mut bext = vec![0u8; 602];
        bext[..9].copy_from_slice(b"Test take");
        bext[256..264].copy_from_slice(b"Test rig");
        bext[320..330].copy_from_slice(b"2026-12-10");
        bext[330..338].copy_from_slice(b"14:30:00");
        bext[338..342].copy_from_slice(&(48_000u32 * 3600).to_le_bytes());
        bext[346..348].copy_from_slice(&1u16.to_le_bytes());
        let chunk = |id: &[u8; 4], body: &[u8], size: u32| {
            let mut v = id.to_vec();
            v.extend_from_slice(&size.to_le_bytes());
            v.extend_from_slice(body);
            if body.len() % 2 == 1 {
                v.push(0);
            }
            v
        };
        let mut body = b"WAVE".to_vec();
        body.extend(chunk(b"ds64", &ds64, ds64.len() as u32));
        body.extend(chunk(b"fmt ", &fmt, 16));
        if with_bext {
            body.extend(chunk(b"bext", &bext, 602));
        }
        body.extend(chunk(b"data", &data, 0xFFFF_FFFF));
        let mut file = magic.to_vec();
        file.extend_from_slice(&0xFFFF_FFFFu32.to_le_bytes());
        file.extend(body);
        std::fs::write(path, file).unwrap();
    }

    #[test]
    fn rf64_and_bw64_are_read_with_the_size_from_ds64() {
        let dir = tempfile::tempdir().unwrap();
        for magic in [b"RF64", b"BW64"] {
            let p = dir.path().join("a.wav");
            write_rf64(&p, magic, 48_000, 2, 4800, false);
            let i = info(&p).unwrap();
            assert_eq!((i.channels, i.sample_rate, i.frames), (2, 48_000, 4800));
            let (ch, data) = decode(&p).unwrap();
            assert_eq!((ch, data.len()), (2, 9600));
            assert!(
                (data[2] - 1.0 / 32768.0).abs() < 1e-9 && (data[3] - 2.0 / 32768.0).abs() < 1e-9
            );
        }
    }

    #[test]
    fn rf64_at_another_rate_is_converted_and_a_cut_file_is_clamped() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.wav");
        write_rf64(&p, b"RF64", 44_100, 1, 44_100, false);
        assert_eq!(info(&p).unwrap().frames_48k(), 48_000);
        // the recorder died: the file ends before the data chunk says
        let mut bytes = std::fs::read(&p).unwrap();
        bytes.truncate(bytes.len() - 10_000);
        std::fs::write(&p, bytes).unwrap();
        let i = info(&p).unwrap();
        assert!(i.frames < 44_100 && i.frames > 30_000);
        assert!(decode(&p).is_ok());
    }

    #[test]
    fn bext_is_read_from_rf64_and_plain_wav_and_ixml_still_works() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("a.wav");
        write_rf64(&p, b"RF64", 48_000, 1, 100, true);
        let b = bext(&p).unwrap();
        assert_eq!(b.description, "Test take");
        assert_eq!(b.originator, "Test rig");
        assert_eq!(
            (b.origination_date.as_str(), b.origination_time.as_str()),
            ("2026-12-10", "14:30:00")
        );
        assert_eq!(b.time_reference, 48_000 * 3600);
        assert_eq!(b.version, 1);
        assert!(track_names(&p).is_empty());
        write_rf64(&p, b"RF64", 48_000, 1, 100, false);
        assert!(bext(&p).is_none());
        assert!(bext(&fixture("none.wav")).is_none());
    }
}
