//! Stream source for the stream player: reads an HTTP or Icecast URL (MP3, AAC, Ogg Vorbis, FLAC),
//! decodes it, converts it to 48 kHz and feeds a ring that the audio thread plays from.
//!
//! The worker thread does everything that can block: connecting, reading, decoding, converting.
//! The audio thread only reads the ring (see `engine::StreamCtl`). The ring is the buffer: playing
//! starts when it holds `buffer_ms`, a dry ring fades out and waits for it to fill up again.
//! When the connection is lost the buffer plays out, fades out, and the worker reconnects with a
//! growing pause until it is stopped.

use std::io::Read;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use symphonia::core::audio::SampleBuffer;
use symphonia::core::codecs::{DecoderOptions, CODEC_TYPE_NULL};
use symphonia::core::errors::Error as SymError;
use symphonia::core::formats::FormatOptions;
use symphonia::core::io::{MediaSourceStream, ReadOnlySource};
use symphonia::core::meta::MetadataOptions;
use symphonia::core::probe::Hint;

use crate::engine::{StreamCtl, StreamSrc};
use crate::resample::StreamResampler;

/// State of the conversion in one connection.
#[derive(Default)]
struct Feed {
    conv: Option<(StreamResampler, u32)>,
    out: Vec<f32>,
    got_audio: bool,
}

/// Raw PCM as announced in a content type.
#[derive(Debug, PartialEq)]
struct RawPcm {
    bits: u8,
    rate: u32,
    channels: usize,
    /// Network byte order (`audio/L16`); WAV is little endian.
    big: bool,
    float: bool,
}

/// Header of a WAV stream up to the start of the audio (the length may be open: 0 or 0xFFFFFFFF).
fn read_wav_header(r: &mut dyn Read) -> Result<RawPcm, String> {
    fn bad<E>(_: E) -> String {
        "the WAV header is incomplete".into()
    }
    let mut h = [0u8; 12];
    r.read_exact(&mut h).map_err(bad)?;
    if &h[0..4] != b"RIFF" || &h[8..12] != b"WAVE" {
        return Err("not a WAV stream".into());
    }
    let mut fmt: Option<RawPcm> = None;
    for _ in 0..32 {
        let mut c = [0u8; 8];
        r.read_exact(&mut c).map_err(bad)?;
        let size = u32::from_le_bytes([c[4], c[5], c[6], c[7]]) as usize;
        if &c[0..4] == b"data" {
            return fmt.ok_or_else(|| "the WAV header has no format".to_string());
        }
        let padded = size + (size & 1);
        if padded > 1 << 20 {
            return Err("the WAV header is not valid".into());
        }
        let mut body = vec![0u8; padded];
        r.read_exact(&mut body).map_err(bad)?;
        if &c[0..4] == b"fmt " && size >= 16 {
            let u16at = |i: usize| u16::from_le_bytes([body[i], body[i + 1]]);
            let mut tag = u16at(0);
            if tag == 0xFFFE && size >= 26 {
                tag = u16at(24);
            }
            let (channels, bits) = (usize::from(u16at(2)), u16at(14));
            let rate = u32::from_le_bytes([body[4], body[5], body[6], body[7]]);
            let float = tag == 3;
            let ok = matches!((tag, bits), (1, 8 | 16 | 24 | 32) | (3, 32));
            if !ok {
                return Err(format!("WAV format {tag} with {bits} bit is not supported"));
            }
            if !(1..=8).contains(&channels) || !(8_000..=192_000).contains(&rate) {
                return Err("the WAV format is not valid".into());
            }
            fmt = Some(RawPcm {
                bits: bits as u8,
                rate,
                channels,
                big: false,
                float,
            });
        }
    }
    Err("the WAV header is not valid".into())
}

/// `audio/L16;rate=44100;channels=2` and its relatives. Missing parameters: 48 kHz, stereo.
fn raw_pcm(content_type: &str) -> Option<RawPcm> {
    let mut parts = content_type.split(';');
    let bits = match parts.next()?.trim() {
        "audio/l16" => 16,
        "audio/l24" => 24,
        "audio/l8" => 8,
        _ => return None,
    };
    let (mut rate, mut channels) = (48_000u32, 2usize);
    for p in parts {
        let (k, v) = p.split_once('=')?;
        let v = v.trim().trim_matches('"');
        match k.trim() {
            "rate" => rate = v.parse().ok().filter(|r| (8_000..=192_000).contains(r))?,
            "channels" => channels = v.parse().ok().filter(|c| (1..=8).contains(c))?,
            _ => {}
        }
    }
    Some(RawPcm {
        bits,
        rate,
        channels,
        big: true,
        float: false,
    })
}

