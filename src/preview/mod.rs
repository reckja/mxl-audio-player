//! Preview listening in the browser (PFL): a library file with its in/out
//! points, fades and level is rendered as stereo, encoded as Opus (10 ms frames)
//! and published over RTSP to MediaMTX, which serves it to the browser by WHEP as
//! `<PREVIEW_PATH_PREFIX>/<session>`. Every browser session has its own stream.
//!
//! The preview never touches the audio engine, the outputs, the meters or an NMOS
//! sender: it has its own thread per stream and runs on the monotonic clock. That
//! is why it works in show mode, too. A stream that gets no sign of life from the
//! browser for [`GRACE`] stops by itself.

pub mod mediamtx;
pub mod monitor;
pub mod rtsp;

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU32, AtomicU64, AtomicU8, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::config::Config;
use crate::model::{Clip, Curve};
use crate::session::Error;

/// A stream without a sign of life from the browser stops after this long.
pub const GRACE: Duration = Duration::from_secs(15);
/// Opus: 10 ms frames, stereo, this bit rate.
pub const FRAME: usize = 480;
pub const BITRATE: i32 = 128_000;
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

pub const CONNECTING: u8 = 1;
pub const PLAYING: u8 = 2;
pub const FINISHED: u8 = 3;
pub const FAILED: u8 = 4;

/// What to play.
#[derive(Clone)]
pub struct PreviewSpec {
    pub clip: Arc<Clip>,
    pub in_frame: usize,
    pub out_frame: usize,
    pub gain: f32,
    pub fade_in: u32,
    pub fade_out: u32,
    pub curve: Curve,
    /// Gain envelope of the layer (frame in the range, dB), like `LayerSpec::env`.
    pub env: Vec<(u32, f32)>,
    /// Listen to one channel on both ears instead of the downmix.
    pub channel: Option<usize>,
    /// Start this many frames after `in_frame`.
    pub offset: usize,
}

impl PreviewSpec {
    pub fn len(&self) -> usize {
        self.out_frame.saturating_sub(self.in_frame)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// One layer sample (before the downmix) with the level, fades and envelope applied.
    fn gain_at(&self, level: f32, off: usize) -> f32 {
        level
            * crate::engine::shape_gain_of(
                self.fade_in,
                self.fade_out,
                self.curve,
                &self.env,
                self.len() as i64,
                off as i64,
            )
    }

    /// The stereo frame (interleaved L R) that starts `pos` frames into the range.
    /// Beyond the range it is silent.
    pub fn render(&self, pos: usize, out: &mut [f32; FRAME * 2]) {
        self.render_ramp(pos, (self.gain, self.gain), out);
    }

    /// Like `render`, the level moves linearly from `level.0` to `level.1` over the frame
    /// (live level change without a step).
    pub fn render_ramp(&self, pos: usize, level: (f32, f32), out: &mut [f32; FRAME * 2]) {
        const C: f32 = std::f32::consts::FRAC_1_SQRT_2;
        let ch = self.clip.channels;
        for k in 0..FRAME {
            let off = pos + k;
            let (mut l, mut r) = (0.0, 0.0);
            if off < self.len() {
                let f = (self.in_frame + off) * ch;
                let s = &self.clip.data[f..f + ch];
                if let Some(c) = self.channel.filter(|c| *c < ch) {
                    (l, r) = (s[c], s[c]);
                } else {
                    // Downmix to stereo: ITU-style, the LFE channel is left out.
                    (l, r) = match ch {
                        1 => (s[0], s[0]),
                        2 => (s[0], s[1]),
                        6 => (s[0] + C * s[2] + C * s[4], s[1] + C * s[2] + C * s[5]),
                        8 => (
                            s[0] + C * s[2] + C * s[4] + C * s[6],
                            s[1] + C * s[2] + C * s[5] + C * s[7],
                        ),
                        _ => (s[0], s[1]),
                    };
                }
                let lv = level.0 + (level.1 - level.0) * (k as f32 / FRAME as f32);
                let g = self.gain_at(lv, off);
                (l, r) = ((l * g).clamp(-1.0, 1.0), (r * g).clamp(-1.0, 1.0));
            }
            out[2 * k] = l;
            out[2 * k + 1] = r;
        }
    }
}

/// The control of one stream, shared with its thread.
struct Ctl {
    stop: AtomicBool,
    paused: AtomicBool,
    /// Position to jump to (frames into the range), or -1.
    seek: AtomicI64,
    pos: AtomicU64,
    /// Level of the layer (f32 bits, linear): the editor changes it while the preview plays.
    gain: AtomicU32,
    /// Largest sample (f32 bits) sent since the status was last read.
    peak: AtomicU32,
    state: AtomicU8,
    length: u64,
    error: Mutex<String>,
    born: Instant,
    /// Milliseconds since `born` of the last sign of life.
    seen: AtomicU64,
}

impl Ctl {
    fn touch(&self) {
        self.seen
            .store(self.born.elapsed().as_millis() as u64, Ordering::Relaxed);
    }

