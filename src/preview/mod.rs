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
    /// Listen to the sum of some channels (bit 0: the first one) on both ears instead of the downmix.
    pub only: Option<u64>,
    /// Start this many frames after `in_frame`.
    pub offset: usize,
    /// Play this part of the range in a circle (see `PreviewSpec::set_loop`).
    pub lp: Option<Loop>,
}

/// A part of the played range that repeats, in frames into the range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Loop {
    from: usize,
    to: usize,
    /// Length of the crossfade at the jump (0: the end runs into the start by itself).
    fade: usize,
}

/// What of a running preview can change without a new stream (the editor moves its handles).
#[derive(Clone)]
pub struct Range {
    pub in_frame: usize,
    pub out_frame: usize,
    pub fade_in: u32,
    pub fade_out: u32,
    pub curve: Curve,
    pub env: Vec<(u32, f32)>,
    /// The part that repeats, in frames of the file.
    pub lp: Option<(usize, usize)>,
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

    /// Repeat the file frames `from..to`; they must lie inside the played range.
    pub fn set_loop(&mut self, part: Option<(usize, usize)>) -> Result<(), Error> {
        self.lp = None;
        let Some((from, to)) = part else {
            return Ok(());
        };
        if from >= to || from < self.in_frame || to > self.out_frame {
            return Err(Error::Invalid(format!(
                "loop {from}..{to} does not lie in the range {}..{}",
                self.in_frame, self.out_frame
            )));
        }
        let (from, to) = (from - self.in_frame, to - self.in_frame);
        let value = |off: usize, right: bool| {
            let (l, r) = self.stereo(self.in_frame + off);
            (if right { r } else { l }) * self.gain_at(1.0, off)
        };
        let join = |right| crate::engine::loop_join(to - from, |i| value(from + i, right));
        let fade = join(false).max(join(true));
        self.lp = Some(Loop { from, to, fade });
        Ok(())
    }

    /// The stereo frame (interleaved L R) that starts `pos` frames into the range.
    /// Beyond the range it is silent.
    pub fn render(&self, pos: usize, out: &mut [f32; FRAME * 2]) {
        self.render_ramp(pos, (self.gain, self.gain), out);
    }

    /// One frame of the file on two ears.
    fn stereo(&self, frame: usize) -> (f32, f32) {
        const C: f32 = std::f32::consts::FRAC_1_SQRT_2;
        let ch = self.clip.channels;
        let s = &self.clip.data[frame * ch..(frame + 1) * ch];
        if let Some(only) = self.only {
            let (mut sum, mut n) = (0.0, 0.0f32);
            for (c, x) in s.iter().enumerate() {
                if only >> c & 1 == 1 {
                    sum += x;
                    n += 1.0;
                }
            }
            // several channels add up as power, so that the sum is about as loud as each of them
            let x = sum / n.max(1.0).sqrt();
            return (x, x);
        }
        // Downmix to stereo: ITU-style, the LFE channel is left out.
        match ch {
            1 => (s[0], s[0]),
            6 => (s[0] + C * s[2] + C * s[4], s[1] + C * s[2] + C * s[5]),
            8 => (
                s[0] + C * s[2] + C * s[4] + C * s[6],
                s[1] + C * s[2] + C * s[5] + C * s[7],
            ),
            _ => (s[0], s[1]),
        }
    }

    /// Like `render`, the level moves linearly from `level.0` to `level.1` over the frame
    /// (live level change without a step). Returns the position after the frame. With a loop the
    /// position stays inside it; the last frames before the jump fade over into what leads to the
    /// start of the loop, so the length of the loop is exact and its first sound stays untouched.
    pub fn render_ramp(
        &self,
        mut pos: usize,
        level: (f32, f32),
        out: &mut [f32; FRAME * 2],
    ) -> usize {
        for k in 0..FRAME {
            if let Some(p) = self.lp.filter(|p| !(p.from..p.to).contains(&pos)) {
                pos = p.from;
            }
            let (mut l, mut r) = (0.0, 0.0);
            if pos < self.len() {
                let lv = level.0 + (level.1 - level.0) * (k as f32 / FRAME as f32);
                (l, r) = self.stereo(self.in_frame + pos);
                let g = self.gain_at(lv, pos);
                (l, r) = (l * g, r * g);
                if let Some(p) = self.lp.filter(|p| p.to - pos <= p.fade) {
                    let left = p.to - pos;
                    let w = (p.fade - left + 1) as f32 / p.fade as f32;
                    let lead = crate::engine::loop_lead(self.in_frame + p.from, left);
                    let (nl, nr) = self.stereo(lead);
                    let g = self.gain_at(lv, p.from) * w;
                    (l, r) = (l * (1.0 - w) + nl * g, r * (1.0 - w) + nr * g);
                }
            }
            out[2 * k] = l.clamp(-1.0, 1.0);
            out[2 * k + 1] = r.clamp(-1.0, 1.0);
            pos += 1;
        }
        pos
    }