/// What the worker reports to the control side.
#[derive(Debug, Clone, Default, serde::Serialize)]
pub struct StreamInfo {
    /// `connecting`, `buffering`, `playing`, `missing` (set by the control side from the audio
    /// thread's state, see [`Stream::status`]).
    pub phase: String,
    /// Why the stream is missing (empty when fine).
    pub error: String,
    /// Codec and format as the stream announced it, e.g. `MP3 44.1 kHz stereo`.
    pub format: String,
}

/// Settings of one stream player.
#[derive(Debug, Clone)]
pub struct StreamSettings {
    pub url: String,
    /// Fill of the buffer before playing starts (and again after a gap), in ms.
    pub buffer_ms: u32,
    /// Output channels of the target output (decides mono to stereo).
    pub out_channels: usize,
}

/// A running stream: the worker and what the control side reads from it.
pub struct Stream {
    stop: Arc<AtomicBool>,
    pub ctl: Arc<StreamCtl>,
    info: Arc<Mutex<StreamInfo>>,
    /// Frames in the ring (written by the worker).
    fill: Arc<AtomicU32>,
    connected: Arc<AtomicBool>,
}

/// Seconds the ring may hold at most, on top of the buffer (back pressure keeps a live source
/// from running ahead).
const RING_EXTRA_MS: u32 = 4000;

pub fn validate_url(url: &str) -> Result<(), String> {
    let u = url.trim();
    if u.len() > 2000 {
        return Err("the URL is too long".into());
    }
    if !(u.starts_with("http://") || u.starts_with("https://")) {
        return Err("the URL must start with http:// or https://".into());
    }
    if u.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("the URL must not contain spaces".into());
    }
    Ok(())
}

impl Stream {
    /// Start the worker. Returns the source for the engine and the handle.
    pub fn start(
        settings: StreamSettings,
        output: usize,
        group: Option<u8>,
        gain: f32,
    ) -> (StreamSrc, Stream) {
        let dst = settings.out_channels.clamp(1, 2);
        let buffer_frames = (settings.buffer_ms as usize * 48).max(4800);
        let ring_frames = buffer_frames + RING_EXTRA_MS as usize * 48;
        let (tx, rx) = rtrb::RingBuffer::new(ring_frames * dst);
        let ctl = Arc::new(StreamCtl::default());
        ctl.gain.store(gain.to_bits(), Ordering::Relaxed);
        let stream = Stream {
            stop: Arc::new(AtomicBool::new(false)),
            ctl: ctl.clone(),
            info: Arc::new(Mutex::new(StreamInfo {
                phase: "connecting".into(),
                ..StreamInfo::default()
            })),
            fill: Arc::new(AtomicU32::new(0)),
            connected: Arc::new(AtomicBool::new(false)),
        };
        let w = Worker {
            settings,
            dst,
            buffer_frames,
            tx,
            ctl: ctl.clone(),
            stop: stream.stop.clone(),
            info: stream.info.clone(),
            fill: stream.fill.clone(),
            connected: stream.connected.clone(),
        };
        std::thread::Builder::new()
            .name("stream".into())
            .spawn(move || w.run())
            .ok();
        (
            StreamSrc {
                rx,
                channels: dst,
                output,
                group,
                ctl,
            },
            stream,
        )
    }

    /// Stop the worker (it ends as soon as its current read returns, at most a few seconds).
    pub fn stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    /// Level of the left and right channel in dBFS (-120 for silence), as the audio thread plays it.
    pub fn peaks_db(&self) -> [f32; 2] {
        let db = |c: usize| {
            let v = f32::from_bits(self.ctl.peak[c].load(Ordering::Relaxed));
            if v > 1e-6 {
                (20.0 * v.log10()).max(-120.0)
            } else {
                -120.0
            }
        };
        [db(0), db(1)]
    }