    fn idle(&self) -> Duration {
        let now = self.born.elapsed().as_millis() as u64;
        Duration::from_millis(now.saturating_sub(self.seen.load(Ordering::Relaxed)))
    }

    fn running(&self) -> bool {
        matches!(self.state.load(Ordering::Relaxed), CONNECTING | PLAYING)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub state: &'static str,
    pub position: u64,
    pub length: u64,
    pub paused: bool,
    /// Peak (linear, 0 to 1) of what was sent since the last status call: the editor's meter.
    pub peak: f32,
    pub error: String,
}

/// Where the browser finds the stream.
#[derive(Debug, Clone, Serialize)]
pub struct Endpoint {
    pub session: String,
    /// Path on MediaMTX, `<prefix>/<session>`.
    pub path: String,
    /// Complete WHEP URL when `PREVIEW_WHEP_URL` is set.
    pub whep_url: Option<String>,
    /// Otherwise: the page's host with this port, `http://<host>:<port>/<path>/whep`.
    pub whep_port: Option<u16>,
}

pub struct Previews {
    publish_base: String,
    prefix: String,
    whep_url: Option<String>,
    whep_port: u16,
    max: usize,
    sessions: Mutex<HashMap<String, Arc<Ctl>>>,
    hub: std::sync::OnceLock<Option<Arc<monitor::Hub>>>,
}

pub fn valid_session(id: &str) -> bool {
    (1..=40).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

impl Previews {
    pub fn new(config: &Config) -> Self {
        let publish_base = config
            .preview_publish_url
            .clone()
            .unwrap_or_else(|| format!("rtsp://127.0.0.1:{}", config.mediamtx_rtsp_port));
        Self {
            publish_base,
            prefix: config.preview_path_prefix.clone(),
            whep_url: config.preview_whep_url.clone(),
            whep_port: config.mediamtx_whep_port,
            max: config.max_preview_streams,
            sessions: Mutex::new(HashMap::new()),
            hub: std::sync::OnceLock::new(),
        }
    }

    /// The WHEP port of the built-in MediaMTX (on this machine).
    pub fn whep_port(&self) -> u16 {
        self.whep_port
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Arc<Ctl>>> {
        self.sessions.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn get(&self, id: &str) -> Result<Arc<Ctl>, Error> {
        self.lock()
            .get(id)
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("preview {id}")))
    }

    pub fn endpoint(&self, id: &str) -> Endpoint {
        let path = format!("{}/{id}", self.prefix);
        match &self.whep_url {
            Some(base) => Endpoint {
                session: id.into(),
                whep_url: Some(format!("{base}/{path}/whep")),
                whep_port: None,
                path,
            },
            None => Endpoint {
                session: id.into(),
                whep_url: None,
                whep_port: Some(self.whep_port),
                path,
            },
        }
    }

    /// Streams that are running now.
    pub fn count(&self) -> usize {
        self.lock().values().filter(|c| c.running()).count()
    }

    /// The monitor hub of this engine (started at the first use).
    pub fn hub(&self, shared: &Arc<crate::engine::Shared>) -> Result<Arc<monitor::Hub>, Error> {
        self.hub
            .get_or_init(|| monitor::Hub::start(shared.clone()))
            .clone()
            .ok_or_else(|| Error::Engine("the monitor is not available".into()))
    }

    /// Listening browsers, per monitor group and per output slot how many listen to it.
    pub fn listeners_all(&self) -> (usize, Vec<u32>, Vec<u32>) {
        self.hub.get().and_then(|h| h.as_ref()).map_or_else(
            || {
                (
                    0,
                    vec![0; crate::engine::MAX_GROUPS],
                    vec![0; crate::engine::MAX_OUTPUTS],
                )
            },
            |h| h.listeners_all(),
        )
    }

    /// Listening browsers and, per monitor group, how many listen to it (zeros before the hub ran).
    pub fn listeners(&self) -> (usize, Vec<u32>) {
        self.hub
            .get()
            .and_then(|h| h.as_ref())
            .map_or((0, vec![0; crate::engine::MAX_GROUPS]), |h| h.listeners())
    }

    /// Start (or restart) the stream of a browser session.
    pub fn start(&self, id: &str, spec: PreviewSpec) -> Result<Endpoint, Error> {
        if !valid_session(id) {
            return Err(Error::Invalid(
                "session: a-z 0-9 -, 1 to 40 characters".into(),
            ));
        }
        if spec.is_empty() || spec.offset >= spec.len() {
            return Err(Error::Invalid("nothing to play in that range".into()));
        }
        let (length, offset) = (spec.len() as u64, spec.offset as u64);
        self.start_source(id, Source::File(spec), length, offset)
    }

    /// Start (or restart) the live monitor stream of a browser session.
    pub fn start_live(&self, id: &str, feed: Arc<monitor::Feed>) -> Result<Endpoint, Error> {
        if !valid_session(id) {
            return Err(Error::Invalid(
                "session: a-z 0-9 -, 1 to 40 characters".into(),
            ));
        }
        self.start_source(id, Source::Live(feed), 0, 0)
    }

    fn start_source(
        &self,
        id: &str,
        source: Source,
        length: u64,
        offset: u64,
    ) -> Result<Endpoint, Error> {
        let mut sessions = self.lock();
        if let Some(old) = sessions.remove(id) {
            old.stop.store(true, Ordering::Relaxed);
        }
        sessions.retain(|_, c| c.running());
        if sessions.len() >= self.max {
            return Err(Error::Conflict(format!(
                "{} previews are running, the limit is reached",
                self.max
            )));
        }
        let ctl = Arc::new(Ctl {
            stop: AtomicBool::new(false),
            paused: AtomicBool::new(false),
            seek: AtomicI64::new(-1),
            pos: AtomicU64::new(offset),
            gain: AtomicU32::new(
                match &source {
                    Source::File(s) => s.gain,
                    Source::Live(_) => 1.0,
                }
                .to_bits(),
            ),
            peak: AtomicU32::new(0),
            state: AtomicU8::new(CONNECTING),
            length,
            error: Mutex::new(String::new()),
            born: Instant::now(),
            seen: AtomicU64::new(0),
        });
        ctl.touch();
        let url = format!("{}/{}/{id}", self.publish_base, self.prefix);
        let worker = ctl.clone();
        std::thread::Builder::new()
            .name(format!("preview-{id}"))
            .spawn(move || run(&url, source, &worker))
            .map_err(|e| Error::Engine(format!("cannot start the preview thread: {e}")))?;
        sessions.insert(id.to_string(), ctl);
        Ok(self.endpoint(id))
    }

    pub fn stop(&self, id: &str) -> Result<(), Error> {
        let ctl = self
            .lock()
            .remove(id)
            .ok_or_else(|| Error::NotFound(format!("preview {id}")))?;
        ctl.stop.store(true, Ordering::Relaxed);
        Ok(())
    }

    pub fn set_paused(&self, id: &str, paused: bool) -> Result<(), Error> {
        let c = self.get(id)?;
        c.touch();
        c.paused.store(paused, Ordering::Relaxed);
        Ok(())
    }

    /// Change the level of a running preview (linear, 0 to 16); it ramps within one frame.
    pub fn set_gain(&self, id: &str, gain: f32) -> Result<(), Error> {
        if !gain.is_finite() || !(0.0..=16.0).contains(&gain) {
            return Err(Error::Invalid("gain must be 0 to 16 (linear)".into()));
        }
        let c = self.get(id)?;
        c.touch();
        c.gain.store(gain.to_bits(), Ordering::Relaxed);
        Ok(())
    }

    pub fn seek(&self, id: &str, position: u64) -> Result<(), Error> {
        let c = self.get(id)?;
        c.touch();
        c.seek
            .store(position.min(c.length) as i64, Ordering::Relaxed);
        Ok(())
    }

    /// The browser says it still listens (repeat every few seconds).
    pub fn keepalive(&self, id: &str) -> Result<Status, Error> {
        let c = self.get(id)?;
        c.touch();
        Ok(status(&c))
    }

    pub fn status(&self, id: &str) -> Result<Status, Error> {
        let c = self.get(id)?;
        Ok(status(&c))
    }

    /// Stop everything (shutdown).
    pub fn stop_all(&self) {
        for (_, c) in self.lock().drain() {
            c.stop.store(true, Ordering::Relaxed);
        }
    }
}

fn status(c: &Ctl) -> Status {
    Status {
        state: match c.state.load(Ordering::Relaxed) {
            CONNECTING => "connecting",
            PLAYING => "playing",
            FINISHED => "finished",
            _ => "failed",
        },
        position: c.pos.load(Ordering::Relaxed),
        length: c.length,
        paused: c.paused.load(Ordering::Relaxed),
        peak: f32::from_bits(c.peak.swap(0, Ordering::Relaxed)),
        error: c.error.lock().map(|e| e.clone()).unwrap_or_default(),
    }
}

fn fail(ctl: &Ctl, message: String) {
    tracing::warn!("preview: {message}");
    if let Ok(mut e) = ctl.error.lock() {
        *e = message;
    }
    ctl.state.store(FAILED, Ordering::Relaxed);
}

/// What a stream plays.
enum Source {
    File(PreviewSpec),
    Live(Arc<monitor::Feed>),
}

/// The thread of one stream: render, encode, send, 10 ms at a time.
fn run(url: &str, source: Source, ctl: &Ctl) {
    let feed = match &source {
        Source::Live(f) => Some(f.clone()),
        Source::File(_) => None,
    };
    run_stream(url, source, ctl);
    if let Some(f) = feed {
        f.closed.store(true, Ordering::Relaxed);
    }
}

fn run_stream(url: &str, source: Source, ctl: &Ctl) {
    let mut publisher = match rtsp::Publisher::connect(url, CONNECT_TIMEOUT) {
        Ok(p) => p,
        Err(e) => return fail(ctl, format!("cannot publish to {url}: {e}")),
    };
    let mut encoder =
        match opus::Encoder::new(48_000, opus::Channels::Stereo, opus::Application::Audio) {
            Ok(e) => e,
            Err(e) => return fail(ctl, format!("Opus: {e}")),
        };
    let _ = encoder.set_bitrate(opus::Bitrate::Bits(BITRATE));
    ctl.state.store(PLAYING, Ordering::Relaxed);

    let (spec, feed) = match source {
        Source::File(s) => (Some(s), None),
        Source::Live(f) => (None, Some(f)),
    };
    let mut pos = spec.as_ref().map_or(0, |s| s.offset);
    let mut frame = Box::new([0.0f32; FRAME * 2]);
    let mut packet = [0u8; 1500];
    let mut t0 = Instant::now();
    let mut k: u64 = 0;
    // After the end a little silence goes out, so that the last samples are heard.
    let mut tail = 5;
    let mut level = spec.as_ref().map_or(1.0, |s| s.gain);
    loop {
        if ctl.stop.load(Ordering::Relaxed) || ctl.idle() > GRACE {
            break;
        }
        let due = t0 + Duration::from_millis(10) * k as u32;
        let now = Instant::now();
        if due > now {
            std::thread::sleep(due - now);
        } else if now - due > Duration::from_millis(250) {
            t0 = now;
            k = 0;
        }
        let jump = ctl.seek.swap(-1, Ordering::Relaxed);
        if jump >= 0 {
            pos = jump as usize;
        }
        if let Some(feed) = &feed {
            feed.pop(&mut frame[..]);
        } else if let Some(spec) = &spec {
            if ctl.paused.load(Ordering::Relaxed) {
                frame.fill(0.0);
            } else if pos < spec.len() {
                // 10 ms: the level follows the field within one frame
                let to = f32::from_bits(ctl.gain.load(Ordering::Relaxed));
                spec.render_ramp(pos, (level, to), &mut frame);
                level = to;
                pos += FRAME;
            } else if tail > 0 {
                frame.fill(0.0);
                tail -= 1;
            } else {
                ctl.state.store(FINISHED, Ordering::Relaxed);
                break;
            }
        }
        if let Some(spec) = &spec {
            ctl.pos.store(pos.min(spec.len()) as u64, Ordering::Relaxed);
            // positive floats order like their bits: a max over the bits is the max sample
            let pk = frame.iter().fold(0.0f32, |a, v| a.max(v.abs()));
            ctl.peak.fetch_max(pk.to_bits(), Ordering::Relaxed);
        }
        let n = match encoder.encode_float(&frame[..], &mut packet) {
            Ok(n) => n,
            Err(e) => return fail(ctl, format!("Opus: {e}")),
        };
        if let Err(e) = publisher.send(&packet[..n], (k as u32).wrapping_mul(FRAME as u32)) {
            return fail(ctl, format!("RTSP: {e}"));
        }
        k += 1;
    }
    if ctl.state.load(Ordering::Relaxed) == PLAYING {
        ctl.state.store(FINISHED, Ordering::Relaxed);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};
    use std::net::TcpListener;

    fn clip(channels: usize, frames: usize, f: impl Fn(usize, usize) -> f32) -> Arc<Clip> {
        let mut data = Vec::with_capacity(channels * frames);
        for i in 0..frames {
            for c in 0..channels {
                data.push(f(i, c));
            }
        }
        Arc::new(Clip::new(channels, data).unwrap())
    }

    fn spec(clip: Arc<Clip>) -> PreviewSpec {
        let out_frame = clip.frames;
        PreviewSpec {
            clip,
            in_frame: 0,
            out_frame,
            gain: 1.0,
            fade_in: 0,
            fade_out: 0,
            curve: Curve::Linear,
            env: Vec::new(),
            channel: None,
            offset: 0,
        }
    }

    fn frame(s: &PreviewSpec, pos: usize) -> Box<[f32; FRAME * 2]> {
        let mut f = Box::new([0.0; FRAME * 2]);
        s.render(pos, &mut f);
        f
    }

    #[test]
    fn mono_is_on_both_ears_and_stereo_stays() {
        let m = spec(clip(1, 1000, |_, _| 0.5));
        assert_eq!(&frame(&m, 0)[..4], &[0.5, 0.5, 0.5, 0.5]);
        let s = spec(clip(2, 1000, |_, c| if c == 0 { 0.25 } else { -0.25 }));
        assert_eq!(&frame(&s, 0)[..2], &[0.25, -0.25]);
    }

    #[test]
    fn surround_is_downmixed_without_the_lfe_and_one_channel_can_be_picked() {
        // 5.1: L R C LFE Ls Rs
        let c = clip(6, 1000, |_, c| [0.1, 0.2, 0.4, 0.9, 0.2, 0.3][c]);
        let mut s = spec(c);
        let f = frame(&s, 0);
        let k = std::f32::consts::FRAC_1_SQRT_2;
        assert!((f[0] - (0.1 + k * 0.4 + k * 0.2)).abs() < 1e-6);
        assert!((f[1] - (0.2 + k * 0.4 + k * 0.3)).abs() < 1e-6);
        s.channel = Some(3);
        assert_eq!(&frame(&s, 0)[..2], &[0.9, 0.9]);
    }

    #[test]
    fn the_gain_envelope_of_the_layer_is_followed() {
        // a straight line in dB from 0 dB at the start to -20 dB at frame 4799, like a layer
        let mut s = spec(clip(1, 6000, |_, _| 1.0));
        s.env = vec![(0, 0.0), (4799, -20.0)];
        let start = frame(&s, 0);
        assert!((start[0] - 1.0).abs() < 1e-3, "0 dB at the first point");
        let at = 4799 - (4799 % FRAME);
        let end = frame(&s, at);
        let want = crate::engine::shape_gain_of(0, 0, Curve::Linear, &s.env, 6000, at as i64);
        assert!((end[0] - want).abs() < 1e-6, "same function as the layer");
        assert!(end[0] < 0.2, "well down at the end: {}", end[0]);
        // the level meter sees the loudest sample
        let m = spec(clip(1, 2000, |i, _| if i == 7 { 0.5 } else { 0.1 }));
        let f = frame(&m, 0);
        assert!((f.iter().fold(0.0f32, |a, v| a.max(v.abs())) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn a_level_change_ramps_over_the_frame() {
        let s = spec(clip(1, 4800, |_, _| 0.5));
        let mut f = [0.0; FRAME * 2];
        s.render_ramp(0, (0.0, 1.0), &mut f);
        let base = 0.5;
        assert!(f[0].abs() < 1e-6, "starts at the old level");
        for k in 1..FRAME {
            let (a, b) = (f[2 * (k - 1)].abs(), f[2 * k].abs());
            assert!(b - a <= base / FRAME as f32 * 1.01 + 1e-6, "no step at {k}");
        }
    }

    #[test]
    fn range_gain_fades_and_the_end_are_applied() {
        let mut s = spec(clip(1, 5000, |_, _| 1.0));
        s.in_frame = 1000;
        s.out_frame = 1000 + 960; // two frames
        s.gain = 0.5;
        s.fade_in = 480;
        s.fade_out = 480;
        let first = frame(&s, 0);
        assert!(first[0] > 0.0 && first[0] < 0.01, "starts silent");
        assert!(
            (first[(FRAME - 1) * 2] - 0.5).abs() < 1e-6,
            "full level after the fade-in"
        );
        let second = frame(&s, FRAME);
        assert!(
            (second[0] - 0.5).abs() < 1e-6,
            "fade-out starts at the full level"
        );
        assert!(second[(FRAME - 1) * 2] < 0.01, "and ends silent");
        let beyond = frame(&s, 960);
        assert!(beyond.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn urls_follow_the_mode() {
        let own = Config::from_lookup(|_| None).unwrap();
        let p = Previews::new(&own);
        assert_eq!(p.publish_base, "rtsp://127.0.0.1:8964");
        let e = p.endpoint("abc");
        assert_eq!(e.path, "mxl-audio-player/abc");
        assert_eq!(e.whep_url, None);
        assert_eq!(e.whep_port, Some(8609));
        let shared = Config::from_lookup(|n| match n {
            "PREVIEW_PUBLISH_URL" => Some("rtsp://127.0.0.1:8554/".into()),
            "PREVIEW_WHEP_URL" => Some("http://studio.example:8889".into()),
            "PREVIEW_PATH_PREFIX" => Some("stack/audio-player".into()),
            _ => None,
        })
        .unwrap();
        let p = Previews::new(&shared);
        assert_eq!(p.publish_base, "rtsp://127.0.0.1:8554");
        let e = p.endpoint("abc");
        assert_eq!(
            e.whep_url.as_deref(),
            Some("http://studio.example:8889/stack/audio-player/abc/whep")
        );
    }

    /// A small RTSP server that accepts a publisher and collects its RTP packets.
    fn fake_mediamtx() -> (u16, std::thread::JoinHandle<Vec<Vec<u8>>>) {
        let listener = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            let (mut s, _) = listener.accept().unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let mut packets = Vec::new();
            let mut buf = Vec::new();
            let mut recording = false;
            let mut chunk = [0u8; 4096];
            loop {
                let n = match s.read(&mut chunk) {
                    Ok(0) | Err(_) => break,
                    Ok(n) => n,
                };
                buf.extend_from_slice(&chunk[..n]);
                loop {
                    if recording {
                        if buf.len() >= 4 && buf[0] == b'$' {
                            let len = u16::from_be_bytes([buf[2], buf[3]]) as usize;
                            if buf.len() < 4 + len {
                                break;
                            }
                            packets.push(buf[4..4 + len].to_vec());
                            buf.drain(..4 + len);
                            continue;
                        }
                        break;
                    }
                    let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") else {
                        break;
                    };
                    let head = String::from_utf8_lossy(&buf[..end]).to_string();
                    let length: usize = head
                        .lines()
                        .find_map(|l| l.strip_prefix("Content-Length: "))
                        .and_then(|v| v.trim().parse().ok())
                        .unwrap_or(0);
                    if buf.len() < end + 4 + length {
                        break;
                    }
                    buf.drain(..end + 4 + length);
                    let method = head.split(' ').next().unwrap_or("");
                    let cseq = head
                        .lines()
                        .find_map(|l| l.strip_prefix("CSeq: "))
                        .unwrap_or("0");
                    let extra = if method == "SETUP" {
                        "Session: abc123\r\n"
                    } else {
                        ""
                    };
                    let reply = format!("RTSP/1.0 200 OK\r\nCSeq: {cseq}\r\n{extra}\r\n");
                    s.write_all(reply.as_bytes()).unwrap();
                    if method == "RECORD" {
                        recording = true;
                    }
                }
            }
            packets
        });
        (port, handle)
    }

    fn previews_for(port: u16, max: usize) -> Previews {
        let cfg = Config::from_lookup(|n| match n {
            "MEDIAMTX_RTSP_PORT" => Some(port.to_string()),
            "MAX_PREVIEW_STREAMS" => Some(max.to_string()),
            _ => None,
        })
        .unwrap();
        Previews::new(&cfg)
    }

    #[test]
    fn a_stream_is_published_as_opus_in_real_time_and_finishes() {
        let (port, server) = fake_mediamtx();
        let previews = previews_for(port, 4);
        // 0.3 s of a 1 kHz tone at -6 dB.
        let tone = clip(1, 14_400, |i, _| {
            0.5 * (2.0 * std::f32::consts::PI * 1000.0 * i as f32 / 48_000.0).sin()
        });
        let started = Instant::now();
        let end = previews.start("tester", spec(tone)).unwrap();
        assert_eq!(end.path, "mxl-audio-player/tester");
        let until = Instant::now() + Duration::from_secs(5);
        while previews.status("tester").unwrap().state != "finished" {
            assert!(Instant::now() < until, "did not finish");
            std::thread::sleep(Duration::from_millis(20));
        }
        // 30 audio frames and 5 of tail, 10 ms each: at least ~0.3 s real time.
        assert!(started.elapsed() >= Duration::from_millis(300));
        previews.stop_all();
        drop(previews);
        let packets = server.join().unwrap();
        assert!(packets.len() >= 35, "{} packets", packets.len());
        let mut decoder = opus::Decoder::new(48_000, opus::Channels::Stereo).unwrap();
        let mut peak = 0.0f32;
        let mut out = vec![0.0f32; FRAME * 2];
        for p in &packets {
            assert_eq!(p[0], 0x80, "RTP version 2");
            let n = decoder.decode_float(&p[12..], &mut out, false).unwrap();
            assert_eq!(n, FRAME);
            peak = peak.max(out.iter().fold(0.0, |m, v| m.max(v.abs())));
        }
        assert!(peak > 0.3 && peak < 0.7, "decoded peak {peak}");
    }

    #[test]
    fn pause_seek_limit_and_stop() {
        let (port, _server) = fake_mediamtx();
        let previews = previews_for(port, 1);
        let long = clip(1, 48_000 * 20, |_, _| 0.1);
        previews.start("a", spec(long.clone())).unwrap();
        // a second session is over the limit, the same session restarts
        assert!(matches!(
            previews.start("b", spec(long.clone())),
            Err(Error::Conflict(_))
        ));
        std::thread::sleep(Duration::from_millis(150));
        let st = previews.status("a").unwrap();
        assert_eq!(st.state, "playing");
        assert!(st.position > 0);
        previews.set_paused("a", true).unwrap();
        std::thread::sleep(Duration::from_millis(60));
        let held = previews.status("a").unwrap().position;
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(previews.status("a").unwrap().position, held);
        previews.seek("a", 480_000).unwrap();
        std::thread::sleep(Duration::from_millis(60));
        assert!(previews.status("a").unwrap().position >= 480_000);
        assert!(previews.status("a").unwrap().paused);
        previews.stop("a").unwrap();
        assert!(matches!(previews.status("a"), Err(Error::NotFound(_))));
        assert!(matches!(
            previews.start("BAD ID", spec(long.clone())),
            Err(Error::Invalid(_))
        ));
        let mut empty = spec(long);
        empty.out_frame = 0;
        assert!(matches!(previews.start("c", empty), Err(Error::Invalid(_))));
        previews.stop_all();
    }

    #[test]
    fn an_unreachable_mediamtx_fails_the_stream_without_a_crash() {
        let free = TcpListener::bind(("127.0.0.1", 0)).unwrap();
        let port = free.local_addr().unwrap().port();
        drop(free);
        let previews = previews_for(port, 4);
        previews
            .start("x", spec(clip(1, 48_000, |_, _| 0.1)))
            .unwrap();
        let until = Instant::now() + Duration::from_secs(5);
        loop {
            let st = previews.status("x").unwrap();
            if st.state == "failed" {
                assert!(st.error.contains("cannot publish"), "{}", st.error);
                break;
            }
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(20));
        }
        assert_eq!(previews.count(), 0);
    }
}