    /// Position in this spec of the place `pos` of `old` (the same place in the file, or the start
    /// when that is in front of the range).
    fn place_of(&self, old: &PreviewSpec, pos: usize) -> usize {
        (old.in_frame + pos).saturating_sub(self.in_frame)
    }
}

/// The first 2 ms of `frame` fade over from `old`.
fn blend(old: &[f32; FRAME * 2], frame: &mut [f32; FRAME * 2]) {
    const N: usize = crate::engine::LOOP_FADE;
    for k in 0..N {
        let w = (k + 1) as f32 / N as f32;
        for i in [2 * k, 2 * k + 1] {
            frame[i] = old[i] * (1.0 - w) + frame[i] * w;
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
    /// The same place as a frame of the file (it stays right while the range changes).
    frame: AtomicU64,
    /// What plays (none for the live monitor); `changed` tells the thread to take it over.
    spec: Mutex<Option<PreviewSpec>>,
    changed: AtomicBool,
    /// Level of the layer (f32 bits, linear): the editor changes it while the preview plays.
    gain: AtomicU32,
    /// Largest sample (f32 bits) sent since the status was last read.
    peak: AtomicU32,
    state: AtomicU8,
    length: AtomicU64,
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
    /// The position as a frame of the file.
    pub frame: u64,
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
            frame: AtomicU64::new(match &source {
                Source::File(s) => s.in_frame as u64 + offset,
                Source::Live(_) => 0,
            }),
            spec: Mutex::new(match &source {
                Source::File(s) => Some(s.clone()),
                Source::Live(_) => None,
            }),
            changed: AtomicBool::new(false),
            gain: AtomicU32::new(
                match &source {
                    Source::File(s) => s.gain,
                    Source::Live(_) => 1.0,
                }
                .to_bits(),
            ),
            peak: AtomicU32::new(0),
            state: AtomicU8::new(CONNECTING),
            length: AtomicU64::new(length),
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

    /// Length of the file a preview plays.
    pub fn file_frames(&self, id: &str) -> Result<usize, Error> {
        let c = self.get(id)?;
        let spec = c.spec.lock().unwrap_or_else(|e| e.into_inner());
        spec.as_ref()
            .map(|s| s.clip.frames)
            .ok_or_else(|| Error::Conflict("this is not a file preview".into()))
    }

    /// Change the range, the fades, the level curve and the loop of a running preview. It plays on
    /// from the same place of the file; outside a loop it jumps to the start of the loop.
    pub fn set_range(&self, id: &str, r: Range) -> Result<(), Error> {
        let c = self.get(id)?;
        let mut held = c.spec.lock().unwrap_or_else(|e| e.into_inner());
        let Some(now) = held.as_ref() else {
            return Err(Error::Conflict("this is not a file preview".into()));
        };
        if r.in_frame >= r.out_frame || r.out_frame > now.clip.frames {
            return Err(Error::Invalid(format!(
                "range {}..{} does not fit {} frames",
                r.in_frame, r.out_frame, now.clip.frames
            )));
        }
        let mut spec = PreviewSpec {
            clip: now.clip.clone(),
            in_frame: r.in_frame,
            out_frame: r.out_frame,
            fade_in: r.fade_in,
            fade_out: r.fade_out,
            curve: r.curve,
            env: r.env,
            lp: None,
            ..*now
        };
        spec.set_loop(r.lp)?;
        c.touch();
        c.length.store(spec.len() as u64, Ordering::Relaxed);
        *held = Some(spec);
        c.changed.store(true, Ordering::Release);
        Ok(())
    }

    /// Listen to other channels of the file (`None`: the downmix); it plays on from the same place.
    pub fn set_channels(&self, id: &str, only: Option<u64>) -> Result<(), Error> {
        let c = self.get(id)?;
        let mut held = c.spec.lock().unwrap_or_else(|e| e.into_inner());
        let Some(spec) = held.as_mut() else {
            return Err(Error::Conflict("this is not a file preview".into()));
        };
        c.touch();
        spec.only = only;
        c.changed.store(true, Ordering::Release);
        Ok(())
    }

    /// Channels of the file a preview plays.
    pub fn file_channels(&self, id: &str) -> Result<usize, Error> {
        let c = self.get(id)?;
        let spec = c.spec.lock().unwrap_or_else(|e| e.into_inner());
        spec.as_ref()
            .map(|s| s.clip.channels)
            .ok_or_else(|| Error::Conflict("this is not a file preview".into()))
    }

    pub fn seek(&self, id: &str, position: u64) -> Result<(), Error> {
        let c = self.get(id)?;
        c.touch();
        c.seek.store(
            position.min(c.length.load(Ordering::Relaxed)) as i64,
            Ordering::Relaxed,
        );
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
        frame: c.frame.load(Ordering::Relaxed),
        length: c.length.load(Ordering::Relaxed),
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

    let (mut spec, feed) = match source {
        Source::File(s) => (Some(s), None),
        Source::Live(f) => (None, Some(f)),
    };
    let mut pos = spec.as_ref().map_or(0, |s| s.offset);
    let mut frame = Box::new([0.0f32; FRAME * 2]);
    let mut before = Box::new([0.0f32; FRAME * 2]);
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
        // the editor moved its handles: go on at the same place of the file with the new range
        let mut old = None;
        if ctl.changed.swap(false, Ordering::Acquire) {
            let new = ctl.spec.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let (Some(new), Some(was)) = (new, spec.take()) {
                let from = pos;
                pos = new.place_of(&was, pos);
                spec = Some(new);
                if !ctl.paused.load(Ordering::Relaxed) {
                    was.render_ramp(from, (level, level), &mut before);
                    old = Some(&before);
                }
            }
        }
        if let Some(feed) = &feed {
            feed.pop(&mut frame[..]);
        } else if let Some(spec) = &spec {
            if ctl.paused.load(Ordering::Relaxed) {
                frame.fill(0.0);
            } else if pos < spec.len() || spec.lp.is_some() || old.is_some() {
                // 10 ms: the level follows the field within one frame
                let to = f32::from_bits(ctl.gain.load(Ordering::Relaxed));
                pos = spec.render_ramp(pos, (level, to), &mut frame);
                level = to;
                if let Some(old) = old {
                    blend(old, &mut frame);
                }
            } else if tail > 0 {
                frame.fill(0.0);
                tail -= 1;
            } else {
                ctl.state.store(FINISHED, Ordering::Relaxed);
                break;
            }
        }
        if let Some(spec) = &spec {
            let at = pos.min(spec.len());
            ctl.pos.store(at as u64, Ordering::Relaxed);
            ctl.frame
                .store((spec.in_frame + at) as u64, Ordering::Relaxed);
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
            only: None,
            offset: 0,
            lp: None,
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
        s.only = Some(1 << 3);
        assert_eq!(&frame(&s, 0)[..2], &[0.9, 0.9]);
        // the sum of several channels, mono on both ears
        s.only = Some(0b11);
        let f = frame(&s, 0);
        assert!((f[0] - 0.3 / 2f32.sqrt()).abs() < 1e-6 && f[0] == f[1]);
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

    /// Play `n` frames of 10 ms, left ear only.
    fn play(s: &PreviewSpec, mut pos: usize, n: usize) -> (Vec<f32>, usize) {
        let mut out = Vec::new();
        let mut f = Box::new([0.0; FRAME * 2]);
        for _ in 0..n {
            pos = s.render_ramp(pos, (1.0, 1.0), &mut f);
            out.extend(f.iter().step_by(2));
        }
        (out, pos)
    }

    fn biggest_step(v: &[f32]) -> f32 {
        v.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
    }

    #[test]
    fn a_loop_repeats_its_part_sample_exact() {
        // a click every time frame 1000 comes round; 700 frames are no multiple of the 480 of a packet
        let mut s = spec(clip(1, 5000, |i, _| if i == 1000 { 0.9 } else { 0.0 }));
        s.set_loop(Some((900, 1600))).unwrap();
        let (v, pos) = play(&s, 0, 6);
        let hits: Vec<usize> = (0..v.len()).filter(|&i| v[i] > 0.5).collect();
        assert_eq!(hits, vec![100, 800, 1500, 2200], "a start outside jumps in");
        assert_eq!(pos, 900 + 2880 % 700);
    }

    #[test]
    fn the_jump_of_a_loop_is_crossfaded_only_when_it_would_click() {
        let sine = |hz: f32| {
            move |i: usize, _: usize| 0.8 * (std::f32::consts::TAU * hz * i as f32 / 48_000.0).sin()
        };
        // 480 frames are 10 periods of 1 kHz: the end runs into the start, nothing is changed
        let mut s = spec(clip(1, 48_000, sine(1000.0)));
        s.set_loop(Some((4800, 5280))).unwrap();
        assert_eq!(s.lp.unwrap().fade, 0);
        let (v, _) = play(&s, 4800, 3);
        assert_eq!(v[..480], v[480..960]);
        // a quarter period too long: without the fade the step is 0.8
        for from in [4800, 0, 50] {
            s.set_loop(Some((from, from + 492))).unwrap();
            assert_eq!(s.lp.unwrap().fade, crate::engine::LOOP_FADE);
            let (v, _) = play(&s, from, 5);
            let natural = 0.8 * std::f32::consts::TAU * 1000.0 / 48_000.0;
            assert!(biggest_step(&v) < 1.5 * natural, "{}", biggest_step(&v));
            assert_eq!(v[..300], v[492..792], "the start of the loop is untouched");
        }
        // shorter than two fades: no overlap
        s.set_loop(Some((12, 13))).unwrap();
        play(&s, 12, 1);
        s.set_loop(Some((12, 72))).unwrap();
        assert_eq!(s.lp.unwrap().fade, 30);
        play(&s, 12, 1);
    }

    #[test]
    fn a_loop_keeps_the_fades_of_the_range_and_must_lie_in_it() {
        let mut s = spec(clip(1, 5000, |_, _| 0.5));
        s.in_frame = 1000;
        s.out_frame = 3000;
        s.fade_in = 1000;
        s.set_loop(Some((1500, 2500))).unwrap();
        let (v, _) = play(&s, 0, 1);
        assert!((v[0] - 0.25).abs() < 0.01, "in the middle of the fade-in");
        for bad in [(999, 2000), (2000, 3001), (2000, 2000), (2500, 2000)] {
            assert!(s.set_loop(Some(bad)).is_err());
        }
        assert_eq!(s.lp, None);
    }

    #[test]
    fn a_running_preview_takes_a_new_range_and_loop() {
        let (port, _server) = fake_mediamtx();
        let previews = previews_for(port, 4);
        let long = clip(1, 48_000 * 20, |_, _| 0.1);
        previews.start("a", spec(long)).unwrap();
        let range = |a, z, lp| Range {
            in_frame: a,
            out_frame: z,
            fade_in: 0,
            fade_out: 0,
            curve: Curve::Linear,
            env: Vec::new(),
            lp,
        };
        let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
        previews
            .set_range("a", range(96_000, 480_000, Some((144_000, 148_800))))
            .unwrap();
        wait(400); // the loop is 100 ms long: it plays on and never leaves its part
        for _ in 0..10 {
            let st = previews.status("a").unwrap();
            assert_eq!((st.state, st.length), ("playing", 384_000));
            assert!((144_000..=148_800).contains(&st.frame), "{}", st.frame);
            assert_eq!(st.position + 96_000, st.frame);
            wait(15);
        }
        assert!(matches!(
            previews.set_range("a", range(0, 48_000 * 21, None)),
            Err(Error::Invalid(_))
        ));
        // loop off: it plays on to the (now near) end of the range and finishes
        previews.set_range("a", range(0, 150_000, None)).unwrap();
        wait(600);
        assert_eq!(previews.status("a").unwrap().state, "finished");
        previews.stop_all();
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