    /// Where the stream is now: `connecting`, `buffering`, `playing` or `missing` (with the reason).
    pub fn status(&self) -> (StreamInfo, f32) {
        let mut i = self.info.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let st = self.ctl.state.load(Ordering::Acquire);
        if i.phase != "missing" && i.phase != "connecting" {
            i.phase = if st == 1 { "playing" } else { "buffering" }.into();
        }
        if i.phase == "playing" && !self.connected.load(Ordering::Acquire) {
            // the buffer still plays, the connection is gone
            i.phase = "missing".into();
        }
        let fill = self.fill.load(Ordering::Relaxed) as f32 / 48.0;
        (i, fill)
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        self.stop();
    }
}

struct Worker {
    settings: StreamSettings,
    dst: usize,
    buffer_frames: usize,
    tx: rtrb::Producer<f32>,
    ctl: Arc<StreamCtl>,
    stop: Arc<AtomicBool>,
    info: Arc<Mutex<StreamInfo>>,
    fill: Arc<AtomicU32>,
    connected: Arc<AtomicBool>,
}

enum End {
    Stopped,
    Lost(String),
}

impl Worker {
    fn set(&self, phase: &str, error: &str) {
        let mut i = self.info.lock().unwrap_or_else(|e| e.into_inner());
        i.phase = phase.into();
        i.error = error.into();
    }

    fn run(mut self) {
        let mut pause = 1u64;
        while !self.stop.load(Ordering::Acquire) {
            self.set("connecting", "");
            self.connected.store(false, Ordering::Release);
            let end = self.session();
            self.connected.store(false, Ordering::Release);
            match end {
                End::Stopped => break,
                End::Lost(why) => {
                    // nothing more will come for now: play out the buffer, fade out
                    self.ctl.ended.store(true, Ordering::Release);
                    self.set("missing", &format!("stream missing: {why}"));
                    for _ in 0..pause * 10 {
                        if self.stop.load(Ordering::Acquire) {
                            return;
                        }
                        // the buffer drains while we wait
                        let used = self.tx.buffer().capacity() - self.tx.slots();
                        self.fill.store((used / self.dst) as u32, Ordering::Relaxed);
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    pause = (pause * 2).min(5);
                }
            }
            if self.connected.load(Ordering::Acquire) {
                pause = 1;
            }
        }
    }

    /// One connection, until it is lost or the stream is stopped.
    fn session(&mut self) -> End {
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(Duration::from_secs(8))
            .timeout_read(Duration::from_secs(6))
            .user_agent(concat!("mxl-audio-player/", env!("CARGO_PKG_VERSION")))
            .build();
        let resp = match agent
            .get(self.settings.url.trim())
            .set("Icy-MetaData", "0")
            .set("Accept", "*/*")
            .call()
        {
            Ok(r) => r,
            Err(ureq::Error::Status(code, _)) => {
                return End::Lost(format!("the server answered {code}"))
            }
            Err(e) => {
                let url = self.settings.url.trim();
                let msg = e.to_string().replace(&format!("{url}: "), "");
                let msg = msg.replace("Connection Failed: Connect error: ", "connection failed: ");
                return End::Lost(short(&msg));
            }
        };
        if self.stop.load(Ordering::Acquire) {
            return End::Stopped;
        }
        let mut hint = Hint::new();
        match resp.content_type().to_ascii_lowercase().as_str() {
            "audio/mpeg" | "audio/mp3" => hint.with_extension("mp3"),
            "audio/aac" | "audio/aacp" | "audio/x-aac" => hint.with_extension("aac"),
            "application/ogg" | "audio/ogg" | "audio/vorbis" => hint.with_extension("ogg"),
            "audio/flac" | "audio/x-flac" => hint.with_extension("flac"),
            _ => &mut hint,
        };
        let ctype = resp
            .header("content-type")
            .unwrap_or("")
            .to_ascii_lowercase();
        let is_wav = matches!(
            ctype.split(';').next().unwrap_or("").trim(),
            "audio/wav" | "audio/x-wav" | "audio/wave" | "audio/vnd.wave"
        );
        let mut raw = raw_pcm(&ctype);
        let metaint = resp
            .header("icy-metaint")
            .and_then(|v| v.parse::<usize>().ok())
            .filter(|n| *n > 0);
        let reader: Box<dyn Read + Send + Sync> = match metaint {
            Some(n) => Box::new(IcyReader::new(resp.into_reader(), n)),
            None => Box::new(resp.into_reader()),
        };
        let mut reader = reader;
        if is_wav {
            match read_wav_header(&mut reader) {
                Ok(f) => raw = Some(f),
                Err(e) => return End::Lost(e),
            }
        }
        if let Some(fmt) = raw {
            return self.raw_session(reader, fmt);
        }
        let mss = MediaSourceStream::new(Box::new(ReadOnlySource::new(reader)), Default::default());
        let probed = match symphonia::default::get_probe().format(
            &hint,
            mss,
            &FormatOptions::default(),
            &MetadataOptions::default(),
        ) {
            Ok(p) => p,
            Err(_) => {
                return End::Lost(
                    "the format is not supported (MP3, AAC, Ogg Vorbis, FLAC and PCM are)".into(),
                )
            }
        };
        let mut format = probed.format;
        let Some(track) = format
            .tracks()
            .iter()
            .find(|t| t.codec_params.codec != CODEC_TYPE_NULL)
            .cloned()
        else {
            return End::Lost("no audio in the stream".into());
        };
        let mut decoder = match symphonia::default::get_codecs()
            .make(&track.codec_params, &DecoderOptions::default())
        {
            Ok(d) => d,
            Err(_) => return End::Lost("the codec is not supported".into()),
        };
        let mut feed = Feed::default();
        let mut sbuf: Option<SampleBuffer<f32>> = None;
        loop {
            if self.stop.load(Ordering::Acquire) {
                return End::Stopped;
            }
            let packet = match format.next_packet() {
                Ok(p) => p,
                Err(SymError::IoError(e)) => return End::Lost(short(&e.to_string())),
                Err(SymError::ResetRequired) => {
                    return End::Lost("the stream changed its format".into())
                }
                Err(e) => return End::Lost(short(&e.to_string())),
            };
            if packet.track_id() != track.id {
                continue;
            }
            let decoded = match decoder.decode(&packet) {
                Ok(d) => d,
                Err(SymError::DecodeError(_)) => continue, // a bad frame: skip it
                Err(e) => return End::Lost(short(&e.to_string())),
            };
            let spec = *decoded.spec();
            let src_ch = spec.channels.count().max(1);
            if sbuf
                .as_ref()
                .is_none_or(|b| b.capacity() < decoded.capacity() * src_ch)
            {
                sbuf = Some(SampleBuffer::new(decoded.capacity() as u64, spec));
            }
            let Some(b) = sbuf.as_mut() else { continue };
            b.copy_interleaved_ref(decoded);
            if let Err(end) = self.feed(
                &mut feed,
                b.samples(),
                src_ch,
                spec.rate,
                codec_name(track.codec_params.codec),
            ) {
                return end;
            }
        }
    }

    /// Raw PCM without a container (`audio/L16`, `audio/L24`, `audio/L8`): the format is in the
    /// content type, the frames are big-endian.
    fn raw_session(&mut self, mut reader: Box<dyn Read + Send + Sync>, fmt: RawPcm) -> End {
        let width = usize::from(fmt.bits / 8);
        let frame = width * fmt.channels;
        let mut feed = Feed::default();
        let mut buf = vec![0u8; frame * 2400];
        let mut have = 0usize;
        let mut samples: Vec<f32> = Vec::new();
        let name = format!(
            "PCM {} bit{}",
            fmt.bits,
            if fmt.float { " float" } else { "" }
        );
        loop {
            if self.stop.load(Ordering::Acquire) {
                return End::Stopped;
            }
            match reader.read(&mut buf[have..]) {
                Ok(0) => return End::Lost("the connection was closed".into()),
                Ok(n) => have += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => return End::Lost(short(&e.to_string())),
            }
            let whole = have / frame * frame;
            if whole == 0 {
                continue;
            }
            samples.clear();
            for b in buf[..whole].chunks_exact(width) {
                let mut w = [0u8; 4];
                w[..width].copy_from_slice(b);
                if fmt.big {
                    w[..width].reverse();
                }
                // `w` is now little endian
                samples.push(match (fmt.bits, fmt.float) {
                    (8, _) => (f32::from(w[0]) - 128.0) / 128.0,
                    (16, _) => f32::from(i16::from_le_bytes([w[0], w[1]])) / 32768.0,
                    (24, _) => {
                        (i32::from_le_bytes([0, w[0], w[1], w[2]]) >> 8) as f32 / 8_388_608.0
                    }
                    (_, true) => f32::from_le_bytes(w),
                    _ => i32::from_le_bytes(w) as f32 / 2_147_483_648.0,
                });
            }
            buf.copy_within(whole..have, 0);
            have -= whole;
            if let Err(end) = self.feed(&mut feed, &samples, fmt.channels, fmt.rate, &name) {
                return end;
            }
        }
    }

    /// Decoded interleaved samples: map the channels, convert to 48 kHz, fill the ring and
    /// report the format when the first audio arrives.
    fn feed(
        &mut self,
        st: &mut Feed,
        data: &[f32],
        src_ch: usize,
        rate: u32,
        codec: &str,
    ) -> Result<(), End> {
        if st.conv.as_ref().is_none_or(|(_, r)| *r != rate) {
            let c = StreamResampler::new(rate, self.dst)
                .unwrap_or_else(|| StreamResampler::passthrough(self.dst));
            st.conv = Some((c, rate));
        }
        // mono → dual mono on stereo outputs, more than two → the first two,
        // stereo on a mono output → the average
        let mut mapped: Vec<f32> = Vec::with_capacity(data.len() / src_ch * self.dst);
        for f in data.chunks_exact(src_ch) {
            match (src_ch, self.dst) {
                (1, 1) => mapped.push(f[0]),
                (1, _) => {
                    mapped.push(f[0]);
                    mapped.push(f[0]);
                }
                (_, 1) => mapped.push((f[0] + f[1]) * 0.5),
                _ => {
                    mapped.push(f[0]);
                    mapped.push(f[1]);
                }
            }
        }
        st.out.clear();
        if let Some((c, _)) = st.conv.as_mut() {
            c.push(&mapped, &mut st.out);
        }
        if !st.got_audio && !st.out.is_empty() {
            st.got_audio = true;
            self.connected.store(true, Ordering::Release);
            self.ctl.ended.store(false, Ordering::Release);
            self.set("buffering", "");
            let layout = match src_ch {
                1 => "mono".to_string(),
                2 => "stereo".to_string(),
                n => format!("{n} channels"),
            };
            let f = format!("{codec} {} kHz {layout}", trim_khz(rate));
            self.info.lock().unwrap_or_else(|e| e.into_inner()).format = f;
        }
        self.push(&st.out)
    }

    /// Put converted samples into the ring. Waits while it is full (back pressure).
    fn push(&mut self, samples: &[f32]) -> Result<(), End> {
        for s in samples {
            while self.tx.push(*s).is_err() {
                if self.stop.load(Ordering::Acquire) {
                    return Err(End::Stopped);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        let cap = self.tx.buffer().capacity();
        let used = cap - self.tx.slots();
        let frames = used / self.dst;
        self.fill.store(frames as u32, Ordering::Relaxed);
        if frames >= self.buffer_frames
            && !self.ctl.go.load(Ordering::Acquire)
            && self.connected.load(Ordering::Acquire)
        {
            self.ctl.go.store(true, Ordering::Release);
        }
        Ok(())
    }
}

fn short(s: &str) -> String {
    let s = s.trim();
    if s.len() > 120 {
        format!("{}…", s.chars().take(120).collect::<String>())
    } else {
        s.to_string()
    }
}

fn trim_khz(rate: u32) -> String {
    let k = f64::from(rate) / 1000.0;
    if (k - k.round()).abs() < 1e-9 {
        format!("{k:.0}")
    } else {
        format!("{k:.1}")
    }
}

fn codec_name(c: symphonia::core::codecs::CodecType) -> &'static str {
    use symphonia::core::codecs::*;
    match c {
        CODEC_TYPE_MP3 => "MP3",
        CODEC_TYPE_AAC => "AAC",
        CODEC_TYPE_VORBIS => "Ogg Vorbis",
        CODEC_TYPE_FLAC => "FLAC",
        CODEC_TYPE_PCM_S8 | CODEC_TYPE_PCM_U8 | CODEC_TYPE_PCM_S16LE | CODEC_TYPE_PCM_S16BE
        | CODEC_TYPE_PCM_S24LE | CODEC_TYPE_PCM_S24BE | CODEC_TYPE_PCM_S32LE
        | CODEC_TYPE_PCM_S32BE | CODEC_TYPE_PCM_F32LE | CODEC_TYPE_PCM_F32BE => "PCM",
        _ => "audio",
    }
}

/// Removes the in-stream metadata blocks of a Shoutcast/Icecast stream (`icy-metaint`).
struct IcyReader<R> {
    inner: R,
    every: usize,
    left: usize,
}

impl<R: Read> IcyReader<R> {
    fn new(inner: R, every: usize) -> Self {
        Self {
            inner,
            every,
            left: every,
        }
    }
}

impl<R: Read> Read for IcyReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if self.left == 0 {
            let mut len = [0u8; 1];
            self.inner.read_exact(&mut len)?;
            let mut skip = usize::from(len[0]) * 16;
            let mut sink = [0u8; 256];
            while skip > 0 {
                let n = skip.min(sink.len());
                self.inner.read_exact(&mut sink[..n])?;
                skip -= n;
            }
            self.left = self.every;
        }
        let n = buf.len().min(self.left);
        let got = self.inner.read(&mut buf[..n])?;
        self.left -= got;
        Ok(got)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    #[test]
    fn urls_are_checked() {
        assert!(validate_url("http://radio.example.com:8000/live.mp3").is_ok());
        assert!(validate_url("https://radio.example.com/stream").is_ok());
        assert!(validate_url("ftp://x").is_err());
        assert!(validate_url("radio.example.com").is_err());
        assert!(validate_url("http://a b").is_err());
        assert!(validate_url(&format!("http://{}", "a".repeat(2100))).is_err());
    }

    #[test]
    fn icy_metadata_blocks_are_removed() {
        let mut raw = Vec::new();
        for block in 0..3u8 {
            raw.extend(std::iter::repeat_n(block, 10));
            // a metadata block of 2 * 16 bytes, then one without
            raw.push(if block == 1 { 0 } else { 2 });
            if block != 1 {
                raw.extend(std::iter::repeat_n(b'x', 32));
            }
        }
        let mut r = IcyReader::new(std::io::Cursor::new(raw), 10);
        let mut got = Vec::new();
        let mut buf = [0u8; 7];
        loop {
            match r.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => got.extend_from_slice(&buf[..n]),
                Err(_) => break,
            }
        }
        let want: Vec<u8> = (0..3u8).flat_map(|b| std::iter::repeat_n(b, 10)).collect();
        assert_eq!(got, want);
    }

    use std::io::Write;
    use std::net::TcpListener;

    /// A small web radio: serves `body` to every connection (in pieces, like a live stream) and
    /// then closes it, or keeps it open when `hold`. Answers `status` instead when it is not 200.
    pub(crate) fn radio(
        body: Vec<u8>,
        ctype: &'static str,
        status: u16,
        hold: bool,
    ) -> (String, Arc<AtomicU32>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/live", l.local_addr().unwrap());
        let conns = Arc::new(AtomicU32::new(0));
        let c = conns.clone();
        std::thread::spawn(move || {
            for sock in l.incoming() {
                let Ok(mut sock) = sock else { break };
                c.fetch_add(1, Ordering::SeqCst);
                let body = body.clone();
                std::thread::spawn(move || {
                    let mut req = [0u8; 2048];
                    let _ = sock.read(&mut req);
                    if status != 200 {
                        let _ = write!(sock, "HTTP/1.0 {status} Nope\r\nContent-Length: 0\r\n\r\n");
                        return;
                    }
                    let _ = write!(
                        sock,
                        "HTTP/1.0 200 OK\r\nContent-Type: {ctype}\r\nicy-name: test\r\n\r\n"
                    );
                    for piece in body.chunks(1500) {
                        if sock.write_all(piece).is_err() {
                            return;
                        }
                        std::thread::sleep(Duration::from_millis(2));
                    }
                    if hold {
                        std::thread::sleep(Duration::from_secs(30));
                    }
                });
            }
        });
        (url, conns)
    }

    fn wait(what: &str, mut f: impl FnMut() -> bool) {
        for _ in 0..400 {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        panic!("timeout: {what}");
    }

    fn settings(url: &str, out_channels: usize) -> StreamSettings {
        StreamSettings {
            url: url.into(),
            buffer_ms: 100,
            out_channels,
        }
    }

    /// Drain what the worker has produced and measure the 1 kHz sine in it (RMS of the channel).
    fn rms(src: &mut StreamSrc, ch: usize) -> (f32, usize) {
        let mut sum = 0.0f64;
        let mut n = 0usize;
        let mut i = 0usize;
        while let Ok(v) = src.rx.pop() {
            if i % src.channels == ch {
                sum += f64::from(v * v);
                n += 1;
            }
            i += 1;
        }
        (((sum / n.max(1) as f64).sqrt()) as f32, n)
    }

    pub(crate) fn data(name: &str) -> Vec<u8> {
        std::fs::read(format!("{}/tests/data/{name}", env!("CARGO_MANIFEST_DIR"))).unwrap()
    }

    #[test]
    fn mp3_ogg_flac_and_aac_streams_play_at_48k_and_report_their_format() {
        // 1 kHz sines, different rates and channel counts: all come out at 48 kHz
        for (file, ctype, format, out_ch, channels) in [
            ("sine_44k.mp3", "audio/mpeg", "MP3 44.1 kHz", 2, 2),
            (
                "sine_32k_mono.ogg",
                "application/ogg",
                "Ogg Vorbis 32 kHz mono",
                2,
                2,
            ),
            ("sine_44k.flac", "audio/flac", "FLAC 44.1 kHz", 2, 2),
            ("stream-1khz.aac", "audio/aac", "AAC 32 kHz mono", 1, 1),
        ] {
            let (url, _) = radio(data(file), ctype, 200, true);
            let (mut src, stream) = Stream::start(settings(&url, out_ch), 0, None, 1.0);
            assert_eq!(src.channels, channels, "{file}");
            wait(file, || src.ctl.go.load(Ordering::Acquire));
            let (info, fill) = stream.status();
            assert!(info.format.starts_with(format), "{file}: {}", info.format);
            assert!(fill > 0.0);
            let (rms_l, n) = rms(&mut src, 0);
            assert!(n > 4800, "{file}: {n} frames");
            // a sine of amplitude a has RMS a / sqrt(2): about 0.7 of full scale, clearly not silence
            assert!(rms_l > 0.05 && rms_l < 1.0, "{file}: level {rms_l}");
            stream.stop();
        }
    }

    /// A 1 kHz sine, `secs` long, as interleaved big-endian 16 bit frames.
    fn sine_l16(rate: u32, channels: usize, secs: u32) -> Vec<u8> {
        let mut v = Vec::new();
        for n in 0..rate * secs {
            let x = (2.0 * std::f32::consts::PI * 1000.0 * n as f32 / rate as f32).sin() * 0.5;
            for _ in 0..channels {
                v.extend_from_slice(&((x * 32767.0) as i16).to_be_bytes());
            }
        }
        v
    }

    #[test]
    fn the_pcm_content_type_is_read() {
        assert_eq!(
            raw_pcm("audio/l16;rate=44100;channels=2"),
            Some(RawPcm {
                bits: 16,
                rate: 44_100,
                channels: 2,
                big: true,
                float: false
            })
        );
        assert_eq!(
            raw_pcm("audio/l24; rate=\"96000\"; channels=1"),
            Some(RawPcm {
                bits: 24,
                rate: 96_000,
                channels: 1,
                big: true,
                float: false
            })
        );
        assert_eq!(
            raw_pcm("audio/l16").map(|p| (p.rate, p.channels)),
            Some((48_000, 2))
        );
        assert_eq!(raw_pcm("audio/l16;rate=5"), None);
        assert_eq!(raw_pcm("audio/mpeg"), None);
    }

    #[test]
    fn raw_pcm_and_wav_streams_play_at_48k() {
        // raw L16 at 44.1 kHz mono and at 48 kHz stereo; WAV with a known and with an open length
        let wav = |len: u32| {
            let pcm = sine_l16(32_000, 1, 3);
            let le: Vec<u8> = pcm.chunks(2).flat_map(|b| [b[1], b[0]]).collect();
            let mut v = Vec::new();
            v.extend_from_slice(b"RIFF");
            v.extend_from_slice(&len.wrapping_add(36).to_le_bytes());
            v.extend_from_slice(b"WAVEfmt ");
            v.extend_from_slice(&16u32.to_le_bytes());
            v.extend_from_slice(&1u16.to_le_bytes());
            v.extend_from_slice(&1u16.to_le_bytes());
            v.extend_from_slice(&32_000u32.to_le_bytes());
            v.extend_from_slice(&64_000u32.to_le_bytes());
            v.extend_from_slice(&2u16.to_le_bytes());
            v.extend_from_slice(&16u16.to_le_bytes());
            v.extend_from_slice(b"data");
            v.extend_from_slice(&len.to_le_bytes());
            v.extend_from_slice(&le);
            v
        };
        let cases: Vec<(Vec<u8>, &str, &str, usize)> = vec![
            (
                sine_l16(44_100, 1, 3),
                "audio/L16;rate=44100;channels=1",
                "PCM 16 bit 44.1 kHz mono",
                2,
            ),
            (
                sine_l16(48_000, 2, 3),
                "audio/L16;rate=48000;channels=2",
                "PCM 16 bit 48 kHz stereo",
                2,
            ),
            (wav(192_000), "audio/wav", "PCM 16 bit 32 kHz mono", 2),
            (wav(0xFFFF_FFFF), "audio/x-wav", "PCM 16 bit 32 kHz mono", 2),
        ];
        for (body, ctype, format, out_ch) in cases {
            let (url, _) = radio(body, ctype, 200, true);
            let (mut src, stream) = Stream::start(settings(&url, out_ch), 0, None, 1.0);
            wait(ctype, || src.ctl.go.load(Ordering::Acquire));
            let (info, _) = stream.status();
            assert!(info.format.starts_with(format), "{ctype}: {}", info.format);
            let (level, n) = rms(&mut src, 0);
            assert!(n > 4800, "{ctype}: {n} frames");
            assert!(level > 0.05 && level < 1.0, "{ctype}: level {level}");
            stream.stop();
        }
    }

    #[test]
    fn mono_streams_play_on_both_channels_of_a_stereo_output() {
        let (url, _) = radio(data("sine_32k_mono.ogg"), "audio/ogg", 200, true);
        let (mut src, stream) = Stream::start(settings(&url, 2), 0, None, 1.0);
        wait("go", || src.ctl.go.load(Ordering::Acquire));
        let mut l = Vec::new();
        let mut r = Vec::new();
        let mut i = 0;
        while let Ok(v) = src.rx.pop() {
            if i % 2 == 0 {
                l.push(v)
            } else {
                r.push(v)
            }
            i += 1;
        }
        assert!(l.len() > 1000 && l == r, "dual mono");
        stream.stop();
    }

    #[test]
    fn a_lost_connection_ends_the_stream_with_a_message_and_it_comes_back_by_itself() {
        let (url, conns) = radio(data("sine_44k.mp3"), "audio/mpeg", 200, false);
        let (src, stream) = Stream::start(settings(&url, 2), 0, None, 1.0);
        // the server closes after the file: the end of the data is a lost stream
        wait("ended", || src.ctl.ended.load(Ordering::Acquire));
        let (info, _) = stream.status();
        assert_eq!(info.phase, "missing");
        assert!(info.error.starts_with("stream missing"), "{}", info.error);
        // it tries again (after about a second) and the second connection delivers audio again
        wait("reconnect", || conns.load(Ordering::SeqCst) >= 2);
        wait("playing again", || !src.ctl.ended.load(Ordering::Acquire));
        stream.stop();
    }

    #[test]
    fn a_server_error_and_a_wrong_format_are_reported_and_a_stop_ends_the_worker() {
        let (url, _) = radio(Vec::new(), "audio/mpeg", 404, false);
        let (src, stream) = Stream::start(settings(&url, 2), 0, None, 1.0);
        wait("missing", || stream.status().0.phase == "missing");
        assert!(
            stream.status().0.error.contains("404"),
            "{}",
            stream.status().0.error
        );
        assert!(src.ctl.ended.load(Ordering::Acquire));
        stream.stop();
        let (url, _) = radio(
            b"<html>this is not audio at all, just text text text text</html>".repeat(200),
            "text/html",
            200,
            false,
        );
        let (_src, stream) = Stream::start(settings(&url, 2), 0, None, 1.0);
        wait("format error", || {
            stream.status().0.error.contains("not supported")
        });
        stream.stop();
    }
}
