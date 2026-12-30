//! The control side of the player: players with cue lists, the mode, the outputs
//! and the transport. The REST and WebSocket API (`api.rs`) is a thin layer over
//! this. Everything that plays goes to the engine as a command; the engine
//! reports positions back through `Shared`.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use crate::engine::{Command, Engine, PlayOpts, TcLink, MAX_TC};
use crate::ltc::{Fps, Tc};
use crate::model::{Clip, Cue, LayerSpec};
use crate::outputs::{valid_key, ApplyReport, OutputDef};

/// Fade of a Panic: short, but without a click.
pub const PANIC_FADE_SAMPLES: u32 = 4_800;
/// Fade of a normal Stop.
pub const STOP_FADE_SAMPLES: u32 = 480;
/// A command needs one block until the engine reports it; until then the
/// intended state counts.
/// Fade of the cues that a solo cue stops (50 ms).
const SOLO_FADE_SAMPLES: u32 = 2400;
const SETTLE: Duration = Duration::from_millis(250);
pub const MAX_PLAYERS: usize = 64;
/// Longest name of a new or renamed player (characters). Older, longer names stay as they are.
pub const MAX_PLAYER_NAME: usize = 24;

/// A new or renamed player name: at most `MAX_PLAYER_NAME` characters.
pub fn check_player_name(name: &str) -> Result<(), Error> {
    if name.chars().count() > MAX_PLAYER_NAME {
        return Err(Error::Invalid(format!(
            "player name: at most {MAX_PLAYER_NAME} characters"
        )));
    }
    Ok(())
}
pub const MAX_CUES: usize = 1000;

/// A control error with the HTTP status it maps to.
#[derive(Debug, PartialEq, Eq)]
pub enum Error {
    NotFound(String),
    /// Wrong state, for example editing in show mode.
    Conflict(String),
    Invalid(String),
    Engine(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::NotFound(m) | Self::Conflict(m) | Self::Invalid(m) | Self::Engine(m)) = self;
        f.write_str(m)
    }
}

impl std::error::Error for Error {}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Edit,
    Show,
}

/// The outputs of the platform side. The real one publishes MXL flows and NMOS
/// senders; the tests use a fake.
pub trait OutputBackend: Send {
    fn defs(&self) -> Vec<OutputDef>;
    fn slot(&self, key: &str) -> Option<usize>;
    fn apply(&mut self, engine: &mut Engine, wanted: &[OutputDef]) -> Result<ApplyReport, String>;
    fn release_all(&mut self, engine: &mut Engine);
}

/// Decoded clips by library file name. Loading happens before the session lock
/// is taken, so a Panic never waits for a disk.
pub struct ClipCache {
    dir: PathBuf,
    clips: Mutex<HashMap<String, Arc<Clip>>>,
    limits: Mutex<crate::preload::Limits>,
    /// Peak and loudness of files that were measured, so nobody measures them twice.
    measured: Mutex<HashMap<String, (FileStamp, crate::analysis::Stats)>>,
    /// The last channel scans (small waveforms and levels), newest at the end.
    scans: Mutex<Vec<(String, FileStamp, Arc<crate::channels::Report>)>>,
    decoding: Mutex<Decoding>,
    decoded: Condvar,
}

/// Channel scans that are remembered.
const SCANS: usize = 16;

/// Size and time of a file: another file of the same name has another stamp.
type FileStamp = (u64, Option<std::time::SystemTime>);

/// The files being decoded now: a second request for the same file waits for the first one
/// instead of decoding it again, and the memory of the running ones counts as used.
#[derive(Default)]
struct Decoding {
    names: HashSet<String>,
    bytes: u64,
}

/// Takes a file off the `Decoding` list, also when the decoder panics.
struct DecodeGuard<'a> {
    cache: &'a ClipCache,
    name: &'a str,
    bytes: u64,
}

impl Drop for DecodeGuard<'_> {
    fn drop(&mut self) {
        let mut d = self
            .cache
            .decoding
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        d.names.remove(self.name);
        d.bytes -= self.bytes;
        self.cache.decoded.notify_all();
    }
}

/// Memory that decoding always leaves free for the rest of the process.
const HARD_MARGIN: u64 = 64 * 1024 * 1024;

impl ClipCache {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            clips: Mutex::new(HashMap::new()),
            limits: Mutex::new(crate::preload::Limits::NONE),
            measured: Mutex::default(),
            scans: Mutex::default(),
            decoding: Mutex::default(),
            decoded: Condvar::new(),
        }
    }

    /// Set the memory budget the preload check uses.
    pub fn with_limits(self, limits: crate::preload::Limits) -> Self {
        self.set_limits(limits);
        self
    }

    pub fn set_limits(&self, limits: crate::preload::Limits) {
        *self.limits.lock().unwrap_or_else(|e| e.into_inner()) = limits;
    }

    pub fn limits(&self) -> crate::preload::Limits {
        *self.limits.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// RAM held by the decoded clips.
    pub fn loaded_bytes(&self) -> u64 {
        self.clips
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .map(|c| crate::preload::decoded_bytes(c.frames as u64, c.channels))
            .sum()
    }

    /// A file name inside the library: relative, no `..`.
    pub fn check_name(name: &str) -> Result<(), Error> {
        let path = Path::new(name);
        let ok = !name.is_empty()
            && path.is_relative()
            && path.components().all(|c| matches!(c, Component::Normal(_)));
        if ok {
            Ok(())
        } else {
            Err(Error::Invalid(format!("file name {name:?} is not allowed")))
        }
    }

    /// Decode `name` unless it is cached. A file that does not fit in memory is refused: the
    /// container would be killed, and with it everything that plays.
    pub fn load(&self, name: &str) -> Result<Arc<Clip>, Error> {
        // the reserve of the preload check, but in a small container at most a quarter
        self.load_leaving(name, |l, limit| l.reserve.min(limit / 4))
    }

    /// Like `load` for files that the preload check has already counted: only what would almost
    /// surely end in a kill is refused.
    pub fn load_checked(&self, name: &str) -> Result<Arc<Clip>, Error> {
        self.load_leaving(name, |_, _| 0)
    }

    fn load_leaving(
        &self,
        name: &str,
        reserve: impl Fn(crate::preload::Limits, u64) -> u64,
    ) -> Result<Arc<Clip>, Error> {
        use crate::preload::decoded_bytes;
        Self::check_name(name)?;
        if let Some(c) = self.get(name) {
            return Ok(c);
        }
        let path = self.dir.join(name);
        let info =
            crate::decode::info(&path).map_err(|e| Error::Invalid(format!("{name}: {e}")))?;
        let size = decoded_bytes(info.frames_48k(), info.channels);
        // the conversion to 48 kHz needs the original samples beside the result
        let peak = if info.sample_rate == crate::resample::TARGET {
            size
        } else {
            size.saturating_add(decoded_bytes(info.frames, info.channels))
        };
        let _guard = {
            let mut d = self.decoding.lock().unwrap_or_else(|e| e.into_inner());
            while d.names.contains(name) {
                d = self.decoded.wait(d).unwrap_or_else(|e| e.into_inner());
            }
            if let Some(c) = self.get(name) {
                return Ok(c);
            }
            let limits = self.limits();
            if let Some(limit) = limits.limit {
                let used = self.loaded_bytes().saturating_add(d.bytes);
                let keeps = limit.saturating_sub(reserve(limits, limit));
                let most = limit.saturating_sub(HARD_MARGIN.min(limit / 8));
                if used.saturating_add(size) > keeps || used.saturating_add(peak) > most {
                    let mb = |b: u64| b.div_ceil(1024 * 1024);
                    return Err(Error::Conflict(format!(
                        "not enough memory for {name}: it needs {} MB, other files use {} MB, the limit is {} MB",
                        mb(peak),
                        mb(used),
                        mb(limit)
                    )));
                }
            }
            d.names.insert(name.to_string());
            d.bytes += peak;
            DecodeGuard {
                cache: self,
                name,
                bytes: peak,
            }
        };
        let clip = Clip::from_file(&path).map_err(|e| Error::Invalid(format!("{name}: {e}")))?;
        let clip = Arc::new(clip);
        self.clips
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(name.to_string(), clip.clone());
        Ok(clip)
    }

    /// The library directory.
    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn get(&self, name: &str) -> Option<Arc<Clip>> {
        self.clips
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(name)
            .cloned()
    }

    fn stamp(&self, name: &str) -> Option<FileStamp> {
        let m = std::fs::metadata(self.dir.join(name)).ok()?;
        Some((m.len(), m.modified().ok()))
    }

    /// Peak and loudness of a file: measured with `f` once, remembered until the file changes.
    pub fn measure<E>(
        &self,
        name: &str,
        f: impl FnOnce() -> Result<crate::analysis::Stats, E>,
    ) -> Result<crate::analysis::Stats, E> {
        let stamp = self.stamp(name);
        {
            let m = self.measured.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((s, stats)) = m.get(name) {
                if Some(*s) == stamp {
                    return Ok(*stats);
                }
            }
        }
        let stats = f()?;
        if let Some(s) = stamp {
            self.measured
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(name.to_string(), (s, stats));
        }
        Ok(stats)
    }

    /// The channel scan of a file when it is remembered and the file is still the same.
    pub fn scan(&self, name: &str) -> Option<Arc<crate::channels::Report>> {
        let stamp = self.stamp(name)?;
        let s = self.scans.lock().unwrap_or_else(|e| e.into_inner());
        s.iter()
            .find(|(n, at, _)| n == name && *at == stamp)
            .map(|(_, _, r)| r.clone())
    }

    /// The channel scan of a file, made with `f` when it is not remembered. The last few are kept.
    pub fn scan_with<E>(
        &self,
        name: &str,
        f: impl FnOnce() -> Result<crate::channels::Report, E>,
    ) -> Result<Arc<crate::channels::Report>, E> {
        if let Some(r) = self.scan(name) {
            return Ok(r);
        }
        let stamp = self.stamp(name);
        let r = Arc::new(f()?);
        if let Some(at) = stamp {
            let mut s = self.scans.lock().unwrap_or_else(|e| e.into_inner());
            s.retain(|(n, _, _)| n != name);
            if s.len() >= SCANS {
                s.remove(0);
            }
            s.push((name.to_string(), at, r.clone()));
        }
        Ok(r)
    }

    /// Forget one clip (the file changes or goes).
    pub fn forget(&self, name: &str) {
        self.clips
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(name);
    }

    /// Forget clips nobody uses (`keep` lists the names in use).
    pub fn retain(&self, keep: &[String]) {
        self.clips
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .retain(|k, _| keep.contains(k));
    }
}

/// Whether the layers of a player may be placed between the speaker pairs of their output.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PanMode {
    /// Layers sit on their channels one to one.
    #[default]
    Off,
    /// One fixed position per layer.
    Static,
    /// The position moves over the clip along key points.
    Timed,
}

/// A key point of the surround panner of a layer (the values of the mixer's surround panner):
/// `frame` into the played range; `azimuth_deg` -180..180 (C = 0, L = -30, clockwise towards R);
/// `elevation_deg` 0..90 (only outputs with height speakers); `spread_pct`, `divergence_pct`
/// 0..100; `lfe_db` -100 (off) to +10; `lfe_only` sends the layer to the LFE only.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PanKey {
    #[serde(default)]
    pub frame: u32,
    #[serde(default)]
    pub azimuth_deg: f32,
    #[serde(default)]
    pub elevation_deg: f32,
    #[serde(default)]
    pub spread_pct: f32,
    #[serde(default)]
    pub divergence_pct: f32,
    #[serde(default = "lfe_off")]
    pub lfe_db: f32,
    #[serde(default)]
    pub lfe_only: bool,
}

fn lfe_off() -> f32 {
    -100.0
}

pub const MAX_PAN_KEYS: usize = 64;

/// At most this many points in the gain envelope of a layer.
pub const MAX_ENV_KEYS: usize = 64;

/// Lowest gain of an envelope point; this value and below is silence.
pub const ENV_MIN_DB: f32 = -100.0;

/// The longest start offset of a layer.
pub const MAX_LAYER_OFFSET_MS: u32 = 3_600_000;
/// Highest gain of an envelope point.
pub const ENV_MAX_DB: f32 = 12.0;

/// A point of the pan curve of a layer on a stereo output: `frame` counts in the played range,
/// `pos` is -1 (left) to 1 (right), 0 the middle.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct BalKey {
    pub frame: u32,
    pub pos: f32,
}

/// A point of the gain envelope of a layer: `frame` counts in the played range, `db` is the
/// gain there. Between two points the gain moves in a straight line (in dB); before the first
/// and after the last point it keeps the value of that point.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct EnvKey {
    pub frame: u32,
    pub db: f32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct LayerDef {
    /// File in the library.
    pub file: String,
    /// Name of the layer, only for the display (the group of the file's channel layout it was made from).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub name: String,
    /// Key of the output.
    pub output: String,
    #[serde(default = "one")]
    pub gain: f32,
    #[serde(default)]
    pub mute: bool,
    /// Played range in frames (non-destructive); the whole file by default.
    #[serde(default)]
    pub in_frame: Option<usize>,
    #[serde(default)]
    pub out_frame: Option<usize>,
    /// Fades at the ends of the played range.
    #[serde(default)]
    pub fade_in_ms: u32,
    #[serde(default)]
    pub fade_out_ms: u32,
    #[serde(default)]
    pub curve: crate::model::Curve,
    /// Channels of the file the layer plays, counted from 0, in this order (for example
    /// `[6, 7]` the seventh and eighth of a polyphonic file; `[0, 0]` a mono channel on
    /// both sides). Default: all channels.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channels: Option<Vec<u8>>,
    /// Position between the front and back pairs of the output (needs a player with
    /// panning, a mono or stereo layer and an output with 4, 6, 8 or 12 channels).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pan: Option<Vec<PanKey>>,
    /// Gain over time (see `EnvKey`), on top of `gain` and the fades. Empty: none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub env: Vec<EnvKey>,
    /// The layer starts this long after the start of the cue (ms): silence in front of it.
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub offset_ms: u32,
    /// Pan curve for a mono or stereo layer on a stereo output (see `BalKey`). Empty: none.
    /// Not together with `pan` (the surround panner).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub balance: Vec<BalKey>,
    /// Routing matrix: which channel of the file goes to which channel of which output of the
    /// player, with what level (sparse: only the cells that sound). A layer can feed several
    /// outputs this way. Not together with `channels`, `pan` or `balance`. `output` stays the
    /// layer's main output (a routed one is best).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routing: Option<Vec<RouteCell>>,
}

/// One cell of a routing matrix: file channel `file_ch` (from 0) to channel `out_ch` (from 0) of
/// the output `output`, `gain_db` dB (−120 and below: off).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RouteCell {
    pub file_ch: u8,
    pub output: String,
    pub out_ch: u8,
    #[serde(default)]
    pub gain_db: f32,
}

/// Most cells of the routing matrix of one layer.
pub const MAX_ROUTE_CELLS: usize = 4096;
/// Range of a routing cell in dB (the lower end is «off»).
pub const ROUTE_MIN_DB: f32 = -120.0;
pub const ROUTE_MAX_DB: f32 = 24.0;

impl LayerDef {
    /// Every output key the layer uses: its own output and those of its routing cells.
    pub fn output_keys(&self) -> impl Iterator<Item = &str> {
        std::iter::once(self.output.as_str())
            .chain(self.routing.iter().flatten().map(|c| c.output.as_str()))
    }

    /// The audible cells of a routing layer by output, in the order the outputs first appear.
    /// A routing layer always yields at least one group (an empty one: silence), so a cue keeps
    /// its length.
    pub fn route_groups(&self) -> Option<Vec<(&str, Vec<&RouteCell>)>> {
        let cells = self.routing.as_ref()?;
        let mut groups: Vec<(&str, Vec<&RouteCell>)> = Vec::new();
        for c in cells.iter().filter(|c| c.gain_db > ROUTE_MIN_DB) {
            match groups.iter_mut().find(|(k, _)| *k == c.output) {
                Some((_, v)) => v.push(c),
                None => groups.push((c.output.as_str(), vec![c])),
            }
        }
        if groups.is_empty() {
            groups.push((self.output.as_str(), Vec::new()));
        }
        Some(groups)
    }

    /// How many layers of the engine this layer becomes (one per output of a routing).
    pub fn engine_layers(&self) -> usize {
        self.route_groups().map_or(1, |g| g.len())
    }
}

fn one() -> f32 {
    1.0
}

/// What follows a cue of a cue-list player.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum After {
    /// Like the player: the next cue starts by itself when «Auto Continue» of the player is on,
    /// otherwise it waits for Go. Shows of older versions stored `stop` for this (it was the
    /// default then), so `stop` is read as `player`.
    #[default]
    #[serde(alias = "stop")]
    Player,
    /// A hold point: the next cue waits for Go, also when the player has Auto Continue on.
    Hold,
    /// The next cue starts together with this one (after the wait).
    Continue,
    /// The next cue starts when this one has ended (after the wait).
    Follow,
}

impl After {
    /// What this cue does with the player's «Auto Continue» taken into account.
    pub fn effective(self, auto_continue: bool) -> After {
        match self {
            After::Player if auto_continue => After::Follow,
            After::Player => After::Hold,
            other => other,
        }
    }
}

/// Longest wait before an automatic start.
pub const MAX_AFTER_WAIT_MS: u32 = 600_000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct CueDef {
    pub name: String,
    pub layers: Vec<LayerDef>,
    /// What follows this cue (cue-list players only).
    #[serde(default)]
    pub after: After,
    /// Wait in ms before the automatic start of the next cue.
    #[serde(default)]
    pub after_wait_ms: u32,
    /// The cue plays again and again until it is stopped.
    #[serde(default)]
    pub looping: bool,
    /// When this cue starts, the other running cues of the player stop (short fade).
    #[serde(default)]
    pub solo: bool,
    /// When this cue is stopped by hand (Stop, console, fader close), the standby moves on to the
    /// next cue (it does not start by itself). Cue-list players only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub stop_advance: bool,
    /// Timecode label (`HH:MM:SS:FF`) at which the timecode of the player starts when this cue
    /// (or tile) plays in follow mode. Empty: the start of the player's timecode.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tc_start: Option<String>,
    /// Where this cue starts while another cue of the player plays: at once (default), on the next beat
    /// or bar of the grid of that cue's file, or on its next marker. Cue-list players only; nothing
    /// to wait for (no running cue, no grid or marker, a looping cue): at once.
    #[serde(default, skip_serializing_if = "StartQuant::is_immediate")]
    pub start_quant: StartQuant,
    /// With a quantised start: what happens to the running cue at the place where this cue starts.
    /// It ends there (default, a hand-over: the next cue is for example the outro of the same music) or
    /// plays on.
    #[serde(default, skip_serializing_if = "HandOver::is_default")]
    pub handover: HandOver,
    /// How the running cue ends at the hand-over (only with `handover` ends).
    #[serde(default, skip_serializing_if = "HandFade::is_default")]
    pub handover_fade: HandFade,
}

/// What a quantised start does to the cue that runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HandOver {
    /// The running cue ends on the frame where this cue starts.
    #[default]
    Ends,
    /// The running cue plays on.
    Keeps,
}

impl HandOver {
    pub fn is_default(&self) -> bool {
        *self == Self::Ends
    }
}

/// The ramp at the end of the running cue in a hand-over, ending on the frame where the next cue starts.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HandFade {
    /// 2 ms, against a click.
    #[default]
    Micro,
    /// None: the last sound is the frame before.
    Hard,
    /// 20 ms.
    Short,
    /// The longest fade-out of the layers of the running cue (a cue without one ends hard).
    Cue,
}

impl HandFade {
    pub fn is_default(&self) -> bool {
        *self == Self::Micro
    }
}

/// Samples of the micro and the short hand-over fade.
pub const HANDOVER_MICRO: u32 = 96;
pub const HANDOVER_SHORT: u32 = 960;

/// When a cue starts relative to the cue that already plays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum StartQuant {
    #[default]
    Immediate,
    Beat,
    Bar,
    Marker,
}

impl StartQuant {
    pub fn is_immediate(&self) -> bool {
        *self == Self::Immediate
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Transport {
    Stopped,
    Playing,
    Paused,
}

/// How a player's timecode runs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TcMode {
    /// Runs from Start until Stop, independent of the cues.
    Free,
    /// Follows the cue that plays: start offset plus the position in the cue;
    /// pauses, seeks and ends with it (cue-list players).
    #[default]
    Follow,
}

/// What a panic does to the timecode of a player.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TcOnPanic {
    #[default]
    Stop,
    Run,
}

/// The timecode generator of a player and its LTC output.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TimecodeCfg {
    /// Engine generator number, unique among the players (0 to 63).
    pub generator: usize,
    /// Key of the mono output that carries the LTC (its `ltc` is this generator).
    pub output: String,
    #[serde(default)]
    pub fps: Fps,
    /// Label the timecode starts at, `HH:MM:SS:FF`.
    #[serde(default = "zero_tc")]
    pub start: String,
    #[serde(default)]
    pub mode: TcMode,
    #[serde(default)]
    pub on_panic: TcOnPanic,
    /// Follow mode: the timecode runs this long behind the cue (in ms). At the start of the cue
    /// it shows `start` minus the delay and reaches `start` after the delay (hours wrap at 24).
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub delay_ms: u32,
}

/// The longest delay of a timecode behind its cue.
pub const MAX_TC_DELAY_MS: u32 = 600_000;

fn is_zero_u32(n: &u32) -> bool {
    *n == 0
}

fn zero_tc() -> String {
    "00:00:00:00".into()
}

impl TimecodeCfg {
    /// Timecode position (samples) at the start of a cue: the start label, minus the delay.
    fn link_offset(&self, cue_start: Option<&str>) -> Result<u64, Error> {
        let start = self.start_pos_of(cue_start.unwrap_or(&self.start))?;
        if self.delay_ms == 0 {
            return Ok(start);
        }
        Ok(start + self.fps.day_samples() - u64::from(self.delay_ms) * 48)
    }

    /// First sample position of the start label.
    fn start_pos(&self) -> Result<u64, Error> {
        self.start_pos_of(&self.start)
    }

    /// First sample position of a label (the start of the player or of one cue).
    fn start_pos_of(&self, label: &str) -> Result<u64, Error> {
        let t = Tc::parse(label, self.fps).ok_or_else(|| {
            Error::Invalid(format!(
                "timecode start {label:?} is not HH:MM:SS:FF for {} fps",
                self.fps.label()
            ))
        })?;
        Ok(self.fps.frame_start(self.fps.frames_of(t)))
    }

    /// Cues (or tiles) that start the timecode at the same label, as groups of indices. Only
    /// groups where at least one cue has its own start count; the player's start is the default of
    /// every other cue.
    fn duplicate_starts(&self, cues: &[CueDef]) -> Vec<Vec<usize>> {
        let mut by: std::collections::BTreeMap<u64, Vec<usize>> = Default::default();
        for (i, c) in cues.iter().enumerate() {
            if let Ok(pos) = self.start_pos_of(c.tc_start.as_deref().unwrap_or(&self.start)) {
                by.entry(pos).or_default().push(i);
            }
        }
        by.into_values()
            .filter(|g| g.len() > 1 && g.iter().any(|i| cues[*i].tc_start.is_some()))
            .collect()
    }
}

/// The timecode of a player as the UI shows it.
#[derive(Debug, Serialize)]
pub struct TimecodeState {
    #[serde(flatten)]
    pub cfg: TimecodeCfg,
    /// Follow mode, cue list: groups of cue numbers (from 0) that start at the same timecode.
    /// A warning, nothing is blocked.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub duplicate_starts: Vec<Vec<usize>>,
    /// `HH:MM:SS:FF` (`;` before the frames at drop-frame).
    pub value: String,
    pub running: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PlayerKind {
    #[default]
    Cuelist,
    Cartwall,
    /// Plays an internet stream (radio, Icecast/Shoutcast, HTTP) to one output.
    Stream,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PadMode {
    /// Plays once to the end.
    #[default]
    Oneshot,
    /// Plays again and again until stopped.
    Loop,
    /// Plays only while the pad is held.
    Gate,
    /// Press starts, press again stops.
    Toggle,
}

/// What a press does while the pad already plays.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Retrigger {
    #[default]
    Restart,
    Stop,
    Ignore,
    /// Every press starts a new instance on top of the running ones (applause); up to
    /// `MAX_PAD_INSTANCES`, then the oldest fades out. A toggle pad still toggles.
    Overlay,
}

/// One pad of a cartwall bank.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct PadDef {
    /// Position in the bank grid, row by row (0 .. rows*cols).
    pub index: usize,
    pub label: String,
    /// CSS colour such as `#2a9d8f`, empty for the default.
    #[serde(default)]
    pub color: String,
    pub cue: CueDef,
    #[serde(default)]
    pub mode: PadMode,
    #[serde(default)]
    pub retrigger: Retrigger,
    /// Pads of one group choke each other (a new one stops the others).
    #[serde(default)]
    pub group: Option<String>,
    #[serde(default)]
    pub fade_in_ms: u32,
    #[serde(default = "default_fade_out_ms")]
    pub fade_out_ms: u32,
    /// Fader Start of this pad: it follows a mixer fader (NMOS IS-07 or TSL tally).
    #[serde(default, skip_serializing_if = "crate::events::FaderCfg::is_default")]
    pub fader: crate::events::FaderCfg,
}

/// The id of a pad as a follower of the Fader Start hub: `pad:<player>:<bank>:<index>`.
pub fn pad_fader_id(player: &str, bank: usize, index: usize) -> String {
    format!("pad:{player}:{bank}:{index}")
}

/// Player, bank and pad index of a follower id made by [`pad_fader_id`].
pub fn parse_pad_fader_id(id: &str) -> Option<(String, usize, usize)> {
    let rest = id.strip_prefix("pad:")?;
    let mut it = rest.rsplitn(3, ':');
    let index = it.next()?.parse().ok()?;
    let bank = it.next()?.parse().ok()?;
    Some((it.next()?.to_string(), bank, index))
}

fn default_fade_out_ms() -> u32 {
    10
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Bank {
    pub name: String,
    pub rows: usize,
    pub cols: usize,
    pub pads: Vec<PadDef>,
}

pub const MAX_BANKS: usize = 16;
pub const MAX_FADE_MS: u32 = 10_000;
/// Restarting a pad cuts the old run with this short fade.
const RESTART_FADE_SAMPLES: u32 = 240;
/// A pad set to «Overlay» plays at most this many instances at once; then the oldest fades out.
pub const MAX_PAD_INSTANCES: usize = 16;

struct Active {
    voice: u64,
    cue: usize,
    pad: Option<(usize, usize)>,
    intent: Transport,
    since: Instant,
    /// Length in frames, for the display.
    length: u64,
    /// The engine reported a fade-out on the voice (a hand-over): when it ends it does not start the
    /// next cue by itself, the cue that took over does.
    faded: bool,
    /// Started by the Fader Start of its pad (a fader close ends only these).
    by_fader: bool,
}

/// Whether a control surface (the Fairlight console) can see and operate this player, and how it is labelled.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PanelCfg {
    #[serde(default)]
    pub enabled: bool,
    /// Short name for the console display (up to 24 characters); empty: the player name.
    #[serde(default)]
    pub label: String,
    /// Position in the console's list (ascending); none: after the numbered ones, by id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub order: Option<u16>,
    /// Names of the consoles that show this player (up to 8, letters, digits, space, `_` and `-`,
    /// up to 24 characters each); empty: every console.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub surfaces: Vec<String>,
}

impl PanelCfg {
    /// Does the console `surface` (none: the unfiltered view) see this player?
    pub fn offers_to(&self, surface: Option<&str>) -> bool {
        self.enabled
            && surface.is_none_or(|s| {
                self.surfaces.is_empty()
                    || self
                        .surfaces
                        .iter()
                        .any(|n| n.eq_ignore_ascii_case(s.trim()))
            })
    }

    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// One player of the control surface list (`GET /api/v1/panel/players`).
#[derive(Debug, Serialize)]
pub struct PanelPlayer {
    pub id: String,
    pub name: String,
    /// The label of the console display: the panel label, else the player name.
    pub label: String,
    pub kind: PlayerKind,
    pub state: Transport,
    /// Cue-list players: the cue the next Go starts.
    pub standby: usize,
    pub repeat: bool,
    pub cue_count: usize,
    /// Number of cues or pads running now.
    pub running: usize,
}

/// One cue of a cue-list player for the console display.
#[derive(Debug, Serialize)]
pub struct PanelCue {
    pub index: usize,
    pub name: String,
    /// `idle`, `standby` (the next Go starts it), `playing` or `paused`.
    pub state: &'static str,
    pub looping: bool,
    /// Frames played and total frames of the running cue (0 when it is not running).
    pub position: u64,
    pub length: u64,
}

/// One pad of a cartwall for the console display.
#[derive(Debug, Serialize)]
pub struct PanelPad {
    pub bank: usize,
    pub index: usize,
    pub label: String,
    pub color: String,
    pub state: &'static str,
    pub position: u64,
    pub length: u64,
}

/// The content of one player for the console display (`GET /api/v1/panel/players/{id}/cues`).
#[derive(Debug, Serialize)]
pub struct PanelContent {
    pub id: String,
    pub label: String,
    pub kind: PlayerKind,
    pub state: Transport,
    pub standby: usize,
    pub cues: Vec<PanelCue>,
    pub pads: Vec<PanelPad>,
}

/// The own web page of a player (`/player/<id>`, optionally on its own port).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct WebCfg {
    /// Off: the page answers 404 and the player is only operated in the normal UI.
    #[serde(default = "yes")]
    pub enabled: bool,
    /// Own port (1024 to 65535); none: only `/player/<id>` on the main port.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// Hash of the page password (`pbkdf2-sha256$…`); none: the page is open.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub password_hash: Option<String>,
}

fn yes() -> bool {
    true
}

/// Settings of a stream player (stored in the show).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct StreamCfg {
    /// `http://` or `https://` address of the stream.
    #[serde(default)]
    pub url: String,
    /// Output key the stream plays to (empty: none chosen yet).
    #[serde(default)]
    pub output: String,
    #[serde(default = "one")]
    pub gain: f32,
    /// Buffer before playing starts, in ms (more is safer, less is quicker).
    #[serde(default = "default_buffer")]
    pub buffer_ms: u32,
}

fn default_buffer() -> u32 {
    STREAM_BUFFER_MS
}

/// Default and limits of the stream buffer.
pub const STREAM_BUFFER_MS: u32 = 2000;
pub const STREAM_BUFFER_MIN_MS: u32 = 500;
pub const STREAM_BUFFER_MAX_MS: u32 = 10_000;

impl Default for StreamCfg {
    fn default() -> Self {
        StreamCfg {
            url: String::new(),
            output: String::new(),
            gain: 1.0,
            buffer_ms: STREAM_BUFFER_MS,
        }
    }
}

impl StreamCfg {
    fn is_default(&self) -> bool {
        *self == StreamCfg::default()
    }
}

/// What the control side sees of a stream player.
#[derive(Debug, Serialize)]
pub struct StreamState {
    #[serde(flatten)]
    pub cfg: StreamCfg,
    /// `idle`, `connecting`, `buffering`, `playing` or `missing`.
    pub phase: String,
    /// Reason while the phase is `missing` (`stream missing: …`).
    pub error: String,
    /// Codec and format as announced by the stream.
    pub format: String,
    /// Audio in the buffer now, in ms.
    pub fill_ms: u32,
    /// Times the buffer ran dry since the start.
    pub underruns: u64,
    /// Level of the audio that is playing, left and right, in dBFS (-120: silence).
    pub peak_db: [f32; 2],
}

/// A started stream player.
struct StreamRun {
    voice: u64,
    stream: crate::stream::Stream,
}

impl Default for WebCfg {
    fn default() -> Self {
        Self {
            enabled: true,
            port: None,
            password_hash: None,
        }
    }
}

impl WebCfg {
    fn is_default(&self) -> bool {
        *self == Self::default()
    }
}

/// What the API shows of [`WebCfg`]: never the hash.
#[derive(Debug, Clone, Serialize)]
pub struct WebState {
    pub enabled: bool,
    pub port: Option<u16>,
    pub password_set: bool,
}

/// Change of the password in [`Session::set_web`].
#[derive(Debug, Clone)]
pub enum PasswordChange {
    Keep,
    Clear,
    Set(String),
}

struct Player {
    fader: crate::events::FaderCfg,
    panel: PanelCfg,
    /// Repeat the list: when the last cue is over the standby goes back to the first cue.
    repeat: bool,
    /// Auto Continue: the cues of the list follow each other by themselves.
    auto_continue: bool,
    /// «Save memory»: in show mode only the cues near the standby are kept decoded in RAM.
    save_memory: bool,
    /// How many cues stay in memory with «Save memory»: the standby cue and the ones after it.
    memory_window: u8,
    /// A start that waits for its files to be decoded (save memory): cue and Go or Play.
    waiting: Option<Waiting>,
    /// Why the last start of a cue could not wait for its files (they could not be decoded).
    load_error: Option<String>,
    web: WebCfg,
    kind: PlayerKind,
    banks: Vec<Bank>,
    name: String,
    cues: Vec<CueDef>,
    standby: usize,
    /// Where Play starts the cue and where Stop returns to (cue index, frames); chosen by the operator.
    cue_point: Option<(usize, u64)>,
    active: Vec<Active>,
    /// Cues that start by themselves (Continue, Follow): index and due time.
    pending: Vec<(usize, Instant)>,
    timecode: Option<TimecodeCfg>,
    panning: PanMode,
    /// Monitor group of the engine (listening in the browser); not stored in the show.
    group: u8,
    /// «Live stumm»: stays off the outputs, still monitored. Always off after a start.
    live_mute: bool,
    stream: StreamCfg,
    run: Option<StreamRun>,
}

/// A start that waits for the files of its cue to be decoded.
#[derive(Debug, Clone, Copy)]
struct Waiting {
    cue: usize,
    advance: bool,
}

/// Default and range of the window of «Save memory» (cues kept decoded, the standby included).
pub const DEFAULT_MEMORY_WINDOW: u8 = 3;
pub const MAX_MEMORY_WINDOW: u8 = 64;

fn default_window() -> u8 {
    DEFAULT_MEMORY_WINDOW
}

fn is_default_window(w: &u8) -> bool {
    *w == DEFAULT_MEMORY_WINDOW
}

/// What a start did: it started a cue, or it waits for the decoding of the files of the cue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Started {
    Voice(u64),
    Loading,
}

#[derive(Debug, Serialize)]
pub struct ActiveState {
    pub voice: u64,
    pub cue: usize,
    /// `[bank, index]` for a pad.
    pub pad: Option<(usize, usize)>,
    pub state: Transport,
    pub position: u64,
    pub length: u64,
}

/// A cue point: the cue and the position in frames of the cue.
#[derive(Debug, Clone, Copy, Serialize)]
pub struct CuePoint {
    pub cue: usize,
    pub position: u64,
}

#[derive(Debug, Serialize)]
pub struct PlayerState {
    pub id: String,
    pub name: String,
    pub kind: PlayerKind,
    pub banks: Vec<Bank>,
    #[serde(default)]
    pub cues: Vec<CueDef>,
    pub standby: usize,
    /// Where Play starts the standby cue and where Stop returns to (set by clicking in the position bar).
    pub cue_point: Option<CuePoint>,
    /// Repeat the list: when the last cue is over the standby goes back to the first cue.
    pub repeat: bool,
    /// Auto Continue: the cues of the list follow each other by themselves (a cue set to hold
    /// stops the run).
    pub auto_continue: bool,
    /// «Save memory» and how many cues stay in memory (cue-list players).
    pub save_memory: bool,
    pub memory_window: u8,
    /// The cue whose start waits for its files to be decoded («loading …»).
    pub loading: Option<usize>,
    /// The files of the last start could not be decoded.
    pub load_error: Option<String>,
    /// Offered to the control surface (Fairlight console).
    pub panel: PanelCfg,
    /// Fader Start (NMOS IS-07).
    pub fader: crate::events::FaderCfg,
    pub state: Transport,
    pub active: Vec<ActiveState>,
    pub timecode: Option<TimecodeState>,
    pub panning: PanMode,
    /// Monitor group slot (engine side) and «Live stumm».
    pub group: u8,
    pub live_mute: bool,
    pub web: WebState,
    /// Only for stream players.
    pub stream: Option<StreamState>,
}

#[derive(Debug, Serialize)]
pub struct Snapshot {
    pub mode: Mode,
    pub outputs: Vec<OutputDef>,
    /// The main LTC is muted («LTC stumm»).
    pub ltc_mute: bool,
    pub players: Vec<PlayerState>,
}

impl ShowFile {
    /// For everything that leaves the server: the page password hashes stay inside.
    pub fn without_secrets(mut self) -> Self {
        for p in &mut self.players {
            p.web.password_hash = None;
        }
        self
    }
}

/// The show as it is stored and exported: outputs, players with their cue lists,
/// and the mode. Layout, MIDI and the like join it in later steps.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowFile {
    pub version: u32,
    pub mode: Mode,
    pub outputs: Vec<OutputDef>,
    pub players: Vec<ShowPlayer>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ShowPlayer {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub kind: PlayerKind,
    #[serde(default)]
    pub banks: Vec<Bank>,
    #[serde(default)]
    pub cues: Vec<CueDef>,
    #[serde(default)]
    pub standby: usize,
    #[serde(default, skip_serializing_if = "is_false")]
    pub repeat: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub auto_continue: bool,
    #[serde(default, skip_serializing_if = "is_false")]
    pub save_memory: bool,
    #[serde(default = "default_window", skip_serializing_if = "is_default_window")]
    pub memory_window: u8,
    #[serde(default, skip_serializing_if = "PanelCfg::is_default")]
    pub panel: PanelCfg,
    #[serde(default, skip_serializing_if = "crate::events::FaderCfg::is_default")]
    pub fader: crate::events::FaderCfg,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timecode: Option<TimecodeCfg>,
    #[serde(default, skip_serializing_if = "is_off")]
    pub panning: PanMode,
    #[serde(default, skip_serializing_if = "WebCfg::is_default")]
    pub web: WebCfg,
    #[serde(default, skip_serializing_if = "StreamCfg::is_default")]
    pub stream: StreamCfg,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_off(m: &PanMode) -> bool {
    *m == PanMode::Off
}

pub const SHOW_VERSION: u32 = 1;

impl ShowPlayer {
    /// Cue list cues and pad cues.
    pub fn all_cues(&self) -> impl Iterator<Item = &CueDef> {
        self.cues.iter().chain(
            self.banks
                .iter()
                .flat_map(|b| b.pads.iter().map(|p| &p.cue)),
        )
    }
}

impl Player {
    pub fn all_cues(&self) -> impl Iterator<Item = &CueDef> {
        self.cues.iter().chain(
            self.banks
                .iter()
                .flat_map(|b| b.pads.iter().map(|p| &p.cue)),
        )
    }
}

impl ShowFile {
    /// Library files the show needs.
    pub fn files(&self) -> Vec<String> {
        let mut f: Vec<String> = self
            .players
            .iter()
            .flat_map(|p| p.all_cues())
            .flat_map(|c| c.layers.iter().map(|l| l.file.clone()))
            .collect();
        f.sort();
        f.dedup();
        f
    }
}

pub fn valid_id(id: &str) -> bool {
    (1..=32).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

pub struct Session {
    engine: Engine,
    backend: Box<dyn OutputBackend>,
    clips: Arc<ClipCache>,
    /// Decodes ahead for players with «Save memory».
    loader: crate::clip_loader::ClipLoader,
    /// The as-run log (`None` in tests that do not need it) and what triggered the call that runs now.
    asrun: Option<Arc<crate::asrun::AsRun>>,
    source: String,
    mode: Mode,
    players: BTreeMap<String, Player>,
    /// The order of the players in the UI, the show and the control surface list (ids). Only a
    /// display order; ids missing here follow by id.
    order: Vec<String>,
    next_voice: u64,
}

/// (player id, cue, pad) of a cue or pad that a log entry is about.
type LogItem = (String, usize, Option<(usize, usize)>);

impl Session {
    pub fn new(engine: Engine, backend: Box<dyn OutputBackend>, clips: Arc<ClipCache>) -> Self {
        Self {
            engine,
            backend,
            loader: crate::clip_loader::ClipLoader::new(clips.clone()),
            asrun: None,
            source: "api".into(),
            clips,
            mode: Mode::Edit,
            players: BTreeMap::new(),
            order: Vec::new(),
            next_voice: 1,
        }
    }

    /// Connect the as-run log.
    pub fn set_asrun(&mut self, log: Arc<crate::asrun::AsRun>) {
        self.asrun = Some(log);
    }

    /// What triggers the calls that follow (`ui`, `api`, `midi`, `osc`, `key`, `fader`, `console`,
    /// `auto`): it goes into the as-run log.
    pub fn set_source(&mut self, source: &str) {
        if self.source != source {
            self.source = source.to_string();
        }
    }

    /// One line for the as-run log: a cue (or a pad `(bank, index)`) of a player. Nothing is built
    /// while the log is off; the writer thread does the disk work.
    fn log_cue(&self, event: &'static str, id: &str, cue: usize, pad: Option<(usize, usize)>) {
        let Some(log) = self.asrun.as_ref().filter(|l| l.enabled()) else {
            return;
        };
        if log.show_only() && self.mode != Mode::Show {
            return;
        }
        let Some(p) = self.players.get(id) else {
            return;
        };
        let (number, name, def) = match pad {
            None => match p.cues.get(cue) {
                Some(d) => ((cue + 1).to_string(), d.name.clone(), d.clone()),
                None => return,
            },
            Some((bank, index)) => {
                match p
                    .banks
                    .get(bank)
                    .and_then(|b| b.pads.iter().find(|x| x.index == index))
                {
                    Some(x) => (
                        format!("{}.{}", bank + 1, index + 1),
                        x.label.clone(),
                        x.cue.clone(),
                    ),
                    None => return,
                }
            }
        };
        let mut files: Vec<String> = Vec::new();
        for l in &def.layers {
            if !files.contains(&l.file) {
                files.push(l.file.clone());
            }
        }
        let tc = p.timecode.as_ref().and_then(|cfg| {
            let (value, running) = self.tc_value(cfg);
            running.then_some(value)
        });
        log.record(crate::asrun::Entry {
            ms: crate::asrun::now_ms(),
            tc,
            player_id: id.to_string(),
            player: p.name.clone(),
            number,
            cue: name,
            files,
            event,
            source: self.source.clone(),
        });
    }

    /// The start configuration of a new production (`PLAYERS_JSON`, D13): makes the players and
    /// outputs that are missing, with the keys, labels and NMOS ids of the web UI. Afterwards
    /// everything can be changed like any other player. Returns what it made, for the log.
    pub fn provision(&mut self, seeds: &[crate::seed::PlayerSeed]) -> Result<Vec<String>, Error> {
        let mode = std::mem::replace(&mut self.mode, Mode::Edit);
        let r = self.provision_now(seeds);
        self.mode = mode;
        r
    }

    fn provision_now(&mut self, seeds: &[crate::seed::PlayerSeed]) -> Result<Vec<String>, Error> {
        let mut log = Vec::new();
        for seed in seeds {
            if !self.players.contains_key(&seed.id) {
                self.create_player_of(&seed.id, &seed.name, seed.kind)?;
                log.push(format!("made player {} ({:?})", seed.id, seed.name));
            }
        }
        // outputs without a player (from before 0.2.0) that nobody uses are dropped: every output
        // has an owner now
        let mut wanted = self.backend.defs();
        let used: std::collections::BTreeSet<String> = self
            .players
            .iter()
            .flat_map(|(id, p)| self.player_refs(id, p))
            .collect();
        let before = wanted.len();
        wanted.retain(|d| {
            d.player.is_some() || d.key == crate::ownership::MAIN_LTC_KEY || used.contains(&d.key)
        });
        let dropped = before - wanted.len();
        if dropped > 0 {
            log.push(format!("dropped {dropped} output(s) without a player"));
        }
        let mut added = 0;
        for seed in seeds {
            for (kind, need) in Self::kinds_needed(seed) {
                let have = wanted
                    .iter()
                    .filter(|d| {
                        d.player.as_deref() == Some(seed.id.as_str())
                            && d.kind.as_deref() == Some(kind.as_str())
                    })
                    .count();
                for _ in have..need {
                    wanted.push(OutputDef {
                        key: String::new(),
                        label: String::new(),
                        channels: 0,
                        ltc: None,
                        player: Some(seed.id.clone()),
                        kind: Some(kind.clone()),
                    });
                    added += 1;
                }
            }
        }
        if added > 0 || !log.is_empty() {
            self.apply_player_outputs(wanted)?;
            log.push(format!("made {added} output(s)"));
        }
        Ok(log)
    }

    fn kinds_needed(seed: &crate::seed::PlayerSeed) -> Vec<(String, usize)> {
        let mut v: Vec<(String, usize)> = Vec::new();
        for k in &seed.outputs {
            match v.iter_mut().find(|(n, _)| n == k) {
                Some((_, c)) => *c += 1,
                None => v.push((k.clone(), 1)),
            }
        }
        v
    }

    pub fn shared(&self) -> Arc<crate::engine::Shared> {
        self.engine.shared().clone()
    }

    /// Anything running, fade tails included.
    fn is_playing(&self) -> bool {
        self.players
            .values()
            .any(|p| !p.active.is_empty() || p.run.is_some())
            || self
                .engine
                .shared()
                .voices
                .load(std::sync::atomic::Ordering::Relaxed)
                > 0
    }

    pub fn mode(&self) -> Mode {
        self.mode
    }

    pub fn clips(&self) -> &Arc<ClipCache> {
        &self.clips
    }

    /// The players in display order: the stored order first, then the rest by id.
    fn ordered(&self) -> Vec<(&String, &Player)> {
        let mut out: Vec<(&String, &Player)> = Vec::with_capacity(self.players.len());
        for id in &self.order {
            if let Some(kv) = self.players.get_key_value(id) {
                if !out.iter().any(|(k, _)| *k == kv.0) {
                    out.push(kv);
                }
            }
        }
        for kv in &self.players {
            if !out.iter().any(|(k, _)| *k == kv.0) {
                out.push(kv);
            }
        }
        out
    }

    /// Sets the order of the players (edit mode). `ids` must name every player exactly once.
    /// Only the order shown to users changes; nothing is processed differently.
    pub fn set_order(&mut self, ids: &[String]) -> Result<(), Error> {
        self.need_edit()?;
        let mut seen = std::collections::BTreeSet::new();
        if ids.len() != self.players.len()
            || !ids
                .iter()
                .all(|i| self.players.contains_key(i) && seen.insert(i))
        {
            return Err(Error::Invalid(
                "the order must list every player exactly once".into(),
            ));
        }
        self.order = ids.to_vec();
        Ok(())
    }

    fn need_edit(&self) -> Result<(), Error> {
        match self.mode {
            Mode::Edit => Ok(()),
            Mode::Show => Err(Error::Conflict("not allowed in show mode".into())),
        }
    }

    fn send(&mut self, command: Command) -> Result<(), Error> {
        self.engine.send(command).map_err(Error::Engine)
    }

    fn player(&self, id: &str) -> Result<&Player, Error> {
        self.players
            .get(id)
            .ok_or_else(|| Error::NotFound(format!("player {id}")))
    }

    fn player_mut(&mut self, id: &str) -> Result<&mut Player, Error> {
        self.players
            .get_mut(id)
            .ok_or_else(|| Error::NotFound(format!("player {id}")))
    }

    // ---- mode and outputs -------------------------------------------------

    /// Switch the mode. Leaving show mode for edit mode stops nothing: what plays
    /// keeps playing.
    pub fn set_mode(&mut self, mode: Mode) {
        self.mode = mode;
    }

    pub fn outputs(&self) -> Vec<OutputDef> {
        self.backend.defs()
    }

    /// Transport state per player, for the metrics.
    pub fn player_states(&self) -> Vec<(String, Transport)> {
        self.snapshot()
            .players
            .into_iter()
            .map(|p| (p.id, p.state))
            .collect()
    }

    /// Files of all cues, for the clip cache.
    pub fn files_in_use(&self) -> Vec<String> {
        self.players
            .values()
            .flat_map(|p| p.all_cues())
            .flat_map(|c| c.layers.iter().map(|l| l.file.clone()))
            .collect()
    }

    /// Apply: make the published outputs equal `wanted`. An output a layer still
    /// uses cannot go.
    pub fn apply_outputs(&mut self, wanted: &[OutputDef]) -> Result<ApplyReport, Error> {
        self.need_edit()?;
        for p in self.players.values() {
            for cue in p.all_cues() {
                for l in &cue.layers {
                    for key in l.output_keys() {
                        if !wanted.iter().any(|d| d.key == key) {
                            return Err(Error::Conflict(format!(
                                "output {key} is used by a layer of cue {:?}",
                                cue.name
                            )));
                        }
                    }
                }
            }
        }
        for p in self.players.values() {
            if let Some(c) = &p.timecode {
                let keeps = wanted
                    .iter()
                    .any(|d| d.key == c.output && d.ltc == Some(c.generator) && d.channels == 1);
                if !keeps {
                    return Err(Error::Conflict(format!(
                        "output {} carries the timecode of player {:?}; remove the timecode first",
                        c.output, p.name
                    )));
                }
            }
        }
        // Nothing may play, not even a fade tail: a new output can reuse the slot of
        // a removed one. This also means a Panic never waits behind an Apply.
        if self.is_playing() {
            return Err(Error::Conflict("stop all players before Apply".into()));
        }
        self.backend
            .apply(&mut self.engine, wanted)
            .map_err(Error::Invalid)
    }

    /// Apply the outputs of the players (D8): every output has its player and kind, the server
    /// makes missing keys, channel counts and labels, and no layer, pad, stream or timecode may
    /// use the output of another player.
    pub fn apply_player_outputs(
        &mut self,
        mut wanted: Vec<OutputDef>,
    ) -> Result<ApplyReport, Error> {
        self.need_edit()?;
        let names: Vec<(String, String)> = self
            .players
            .iter()
            .map(|(k, p)| (k.clone(), p.name.clone()))
            .collect();
        let names: Vec<(&str, &str)> = names
            .iter()
            .map(|(a, b)| (a.as_str(), b.as_str()))
            .collect();
        crate::ownership::fill(&mut wanted, &names).map_err(Error::Invalid)?;
        for (id, p) in &self.players {
            for key in self.player_refs(id, p) {
                if let Some(d) = wanted.iter().find(|d| d.key == key) {
                    if d.key != crate::ownership::MAIN_LTC_KEY
                        && d.player.as_deref() != Some(id.as_str())
                    {
                        return Err(Error::Conflict(format!(
                            "player {:?} uses the output {:?} of another player",
                            p.name, d.label
                        )));
                    }
                }
            }
        }
        self.apply_outputs(&wanted)
    }

    /// Output keys a player uses (cues, pads, stream, timecode).
    fn player_refs(&self, _id: &str, p: &Player) -> Vec<String> {
        let mut v: Vec<String> = p
            .all_cues()
            .flat_map(|c| {
                c.layers
                    .iter()
                    .flat_map(|l| l.output_keys().map(str::to_string).collect::<Vec<_>>())
            })
            .collect();
        if !p.stream.output.is_empty() {
            v.push(p.stream.output.clone());
        }
        if let Some(t) = &p.timecode {
            v.push(t.output.clone());
        }
        v
    }

    /// A player may only use outputs that belong to it.
    fn check_owned<'a>(&self, id: &str, keys: impl Iterator<Item = &'a str>) -> Result<(), Error> {
        let defs = self.backend.defs();
        for k in keys {
            if let Some(d) = defs.iter().find(|d| d.key == k) {
                if d.player.as_deref().is_some_and(|o| o != id) {
                    return Err(Error::Conflict(format!(
                        "the output {:?} belongs to another player; every player has its own outputs",
                        d.label
                    )));
                }
            }
        }
        Ok(())
    }

    /// The labels of the outputs follow the names of the players.
    fn relabel_outputs(&mut self) -> Result<(), Error> {
        let before = self.backend.defs();
        let mut after = before.clone();
        let names: Vec<(&str, &str)> = self
            .players
            .iter()
            .map(|(k, p)| (k.as_str(), p.name.as_str()))
            .collect();
        crate::ownership::relabel(&mut after, &names);
        if after == before {
            return Ok(());
        }
        if self.is_playing() {
            return Err(Error::Conflict(
                "stop all players before renaming a player".into(),
            ));
        }
        self.backend
            .apply(&mut self.engine, &after)
            .map(|_| ())
            .map_err(Error::Invalid)
    }

    // ---- players and cues -------------------------------------------------

    pub fn create_player(&mut self, id: &str, name: &str) -> Result<(), Error> {
        self.create_player_of(id, name, PlayerKind::Cuelist)
    }

    pub fn create_player_of(
        &mut self,
        id: &str,
        name: &str,
        kind: PlayerKind,
    ) -> Result<(), Error> {
        self.need_edit()?;
        if !valid_id(id) {
            return Err(Error::Invalid(
                "player id: a-z 0-9 -, 1 to 32 characters".into(),
            ));
        }
        if self.players.contains_key(id) {
            return Err(Error::Conflict(format!("player {id} exists")));
        }
        if self.players.len() >= MAX_PLAYERS {
            return Err(Error::Conflict(format!("more than {MAX_PLAYERS} players")));
        }
        let group = (0..MAX_PLAYERS as u8)
            .find(|g| self.players.values().all(|p| p.group != *g))
            .ok_or_else(|| Error::Conflict("no free monitor group".into()))?;
        self.order.retain(|o| o != id);
        self.order.push(id.to_string());
        self.players.insert(
            id.to_string(),
            Player {
                group,
                live_mute: false,
                kind,
                banks: Vec::new(),
                name: name.to_string(),
                cues: Vec::new(),
                standby: 0,
                repeat: false,
                auto_continue: false,
                save_memory: false,
                memory_window: DEFAULT_MEMORY_WINDOW,
                waiting: None,
                load_error: None,
                panel: PanelCfg::default(),
                fader: crate::events::FaderCfg::default(),
                active: Vec::new(),
                pending: Vec::new(),
                cue_point: None,
                timecode: None,
                panning: PanMode::Off,
                web: WebCfg::default(),
                stream: StreamCfg::default(),
                run: None,
            },
        );
        Ok(())
    }

    pub fn rename_player(&mut self, id: &str, name: &str) -> Result<(), Error> {
        self.need_edit()?;
        // an older, longer name may stay; a different name is checked
        if self.player(id)?.name != name {
            check_player_name(name)?;
        }
        let old = std::mem::replace(&mut self.player_mut(id)?.name, name.to_string());
        if let Err(e) = self.relabel_outputs() {
            self.player_mut(id)?.name = old;
            return Err(e);
        }
        Ok(())
    }

    pub fn delete_player(&mut self, id: &str) -> Result<(), Error> {
        self.need_edit()?;
        let voices: Vec<u64> = self.player(id)?.active.iter().map(|a| a.voice).collect();
        for voice in voices {
            self.send(Command::Stop { id: voice })?;
        }
        self.stop_stream(id)?;
        // its outputs go with it (the NMOS senders are removed)
        let mine: Vec<String> = self
            .backend
            .defs()
            .into_iter()
            .filter(|d| d.player.as_deref() == Some(id))
            .map(|d| d.key)
            .collect();
        if !mine.is_empty() {
            if self.is_playing() {
                return Err(Error::Conflict(
                    "stop all players before deleting a player that has outputs".into(),
                ));
            }
            let rest: Vec<OutputDef> = self
                .backend
                .defs()
                .into_iter()
                .filter(|d| !mine.contains(&d.key))
                .collect();
            self.backend
                .apply(&mut self.engine, &rest)
                .map_err(Error::Invalid)?;
        }
        self.order.retain(|o| o != id);
        if let Some(p) = self.players.remove(id) {
            self.shared().live_mute[usize::from(p.group)]
                .store(false, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(())
    }

    /// «Live stumm»: the player's voices stay off the outputs and are still monitored.
    /// Allowed in show mode (it is a performance control).
    pub fn set_live_mute(&mut self, id: &str, on: bool) -> Result<(), Error> {
        let p = self.player_mut(id)?;
        p.live_mute = on;
        let g = usize::from(p.group);
        self.shared().live_mute[g].store(on, std::sync::atomic::Ordering::Relaxed);
        Ok(())
    }

    /// The generator of the main LTC, if there is one.
    fn main_ltc_generator(&self) -> Option<usize> {
        self.backend
            .defs()
            .iter()
            .find(|d| d.key == crate::ownership::MAIN_LTC_KEY)
            .and_then(|d| d.ltc)
    }

    /// «LTC stumm» of the main LTC: the output is silent, the generator runs on (the timecode
    /// shown stays right). Allowed in show mode. Without a main LTC it is a conflict.
    pub fn set_ltc_mute(&mut self, on: bool) -> Result<(), Error> {
        let g = self
            .main_ltc_generator()
            .ok_or_else(|| Error::Conflict("there is no main LTC".into()))?;
        for (i, f) in self.shared().tc_mute.iter().enumerate() {
            f.store(on && i == g, std::sync::atomic::Ordering::Relaxed);
        }
        Ok(())
    }

    /// Whether the main LTC is muted.
    pub fn ltc_muted(&self) -> bool {
        self.main_ltc_generator()
            .is_some_and(|g| self.shared().tc_mute[g].load(std::sync::atomic::Ordering::Relaxed))
    }

    /// Settings of the own web page of a player (edit mode). `port`: `Some(None)` removes it.
    pub fn set_web(
        &mut self,
        id: &str,
        enabled: Option<bool>,
        port: Option<Option<u16>>,
        password: PasswordChange,
    ) -> Result<(), Error> {
        self.need_edit()?;
        self.player(id)?;
        if let Some(Some(n)) = port {
            if n < 1024 {
                return Err(Error::Invalid("the port must be 1024 or higher".into()));
            }
            if let Some((other, _)) = self
                .players
                .iter()
                .find(|(k, p)| k.as_str() != id && p.web.port == Some(n))
            {
                return Err(Error::Conflict(format!(
                    "port {n} is used by player {other}"
                )));
            }
        }
        let hash = match password {
            PasswordChange::Keep => None,
            PasswordChange::Clear => Some(None),
            PasswordChange::Set(pw) => {
                if pw.is_empty() || pw.len() > 200 {
                    return Err(Error::Invalid(
                        "the password must have 1 to 200 characters".into(),
                    ));
                }
                Some(Some(crate::pages::hash_password(&pw)))
            }
        };
        let p = self.player_mut(id)?;
        if let Some(e) = enabled {
            p.web.enabled = e;
        }
        if let Some(n) = port {
            p.web.port = n;
        }
        if let Some(h) = hash {
            p.web.password_hash = h;
        }
        Ok(())
    }

    /// Web page settings of a player, with the hash (for the page server).
    pub fn web_cfg(&self, id: &str) -> Option<WebCfg> {
        self.players.get(id).map(|p| p.web.clone())
    }

    /// Every player with its web page settings.
    pub fn web_cfgs(&self) -> Vec<(String, WebCfg)> {
        self.players
            .iter()
            .map(|(id, p)| (id.clone(), p.web.clone()))
            .collect()
    }

    /// Engine slot of an output (for listening to it).
    pub fn output_slot(&self, key: &str) -> Result<usize, Error> {
        self.backend
            .slot(key)
            .ok_or_else(|| Error::Invalid(format!("output {key} does not exist")))
    }

    /// Monitor group slot of a player.
    pub fn group_of(&self, id: &str) -> Result<u8, Error> {
        Ok(self.player(id)?.group)
    }

    /// Player ids with their monitor group slots.
    pub fn groups(&self) -> Vec<(String, u8)> {
        self.players
            .iter()
            .map(|(k, p)| (k.clone(), p.group))
            .collect()
    }

    /// Check a cue list against the loaded clips and the given outputs.
    /// The own timecode starts of cues fit the frame rate of the player's timecode.
    fn check_cue_starts(tc: Option<&TimecodeCfg>, cues: &[CueDef]) -> Result<(), Error> {
        if let Some(cfg) = tc {
            for l in cues.iter().filter_map(|c| c.tc_start.as_deref()) {
                cfg.start_pos_of(l)?;
            }
        }
        Ok(())
    }

    fn validate_cues(
        &self,
        cues: &[CueDef],
        outputs: &[OutputDef],
        panning: PanMode,
    ) -> Result<(), Error> {
        for cue in cues {
            if let Some(label) = &cue.tc_start {
                // the frame rate of the player is checked when the timecode is set up and when it changes
                if Tc::parse(label, Fps::F30).is_none() {
                    return Err(Error::Invalid(format!(
                        "timecode start {label:?} of cue {:?} is not HH:MM:SS:FF",
                        cue.name
                    )));
                }
            }
            if cue.layers.is_empty() {
                return Err(Error::Invalid(format!("cue {:?} has no layer", cue.name)));
            }
            if cue.after_wait_ms > MAX_AFTER_WAIT_MS {
                return Err(Error::Invalid(format!(
                    "the wait after a cue is at most {MAX_AFTER_WAIT_MS} ms"
                )));
            }
            if cue.looping && cue.after == After::Follow {
                return Err(Error::Invalid(format!(
                    "cue {:?} loops and never ends, so nothing can follow it",
                    cue.name
                )));
            }
            for l in &cue.layers {
                ClipCache::check_name(&l.file)?;
                if l.name.chars().count() > crate::markers::MAX_NAME
                    || l.name.chars().any(char::is_control)
                {
                    return Err(Error::Invalid(format!(
                        "the name of a layer has at most {} characters",
                        crate::markers::MAX_NAME
                    )));
                }
                if !l.gain.is_finite() || !(0.0..=16.0).contains(&l.gain) {
                    return Err(Error::Invalid("gain must be 0 to 16 (linear)".into()));
                }
                let clip = self
                    .clips
                    .get(&l.file)
                    .ok_or_else(|| Error::Invalid(format!("{} is not loaded", l.file)))?;
                let out = outputs
                    .iter()
                    .find(|d| d.key == l.output)
                    .ok_or_else(|| Error::Invalid(format!("output {} does not exist", l.output)))?;
                if !valid_key(&l.output) {
                    return Err(Error::Invalid(format!("output key {}", l.output)));
                }
                if out.ltc.is_some() {
                    return Err(Error::Invalid(format!(
                        "output {} carries timecode, not audio",
                        out.key
                    )));
                }
                if l.routing.is_some() {
                    Self::check_routing(l, clip.channels, outputs)?;
                }
                let width = match &l.channels {
                    _ if l.routing.is_some() => 0,
                    None => clip.channels,
                    Some(m) => {
                        if m.is_empty() || m.len() > crate::model::MAX_CHANNELS {
                            return Err(Error::Invalid(format!(
                                "{}: pick 1 to {} channels",
                                l.file,
                                crate::model::MAX_CHANNELS
                            )));
                        }
                        if let Some(bad) = m.iter().find(|c| usize::from(**c) >= clip.channels) {
                            return Err(Error::Invalid(format!(
                                "{} has {} channels, there is no channel {}",
                                l.file,
                                clip.channels,
                                u32::from(*bad) + 1
                            )));
                        }
                        m.len()
                    }
                };
                if width > out.channels {
                    return Err(Error::Invalid(format!(
                        "{}: {} channels do not fit output {} ({} channels)",
                        l.file, width, out.key, out.channels
                    )));
                }
                if l.fade_in_ms > MAX_FADE_MS || l.fade_out_ms > MAX_FADE_MS {
                    return Err(Error::Invalid(format!(
                        "fades are at most {MAX_FADE_MS} ms"
                    )));
                }
                if let Some(keys) = &l.pan {
                    Self::check_pan(keys, panning, width, out)?;
                }
                let (a, b) = (l.in_frame.unwrap_or(0), l.out_frame.unwrap_or(clip.frames));
                if a >= b || b > clip.frames {
                    return Err(Error::Invalid(format!(
                        "range {a}..{b} does not fit {} ({} frames)",
                        l.file, clip.frames
                    )));
                }
                Self::check_env(&l.env, b - a)?;
                Self::check_balance(&l.balance, b - a, width, out, l.pan.is_some())?;
                if l.offset_ms > MAX_LAYER_OFFSET_MS {
                    return Err(Error::Invalid(format!(
                        "the start offset of a layer is at most {} s",
                        MAX_LAYER_OFFSET_MS / 1000
                    )));
                }
            }
        }
        Ok(())
    }

    /// A routing matrix: exclusive with `channels`, `pan` and `balance`; every cell names an
    /// existing audio output of the player, existing channels and a level in range.
    fn check_routing(
        l: &LayerDef,
        file_channels: usize,
        outputs: &[OutputDef],
    ) -> Result<(), Error> {
        let cells = l.routing.as_deref().unwrap_or_default();
        if l.channels.is_some() || l.pan.is_some() || !l.balance.is_empty() {
            return Err(Error::Invalid(format!(
                "{}: a routing matrix replaces channels, pan and balance, use only one of them",
                l.file
            )));
        }
        if cells.is_empty() {
            return Err(Error::Invalid(format!(
                "{}: the routing has no cell (leave it out for the normal routing)",
                l.file
            )));
        }
        if cells.len() > MAX_ROUTE_CELLS {
            return Err(Error::Invalid(format!(
                "a routing has at most {MAX_ROUTE_CELLS} cells"
            )));
        }
        let mut seen = std::collections::HashSet::new();
        for c in cells {
            let out = outputs
                .iter()
                .find(|d| d.key == c.output)
                .ok_or_else(|| Error::Invalid(format!("output {} does not exist", c.output)))?;
            if !valid_key(&c.output) {
                return Err(Error::Invalid(format!("output key {}", c.output)));
            }
            if out.ltc.is_some() {
                return Err(Error::Invalid(format!(
                    "output {} carries timecode, not audio",
                    out.key
                )));
            }
            if usize::from(c.out_ch) >= out.channels {
                return Err(Error::Invalid(format!(
                    "output {} has {} channels, there is no channel {}",
                    out.key,
                    out.channels,
                    u32::from(c.out_ch) + 1
                )));
            }
            if usize::from(c.file_ch) >= file_channels {
                return Err(Error::Invalid(format!(
                    "{} has {} channels, there is no channel {}",
                    l.file,
                    file_channels,
                    u32::from(c.file_ch) + 1
                )));
            }
            if !c.gain_db.is_finite() || !(ROUTE_MIN_DB..=ROUTE_MAX_DB).contains(&c.gain_db) {
                return Err(Error::Invalid(format!(
                    "a routing level is {ROUTE_MIN_DB} to {ROUTE_MAX_DB} dB"
                )));
            }
            if !seen.insert((c.file_ch, c.output.as_str(), c.out_ch)) {
                return Err(Error::Invalid(format!(
                    "the routing has channel {} to {} channel {} twice",
                    u32::from(c.file_ch) + 1,
                    c.output,
                    u32::from(c.out_ch) + 1
                )));
            }
        }
        Ok(())
    }

    fn check_balance(
        keys: &[BalKey],
        len: usize,
        width: usize,
        out: &OutputDef,
        surround: bool,
    ) -> Result<(), Error> {
        if keys.is_empty() {
            return Ok(());
        }
        let bad = |m: String| Err(Error::Invalid(m));
        if keys.len() > MAX_ENV_KEYS {
            return bad(format!("the pan curve takes at most {MAX_ENV_KEYS} points"));
        }
        if keys
            .iter()
            .any(|k| !k.pos.is_finite() || !(-1.0..=1.0).contains(&k.pos))
        {
            return bad("pan curve: position -1 (left) to 1 (right)".into());
        }
        if keys.windows(2).any(|w| w[0].frame >= w[1].frame) {
            return bad("pan curve points must be in time order".into());
        }
        if keys.last().is_some_and(|k| k.frame as usize > len) {
            return bad("a pan curve point lies behind the end of the layer".into());
        }
        if surround {
            return bad("a layer has either the surround panner or a pan curve".into());
        }
        if width > 2 || out.channels != 2 {
            return bad(format!(
                "the pan curve needs a mono or stereo layer on a stereo output ({} has {} channels)",
                out.key, out.channels
            ));
        }
        Ok(())
    }

    pub(crate) fn check_env(keys: &[EnvKey], len: usize) -> Result<(), Error> {
        let bad = |m: String| Err(Error::Invalid(m));
        if keys.len() > MAX_ENV_KEYS {
            return bad(format!(
                "the gain envelope takes at most {MAX_ENV_KEYS} points"
            ));
        }
        if keys
            .iter()
            .any(|k| !k.db.is_finite() || !(ENV_MIN_DB..=ENV_MAX_DB).contains(&k.db))
        {
            return bad(format!("gain envelope: {ENV_MIN_DB} to {ENV_MAX_DB} dB"));
        }
        if keys.windows(2).any(|w| w[0].frame >= w[1].frame) {
            return bad("gain envelope points must be in time order".into());
        }
        if keys.last().is_some_and(|k| k.frame as usize > len) {
            return bad("a gain envelope point lies behind the end of the layer".into());
        }
        Ok(())
    }

    fn check_pan(
        keys: &[PanKey],
        panning: PanMode,
        width: usize,
        out: &OutputDef,
    ) -> Result<(), Error> {
        let bad = |m: String| Err(Error::Invalid(m));
        match panning {
            PanMode::Off => {
                return bad("this player has no panning (turn it on for the player)".into())
            }
            PanMode::Static if keys.len() != 1 => {
                return bad("static panning takes exactly one position".into())
            }
            PanMode::Timed if keys.is_empty() || keys.len() > MAX_PAN_KEYS => {
                return bad(format!(
                    "panning over time takes 1 to {MAX_PAN_KEYS} key points"
                ))
            }
            _ => {}
        }
        let in_range = |v: f32, a: f32, b: f32| v.is_finite() && (a..=b).contains(&v);
        if keys.iter().any(|k| {
            !in_range(k.azimuth_deg, -180.0, 180.0)
                || !in_range(k.elevation_deg, 0.0, 90.0)
                || !in_range(k.spread_pct, 0.0, 100.0)
                || !in_range(k.divergence_pct, 0.0, 100.0)
                || !in_range(k.lfe_db, -100.0, 10.0)
        }) {
            return bad("pan: azimuth -180 to 180, elevation 0 to 90, spread and divergence 0 to 100, lfe -100 to 10".into());
        }
        if keys.windows(2).any(|w| w[0].frame >= w[1].frame) {
            return bad("pan key points must be in time order".into());
        }
        if width > 2 {
            return bad("only mono and stereo layers can be panned".into());
        }
        if crate::panner::layout(out.channels).is_none() {
            return bad(format!(
                "output {} has {} channels: panning needs 3, 6, 8, 10 or 12",
                out.key, out.channels
            ));
        }
        Ok(())
    }

    /// Switch panning of a player on or off; the cues must still fit.
    pub fn set_panning(&mut self, id: &str, mode: PanMode) -> Result<(), Error> {
        self.need_edit()?;
        let p = self.player(id)?;
        let mut cues = p.cues.clone();
        cues.extend(
            p.banks
                .iter()
                .flat_map(|b| b.pads.iter().map(|d| d.cue.clone())),
        );
        self.validate_cues(&cues, &self.backend.defs(), mode)?;
        self.player_mut(id)?.panning = mode;
        Ok(())
    }

    /// Fader Start of a cue-list player (edit mode): see `events`.
    pub fn set_fader(&mut self, id: &str, cfg: crate::events::FaderCfg) -> Result<(), Error> {
        self.need_edit()?;
        if self.player(id)?.kind != PlayerKind::Cuelist {
            return Err(Error::Conflict(
                "Fader Start is for cue-list players".into(),
            ));
        }
        let cfg = cfg.checked_for_player().map_err(Error::Invalid)?;
        self.player_mut(id)?.fader = cfg;
        Ok(())
    }

    /// The players with Fader Start switched on.
    pub fn fader_players(&self) -> Vec<(String, crate::events::FaderCfg)> {
        self.players
            .iter()
            .filter(|(_, p)| p.fader.enabled)
            .map(|(id, p)| (id.clone(), p.fader.clone()))
            .collect()
    }

    /// Offer a player to the control surface (edit mode); the label is at most 24 characters.
    pub fn set_panel(&mut self, id: &str, cfg: PanelCfg) -> Result<(), Error> {
        self.need_edit()?;
        let label = cfg.label.trim().to_string();
        if label.chars().count() > 24 || label.chars().any(char::is_control) {
            return Err(Error::Invalid(
                "the panel label has at most 24 characters".into(),
            ));
        }
        let mut surfaces: Vec<String> = Vec::new();
        for n in cfg
            .surfaces
            .iter()
            .map(|n| n.trim())
            .filter(|n| !n.is_empty())
        {
            let ok = n.chars().count() <= 24
                && n.chars()
                    .all(|c| c.is_alphanumeric() || matches!(c, ' ' | '_' | '-'));
            if !ok {
                return Err(Error::Invalid(
                    "a console name has up to 24 letters, digits, spaces, _ or -".into(),
                ));
            }
            if !surfaces.iter().any(|x| x.eq_ignore_ascii_case(n)) {
                surfaces.push(n.to_string());
            }
        }
        if surfaces.len() > 8 {
            return Err(Error::Invalid("at most 8 consoles per player".into()));
        }
        self.player_mut(id)?.panel = PanelCfg {
            label,
            surfaces,
            ..cfg
        };
        Ok(())
    }

    /// The players offered to the control surface, in the order of the console.
    pub fn panel_players(&self, surface: Option<&str>) -> Vec<PanelPlayer> {
        let mut list: Vec<(Option<u16>, PanelPlayer)> = self
            .snapshot()
            .players
            .into_iter()
            .filter(|p| p.panel.offers_to(surface))
            .map(|p| {
                let label = if p.panel.label.is_empty() {
                    p.name.clone()
                } else {
                    p.panel.label.clone()
                };
                (
                    p.panel.order,
                    PanelPlayer {
                        id: p.id,
                        name: p.name,
                        label,
                        kind: p.kind,
                        state: p.state,
                        standby: p.standby,
                        repeat: p.repeat,
                        cue_count: if p.kind == PlayerKind::Cartwall {
                            p.banks.iter().map(|b| b.pads.len()).sum()
                        } else {
                            p.cues.len()
                        },
                        running: p.active.len(),
                    },
                )
            })
            .collect();
        list.sort_by_key(|(o, _)| o.unwrap_or(u16::MAX)); // stable: the rest stays by id
        list.into_iter().map(|(_, p)| p).collect()
    }

    /// The cues (or pads) of a player offered to the control surface, with their state.
    pub fn panel_content(&self, id: &str, surface: Option<&str>) -> Result<PanelContent, Error> {
        let p = self
            .snapshot()
            .players
            .into_iter()
            .find(|p| p.id == id && p.panel.offers_to(surface))
            .ok_or_else(|| Error::NotFound(format!("player {id} is not offered to the panel")))?;
        let run = |pad: Option<(usize, usize)>, cue: usize| {
            // a running cue wins over a paused one
            let mut hit: Option<&ActiveState> = None;
            for a in p
                .active
                .iter()
                .filter(|a| a.pad == pad && (pad.is_some() || a.cue == cue))
            {
                if hit.is_none_or(|h| h.state != Transport::Playing) {
                    hit = Some(a);
                }
            }
            hit
        };
        let name = |s: Option<&ActiveState>, idle: &'static str| match s.map(|a| a.state) {
            Some(Transport::Playing) => "playing",
            Some(Transport::Paused) => "paused",
            _ => idle,
        };
        let cues = p
            .cues
            .iter()
            .enumerate()
            .filter(|_| p.kind != PlayerKind::Cartwall)
            .map(|(i, c)| {
                let a = run(None, i);
                PanelCue {
                    index: i,
                    name: c.name.clone(),
                    state: name(a, if i == p.standby { "standby" } else { "idle" }),
                    looping: c.looping,
                    position: a.map_or(0, |a| a.position),
                    length: a.map_or(0, |a| a.length),
                }
            })
            .collect();
        let mut pads = Vec::new();
        for (b, bank) in p.banks.iter().enumerate() {
            for pad in &bank.pads {
                let a = run(Some((b, pad.index)), 0);
                pads.push(PanelPad {
                    bank: b,
                    index: pad.index,
                    label: pad.label.clone(),
                    color: pad.color.clone(),
                    state: name(a, "idle"),
                    position: a.map_or(0, |a| a.position),
                    length: a.map_or(0, |a| a.length),
                });
            }
        }
        let label = if p.panel.label.is_empty() {
            p.name.clone()
        } else {
            p.panel.label.clone()
        };
        Ok(PanelContent {
            id: p.id,
            label,
            kind: p.kind,
            state: p.state,
            standby: p.standby,
            cues,
            pads,
        })
    }

    /// «Repeat list» of a cue-list player (edit mode): when the last cue is over (or Go was
    /// pressed on it) the standby goes back to the first cue. It does not start anything by
    /// itself; with «Auto Continue» on the first cue follows the last one (endless run).
    pub fn set_repeat(&mut self, id: &str, on: bool) -> Result<(), Error> {
        self.need_edit()?;
        if self.player(id)?.kind != PlayerKind::Cuelist {
            return Err(Error::Conflict("this is not a cue-list player".into()));
        }
        self.player_mut(id)?.repeat = on;
        Ok(())
    }

    /// «Auto Continue» of a cue-list player (edit mode): the cues follow each other by
    /// themselves (every cue set to «Like the player» that ends on its own is followed by the
    /// next one); a cue set to hold stops the run. Off: every cue waits for Go.
    pub fn set_auto_continue(&mut self, id: &str, on: bool) -> Result<(), Error> {
        self.need_edit()?;
        if self.player(id)?.kind != PlayerKind::Cuelist {
            return Err(Error::Conflict("this is not a cue-list player".into()));
        }
        self.player_mut(id)?.auto_continue = on;
        Ok(())
    }

    /// «Save memory» of a cue-list player (edit mode): in show mode only `window` cues (the standby
    /// cue and the ones after it) are kept decoded in RAM; the others are decoded ahead in the
    /// background and let go when they are behind. `window` keeps its value when `None`.
    pub fn set_save_memory(&mut self, id: &str, on: bool, window: Option<u8>) -> Result<(), Error> {
        self.need_edit()?;
        if self.player(id)?.kind != PlayerKind::Cuelist {
            return Err(Error::Conflict("this is not a cue-list player".into()));
        }
        if let Some(w) = window {
            if !(1..=MAX_MEMORY_WINDOW).contains(&w) {
                return Err(Error::Invalid(format!(
                    "window: 1 to {MAX_MEMORY_WINDOW} cues"
                )));
            }
        }
        let p = self.player_mut(id)?;
        p.save_memory = on;
        if let Some(w) = window {
            p.memory_window = w;
        }
        p.waiting = None;
        Ok(())
    }

    /// Every file of the cues of a player (for loading before a change).
    pub fn player_files(&self, id: &str) -> Result<Vec<String>, Error> {
        let mut f: Vec<String> = self
            .player(id)?
            .all_cues()
            .flat_map(|c| c.layers.iter().map(|l| l.file.clone()))
            .collect();
        f.sort();
        f.dedup();
        Ok(f)
    }

    /// The cues of a «Save memory» player that stay in memory: the window from the standby cue
    /// (it wraps round with Repeat), the running cues and the one after each, the ones that wait to
    /// start by themselves and the one whose start waits for its files. In list order of need.
    fn resident_cues(p: &Player) -> Vec<usize> {
        let n = p.cues.len();
        let mut out: Vec<usize> = Vec::new();
        if n == 0 {
            return out;
        }
        let mut add = |i: usize| {
            if i < n && !out.contains(&i) {
                out.push(i);
            }
        };
        let next = |i: usize| {
            if i + 1 < n {
                Some(i + 1)
            } else if p.repeat {
                Some(0)
            } else {
                None
            }
        };
        for k in 0..usize::from(p.memory_window.max(1)) {
            if p.standby + k < n {
                add(p.standby + k);
            } else if p.repeat {
                add((p.standby + k) % n);
            }
        }
        if let Some(w) = p.waiting {
            add(w.cue);
        }
        for a in p.active.iter().filter(|a| a.pad.is_none()) {
            add(a.cue);
            if let Some(i) = next(a.cue) {
                add(i);
            }
        }
        for &(cue, _) in &p.pending {
            add(cue);
        }
        out
    }

    /// `(wanted, keep, drop)`: the files of the «Save memory» players in the order they are needed;
    /// every file that must stay (all players); the files of «Save memory» players that may go.
    fn memory_plan(&self) -> (Vec<String>, std::collections::HashSet<String>, Vec<String>) {
        use std::collections::HashSet;
        let mut wanted: Vec<String> = Vec::new();
        let mut keep: HashSet<String> = HashSet::new();
        let mut all_save: Vec<String> = Vec::new();
        for p in self.players.values() {
            if p.kind == PlayerKind::Cuelist && p.save_memory {
                for i in Self::resident_cues(p) {
                    for l in &p.cues[i].layers {
                        if !wanted.contains(&l.file) {
                            wanted.push(l.file.clone());
                        }
                        keep.insert(l.file.clone());
                    }
                }
                all_save.extend(
                    p.cues
                        .iter()
                        .flat_map(|c| c.layers.iter().map(|l| l.file.clone())),
                );
            } else {
                keep.extend(
                    p.all_cues()
                        .flat_map(|c| c.layers.iter().map(|l| l.file.clone())),
                );
            }
        }
        all_save.sort();
        all_save.dedup();
        let drop = all_save.into_iter().filter(|f| !keep.contains(f)).collect();
        (wanted, keep, drop)
    }

    /// Files the show mode needs in RAM at the start: everything of the players without «Save
    /// memory», only the window of the others.
    pub fn preload_files(&self) -> Vec<String> {
        let (wanted, _, _) = self.memory_plan();
        let mut out: Vec<String> = self
            .players
            .values()
            .filter(|p| !(p.kind == PlayerKind::Cuelist && p.save_memory))
            .flat_map(|p| p.all_cues())
            .flat_map(|c| c.layers.iter().map(|l| l.file.clone()))
            .collect();
        out.extend(wanted);
        out
    }

    /// Before the switch to show mode: let go of the clips of «Save memory» players that are not
    /// in the window (they were loaded for editing).
    pub fn trim_for_show(&mut self) {
        let (_, _, drop) = self.memory_plan();
        for f in drop {
            self.clips.forget(&f);
        }
    }

    /// In show mode: let go of what left the window and decode what comes next.
    fn manage_memory(&mut self) {
        if self.mode != Mode::Show || !self.players.values().any(|p| p.save_memory) {
            return;
        }
        let (wanted, _, drop) = self.memory_plan();
        for f in drop {
            self.clips.forget(&f);
        }
        for f in wanted {
            if self.clips.get(&f).is_none()
                && !self.loader.busy(&f)
                && self.loader.failure(&f).is_none()
            {
                self.loader.request(&f);
            }
        }
    }

    /// Start like [`Session::start`], but a «Save memory» cue whose files are not in memory yet is
    /// decoded first and starts as soon as it is ready (`Started::Loading`). Nothing fails silently:
    /// a file that cannot be decoded ends the wait with `load_error` in the state.
    pub fn start_checked(
        &mut self,
        id: &str,
        index: Option<usize>,
        advance: bool,
    ) -> Result<Started, Error> {
        let p = self.player(id)?;
        if p.kind == PlayerKind::Cuelist && p.save_memory {
            let idx = index.unwrap_or(p.standby);
            if let Some(def) = p.cues.get(idx) {
                let mut missing: Vec<String> = def
                    .layers
                    .iter()
                    .map(|l| l.file.clone())
                    .filter(|f| self.clips.get(f).is_none())
                    .collect();
                missing.sort();
                missing.dedup();
                if !missing.is_empty() {
                    for f in &missing {
                        self.loader.request(f);
                    }
                    let p = self.player_mut(id)?;
                    p.waiting = Some(Waiting { cue: idx, advance });
                    p.load_error = None;
                    return Ok(Started::Loading);
                }
            }
        }
        let voice = self.start(id, index, advance)?;
        let p = self.player_mut(id)?;
        p.waiting = None;
        p.load_error = None;
        Ok(Started::Voice(voice))
    }

    /// Starts that waited for their files: start them when the files are there, end the wait when
    /// they cannot be decoded.
    fn run_waiting(&mut self) -> bool {
        let waits: Vec<(String, Waiting)> = self
            .players
            .iter()
            .filter_map(|(id, p)| p.waiting.map(|w| (id.clone(), w)))
            .collect();
        let mut changed = false;
        for (id, w) in waits {
            let files: Vec<String> = self
                .players
                .get(&id)
                .and_then(|p| p.cues.get(w.cue))
                .map(|c| c.layers.iter().map(|l| l.file.clone()).collect())
                .unwrap_or_default();
            let missing: Vec<&String> = files
                .iter()
                .filter(|f| self.clips.get(f).is_none())
                .collect();
            if missing.is_empty() {
                if let Some(p) = self.players.get_mut(&id) {
                    p.waiting = None;
                }
                match self.start(&id, Some(w.cue), w.advance) {
                    Ok(_) => {}
                    Err(e) => {
                        tracing::warn!(player = %id, cue = w.cue, error = %e, "start after loading failed");
                        if let Some(p) = self.players.get_mut(&id) {
                            p.load_error = Some(e.to_string());
                        }
                    }
                }
                changed = true;
            } else if let Some(err) = missing.iter().find_map(|f| self.loader.failure(f)) {
                tracing::warn!(player = %id, cue = w.cue, error = %err, "cue not started: its files cannot be decoded");
                if let Some(p) = self.players.get_mut(&id) {
                    p.waiting = None;
                    p.load_error = Some(err);
                }
                changed = true;
            } else {
                // a clip that was let go while it was on its way is asked for again
                for f in missing {
                    if !self.loader.busy(f) {
                        self.loader.request(f);
                    }
                }
            }
        }
        changed
    }

    /// What «Import from ZIP» needs of a cue-list player: its cues, whether anything of it plays, and
    /// its audio outputs (without LTC) in order.
    pub fn import_context(&self, id: &str) -> Result<(Vec<CueDef>, bool, Vec<OutputDef>), Error> {
        let p = self.player(id)?;
        if p.kind != PlayerKind::Cuelist {
            return Err(Error::Conflict("this is not a cue-list player".into()));
        }
        let outs = self
            .backend
            .defs()
            .into_iter()
            .filter(|d| d.ltc.is_none() && d.player.as_deref() == Some(id))
            .collect();
        Ok((p.cues.clone(), !p.active.is_empty(), outs))
    }

    /// Replace the cue list. All files must be in the clip cache (the API loads
    /// them first) and all outputs must exist.
    pub fn set_cues(&mut self, id: &str, cues: Vec<CueDef>) -> Result<(), Error> {
        self.need_edit()?;
        if cues.len() > MAX_CUES {
            return Err(Error::Invalid(format!("more than {MAX_CUES} cues")));
        }
        if self.player(id)?.kind != PlayerKind::Cuelist {
            return Err(Error::Conflict("this is not a cue-list player".into()));
        }
        if !self.player(id)?.active.is_empty() {
            return Err(Error::Conflict(
                "stop the player before changing its cues".into(),
            ));
        }
        self.check_owned(
            id,
            cues.iter()
                .flat_map(|c| c.layers.iter().flat_map(LayerDef::output_keys)),
        )?;
        self.validate_cues(&cues, &self.backend.defs(), self.player(id)?.panning)?;
        Self::check_cue_starts(self.player(id)?.timecode.as_ref(), &cues)?;
        let p = self.player_mut(id)?;
        p.cues = cues;
        p.cue_point = None;
        p.waiting = None;
        p.standby = p.standby.min(p.cues.len().saturating_sub(1));
        let keep = self.files_in_use();
        self.clips.retain(&keep);
        Ok(())
    }

    // ---- show ----------------------------------------------------------------

    pub fn export_show(&self) -> ShowFile {
        ShowFile {
            version: SHOW_VERSION,
            mode: self.mode,
            outputs: self.backend.defs(),
            players: self
                .ordered()
                .into_iter()
                .map(|(id, p)| ShowPlayer {
                    id: id.clone(),
                    name: p.name.clone(),
                    kind: p.kind,
                    banks: p.banks.clone(),
                    cues: p.cues.clone(),
                    standby: p.standby,
                    repeat: p.repeat,
                    auto_continue: p.auto_continue,
                    save_memory: p.save_memory,
                    memory_window: p.memory_window,
                    panel: p.panel.clone(),
                    fader: p.fader.clone(),
                    timecode: p.timecode.clone(),
                    panning: p.panning,
                    web: p.web.clone(),
                    stream: p.stream.clone(),
                })
                .collect(),
        }
    }

    fn check_show_shape(show: &ShowFile) -> Result<(), Error> {
        if show.version != SHOW_VERSION {
            return Err(Error::Invalid(format!(
                "show version {} is not supported (need {SHOW_VERSION})",
                show.version
            )));
        }
        if show.players.len() > MAX_PLAYERS {
            return Err(Error::Invalid(format!("more than {MAX_PLAYERS} players")));
        }
        let mut ids = std::collections::BTreeSet::new();
        for p in &show.players {
            if !valid_id(&p.id) || !ids.insert(p.id.as_str()) {
                return Err(Error::Invalid(format!(
                    "player id {:?} is invalid or twice",
                    p.id
                )));
            }
            if p.cues.len() > MAX_CUES {
                return Err(Error::Invalid(format!("more than {MAX_CUES} cues")));
            }
            for l in p.cues.iter().flat_map(|c| &c.layers) {
                if l.routing
                    .as_ref()
                    .is_some_and(|r| r.len() > MAX_ROUTE_CELLS)
                {
                    return Err(Error::Invalid(format!(
                        "a routing has at most {MAX_ROUTE_CELLS} cells"
                    )));
                }
            }
        }
        Self::check_timecodes(
            show.players.iter().map(|p| (p.kind, &p.timecode)),
            &show.outputs,
        )?;
        Ok(())
    }

    /// Load a show (edit mode, nothing playing). Everything is checked before
    /// anything changes; the files must be in the clip cache. If Apply of the
    /// outputs fails the old players stay.
    pub fn load_show(&mut self, mut show: ShowFile) -> Result<ApplyReport, Error> {
        self.need_edit()?;
        // an old show (shared outputs) is brought to the rule: every output has one player
        crate::ownership::migrate(&mut show).map_err(Error::Invalid)?;
        Self::check_show_shape(&show)?;
        crate::ownership::check(&show).map_err(Error::Invalid)?;
        for p in &show.players {
            let cues: Vec<CueDef> = p.all_cues().cloned().collect();
            self.validate_cues(&cues, &show.outputs, p.panning)?;
            Self::check_cue_starts(p.timecode.as_ref(), &cues)?;
            Self::check_banks(&p.banks)?;
        }
        if self.is_playing() {
            return Err(Error::Conflict(
                "stop all players before loading a show".into(),
            ));
        }
        let old = std::mem::take(&mut self.players);
        match self.apply_outputs(&show.outputs) {
            Ok(report) => {
                let mut show = show;
                // The export carries no page password hashes: players of the same id keep theirs.
                for p in &mut show.players {
                    if p.web.password_hash.is_none() {
                        p.web.password_hash =
                            old.get(&p.id).and_then(|o| o.web.password_hash.clone());
                    }
                }
                self.install_players(&show);
                self.mode = show.mode;
                Ok(report)
            }
            Err(e) => {
                self.players = old;
                Err(e)
            }
        }
    }

    /// Restore at start-up: no checks that a file may be missing (a library that is
    /// not mounted yet must not lose the show). Playing such a cue fails with a clear
    /// message.
    pub fn restore_players(&mut self, show: &ShowFile) {
        self.install_players(show);
        self.mode = show.mode;
    }

    fn install_players(&mut self, show: &ShowFile) {
        for f in &self.shared().live_mute {
            f.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        for f in &self.shared().tc_mute {
            f.store(false, std::sync::atomic::Ordering::Relaxed);
        }
        self.order = show.players.iter().map(|p| p.id.clone()).collect();
        self.players = show
            .players
            .iter()
            .enumerate()
            .map(|(n, p)| {
                (
                    p.id.clone(),
                    Player {
                        kind: p.kind,
                        banks: p.banks.clone(),
                        name: p.name.clone(),
                        cues: p.cues.clone(),
                        standby: p.standby.min(p.cues.len().saturating_sub(1)),
                        repeat: p.repeat,
                        auto_continue: p.auto_continue,
                        save_memory: p.save_memory && p.kind == PlayerKind::Cuelist,
                        memory_window: p.memory_window.clamp(1, MAX_MEMORY_WINDOW),
                        waiting: None,
                        load_error: None,
                        panel: p.panel.clone(),
                        fader: p.fader.clone(),
                        active: Vec::new(),
                        pending: Vec::new(),
                        cue_point: None,
                        timecode: p.timecode.clone(),
                        panning: p.panning,
                        web: p.web.clone(),
                        stream: p.stream.clone(),
                        run: None,
                        group: (n % MAX_PLAYERS) as u8,
                        live_mute: false,
                    },
                )
            })
            .collect();
    }

    // ---- transport --------------------------------------------------------

    fn build_cue(&self, def: &CueDef) -> Result<(Cue, u64), Error> {
        let mut layers = Vec::new();
        for l in &def.layers {
            let clip = self
                .clips
                .get(&l.file)
                .ok_or_else(|| Error::Invalid(format!("{} is not loaded", l.file)))?;
            let (clip_frames, clip_channels) = (clip.frames, clip.channels);
            // A routing matrix becomes one layer per output, all in the same cue: they start
            // in the same render block, so they stay sample-aligned.
            let groups: Vec<(&str, Option<crate::model::Matrix>)> = match l.route_groups() {
                None => vec![(l.output.as_str(), None)],
                Some(g) => g
                    .into_iter()
                    .map(|(key, cells)| {
                        let m = cells
                            .iter()
                            .map(|c| (c.file_ch, c.out_ch, 10f32.powf(c.gain_db / 20.0)))
                            .collect();
                        (key, Some(m))
                    })
                    .collect(),
            };
            if l.routing.is_some() {
                if let Some(bad) = l
                    .routing
                    .iter()
                    .flatten()
                    .find(|c| usize::from(c.file_ch) >= clip_channels)
                {
                    return Err(Error::Invalid(format!(
                        "{}: the file has {} channels, there is no channel {}",
                        l.file,
                        clip_channels,
                        u32::from(bad.file_ch) + 1
                    )));
                }
            }
            for (key, matrix) in groups {
                let slot = self
                    .backend
                    .slot(key)
                    .ok_or_else(|| Error::Invalid(format!("output {key} does not exist")))?;
                let mut spec = LayerSpec::new(clip.clone(), slot);
                spec.matrix = matrix;
                spec.gain = l.gain;
                spec.mute = l.mute;
                spec.in_frame = l.in_frame.unwrap_or(0);
                spec.out_frame = l.out_frame.unwrap_or(spec.out_frame);
                spec.fade_in = l.fade_in_ms.saturating_mul(48);
                spec.fade_out = l.fade_out_ms.saturating_mul(48);
                spec.curve = l.curve;
                spec.channels = l.channels.clone();
                spec.env = l.env.iter().map(|k| (k.frame, k.db)).collect();
                spec.start = l.offset_ms as usize * 48;
                spec.bal = l.balance.iter().map(|k| (k.frame, k.pos)).collect();
                // The file may have been replaced since the cue was made.
                if spec.in_frame > spec.out_frame || spec.out_frame > clip_frames {
                    return Err(Error::Invalid(format!(
                        "{}: the range {}..{} is outside the file ({} frames)",
                        l.file, spec.in_frame, spec.out_frame, clip_frames
                    )));
                }
                if let Some(c) = &spec.channels {
                    if c.is_empty() || c.iter().any(|&i| usize::from(i) >= clip_channels) {
                        return Err(Error::Invalid(format!(
                            "{}: channels {:?} do not exist in the file ({} channels)",
                            l.file, c, clip_channels
                        )));
                    }
                }
                if let Some(keys) = &l.pan {
                    let channels = self
                        .backend
                        .defs()
                        .iter()
                        .find(|d| d.key == l.output)
                        .map_or(0, |d| d.channels);
                    spec.pan = crate::panner::layout(channels).map(|layout| crate::panner::Pan {
                        layout,
                        keys: keys
                            .iter()
                            .map(|k| crate::panner::PanKey {
                                frame: k.frame,
                                azimuth: k.azimuth_deg,
                                elevation: k.elevation_deg,
                                spread: k.spread_pct,
                                divergence: k.divergence_pct,
                                lfe_db: k.lfe_db,
                                lfe_only: k.lfe_only,
                            })
                            .collect(),
                    });
                }
                layers.push(spec);
            }
        }
        let cue = Cue { layers };
        let len = cue.len() as u64;
        Ok((cue, len))
    }

    /// The «start on the next beat, bar or marker» of a cue: the reference is the running cue of the
    /// player that started last and whose first layer file has a grid (beat, bar) or markers (marker).
    fn quant_for(&self, id: &str, def: &CueDef) -> Option<crate::engine::Quant> {
        use crate::engine::{Quant, QuantKind, QUANT_MARKS};
        let kind = match def.start_quant {
            StartQuant::Immediate => return None,
            StartQuant::Beat => QuantKind::Beat,
            StartQuant::Bar => QuantKind::Bar,
            StartQuant::Marker => QuantKind::Marker,
        };
        let p = self.player(id).ok()?;
        let dir = self.clips.dir().to_path_buf();
        for a in p.active.iter().rev().filter(|a| a.pad.is_none()) {
            if a.intent != Transport::Playing {
                continue;
            }
            let rdef = p.cues.get(a.cue)?;
            if rdef.looping {
                continue;
            }
            let end = match (def.handover, def.handover_fade) {
                (HandOver::Keeps, _) => None,
                (_, HandFade::Micro) => Some(HANDOVER_MICRO),
                (_, HandFade::Hard) => Some(0),
                (_, HandFade::Short) => Some(HANDOVER_SHORT),
                (_, HandFade::Cue) => Some(
                    rdef.layers
                        .iter()
                        .map(|l| l.fade_out_ms.saturating_mul(48))
                        .max()
                        .unwrap_or(0),
                ),
            };
            let Some(l) = rdef.layers.first() else {
                continue;
            };
            let Ok(info) = crate::decode::info(&dir.join(&l.file)) else {
                continue;
            };
            let frames = info.frames_48k();
            // file frame f is at cue time f - in_frame + delay
            let shift = l.offset_ms as i64 * 48 - l.in_frame.unwrap_or(0) as i64;
            let mut q = Quant {
                reference: a.voice,
                kind,
                first: 0,
                period_milli: 0,
                per_bar: 1,
                marks: [0; QUANT_MARKS],
                n_marks: 0,
                end_fade: end,
            };
            if kind == QuantKind::Marker {
                let list = crate::markers::load(&dir, &l.file, frames);
                if list.is_empty() {
                    continue;
                }
                for (i, m) in list.iter().take(QUANT_MARKS).enumerate() {
                    q.marks[i] = m.position as i64 + shift;
                    q.n_marks = (i + 1) as u8;
                }
            } else {
                let Some(g) = crate::markers::load_grid(&dir, &l.file, frames) else {
                    continue;
                };
                q.first = g.first_beat as i64 + shift;
                q.period_milli = (g.period() * 1000.0).round() as u64;
                q.per_bar = g.beats_per_bar;
            }
            return Some(q);
        }
        None
    }

    /// Start cue `index` (the standby cue when `None`). `advance` moves the
    /// standby cue to the next one (Go).
    pub fn start(&mut self, id: &str, index: Option<usize>, advance: bool) -> Result<u64, Error> {
        let p = self.player(id)?;
        if p.kind == PlayerKind::Stream {
            return self.start_stream(id);
        }
        if p.kind != PlayerKind::Cuelist {
            return Err(Error::Conflict("this is not a cue-list player".into()));
        }
        let index = index.unwrap_or(p.standby);
        let def = p
            .cues
            .get(index)
            .ok_or_else(|| Error::NotFound(format!("cue {index}")))?
            .clone();
        let group = self.player(id)?.group;
        let tc = match &self.player(id)?.timecode {
            Some(cfg) if cfg.mode == TcMode::Follow => Some(TcLink {
                tc: cfg.generator,
                fps: cfg.fps,
                offset: cfg.link_offset(def.tc_start.as_deref())?,
            }),
            _ => None,
        };
        let start_pos = self
            .player(id)?
            .cue_point
            .filter(|(c, _)| *c == index)
            .map_or(0, |(_, pos)| pos);
        let quant = self.quant_for(id, &def);
        let (voice, length) = self.launch_at(
            &def,
            PlayOpts {
                tc,
                group: Some(group),
                looping: def.looping,
                ..PlayOpts::default()
            },
            start_pos,
            quant.map(Box::new),
        )?;
        // One copy of a cue at a time: a start of a cue that already runs fades the old copy
        // out (like Stop, but without «stopped by hand» effects) and starts it anew.
        let same: Vec<u64> = self
            .player(id)?
            .active
            .iter()
            .filter(|a| a.pad.is_none() && a.cue == index)
            .map(|a| a.voice)
            .collect();
        for v in same {
            self.send(Command::FadeOut {
                id: v,
                samples: STOP_FADE_SAMPLES,
            })?;
        }
        // Solo: the cues that run so far stop with a short fade.
        let others: Vec<u64> = if def.solo {
            self.player(id)?
                .active
                .iter()
                .filter(|a| a.pad.is_none() && a.cue != index)
                .map(|a| a.voice)
                .collect()
        } else {
            Vec::new()
        };
        for v in others {
            self.send(Command::FadeOut {
                id: v,
                samples: SOLO_FADE_SAMPLES,
            })?;
        }
        let p = self.player_mut(id)?;
        p.active.retain(|a| a.pad.is_some() || a.cue != index);
        if def.after == After::Continue {
            // the old copy's chain does not start the next cue a second time
            p.pending.retain(|&(cue, _)| cue != index + 1);
        }
        if def.solo {
            p.active.retain(|a| a.pad.is_some());
            p.pending.clear();
        }
        p.active.push(Active {
            voice,
            cue: index,
            pad: None,
            intent: Transport::Playing,
            since: Instant::now(),
            length,
            faded: false,
            by_fader: false,
        });
        if def.after == After::Continue && index + 1 < p.cues.len() {
            let due = Instant::now() + Duration::from_millis(u64::from(def.after_wait_ms));
            p.pending.push((index + 1, due));
        }
        // Go uses the point once; playing another cue lets go of it (the first cue then starts from the top again)
        if p.cue_point.is_some_and(|(c, _)| advance || c != index) {
            p.cue_point = None;
        }
        p.standby = if advance {
            // at the end of a repeating list the standby goes back to the top
            if p.repeat && index + 1 >= p.cues.len() {
                0
            } else {
                (index + 1).min(p.cues.len().saturating_sub(1))
            }
        } else {
            index
        };
        self.log_cue("start", id, index, None);
        Ok(voice)
    }

    /// Settings of a stream player, `None` for any other player.
    pub fn stream_cfg(&self, id: &str) -> Option<StreamCfg> {
        self.players
            .get(id)
            .filter(|p| p.kind == PlayerKind::Stream)
            .map(|p| p.stream.clone())
    }

    /// Settings of a stream player (edit mode). The URL is checked; the output must exist.
    pub fn set_stream(&mut self, id: &str, cfg: StreamCfg) -> Result<(), Error> {
        self.need_edit()?;
        if self.player(id)?.kind != PlayerKind::Stream {
            return Err(Error::Conflict("this is not a stream player".into()));
        }
        Self::check_stream_cfg(&cfg)?;
        self.check_owned(id, std::iter::once(cfg.output.as_str()))?;
        if !cfg.output.is_empty() && self.backend.slot(&cfg.output).is_none() {
            return Err(Error::Invalid(format!(
                "output {} does not exist",
                cfg.output
            )));
        }
        if self.player(id)?.run.is_some() {
            return Err(Error::Conflict("stop the stream first".into()));
        }
        self.player_mut(id)?.stream = cfg;
        Ok(())
    }

    fn check_stream_cfg(cfg: &StreamCfg) -> Result<(), Error> {
        if !cfg.url.is_empty() {
            crate::stream::validate_url(&cfg.url).map_err(Error::Invalid)?;
        }
        if !(STREAM_BUFFER_MIN_MS..=STREAM_BUFFER_MAX_MS).contains(&cfg.buffer_ms) {
            return Err(Error::Invalid(format!(
                "buffer: {STREAM_BUFFER_MIN_MS} to {STREAM_BUFFER_MAX_MS} ms"
            )));
        }
        if !cfg.gain.is_finite() || !(0.0..=4.0).contains(&cfg.gain) {
            return Err(Error::Invalid("level: 0 to 4".into()));
        }
        Ok(())
    }

    /// Level of a running or stopped stream player. Allowed in show mode.
    pub fn set_stream_gain(&mut self, id: &str, gain: f32) -> Result<(), Error> {
        if self.player(id)?.kind != PlayerKind::Stream {
            return Err(Error::Conflict("this is not a stream player".into()));
        }
        if !gain.is_finite() || !(0.0..=4.0).contains(&gain) {
            return Err(Error::Invalid("level: 0 to 4".into()));
        }
        let p = self.player_mut(id)?;
        p.stream.gain = gain;
        if let Some(r) = &p.run {
            r.stream
                .ctl
                .gain
                .store(gain.to_bits(), std::sync::atomic::Ordering::Relaxed);
        }
        Ok(())
    }

    fn start_stream(&mut self, id: &str) -> Result<u64, Error> {
        let p = self.player(id)?;
        if p.run.is_some() {
            return Ok(p.run.as_ref().map_or(0, |r| r.voice));
        }
        let cfg = p.stream.clone();
        let group = p.group;
        if cfg.url.is_empty() {
            return Err(Error::Invalid("the stream has no URL".into()));
        }
        if cfg.output.is_empty() {
            return Err(Error::Invalid("the stream has no output".into()));
        }
        let slot = self
            .backend
            .slot(&cfg.output)
            .ok_or_else(|| Error::Invalid(format!("output {} does not exist", cfg.output)))?;
        let channels = self
            .backend
            .defs()
            .iter()
            .find(|d| d.key == cfg.output)
            .map_or(2, |d| d.channels);
        let running = self.players.values().filter(|p| p.run.is_some()).count();
        if running >= crate::engine::MAX_STREAMS {
            return Err(Error::Conflict(format!(
                "{} streams are already running, the limit is reached",
                crate::engine::MAX_STREAMS
            )));
        }
        let (src, stream) = crate::stream::Stream::start(
            crate::stream::StreamSettings {
                url: cfg.url.clone(),
                buffer_ms: cfg.buffer_ms,
                out_channels: channels,
            },
            slot,
            Some(group),
            cfg.gain,
        );
        let voice = self.next_voice;
        self.next_voice += 1;
        if let Err(e) = self.send(Command::PlayStream {
            id: voice,
            src: Box::new(src),
        }) {
            stream.stop();
            return Err(e);
        }
        self.player_mut(id)?.run = Some(StreamRun { voice, stream });
        Ok(voice)
    }

    fn stop_stream(&mut self, id: &str) -> Result<(), Error> {
        if let Some(r) = self.player_mut(id)?.run.take() {
            r.stream.stop();
            self.send(Command::StopStream {
                id: r.voice,
                samples: STOP_FADE_SAMPLES,
            })?;
        }
        Ok(())
    }

    /// Build and start a voice. Returns its id and the length in frames.
    fn launch(&mut self, def: &CueDef, opts: PlayOpts) -> Result<(u64, u64), Error> {
        self.launch_at(def, opts, 0, None)
    }

    /// Like `launch`, starting `start_pos` frames into the cue (below its length).
    fn launch_at(
        &mut self,
        def: &CueDef,
        opts: PlayOpts,
        start_pos: u64,
        quant: Option<Box<crate::engine::Quant>>,
    ) -> Result<(u64, u64), Error> {
        let (mut cue, length) = self.build_cue(def)?;
        if opts.looping {
            cue.join_loop();
        }
        let running = self
            .engine
            .shared()
            .voices
            .load(std::sync::atomic::Ordering::Relaxed) as usize;
        let known: usize = self.players.values().map(|p| p.active.len()).sum();
        if running.max(known) >= crate::engine::MAX_VOICES {
            return Err(Error::Conflict(format!(
                "{} cues are already running, the limit is reached",
                crate::engine::MAX_VOICES
            )));
        }
        let voice = self.next_voice;
        self.next_voice += 1;
        self.send(Command::Play {
            id: voice,
            cue: Box::new(cue),
            start_pos: start_pos.min(length.saturating_sub(1)),
            opts,
            quant,
        })?;
        Ok((voice, length))
    }

    // ---- timecode -----------------------------------------------------------

    fn check_timecodes<'a>(
        players: impl Iterator<Item = (PlayerKind, &'a Option<TimecodeCfg>)>,
        outputs: &[OutputDef],
    ) -> Result<(), Error> {
        let mut used = std::collections::BTreeSet::new();
        let mut main_fps: Option<Fps> = None;
        for (kind, cfg) in players {
            let Some(cfg) = cfg else { continue };
            // players on the main LTC share one generator (and so one frame rate)
            let shared = cfg.output == crate::ownership::MAIN_LTC_KEY;
            if shared {
                if main_fps.is_some_and(|f| f != cfg.fps) {
                    return Err(Error::Invalid(
                        "all players on the main LTC need the same frame rate".into(),
                    ));
                }
                main_fps = Some(cfg.fps);
            }
            if cfg.generator >= MAX_TC || (!shared && !used.insert(cfg.generator)) {
                return Err(Error::Invalid(format!(
                    "timecode generator {} is twice or not below {MAX_TC}",
                    cfg.generator
                )));
            }
            cfg.start_pos()?;
            if cfg.delay_ms > MAX_TC_DELAY_MS {
                return Err(Error::Invalid(format!(
                    "the timecode delay is at most {} s",
                    MAX_TC_DELAY_MS / 1000
                )));
            }
            if cfg.delay_ms > 0 && cfg.mode != TcMode::Follow {
                return Err(Error::Invalid(
                    "the timecode delay only works when the timecode follows the cues".into(),
                ));
            }
            let _ = kind; // follow mode works for cue lists and for cartwalls (the last tile that starts drives it)
            let ok = outputs
                .iter()
                .any(|d| d.key == cfg.output && d.ltc == Some(cfg.generator) && d.channels == 1);
            if !ok {
                return Err(Error::Invalid(format!(
                    "output {} is not the LTC output of generator {}",
                    cfg.output, cfg.generator
                )));
            }
        }
        Ok(())
    }

    /// Set (or with `None` remove) the timecode of a player. Edit mode, player
    /// stopped. The LTC output must exist (`ltc` = the generator number).
    pub fn set_timecode(&mut self, id: &str, cfg: Option<TimecodeCfg>) -> Result<(), Error> {
        self.need_edit()?;
        let kind = self.player(id)?.kind;
        if !self.player(id)?.active.is_empty() {
            return Err(Error::Conflict(
                "stop the player before changing its timecode".into(),
            ));
        }
        if let Some(c) = &cfg {
            self.check_owned(id, std::iter::once(c.output.as_str()))?;
        }
        let others: Vec<(PlayerKind, Option<TimecodeCfg>)> = self
            .players
            .iter()
            .filter(|(k, _)| k.as_str() != id)
            .map(|(_, p)| (p.kind, p.timecode.clone()))
            .chain([(kind, cfg.clone())])
            .collect();
        Self::check_timecodes(others.iter().map(|(k, c)| (*k, c)), &self.backend.defs())?;
        if let Some(cfg) = &cfg {
            // the own starts of cues and tiles must fit the frame rate
            let p = self.player(id)?;
            for c in p
                .cues
                .iter()
                .chain(p.banks.iter().flat_map(|b| b.pads.iter().map(|d| &d.cue)))
            {
                if let Some(l) = &c.tc_start {
                    cfg.start_pos_of(l)?;
                }
            }
        }
        if let Some(old) = self.player(id)?.timecode.clone() {
            let shared = self.players.iter().any(|(k, p)| {
                k != id
                    && p.timecode
                        .as_ref()
                        .is_some_and(|t| t.generator == old.generator)
            });
            if !shared {
                self.send(Command::TcReset { tc: old.generator })?;
            }
        }
        self.player_mut(id)?.timecode = cfg;
        Ok(())
    }

    fn tc_cfg(&self, id: &str) -> Result<TimecodeCfg, Error> {
        self.player(id)?
            .timecode
            .clone()
            .ok_or_else(|| Error::Conflict(format!("player {id} has no timecode")))
    }

    /// Start the timecode of a player in free-run mode at `from` (a label) or at
    /// its start label. Allowed in both modes.
    pub fn tc_start(&mut self, id: &str, from: Option<&str>) -> Result<(), Error> {
        let mut cfg = self.tc_cfg(id)?;
        if cfg.mode != TcMode::Free {
            return Err(Error::Conflict(
                "this timecode follows the cues; it starts with them".into(),
            ));
        }
        if let Some(f) = from {
            cfg.start = f.to_string();
        }
        let pos = cfg.start_pos()?;
        self.send(Command::TcRun {
            tc: cfg.generator,
            pos,
            fps: cfg.fps,
        })
    }

    /// Stop the free-run timecode (the value stays).
    pub fn tc_stop(&mut self, id: &str) -> Result<(), Error> {
        let cfg = self.tc_cfg(id)?;
        if cfg.mode != TcMode::Free {
            return Err(Error::Conflict(
                "this timecode follows the cues; it stops with them".into(),
            ));
        }
        self.send(Command::TcStop { tc: cfg.generator })
    }

    /// The label to show and whether it runs. Before the first start: the start label.
    fn tc_value(&self, cfg: &TimecodeCfg) -> (String, bool) {
        match self.engine.shared().tc(cfg.generator) {
            Some(i) if i.fps == cfg.fps => (
                cfg.fps.label_of(cfg.fps.frame_at(i.pos)).to_string(),
                i.running,
            ),
            _ => (
                Tc::parse(&cfg.start, cfg.fps)
                    .unwrap_or_default()
                    .to_string(),
                false,
            ),
        }
    }

    // ---- cartwall ---------------------------------------------------------

    fn check_banks(banks: &[Bank]) -> Result<(), Error> {
        if banks.len() > MAX_BANKS {
            return Err(Error::Invalid(format!("more than {MAX_BANKS} banks")));
        }
        for b in banks {
            if !(1..=16).contains(&b.rows) || !(1..=16).contains(&b.cols) {
                return Err(Error::Invalid("a bank has 1 to 16 rows and columns".into()));
            }
            let mut seen = std::collections::BTreeSet::new();
            for p in &b.pads {
                if p.index >= b.rows * b.cols || !seen.insert(p.index) {
                    return Err(Error::Invalid(format!(
                        "pad index {} is outside the grid or used twice",
                        p.index
                    )));
                }
                if p.fade_in_ms > MAX_FADE_MS || p.fade_out_ms > MAX_FADE_MS {
                    return Err(Error::Invalid(format!(
                        "fades are at most {MAX_FADE_MS} ms"
                    )));
                }
                if p.group
                    .as_ref()
                    .is_some_and(|g| g.is_empty() || g.len() > 32)
                {
                    return Err(Error::Invalid("group names have 1 to 32 characters".into()));
                }
            }
        }
        Ok(())
    }

    /// Replace the banks of a cartwall player (edit mode, nothing playing).
    pub fn set_banks(&mut self, id: &str, banks: Vec<Bank>) -> Result<(), Error> {
        self.need_edit()?;
        if self.player(id)?.kind != PlayerKind::Cartwall {
            return Err(Error::Conflict("this is not a cartwall player".into()));
        }
        if !self.player(id)?.active.is_empty() {
            return Err(Error::Conflict(
                "stop the player before changing its pads".into(),
            ));
        }
        Self::check_banks(&banks)?;
        let mut banks = banks;
        for pad in banks.iter_mut().flat_map(|b| b.pads.iter_mut()) {
            pad.fader = std::mem::take(&mut pad.fader)
                .checked_for_pad()
                .map_err(Error::Invalid)?;
        }
        let cues: Vec<CueDef> = banks
            .iter()
            .flat_map(|b| b.pads.iter().map(|p| p.cue.clone()))
            .collect();
        self.check_owned(
            id,
            cues.iter()
                .flat_map(|c| c.layers.iter().flat_map(LayerDef::output_keys)),
        )?;
        self.validate_cues(&cues, &self.backend.defs(), self.player(id)?.panning)?;
        Self::check_cue_starts(self.player(id)?.timecode.as_ref(), &cues)?;
        self.player_mut(id)?.banks = banks;
        let keep = self.files_in_use();
        self.clips.retain(&keep);
        Ok(())
    }

    fn pad(&self, id: &str, bank: usize, index: usize) -> Result<PadDef, Error> {
        let p = self.player(id)?;
        if p.kind != PlayerKind::Cartwall {
            return Err(Error::Conflict("this is not a cartwall player".into()));
        }
        p.banks
            .get(bank)
            .and_then(|b| b.pads.iter().find(|pad| pad.index == index))
            .cloned()
            .ok_or_else(|| Error::NotFound(format!("pad {bank}/{index}")))
    }

    /// Fade out the running voices of a player that match `which`, and forget them.
    fn fade_where(
        &mut self,
        id: &str,
        samples: u32,
        which: impl Fn(&Active) -> bool,
    ) -> Result<(), Error> {
        let voices: Vec<u64> = self
            .player(id)?
            .active
            .iter()
            .filter(|a| which(a))
            .map(|a| a.voice)
            .collect();
        for v in &voices {
            self.send(Command::FadeOut { id: *v, samples })?;
        }
        self.player_mut(id)?
            .active
            .retain(|a| !voices.contains(&a.voice));
        Ok(())
    }

    /// A pad is pressed. Returns the voice when something started.
    pub fn press(&mut self, id: &str, bank: usize, index: usize) -> Result<Option<u64>, Error> {
        self.press_by(id, bank, index, false)
    }

    /// A pad starts: by a press (`by_fader` false) or because its fader opened. A fader that opens
    /// never toggles or stops a running pad.
    fn press_by(
        &mut self,
        id: &str,
        bank: usize,
        index: usize,
        by_fader: bool,
    ) -> Result<Option<u64>, Error> {
        let pad = self.pad(id, bank, index)?;
        let key = Some((bank, index));
        let out_samples = pad.fade_out_ms.saturating_mul(48);
        let instances = self
            .player(id)?
            .active
            .iter()
            .filter(|a| a.pad == key)
            .count();
        if instances > 0 {
            let end = |s: &mut Self| s.fade_where(id, out_samples, |a| a.pad == key);
            match (pad.mode, pad.retrigger) {
                (PadMode::Toggle, _) | (_, Retrigger::Stop) => {
                    if by_fader {
                        return Ok(None);
                    }
                    end(self)?;
                    self.log_cue("stop", id, 0, key);
                    return Ok(None);
                }
                (_, Retrigger::Ignore) => return Ok(None),
                (_, Retrigger::Restart) => {
                    self.fade_where(id, RESTART_FADE_SAMPLES, |a| a.pad == key)?;
                }
                (_, Retrigger::Overlay) => {
                    if instances >= MAX_PAD_INSTANCES {
                        // the oldest instance goes (they are kept in the order they started)
                        if let Some(oldest) = self
                            .player(id)?
                            .active
                            .iter()
                            .find(|a| a.pad == key)
                            .map(|a| a.voice)
                        {
                            self.fade_where(id, RESTART_FADE_SAMPLES, |a| a.voice == oldest)?;
                        }
                    }
                }
            }
        }
        // Choke: a new pad of the group stops the others of the group.
        if let Some(group) = &pad.group {
            let others: Vec<(usize, usize)> = self
                .player(id)?
                .banks
                .iter()
                .enumerate()
                .flat_map(|(bi, b)| {
                    b.pads
                        .iter()
                        .filter(|p| p.group.as_ref() == Some(group))
                        .map(move |p| (bi, p.index))
                })
                .filter(|k| Some(*k) != key)
                .collect();
            self.fade_where(id, out_samples.max(RESTART_FADE_SAMPLES), |a| {
                a.pad.is_some_and(|k| others.contains(&k))
            })?;
        }
        let opts = PlayOpts {
            looping: pad.mode == PadMode::Loop,
            fade_in: pad.fade_in_ms.saturating_mul(48),
            tc: match &self.player(id)?.timecode {
                Some(cfg) if cfg.mode == TcMode::Follow => Some(TcLink {
                    tc: cfg.generator,
                    fps: cfg.fps,
                    offset: cfg.link_offset(pad.cue.tc_start.as_deref())?,
                }),
                _ => None,
            },
            group: Some(self.player(id)?.group),
        };
        let (voice, length) = self.launch(&pad.cue, opts)?;
        self.player_mut(id)?.active.push(Active {
            voice,
            cue: 0,
            pad: key,
            intent: Transport::Playing,
            since: Instant::now(),
            length,
            faded: false,
            by_fader,
        });
        self.log_cue("start", id, 0, key);
        Ok(Some(voice))
    }

    /// The fader of a pad opened: start it (a new instance on top when the pad overlays).
    pub fn pad_fader_open(
        &mut self,
        id: &str,
        bank: usize,
        index: usize,
        cfg: &crate::events::FaderCfg,
    ) -> Result<(), Error> {
        if cfg.on_open == crate::events::OnOpen::None || self.pad(id, bank, index).is_err() {
            return Ok(());
        }
        self.press_by(id, bank, index, true).map(|_| ())
    }

    /// The fader of a pad closed: the instances it started fade out (or stop); a pad started by hand
    /// keeps playing.
    pub fn pad_fader_close(
        &mut self,
        id: &str,
        bank: usize,
        index: usize,
        cfg: &crate::events::FaderCfg,
    ) -> Result<(), Error> {
        use crate::events::OnClose;
        let Ok(pad) = self.pad(id, bank, index) else {
            return Ok(());
        };
        let samples = match cfg.on_close {
            OnClose::Fade => pad.fade_out_ms.saturating_mul(48),
            OnClose::Stop => RESTART_FADE_SAMPLES,
            _ => return Ok(()),
        };
        let key = Some((bank, index));
        let was = self
            .player(id)?
            .active
            .iter()
            .any(|a| a.pad == key && a.by_fader);
        self.fade_where(id, samples, |a| a.pad == key && a.by_fader)?;
        if was {
            self.log_cue("stop", id, 0, key);
        }
        Ok(())
    }

    /// Fader Start of one pad (edit mode, nothing playing).
    pub fn set_pad_fader(
        &mut self,
        id: &str,
        bank: usize,
        index: usize,
        cfg: crate::events::FaderCfg,
    ) -> Result<(), Error> {
        self.need_edit()?;
        let cfg = cfg.checked_for_pad().map_err(Error::Invalid)?;
        self.pad(id, bank, index)?;
        let pad = self
            .player_mut(id)?
            .banks
            .get_mut(bank)
            .and_then(|b| b.pads.iter_mut().find(|p| p.index == index))
            .ok_or_else(|| Error::NotFound(format!("pad {bank}/{index}")))?;
        pad.fader = cfg;
        Ok(())
    }

    /// The pads with Fader Start switched on: (follower id, bank, index, setting). The id is
    /// `pad:<player>:<bank>:<index>`.
    pub fn fader_pads(&self) -> Vec<(String, usize, usize, crate::events::FaderCfg)> {
        let mut out = Vec::new();
        for (id, p) in &self.players {
            for (bi, b) in p.banks.iter().enumerate() {
                for pad in b.pads.iter().filter(|d| d.fader.enabled) {
                    out.push((
                        pad_fader_id(id, bi, pad.index),
                        bi,
                        pad.index,
                        pad.fader.clone(),
                    ));
                }
            }
        }
        out
    }

    /// A pad is released: only a gate pad reacts, it stops with its fade-out.
    pub fn release(&mut self, id: &str, bank: usize, index: usize) -> Result<(), Error> {
        let pad = self.pad(id, bank, index)?;
        if pad.mode == PadMode::Gate {
            let key = Some((bank, index));
            let was = self.player(id)?.active.iter().any(|a| a.pad == key);
            self.fade_where(id, pad.fade_out_ms.saturating_mul(48), |a| a.pad == key)?;
            if was {
                self.log_cue("stop", id, 0, key);
            }
        }
        Ok(())
    }

    pub fn select(&mut self, id: &str, index: usize) -> Result<(), Error> {
        let p = self.player_mut(id)?;
        if index >= p.cues.len() {
            return Err(Error::NotFound(format!("cue {index}")));
        }
        if p.cue_point.is_some_and(|(c, _)| c != index) {
            p.cue_point = None;
        }
        p.standby = index;
        Ok(())
    }

    /// Move the standby cue by `delta` (clamped to the list).
    pub fn step(&mut self, id: &str, delta: i64) -> Result<(), Error> {
        let p = self.player_mut(id)?;
        let last = p.cues.len().saturating_sub(1) as i64;
        let to = (p.standby as i64 + delta).clamp(0, last) as usize;
        if p.cue_point.is_some_and(|(c, _)| c != to) {
            p.cue_point = None;
        }
        p.standby = to;
        Ok(())
    }

    /// The cue point of the player (cuelist): where Play starts `cue` (the standby cue when `None`) and
    /// where Stop returns to. `position` in frames of the cue; `None` clears it. Not an edit-mode change.
    pub fn set_cue_point(
        &mut self,
        id: &str,
        cue: Option<usize>,
        position: Option<u64>,
    ) -> Result<(), Error> {
        let p = self.player(id)?;
        if p.kind != PlayerKind::Cuelist {
            return Err(Error::Conflict("this is not a cue-list player".into()));
        }
        let Some(position) = position else {
            self.player_mut(id)?.cue_point = None;
            return Ok(());
        };
        let index = cue.unwrap_or(p.standby);
        let def = p
            .cues
            .get(index)
            .ok_or_else(|| Error::NotFound(format!("cue {index}")))?
            .clone();
        let (_, length) = self.build_cue(&def)?;
        if position >= length {
            return Err(Error::Invalid(format!(
                "the cue point must be inside the cue (0 to {} frames)",
                length.saturating_sub(1)
            )));
        }
        self.player_mut(id)?.cue_point = Some((index, position));
        Ok(())
    }

    pub fn pause(&mut self, id: &str) -> Result<(), Error> {
        if self.player(id)?.kind == PlayerKind::Stream {
            return Err(Error::Conflict(
                "a stream cannot be paused, stop it instead".into(),
            ));
        }
        let voices = self.voices_where(id, Transport::Playing)?;
        for v in &voices {
            self.send(Command::Pause { id: *v })?;
        }
        self.set_intent(id, &voices, Transport::Paused)
    }

    pub fn resume(&mut self, id: &str) -> Result<(), Error> {
        let voices = self.voices_where(id, Transport::Paused)?;
        for v in &voices {
            self.send(Command::Resume { id: *v })?;
        }
        self.set_intent(id, &voices, Transport::Playing)
    }

    /// Stop one cue of a cue-list player with the normal fade; the other running cues play on.
    /// Like Stop, a cue with `stop_advance` moves the standby on when it is stopped by hand.
    pub fn stop_cue(&mut self, id: &str, index: usize) -> Result<(), Error> {
        let p = self.player(id)?;
        if p.kind != PlayerKind::Cuelist {
            return Err(Error::Conflict("only a cue list has cues to stop".into()));
        }
        let voices: Vec<u64> = p
            .active
            .iter()
            .filter(|a| a.pad.is_none() && a.cue == index)
            .map(|a| a.voice)
            .collect();
        if voices.is_empty() {
            return Ok(());
        }
        for v in &voices {
            self.send(Command::FadeOut {
                id: *v,
                samples: STOP_FADE_SAMPLES,
            })?;
        }
        self.log_cue("stop", id, index, None);
        let p = self.player_mut(id)?;
        p.active.retain(|a| a.pad.is_some() || a.cue != index);
        // a «continue» chain of this cue does not start the next one any more
        if p.cues
            .get(index)
            .is_some_and(|d| d.after == After::Continue)
        {
            p.pending.retain(|&(cue, _)| cue != index + 1);
        }
        if p.cues.get(index).is_some_and(|d| d.stop_advance) {
            p.standby = if index + 1 < p.cues.len() {
                index + 1
            } else if p.repeat {
                0
            } else {
                index
            };
        }
        Ok(())
    }

    pub fn stop(&mut self, id: &str) -> Result<(), Error> {
        self.stop_stream(id)?;
        let voices: Vec<u64> = self.player(id)?.active.iter().map(|a| a.voice).collect();
        let running: Vec<(usize, Option<(usize, usize)>)> = self
            .player(id)?
            .active
            .iter()
            .map(|a| (a.cue, a.pad))
            .collect();
        for (cue, pad) in running {
            self.log_cue("stop", id, cue, pad);
        }
        for v in &voices {
            self.send(Command::FadeOut {
                id: *v,
                samples: STOP_FADE_SAMPLES,
            })?;
        }
        let p = self.player_mut(id)?;
        // «When stopped by hand: continue with the next cue»: the cue started last decides
        if p.kind == PlayerKind::Cuelist {
            if let Some(cue) = p
                .active
                .iter()
                .rev()
                .find(|a| a.pad.is_none())
                .map(|a| a.cue)
                .filter(|c| p.cues.get(*c).is_some_and(|d| d.stop_advance))
            {
                p.standby = if cue + 1 < p.cues.len() {
                    cue + 1
                } else if p.repeat {
                    0
                } else {
                    cue
                };
            }
        }
        p.active.clear();
        p.pending.clear();
        p.waiting = None;
        Ok(())
    }

    /// Move every running cue of the player to `position` frames.
    pub fn seek(&mut self, id: &str, position: u64) -> Result<(), Error> {
        let active: Vec<(u64, u64)> = self
            .player(id)?
            .active
            .iter()
            .map(|a| (a.voice, a.length))
            .collect();
        for (voice, length) in active {
            self.send(Command::Seek {
                id: voice,
                pos: position.min(length),
            })?;
        }
        Ok(())
    }

    /// Panic: every player stops with a short fade. The cue lists and the standby
    /// cues stay as they are.
    pub fn panic(&mut self) -> Result<(), Error> {
        // a timecode that should keep running lets go of its voices first
        let keep: Vec<u64> = self
            .players
            .values()
            .filter(|p| {
                p.timecode
                    .as_ref()
                    .is_some_and(|c| c.on_panic == TcOnPanic::Run)
            })
            .flat_map(|p| p.active.iter().map(|a| a.voice))
            .collect();
        for id in keep {
            self.send(Command::TcUnlink { id })?;
        }
        let stop: Vec<usize> = self
            .players
            .values()
            .filter_map(|p| p.timecode.as_ref())
            .filter(|c| c.mode == TcMode::Free && c.on_panic == TcOnPanic::Stop)
            .map(|c| c.generator)
            .collect();
        for tc in stop {
            self.send(Command::TcStop { tc })?;
        }
        self.send(Command::FadeAll {
            samples: PANIC_FADE_SAMPLES,
        })?;
        let running: Vec<LogItem> = self
            .players
            .iter()
            .flat_map(|(id, p)| p.active.iter().map(move |a| (id.clone(), a.cue, a.pad)))
            .collect();
        for (id, cue, pad) in running {
            self.log_cue("panic", &id, cue, pad);
        }
        for p in self.players.values_mut() {
            p.active.clear();
            p.pending.clear();
            p.waiting = None;
            if let Some(r) = p.run.take() {
                r.stream.stop();
            }
        }
        Ok(())
    }

    /// Change a layer while it plays or not (level and mute are allowed in both
    /// modes).
    pub fn set_layer(
        &mut self,
        id: &str,
        cue: usize,
        layer: usize,
        gain: f32,
        mute: bool,
    ) -> Result<(), Error> {
        if !gain.is_finite() || !(0.0..=16.0).contains(&gain) {
            return Err(Error::Invalid("gain must be 0 to 16 (linear)".into()));
        }
        let p = self.player_mut(id)?;
        let c = p
            .cues
            .get_mut(cue)
            .ok_or_else(|| Error::NotFound(format!("cue {cue} layer {layer}")))?;
        // a layer with a routing is several layers of the engine, one per output
        let base: usize = c
            .layers
            .iter()
            .take(layer)
            .map(LayerDef::engine_layers)
            .sum();
        let l = c
            .layers
            .get_mut(layer)
            .ok_or_else(|| Error::NotFound(format!("cue {cue} layer {layer}")))?;
        let count = l.engine_layers();
        l.gain = gain;
        l.mute = mute;
        let voices: Vec<u64> = p
            .active
            .iter()
            .filter(|a| a.cue == cue)
            .map(|a| a.voice)
            .collect();
        for v in voices {
            for sub in base..base + count {
                self.send(Command::SetLayer {
                    id: v,
                    layer: sub,
                    gain,
                    mute,
                })?;
            }
        }
        Ok(())
    }

    fn voices_where(&self, id: &str, state: Transport) -> Result<Vec<u64>, Error> {
        Ok(self
            .player(id)?
            .active
            .iter()
            .filter(|a| a.intent == state)
            .map(|a| a.voice)
            .collect())
    }

    fn set_intent(&mut self, id: &str, voices: &[u64], state: Transport) -> Result<(), Error> {
        for a in &mut self.player_mut(id)?.active {
            if voices.contains(&a.voice) {
                a.intent = state;
                a.since = Instant::now();
            }
        }
        Ok(())
    }

    // ---- observation --------------------------------------------------------

    /// Forget cues the engine finished. Returns `true` when something changed.
    /// Call it regularly (the API does, ten times a second).
    pub fn poll(&mut self) -> bool {
        let shared = self.engine.shared().clone();
        let mut changed = false;
        let now = Instant::now();
        let mut due: Vec<(String, usize)> = Vec::new();
        // what the session does by itself is «auto» in the as-run log
        self.set_source("auto");
        let mut finished: Vec<LogItem> = Vec::new();
        for (id, p) in &mut self.players {
            let before = p.active.len();
            let mut ended: Vec<usize> = Vec::new();
            p.active.retain_mut(|a| {
                if let Some(v) = shared.voice(a.voice) {
                    a.faded |= v.fading;
                }
                let alive = shared.voice(a.voice).is_some() || a.since.elapsed() < SETTLE;
                if !alive && a.pad.is_none() && !a.faded {
                    ended.push(a.cue);
                }
                if !alive && !a.faded {
                    finished.push((id.clone(), a.cue, a.pad));
                }
                alive
            });
            changed |= p.active.len() != before;
            // The next cue starts when this one has ended on its own and it follows (set to
            // «Follow», or «Like the player» with Auto Continue on); a hold point and a stop by
            // hand (or a solo) take it out of the list before. «Repeat list» only wraps: when the
            // last cue is over the standby goes back to the first one, which starts only when that
            // last cue follows (endless run).
            for cue in ended {
                if let Some(def) = p.cues.get(cue) {
                    if def.looping {
                        continue;
                    }
                    let follows = def.after.effective(p.auto_continue) == After::Follow;
                    let wait = Duration::from_millis(u64::from(def.after_wait_ms));
                    if cue + 1 < p.cues.len() {
                        if follows {
                            p.pending.push((cue + 1, now + wait));
                        }
                    } else if p.repeat {
                        if follows {
                            p.pending.push((0, now + wait));
                        } else if p.standby != 0 {
                            p.standby = 0;
                            changed = true;
                        }
                    }
                }
            }
            // Nothing starts by itself while the player is paused.
            let paused = p
                .active
                .iter()
                .any(|a| shared.voice(a.voice).is_some_and(|i| i.paused));
            if !paused {
                p.pending.retain(|&(cue, at)| {
                    if at <= now {
                        due.push((id.clone(), cue));
                        false
                    } else {
                        true
                    }
                });
            }
        }
        for (id, cue, pad) in finished {
            self.log_cue("end", &id, cue, pad);
        }
        for (id, cue) in due {
            match self.start_checked(&id, Some(cue), true) {
                Ok(_) => changed = true,
                Err(e) => tracing::warn!(player = %id, cue, error = %e, "automatic start failed"),
            }
        }
        changed |= self.run_waiting();
        self.manage_memory();
        self.engine.drain_garbage();
        changed
    }

    pub fn snapshot(&self) -> Snapshot {
        let shared = self.engine.shared();
        let players = self
            .ordered()
            .into_iter()
            .map(|(id, p)| {
                let active: Vec<ActiveState> = p
                    .active
                    .iter()
                    .map(|a| {
                        let info = shared.voice(a.voice);
                        ActiveState {
                            voice: a.voice,
                            cue: a.cue,
                            pad: a.pad,
                            // Right after a command the intended state counts; the
                            // engine needs a block to follow.
                            state: match info {
                                _ if a.since.elapsed() < SETTLE => a.intent,
                                Some(i) if i.paused => Transport::Paused,
                                Some(_) => Transport::Playing,
                                None => a.intent,
                            },
                            position: info.map_or(0, |i| i.pos),
                            length: a.length,
                        }
                    })
                    .collect();
                let state =
                    if p.run.is_some() || active.iter().any(|a| a.state == Transport::Playing) {
                        Transport::Playing
                    } else if active.iter().any(|a| a.state == Transport::Paused) {
                        Transport::Paused
                    } else {
                        Transport::Stopped
                    };
                PlayerState {
                    id: id.clone(),
                    name: p.name.clone(),
                    kind: p.kind,
                    banks: p.banks.clone(),
                    cues: p.cues.clone(),
                    standby: p.standby,
                    cue_point: p
                        .cue_point
                        .map(|(cue, position)| CuePoint { cue, position }),
                    repeat: p.repeat,
                    auto_continue: p.auto_continue,
                    save_memory: p.save_memory,
                    memory_window: p.memory_window,
                    loading: p.waiting.map(|w| w.cue),
                    load_error: p.load_error.clone(),
                    panel: p.panel.clone(),
                    fader: p.fader.clone(),
                    state,
                    active,
                    group: p.group,
                    panning: p.panning,
                    live_mute: p.live_mute,
                    stream: (p.kind == PlayerKind::Stream).then(|| {
                        let (info, fill) = p.run.as_ref().map_or_else(
                            || (crate::stream::StreamInfo::default(), 0.0),
                            |r| r.stream.status(),
                        );
                        StreamState {
                            cfg: p.stream.clone(),
                            phase: if p.run.is_some() {
                                info.phase
                            } else {
                                "idle".into()
                            },
                            error: info.error,
                            format: info.format,
                            fill_ms: fill as u32,
                            underruns: p.run.as_ref().map_or(0, |r| {
                                r.stream
                                    .ctl
                                    .underruns
                                    .load(std::sync::atomic::Ordering::Relaxed)
                            }),
                            peak_db: p.run.as_ref().map_or([-120.0; 2], |r| r.stream.peaks_db()),
                        }
                    }),
                    web: WebState {
                        enabled: p.web.enabled,
                        port: p.web.port,
                        password_set: p.web.password_hash.is_some(),
                    },
                    timecode: p.timecode.as_ref().map(|cfg| {
                        let (value, running) = self.tc_value(cfg);
                        let dup = if cfg.mode == TcMode::Follow && p.kind == PlayerKind::Cuelist {
                            cfg.duplicate_starts(&p.cues)
                        } else {
                            Vec::new()
                        };
                        TimecodeState {
                            duplicate_starts: dup,
                            cfg: cfg.clone(),
                            value,
                            running,
                        }
                    }),
                }
            })
            .collect();
        Snapshot {
            mode: self.mode,
            outputs: self.backend.defs(),
            ltc_mute: self.ltc_muted(),
            players,
        }
    }

    /// Peak per output and channel since the last call, in dBFS (`-inf` is
    /// reported as -120). Only one caller (the ticker) may use this.
    pub fn meters(&self) -> BTreeMap<String, Vec<f32>> {
        let shared = self.engine.shared();
        self.backend
            .defs()
            .into_iter()
            .filter_map(|d| {
                let slot = self.backend.slot(&d.key)?;
                let peaks = (0..d.channels)
                    .map(|c| {
                        let p = shared.take_peak(slot, c);
                        if p > 1e-6 {
                            (20.0 * p.log10()).max(-120.0)
                        } else {
                            -120.0
                        }
                    })
                    .collect();
                Some((d.key, peaks))
            })
            .collect()
    }

    /// Stop everything and release the outputs (shutdown).
    pub fn shutdown(&mut self) {
        let _ = self.engine.send(Command::StopAll);
        self.backend.release_all(&mut self.engine);
        for p in self.players.values_mut() {
            p.active.clear();
            if let Some(r) = p.run.take() {
                r.stream.stop();
            }
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::engine::{EngineConfig, Output, Sink};
    use std::sync::atomic::Ordering;

    /// Collects what an output wrote.
    #[derive(Clone, Default)]
    pub struct Recorder(pub Arc<Mutex<Vec<f32>>>);

    impl Sink for Recorder {
        fn write(&mut self, _start: u64, count: usize, planar: &[f32]) -> Result<(), String> {
            // Channel 0 only, that is enough to see level and silence.
            self.0.lock().unwrap().extend_from_slice(&planar[..count]);
            Ok(())
        }
    }

    pub struct Fake {
        outs: Vec<(OutputDef, usize)>,
        pub rec: Recorder,
    }

    impl Fake {
        pub fn new() -> Self {
            Self {
                outs: Vec::new(),
                rec: Recorder::default(),
            }
        }
    }

    impl OutputBackend for Fake {
        fn defs(&self) -> Vec<OutputDef> {
            self.outs.iter().map(|(d, _)| d.clone()).collect()
        }
        fn slot(&self, key: &str) -> Option<usize> {
            self.outs
                .iter()
                .find(|(d, _)| d.key == key)
                .map(|(_, s)| *s)
        }
        fn apply(
            &mut self,
            engine: &mut Engine,
            wanted: &[OutputDef],
        ) -> Result<ApplyReport, String> {
            let mut report = ApplyReport::default();
            self.outs.retain(|(d, slot)| {
                let keep = wanted.iter().any(|w| w.key == d.key);
                if !keep {
                    let _ = engine.send(Command::SetOutput {
                        slot: *slot,
                        output: None,
                    });
                    report.removed.push(d.key.clone());
                }
                keep
            });
            for w in wanted {
                if let Some((d, _)) = self.outs.iter_mut().find(|(d, _)| d.key == w.key) {
                    if d != w {
                        *d = w.clone();
                        report.relabelled.push(w.key.clone());
                    }
                    continue;
                }
                let slot = (0..128)
                    .find(|s| !self.outs.iter().any(|(_, o)| o == s))
                    .unwrap();
                let out = match w.ltc {
                    Some(tc) => Output::ltc(Box::new(self.rec.clone()), tc, 240)?,
                    None => Output::new(Box::new(self.rec.clone()), w.channels, 240)?,
                };
                engine.send(Command::SetOutput {
                    slot,
                    output: Some(Box::new(out)),
                })?;
                self.outs.push((w.clone(), slot));
                report.added.push(w.key.clone());
            }
            Ok(report)
        }
        fn release_all(&mut self, _engine: &mut Engine) {
            self.outs.clear();
        }
    }

    pub fn wav(dir: &Path, name: &str, channels: u16, frames: usize, value: f32) {
        let spec = hound::WavSpec {
            channels,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut w = hound::WavWriter::create(dir.join(name), spec).unwrap();
        for _ in 0..frames * usize::from(channels) {
            w.write_sample(value).unwrap();
        }
        w.finalize().unwrap();
    }

    pub fn out(key: &str, channels: usize) -> OutputDef {
        OutputDef {
            player: None,
            kind: None,
            key: key.into(),
            label: key.into(),
            channels,
            ltc: None,
        }
    }

    pub fn session() -> (Session, tempfile::TempDir, Recorder) {
        let dir = tempfile::tempdir().unwrap();
        wav(dir.path(), "long.wav", 2, 48_000 * 5, 0.5);
        wav(dir.path(), "short.wav", 1, 480, 0.5);
        let engine = Engine::start(EngineConfig::default()).unwrap();
        let fake = Fake::new();
        let rec = fake.rec.clone();
        let clips = Arc::new(ClipCache::new(dir.path().to_path_buf()));
        let mut s = Session::new(engine, Box::new(fake), clips);
        s.apply_outputs(&[out("main", 2), out("aux", 1)]).unwrap();
        (s, dir, rec)
    }

    pub fn cue(name: &str, file: &str, output: &str) -> CueDef {
        CueDef {
            name: name.into(),
            layers: vec![LayerDef {
                name: String::new(),
                file: file.into(),
                output: output.into(),
                gain: 1.0,
                mute: false,
                in_frame: None,
                out_frame: None,
                fade_in_ms: 0,
                fade_out_ms: 0,
                curve: Default::default(),
                channels: None,
                pan: None,
                env: Vec::new(),
                offset_ms: 0,
                balance: Vec::new(),
                routing: None,
            }],
            ..Default::default()
        }
    }

    fn load(s: &Session, names: &[&str]) {
        for n in names {
            s.clips().load(n).unwrap();
        }
    }

    fn wait(mut f: impl FnMut() -> bool) {
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timeout");
    }

    #[test]
    fn go_plays_the_standby_cue_and_advances() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav", "short.wav"]);
        s.create_player("p1", "Player 1").unwrap();
        s.set_cues(
            "p1",
            vec![cue("a", "long.wav", "main"), cue("b", "short.wav", "aux")],
        )
        .unwrap();
        s.start("p1", None, true).unwrap();
        let snap = s.snapshot();
        assert_eq!(snap.players[0].standby, 1);
        assert_eq!(snap.players[0].state, Transport::Playing);
        wait(|| s.snapshot().players[0].active[0].position > 0);
        s.stop("p1").unwrap();
        assert_eq!(s.snapshot().players[0].state, Transport::Stopped);
    }

    fn with(mut c: CueDef, f: impl FnOnce(&mut CueDef)) -> CueDef {
        f(&mut c);
        c
    }

    #[test]
    fn a_solo_cue_stops_the_cues_that_run() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues(
            "p1",
            vec![
                cue("a", "long.wav", "main"),
                with(cue("b", "long.wav", "main"), |c| c.solo = true),
            ],
        )
        .unwrap();
        s.start("p1", Some(0), false).unwrap();
        s.start("p1", Some(1), false).unwrap();
        let cues: Vec<usize> = s.snapshot().players[0]
            .active
            .iter()
            .map(|a| a.cue)
            .collect();
        assert_eq!(cues, vec![1], "only the solo cue runs");
        s.stop("p1").unwrap();
    }

    #[test]
    fn continue_starts_the_next_cue_by_itself_after_the_wait() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues(
            "p1",
            vec![
                with(cue("a", "long.wav", "main"), |c| {
                    c.after = After::Continue;
                    c.after_wait_ms = 300;
                }),
                cue("b", "long.wav", "main"),
            ],
        )
        .unwrap();
        s.start("p1", None, true).unwrap();
        s.poll();
        assert_eq!(
            s.snapshot().players[0].active.len(),
            1,
            "not before the wait"
        );
        wait(|| {
            s.poll();
            s.snapshot().players[0].active.len() == 2
        });
        assert_eq!(
            s.snapshot().players[0].standby,
            1,
            "the list ends at the last cue"
        );
        s.stop("p1").unwrap();
    }

    #[test]
    fn follow_starts_the_next_cue_when_the_first_has_ended() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav", "short.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues(
            "p1",
            vec![
                with(cue("a", "short.wav", "main"), |c| c.after = After::Follow),
                cue("b", "long.wav", "main"),
            ],
        )
        .unwrap();
        s.start("p1", None, true).unwrap();
        wait(|| {
            s.poll();
            let a = s.snapshot().players[0]
                .active
                .iter()
                .map(|a| a.cue)
                .collect::<Vec<_>>();
            a == vec![1]
        });
        s.stop("p1").unwrap();
    }

    #[test]
    fn the_order_of_the_players_is_kept_in_snapshot_show_and_panel() {
        let (mut s, _d, _r) = session();
        for id in ["a", "b", "c"] {
            s.create_player(id, id).unwrap();
        }
        let ids = |s: &Session| -> Vec<String> {
            s.snapshot().players.into_iter().map(|p| p.id).collect()
        };
        assert_eq!(ids(&s), ["a", "b", "c"]);
        let new: Vec<String> = ["c", "a", "b"].map(String::from).to_vec();
        s.set_order(&new).unwrap();
        assert_eq!(ids(&s), ["c", "a", "b"]);
        let show = s.export_show();
        assert_eq!(
            show.players
                .iter()
                .map(|p| p.id.as_str())
                .collect::<Vec<_>>(),
            ["c", "a", "b"]
        );
        // not every player once -> refused
        assert!(s.set_order(&["a".into(), "b".into()]).is_err());
        assert!(s.set_order(&["a".into(), "a".into(), "b".into()]).is_err());
        // delete and create keep the rest in order, new players go last
        s.delete_player("a").unwrap();
        s.create_player("d", "d").unwrap();
        assert_eq!(ids(&s), ["c", "b", "d"]);
        // a show loaded again keeps the order
        s.load_show(show).unwrap();
        assert_eq!(ids(&s), ["c", "a", "b"]);
        s.set_mode(Mode::Show);
        assert!(s.set_order(&new).is_err());
    }

    fn three_short_cues(s: &mut Session) {
        load(s, &["short.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues(
            "p1",
            vec![
                cue("a", "short.wav", "main"),
                cue("b", "short.wav", "main"),
                cue("c", "short.wav", "main"),
            ],
        )
        .unwrap();
    }

    /// The cues that run, in the order they appear, until `n` are seen or the time is up.
    fn run_order(s: &mut Session, n: usize) -> Vec<usize> {
        let mut seen: Vec<usize> = Vec::new();
        let t0 = Instant::now();
        while seen.len() < n && t0.elapsed() < Duration::from_secs(5) {
            s.poll();
            for a in &s.snapshot().players[0].active {
                if seen.last() != Some(&a.cue) {
                    seen.push(a.cue);
                }
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        seen
    }

    #[test]
    fn repeat_only_sends_the_standby_back_to_the_top_and_starts_nothing() {
        let (mut s, _d, _r) = session();
        three_short_cues(&mut s);
        // without the setting the list ends at the last cue
        s.start("p1", Some(2), true).unwrap();
        assert_eq!(s.snapshot().players[0].standby, 2);
        s.stop("p1").unwrap();
        s.set_repeat("p1", true).unwrap();
        assert!(s.snapshot().players[0].repeat);
        // Go on the last cue sets the standby back to the top
        s.start("p1", Some(2), true).unwrap();
        assert_eq!(s.snapshot().players[0].standby, 0);
        s.stop("p1").unwrap();
        // the first cue ends on its own: «Like the player» with Auto Continue off waits for Go
        s.start("p1", Some(0), true).unwrap();
        assert_eq!(run_order(&mut s, 2), [0], "nothing follows by itself");
        std::thread::sleep(Duration::from_millis(500));
        s.poll();
        assert!(s.snapshot().players[0].active.is_empty());
        assert_eq!(s.snapshot().players[0].standby, 1);
        // the last cue ends on its own (not started with Go): the standby goes to the top
        s.start("p1", Some(2), false).unwrap();
        assert_eq!(s.snapshot().players[0].standby, 2);
        std::thread::sleep(Duration::from_millis(500));
        s.poll();
        let snap = s.snapshot();
        assert!(snap.players[0].active.is_empty(), "nothing started again");
        assert_eq!(snap.players[0].standby, 0);
        assert!(s.export_show().players[0].repeat);
    }

    #[test]
    fn auto_continue_runs_the_list_and_a_hold_point_stops_the_run() {
        let (mut s, _d, _r) = session();
        three_short_cues(&mut s);
        // only for cue-list players, and the flag is part of the show
        s.set_auto_continue("p1", true).unwrap();
        assert!(s.snapshot().players[0].auto_continue);
        assert!(s.export_show().players[0].auto_continue);
        // with Repeat the run is endless
        s.set_repeat("p1", true).unwrap();
        s.start("p1", Some(0), true).unwrap();
        let seen = run_order(&mut s, 5);
        assert_eq!(seen[..5], [0, 1, 2, 0, 1], "{seen:?}");
        s.stop("p1").unwrap();
        // stopped by hand: nothing starts again
        std::thread::sleep(Duration::from_millis(400));
        s.poll();
        assert!(s.snapshot().players[0].active.is_empty());
        // a hold point in the middle stops the run, the next cue waits for Go
        let mut cues = s.snapshot().players[0].cues.clone();
        cues[1].after = After::Hold;
        s.set_cues("p1", cues).unwrap();
        s.start("p1", Some(0), true).unwrap();
        let seen = run_order(&mut s, 3);
        assert_eq!(seen, [0, 1], "{seen:?}");
        std::thread::sleep(Duration::from_millis(500));
        s.poll();
        assert!(s.snapshot().players[0].active.is_empty());
        // Auto Continue off again: «Like the player» waits for Go
        s.set_auto_continue("p1", false).unwrap();
        s.start("p1", Some(0), true).unwrap();
        assert_eq!(run_order(&mut s, 2), [0]);
    }

    #[test]
    fn a_cue_set_to_follow_runs_on_without_auto_continue() {
        let (mut s, _d, _r) = session();
        three_short_cues(&mut s);
        let mut cues = s.snapshot().players[0].cues.clone();
        cues[0].after = After::Follow;
        s.set_cues("p1", cues).unwrap();
        s.start("p1", Some(0), true).unwrap();
        assert_eq!(run_order(&mut s, 3), [0, 1], "only the first one follows");
    }

    #[test]
    fn starting_a_cue_that_runs_replaces_it_and_leaves_the_others_alone() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        let mut a = cue("a", "long.wav", "main");
        a.stop_advance = true;
        s.set_cues(
            "p1",
            vec![
                a,
                cue("b", "long.wav", "main"),
                cue("c", "long.wav", "main"),
            ],
        )
        .unwrap();
        s.start("p1", Some(1), false).unwrap();
        s.start("p1", Some(0), false).unwrap();
        s.start("p1", Some(0), false).unwrap();
        s.start("p1", Some(0), false).unwrap();
        let snap = s.snapshot();
        let mut cues: Vec<usize> = snap.players[0].active.iter().map(|a| a.cue).collect();
        cues.sort_unstable();
        assert_eq!(cues, [0, 1], "one copy of each: {cues:?}");
        // the replaced copy is not «stopped by hand»: the standby stays at the cue
        assert_eq!(snap.players[0].standby, 0);
        // Go on a cue that runs: one copy, the standby moves on as usual
        s.start("p1", None, true).unwrap();
        let snap = s.snapshot();
        assert_eq!(
            snap.players[0].active.iter().filter(|a| a.cue == 0).count(),
            1
        );
        assert_eq!(snap.players[0].standby, 1);
    }

    #[test]
    fn the_cue_end_setting_reads_old_shows_and_writes_hold() {
        let old: CueDef =
            serde_json::from_str(r#"{"name":"a","layers":[],"after":"stop"}"#).unwrap();
        assert_eq!(
            old.after,
            After::Player,
            "«stop» of older shows is «like the player»"
        );
        let none: CueDef = serde_json::from_str(r#"{"name":"a","layers":[]}"#).unwrap();
        assert_eq!(none.after, After::Player);
        for (after, text) in [
            (After::Player, "player"),
            (After::Hold, "hold"),
            (After::Continue, "continue"),
            (After::Follow, "follow"),
        ] {
            let c = CueDef {
                after,
                ..CueDef::default()
            };
            let v = serde_json::to_value(&c).unwrap();
            assert_eq!(v["after"], text);
            let back: CueDef = serde_json::from_value(v).unwrap();
            assert_eq!(back.after, after);
        }
        assert_eq!(After::Player.effective(false), After::Hold);
        assert_eq!(After::Player.effective(true), After::Follow);
        assert_eq!(After::Hold.effective(true), After::Hold);
    }

    #[test]
    fn the_panel_lists_only_offered_players_with_the_state_of_their_cues() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav", "short.wav"]);
        for id in ["p1", "p2", "p3"] {
            s.create_player(id, &format!("Player {id}")).unwrap();
        }
        s.set_cues(
            "p1",
            vec![cue("a", "long.wav", "main"), cue("b", "short.wav", "main")],
        )
        .unwrap();
        assert!(
            s.panel_players(None).is_empty(),
            "nothing is offered by default"
        );
        assert!(matches!(
            s.panel_content("p1", None),
            Err(Error::NotFound(_))
        ));
        let on = |label: &str, order| PanelCfg {
            enabled: true,
            label: label.into(),
            order,
            surfaces: Vec::new(),
        };
        s.set_panel("p1", on("  Band ", Some(2))).unwrap();
        s.set_panel("p3", on("", Some(1))).unwrap();
        s.set_panel("p2", on("", None)).unwrap();
        let ids: Vec<_> = s.panel_players(None).into_iter().map(|p| p.id).collect();
        assert_eq!(
            ids,
            ["p3", "p1", "p2"],
            "ordered by the number, the rest after"
        );
        let p1 = &s.panel_players(None)[1];
        assert_eq!((p1.label.as_str(), p1.cue_count), ("Band", 2));
        assert_eq!(
            s.panel_players(None)[0].label,
            "Player p3",
            "no label: the name"
        );
        assert!(s.set_panel("p1", on(&"x".repeat(25), None)).is_err());
        // the cues: the standby one is marked, a running one has a position
        let c = s.panel_content("p1", None).unwrap();
        assert_eq!(
            c.cues.iter().map(|c| c.state).collect::<Vec<_>>(),
            ["standby", "idle"]
        );
        s.start("p1", Some(1), false).unwrap();
        let c = s.panel_content("p1", None).unwrap();
        assert_eq!(c.cues[1].state, "playing");
        assert!(c.cues[1].length > 0);
        // Play moves the standby to the cue it started; a running cue shows as playing
        assert_eq!(c.cues[0].state, "idle");
        s.stop("p1").unwrap();
        // several consoles: a player with names is only seen by those, one without names by all
        s.set_panel(
            "p1",
            PanelCfg {
                surfaces: vec!["Console A".into(), "console a".into(), " ".into()],
                ..on("Band", Some(2))
            },
        )
        .unwrap();
        assert_eq!(s.snapshot().players[0].panel.surfaces, ["Console A"]);
        let seen = |n: &str| {
            s.panel_players(Some(n))
                .into_iter()
                .map(|p| p.id)
                .collect::<Vec<_>>()
        };
        assert_eq!(seen("console a"), ["p3", "p1", "p2"]);
        assert_eq!(seen("B"), ["p3", "p2"], "p1 belongs to console A only");
        assert!(s.panel_content("p1", Some("B")).is_err());
        assert!(s.panel_content("p1", Some("Console A")).is_ok());
        assert!(s
            .set_panel(
                "p1",
                PanelCfg {
                    surfaces: vec!["bad/name".into()],
                    ..on("", None)
                }
            )
            .is_err());
        // the setting is part of the show and needs edit mode
        assert!(s.export_show().players[0].panel.enabled);
        s.set_mode(Mode::Show);
        assert!(s.set_panel("p1", PanelCfg::default()).is_err());
    }

    #[test]
    fn stop_cancels_the_automatic_start() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues(
            "p1",
            vec![
                with(cue("a", "long.wav", "main"), |c| {
                    c.after = After::Continue;
                    c.after_wait_ms = 200;
                }),
                cue("b", "long.wav", "main"),
            ],
        )
        .unwrap();
        s.start("p1", None, true).unwrap();
        s.stop("p1").unwrap();
        std::thread::sleep(Duration::from_millis(400));
        s.poll();
        assert!(s.snapshot().players[0].active.is_empty());
    }

    #[test]
    fn a_looping_cue_runs_past_its_length_and_cannot_be_followed() {
        let (mut s, _d, _r) = session();
        load(&s, &["short.wav", "long.wav"]);
        s.create_player("p1", "P").unwrap();
        let looped = with(cue("a", "short.wav", "main"), |c| c.looping = true);
        s.set_cues("p1", vec![looped.clone()]).unwrap();
        s.start("p1", None, false).unwrap();
        std::thread::sleep(Duration::from_millis(400));
        s.poll();
        assert_eq!(
            s.snapshot().players[0].active.len(),
            1,
            "10 ms cue still plays after 400 ms"
        );
        s.stop("p1").unwrap();
        let bad = with(looped, |c| c.after = After::Follow);
        assert!(matches!(
            s.set_cues("p1", vec![bad]),
            Err(Error::Invalid(_))
        ));
        let long_wait = with(cue("a", "long.wav", "main"), |c| {
            c.after_wait_ms = MAX_AFTER_WAIT_MS + 1;
        });
        assert!(matches!(
            s.set_cues("p1", vec![long_wait]),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn a_cue_that_ends_leaves_the_active_list() {
        let (mut s, _d, _r) = session();
        load(&s, &["short.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues("p1", vec![cue("a", "short.wav", "main")])
            .unwrap();
        s.start("p1", None, false).unwrap();
        wait(|| {
            s.poll();
            s.snapshot().players[0].active.is_empty()
        });
    }

    #[test]
    fn pause_resume_and_seek() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        s.start("p1", None, false).unwrap();
        wait(|| s.snapshot().players[0].active[0].position > 0);
        s.pause("p1").unwrap();
        wait(|| s.snapshot().players[0].state == Transport::Paused);
        s.seek("p1", 100_000).unwrap();
        wait(|| s.snapshot().players[0].active[0].position == 100_000);
        s.resume("p1").unwrap();
        wait(|| s.snapshot().players[0].active[0].position > 100_000);
        assert_eq!(s.snapshot().players[0].state, Transport::Playing);
    }

    #[test]
    fn play_starts_at_the_cue_point_and_stop_keeps_it() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues(
            "p1",
            vec![cue("a", "long.wav", "main"), cue("b", "long.wav", "main")],
        )
        .unwrap();
        let point = |s: &Session| {
            s.snapshot().players[0]
                .cue_point
                .map(|c| (c.cue, c.position))
        };
        assert_eq!(point(&s), None);
        // a point inside the cue; the standby cue is the default
        s.set_cue_point("p1", None, Some(100_000)).unwrap();
        assert_eq!(point(&s), Some((0, 100_000)));
        // not inside the cue / no such cue
        assert!(s.set_cue_point("p1", None, Some(10_000_000)).is_err());
        assert!(s.set_cue_point("p1", Some(9), Some(10)).is_err());
        assert_eq!(point(&s), Some((0, 100_000)));
        // Play starts there
        s.start("p1", None, false).unwrap();
        wait(|| {
            s.snapshot().players[0]
                .active
                .first()
                .is_some_and(|a| a.position >= 100_000)
        });
        assert!(s.snapshot().players[0].active[0].position < 200_000);
        // Stop keeps the point: the next Play starts there again
        s.stop("p1").unwrap();
        wait(|| s.snapshot().players[0].active.is_empty());
        assert_eq!(point(&s), Some((0, 100_000)));
        s.start("p1", None, false).unwrap();
        wait(|| {
            s.snapshot().players[0]
                .active
                .first()
                .is_some_and(|a| a.position >= 100_000)
        });
        s.stop("p1").unwrap();
        wait(|| s.snapshot().players[0].active.is_empty());
        // another cue clears it; clearing by hand works, so does a change of the cues
        s.select("p1", 1).unwrap();
        assert_eq!(point(&s), None);
        s.set_cue_point("p1", None, Some(5)).unwrap();
        assert_eq!(point(&s), Some((1, 5)));
        s.set_cue_point("p1", None, None).unwrap();
        assert_eq!(point(&s), None);
        s.set_cue_point("p1", Some(0), Some(7)).unwrap();
        assert_eq!(point(&s), Some((0, 7)));
        s.set_cues(
            "p1",
            vec![cue("a", "long.wav", "main"), cue("b", "long.wav", "main")],
        )
        .unwrap();
        assert_eq!(point(&s), None);
        // Go uses the point once and then lets go of it
        s.select("p1", 0).unwrap();
        s.set_cue_point("p1", None, Some(100_000)).unwrap();
        s.start("p1", None, true).unwrap();
        wait(|| {
            s.snapshot().players[0]
                .active
                .first()
                .is_some_and(|a| a.position >= 100_000)
        });
        assert_eq!(point(&s), None);
        // playing another cue lets go of the point
        s.stop("p1").unwrap();
        s.select("p1", 0).unwrap();
        s.set_cue_point("p1", None, Some(100_000)).unwrap();
        s.start("p1", Some(1), false).unwrap();
        assert_eq!(point(&s), None);
    }

    #[test]
    fn a_cue_can_ask_to_start_on_the_next_beat_bar_or_marker_of_the_running_cue() {
        let (mut s, d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        let mut b = cue("b", "long.wav", "main");
        b.start_quant = StartQuant::Beat;
        s.set_cues("p1", vec![cue("a", "long.wav", "main"), b.clone()])
            .unwrap();
        // nothing runs: at once
        assert!(s.quant_for("p1", &b).is_none());
        s.start("p1", Some(0), false).unwrap();
        let voice = s.snapshot().players[0].active[0].voice;
        // no grid on the file of the running cue: at once
        assert!(s.quant_for("p1", &b).is_none());
        let g = crate::markers::Grid {
            bpm: 120.0,
            first_beat: 1000,
            beats_per_bar: 3,
        };
        crate::markers::save_grid(d.path(), "long.wav", 240_000, Some(g)).unwrap();
        let q = s.quant_for("p1", &b).unwrap();
        assert_eq!(q.reference, voice);
        assert_eq!(q.kind, crate::engine::QuantKind::Beat);
        assert_eq!((q.first, q.period_milli, q.per_bar), (1000, 24_000_000, 3));
        b.start_quant = StartQuant::Bar;
        assert_eq!(
            s.quant_for("p1", &b).unwrap().kind,
            crate::engine::QuantKind::Bar
        );
        // markers: none yet, then two (the layer's range start moves them in cue time)
        b.start_quant = StartQuant::Marker;
        assert!(s.quant_for("p1", &b).is_none());
        let m = |position| crate::markers::Marker {
            position,
            name: String::new(),
        };
        crate::markers::save(d.path(), "long.wav", 240_000, &[m(5000), m(90_000)]).unwrap();
        let q = s.quant_for("p1", &b).unwrap();
        assert_eq!((q.n_marks, q.marks[0], q.marks[1]), (2, 5000, 90_000));
        // the default does not wait; and the field is only written when set
        b.start_quant = StartQuant::Immediate;
        assert!(s.quant_for("p1", &b).is_none());
        assert!(!serde_json::to_string(&b).unwrap().contains("start_quant"));
        b.start_quant = StartQuant::Bar;
        assert!(serde_json::to_string(&b)
            .unwrap()
            .contains("\"start_quant\":\"bar\""));
        // the hand-over: ends with a micro fade by default, and the other choices
        b.start_quant = StartQuant::Beat;
        assert_eq!(
            s.quant_for("p1", &b).unwrap().end_fade,
            Some(HANDOVER_MICRO)
        );
        b.handover_fade = HandFade::Hard;
        assert_eq!(s.quant_for("p1", &b).unwrap().end_fade, Some(0));
        b.handover_fade = HandFade::Short;
        assert_eq!(
            s.quant_for("p1", &b).unwrap().end_fade,
            Some(HANDOVER_SHORT)
        );
        b.handover_fade = HandFade::Cue;
        // a running cue without a fade-out ends hard; with one, over its length
        assert_eq!(s.quant_for("p1", &b).unwrap().end_fade, Some(0));
        let mut a = cue("a", "long.wav", "main");
        a.layers[0].fade_out_ms = 10;
        s.stop("p1").unwrap();
        wait(|| s.snapshot().players[0].active.is_empty());
        s.set_cues("p1", vec![a, b.clone()]).unwrap();
        s.start("p1", Some(0), false).unwrap();
        assert_eq!(s.quant_for("p1", &b).unwrap().end_fade, Some(480));
        b.handover = HandOver::Keeps;
        assert_eq!(s.quant_for("p1", &b).unwrap().end_fade, None);
        // only non-default values are written, and old shows read as the default
        let json = serde_json::to_string(&b).unwrap();
        assert!(
            json.contains("\"handover\":\"keeps\"") && json.contains("\"handover_fade\":\"cue\"")
        );
        let plain = serde_json::to_string(&cue("a", "long.wav", "main")).unwrap();
        assert!(!plain.contains("handover"));
        let back: CueDef = serde_json::from_str(&plain).unwrap();
        assert_eq!(
            (back.handover, back.handover_fade),
            (HandOver::Ends, HandFade::Micro)
        );
        // starting such a cue works (the engine decides on the place)
        s.start("p1", Some(1), false).unwrap();
        assert_eq!(s.snapshot().players[0].active.len(), 2);
    }

    #[test]
    fn stopping_one_of_two_running_cues_keeps_the_other_playing() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        let mut cues = vec![cue("a", "long.wav", "main"), cue("b", "long.wav", "main")];
        cues[0].stop_advance = true;
        s.set_cues("p1", cues).unwrap();
        s.start("p1", Some(0), false).unwrap();
        s.start("p1", Some(1), false).unwrap();
        assert_eq!(s.snapshot().players[0].active.len(), 2);
        s.stop_cue("p1", 0).unwrap();
        let st = s.snapshot();
        let act = &st.players[0].active;
        assert_eq!(act.len(), 1);
        assert_eq!(act[0].cue, 1);
        assert_eq!(st.players[0].standby, 1, "stop_advance of the stopped cue");
        // a cue that does not run: nothing happens
        s.stop_cue("p1", 0).unwrap();
        assert_eq!(s.snapshot().players[0].active.len(), 1);
    }

    #[test]
    fn stopping_by_hand_moves_the_standby_when_the_cue_asks_for_it() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        let mut cues = vec![
            cue("a", "long.wav", "main"),
            cue("b", "long.wav", "main"),
            cue("c", "long.wav", "main"),
        ];
        s.set_cues("p1", cues.clone()).unwrap();
        let standby = |s: &Session| s.snapshot().players[0].standby;
        // without the option the standby stays on the cue that was started
        s.start("p1", Some(0), false).unwrap();
        s.stop("p1").unwrap();
        assert_eq!(standby(&s), 0);
        // with the option: next cue, not started
        cues[0].stop_advance = true;
        cues[2].stop_advance = true;
        s.set_cues("p1", cues).unwrap();
        s.start("p1", Some(0), false).unwrap();
        s.stop("p1").unwrap();
        assert_eq!(standby(&s), 1);
        assert!(s.snapshot().players[0].active.is_empty());
        // the last cue stays; with Repeat the list starts again at the top
        s.start("p1", Some(2), false).unwrap();
        s.stop("p1").unwrap();
        assert_eq!(standby(&s), 2);
        s.set_repeat("p1", true).unwrap();
        s.start("p1", Some(2), false).unwrap();
        s.stop("p1").unwrap();
        assert_eq!(standby(&s), 0);
    }

    #[test]
    fn a_cue_that_ends_by_itself_does_not_use_stop_advance() {
        let (mut s, _d, _r) = session();
        load(&s, &["short.wav"]);
        s.create_player("p1", "P").unwrap();
        let mut a = cue("a", "short.wav", "main");
        a.stop_advance = true;
        s.set_cues("p1", vec![a, cue("b", "short.wav", "main")])
            .unwrap();
        s.start("p1", Some(0), false).unwrap();
        wait(|| {
            s.poll();
            s.snapshot().players[0].active.is_empty()
        });
        assert_eq!(s.snapshot().players[0].standby, 0);
    }

    #[test]
    fn panic_fades_out_and_keeps_the_cue_list() {
        let (mut s, _d, rec) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.create_player("p2", "Q").unwrap();
        for p in ["p1", "p2"] {
            s.set_cues(
                p,
                vec![cue("a", "long.wav", "main"), cue("b", "long.wav", "main")],
            )
            .unwrap();
            s.start(p, None, true).unwrap();
        }
        wait(|| rec.0.lock().unwrap().iter().any(|v| *v > 0.0));
        s.panic().unwrap();
        let snap = s.snapshot();
        assert!(snap.players.iter().all(|p| p.state == Transport::Stopped));
        assert!(snap
            .players
            .iter()
            .all(|p| p.standby == 1 && p.cues.len() == 2));
        // The fade lasts 100 ms; then the output is silent.
        std::thread::sleep(Duration::from_millis(400));
        let n = rec.0.lock().unwrap().len();
        std::thread::sleep(Duration::from_millis(100));
        let tail: Vec<f32> = rec.0.lock().unwrap()[n..].to_vec();
        assert!(!tail.is_empty() && tail.iter().all(|v| *v == 0.0));
        assert_eq!(s.engine.shared().voices.load(Ordering::Relaxed), 0);
    }

    #[test]
    fn show_mode_locks_editing_but_not_playing() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        s.set_mode(Mode::Show);
        assert!(matches!(
            s.create_player("p2", "x"),
            Err(Error::Conflict(_))
        ));
        assert!(matches!(s.apply_outputs(&[]), Err(Error::Conflict(_))));
        assert!(matches!(s.set_cues("p1", vec![]), Err(Error::Conflict(_))));
        s.start("p1", None, false).unwrap();
        s.set_layer("p1", 0, 0, 0.5, false).unwrap();
        s.panic().unwrap();
    }

    #[test]
    fn cues_are_validated() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        // 2-channel file to a 1-channel output
        assert!(matches!(
            s.set_cues("p1", vec![cue("a", "long.wav", "aux")]),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            s.set_cues("p1", vec![cue("a", "long.wav", "nope")]),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            s.set_cues("p1", vec![cue("a", "../etc/passwd", "main")]),
            Err(Error::Invalid(_))
        ));
        let mut bad = cue("a", "long.wav", "main");
        bad.layers[0].out_frame = Some(999_999_999);
        assert!(matches!(
            s.set_cues("p1", vec![bad]),
            Err(Error::Invalid(_))
        ));
        // not loaded
        assert!(matches!(
            s.set_cues("p1", vec![cue("a", "short.wav", "main")]),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            s.start("p1", None, false),
            Err(Error::NotFound(_))
        ));
    }

    #[test]
    fn apply_refuses_to_drop_an_output_in_use() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        assert!(matches!(
            s.apply_outputs(&[out("aux", 1)]),
            Err(Error::Conflict(_))
        ));
        let r = s.apply_outputs(&[out("main", 2), out("extra", 8)]).unwrap();
        assert_eq!(r.added, ["extra"]);
        assert_eq!(r.removed, ["aux"]);
    }

    #[test]
    fn meters_report_dbfs_per_channel() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        s.start("p1", None, false).unwrap();
        wait(|| s.meters()["main"][0] > -7.0);
        let m = s.meters();
        assert_eq!(m["aux"], vec![-120.0]);
    }

    #[test]
    fn a_fade_tail_blocks_apply_and_the_voice_limit_is_enforced() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        s.start("p1", None, false).unwrap();
        wait(|| s.engine.shared().voices.load(Ordering::Relaxed) == 1);
        s.panic().unwrap();
        assert!(matches!(
            s.apply_outputs(&[out("main", 2)]),
            Err(Error::Conflict(_))
        ));
        wait(|| s.engine.shared().voices.load(Ordering::Relaxed) == 0);
        s.apply_outputs(&[out("main", 2), out("x", 2)]).unwrap();
        // a cue runs once at a time, so the limit is reached with different cues
        let many: Vec<CueDef> = (0..=crate::engine::MAX_VOICES)
            .map(|_| cue("a", "long.wav", "main"))
            .collect();
        s.set_cues("p1", many).unwrap();
        for i in 0..crate::engine::MAX_VOICES {
            s.start("p1", Some(i), false).unwrap();
        }
        assert!(matches!(
            s.start("p1", Some(crate::engine::MAX_VOICES), false),
            Err(Error::Conflict(_))
        ));
    }

    #[test]
    fn step_and_select_stay_inside_the_list() {
        let (mut s, _d, _r) = session();
        load(&s, &["long.wav"]);
        s.create_player("p1", "P").unwrap();
        s.set_cues(
            "p1",
            vec![cue("a", "long.wav", "main"), cue("b", "long.wav", "main")],
        )
        .unwrap();
        s.step("p1", 5).unwrap();
        assert_eq!(s.snapshot().players[0].standby, 1);
        s.step("p1", -5).unwrap();
        assert_eq!(s.snapshot().players[0].standby, 0);
        assert!(s.select("p1", 2).is_err());
    }
}

#[cfg(test)]
mod show_tests {
    use super::tests::*;
    use super::*;

    fn built() -> (Session, tempfile::TempDir) {
        let (mut s, d, _r) = session();
        for n in ["long.wav", "short.wav"] {
            s.clips().load(n).unwrap();
        }
        s.create_player("p1", "Player 1").unwrap();
        s.set_cues(
            "p1",
            vec![cue("a", "long.wav", "main"), cue("b", "short.wav", "aux")],
        )
        .unwrap();
        s.step("p1", 1).unwrap();
        (s, d)
    }

    #[test]
    fn a_show_round_trips_through_json() {
        let (s, _d) = built();
        let show = s.export_show();
        let json = serde_json::to_string(&show).unwrap();
        let back: ShowFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back, show);
        assert_eq!(back.players[0].standby, 1);
        assert_eq!(back.files(), ["long.wav", "short.wav"]);
    }

    #[test]
    fn load_replaces_outputs_and_players() {
        let (mut s, _d) = built();
        let mut show = s.export_show();
        show.outputs = vec![out("main", 2), out("aux", 1), out("extra", 6)];
        show.players[0].name = "Renamed".into();
        show.players.push(ShowPlayer {
            repeat: false,
            auto_continue: false,
            save_memory: false,
            memory_window: DEFAULT_MEMORY_WINDOW,
            panel: PanelCfg::default(),
            fader: crate::events::FaderCfg::default(),
            panning: PanMode::Off,
            web: WebCfg::default(),
            stream: StreamCfg::default(),
            id: "p2".into(),
            name: "Two".into(),
            kind: PlayerKind::Cuelist,
            banks: vec![],
            cues: vec![cue("x", "long.wav", "extra")],
            standby: 0,
            timecode: None,
        });
        let report = s.load_show(show).unwrap();
        assert_eq!(report.added, ["extra"]);
        let snap = s.snapshot();
        assert_eq!(snap.players.len(), 2);
        assert_eq!(snap.players[0].name, "Renamed");
        assert_eq!(snap.outputs.len(), 3);
    }

    #[test]
    fn a_bad_show_changes_nothing() {
        let (mut s, _d) = built();
        let before = s.export_show();
        // layer on an output the show does not have
        let mut bad = before.clone();
        bad.outputs = vec![out("main", 2)];
        assert!(matches!(s.load_show(bad), Err(Error::Invalid(_))));
        // wrong version
        let mut bad = before.clone();
        bad.version = 99;
        assert!(matches!(s.load_show(bad), Err(Error::Invalid(_))));
        // duplicate player
        let mut bad = before.clone();
        bad.players.push(bad.players[0].clone());
        assert!(matches!(s.load_show(bad), Err(Error::Invalid(_))));
        // file that is not loaded
        let mut bad = before.clone();
        bad.players[0].cues[0].layers[0].file = "missing.wav".into();
        assert!(matches!(s.load_show(bad), Err(Error::Invalid(_))));
        assert_eq!(s.export_show(), before);
        // not while something plays
        s.start("p1", None, false).unwrap();
        assert!(matches!(
            s.load_show(before.clone()),
            Err(Error::Conflict(_))
        ));
        assert_eq!(
            s.snapshot().players.len(),
            1,
            "players kept after the refusal"
        );
    }

    #[test]
    fn restore_keeps_cues_of_missing_files_and_play_says_why() {
        let (mut s, _d) = built();
        let mut show = s.export_show();
        show.players[0].cues[0].layers[0].file = "gone.wav".into();
        show.mode = Mode::Show;
        s.restore_players(&show);
        assert_eq!(s.mode(), Mode::Show);
        assert_eq!(
            s.export_show().players[0].cues[0].layers[0].file,
            "gone.wav"
        );
        assert!(matches!(
            s.start("p1", Some(0), false),
            Err(Error::Invalid(_))
        ));
        assert!(s.start("p1", Some(1), false).is_ok());
    }
}

#[cfg(test)]
mod cartwall_tests {
    use super::tests::*;
    use super::*;

    fn pad(index: usize, file: &str, output: &str) -> PadDef {
        PadDef {
            index,
            label: format!("pad {index}"),
            color: String::new(),
            cue: cue("c", file, output),
            mode: PadMode::Oneshot,
            retrigger: Retrigger::Restart,
            group: None,
            fade_in_ms: 0,
            fade_out_ms: 10,
            fader: Default::default(),
        }
    }

    fn wall(pads: Vec<PadDef>) -> (Session, tempfile::TempDir) {
        let (mut s, d, _r) = session();
        for n in ["long.wav", "short.wav"] {
            s.clips().load(n).unwrap();
        }
        s.create_player_of("w", "Wall", PlayerKind::Cartwall)
            .unwrap();
        s.set_banks(
            "w",
            vec![Bank {
                name: "A".into(),
                rows: 2,
                cols: 4,
                pads,
            }],
        )
        .unwrap();
        (s, d)
    }

    fn running(s: &Session) -> Vec<Option<(usize, usize)>> {
        s.snapshot().players[0]
            .active
            .iter()
            .map(|a| a.pad)
            .collect()
    }

    #[test]
    fn a_press_starts_the_pad_and_the_wrong_kind_is_refused() {
        let (mut s, _d) = wall(vec![pad(0, "long.wav", "main")]);
        assert!(s.press("w", 0, 0).unwrap().is_some());
        assert_eq!(running(&s), [Some((0, 0))]);
        assert!(matches!(s.press("w", 0, 5), Err(Error::NotFound(_))));
        assert!(matches!(s.start("w", None, false), Err(Error::Conflict(_))));
        assert!(matches!(s.set_cues("w", vec![]), Err(Error::Conflict(_))));
        s.create_player("cl", "List").unwrap();
        assert!(matches!(s.press("cl", 0, 0), Err(Error::Conflict(_))));
        assert!(matches!(s.set_banks("cl", vec![]), Err(Error::Conflict(_))));
    }

    #[test]
    fn retrigger_restart_stop_and_ignore() {
        let mut restart = pad(0, "long.wav", "main");
        restart.retrigger = Retrigger::Restart;
        let mut stop = pad(1, "long.wav", "main");
        stop.retrigger = Retrigger::Stop;
        let mut ignore = pad(2, "long.wav", "main");
        ignore.retrigger = Retrigger::Ignore;
        let (mut s, _d) = wall(vec![restart, stop, ignore]);
        let first = s.press("w", 0, 0).unwrap().unwrap();
        let second = s.press("w", 0, 0).unwrap().unwrap();
        assert_ne!(first, second);
        assert_eq!(running(&s), [Some((0, 0))], "the old run is cut, one runs");
        s.press("w", 0, 1).unwrap();
        assert_eq!(s.press("w", 0, 1).unwrap(), None);
        assert!(!running(&s).contains(&Some((0, 1))));
        s.press("w", 0, 2).unwrap();
        assert_eq!(s.press("w", 0, 2).unwrap(), None);
        assert!(running(&s).contains(&Some((0, 2))), "ignore keeps playing");
    }

    fn fader_cfg() -> crate::events::FaderCfg {
        crate::events::FaderCfg {
            enabled: true,
            url: "ws://192.0.2.10:3002/x".into(),
            source_id: "0f6b2f0a-6c3c-4f5e-8f55-1f6a1b2c3d4e".into(),
            on_open: crate::events::OnOpen::Start,
            on_close: crate::events::OnClose::Fade,
            ..Default::default()
        }
    }

    #[test]
    fn overlay_starts_a_new_instance_on_every_press_up_to_the_cap() {
        let mut o = pad(0, "long.wav", "main");
        o.retrigger = Retrigger::Overlay;
        let (mut s, _d) = wall(vec![o]);
        for n in 1..=3 {
            assert!(s.press("w", 0, 0).unwrap().is_some());
            assert_eq!(running(&s).len(), n, "every press layers one more");
        }
        let first = s.snapshot().players[0].active[0].voice;
        for _ in 0..MAX_PAD_INSTANCES {
            s.press("w", 0, 0).unwrap();
        }
        let r = s.snapshot().players[0]
            .active
            .iter()
            .map(|a| a.voice)
            .collect::<Vec<_>>();
        assert_eq!(r.len(), MAX_PAD_INSTANCES, "the cap holds");
        assert!(!r.contains(&first), "the oldest instance went");
    }

    #[test]
    fn a_toggle_pad_with_overlay_still_toggles() {
        let mut t = pad(0, "long.wav", "main");
        t.mode = PadMode::Toggle;
        t.retrigger = Retrigger::Overlay;
        let (mut s, _d) = wall(vec![t]);
        s.press("w", 0, 0).unwrap();
        s.press("w", 0, 0).unwrap();
        assert!(running(&s).is_empty());
    }

    #[test]
    fn the_fader_of_a_pad_starts_it_and_stacks_instances_when_it_overlays() {
        let mut o = pad(0, "long.wav", "main");
        o.retrigger = Retrigger::Overlay;
        o.fader = fader_cfg();
        let mut r = pad(1, "long.wav", "main");
        r.fader = fader_cfg();
        let (mut s, _d) = wall(vec![o, r]);
        let cfg = fader_cfg();
        s.pad_fader_open("w", 0, 0, &cfg).unwrap();
        s.pad_fader_open("w", 0, 0, &cfg).unwrap();
        assert_eq!(running(&s).len(), 2, "two opens, two instances on top");
        s.pad_fader_open("w", 0, 1, &cfg).unwrap();
        s.pad_fader_open("w", 0, 1, &cfg).unwrap();
        assert_eq!(
            running(&s).iter().filter(|k| **k == Some((0, 1))).count(),
            1,
            "a restart pad keeps one run"
        );
        let none = crate::events::FaderCfg {
            on_open: crate::events::OnOpen::None,
            ..cfg
        };
        let before = running(&s).len();
        s.pad_fader_open("w", 0, 0, &none).unwrap();
        assert_eq!(running(&s).len(), before, "«none» does nothing");
    }

    #[test]
    fn a_fader_that_opens_never_toggles_or_stops_a_running_pad() {
        let mut t = pad(0, "long.wav", "main");
        t.mode = PadMode::Toggle;
        let mut st = pad(1, "long.wav", "main");
        st.retrigger = Retrigger::Stop;
        let (mut s, _d) = wall(vec![t, st]);
        let cfg = fader_cfg();
        for i in 0..2 {
            s.pad_fader_open("w", 0, i, &cfg).unwrap();
            s.pad_fader_open("w", 0, i, &cfg).unwrap();
            assert_eq!(
                running(&s).iter().filter(|k| **k == Some((0, i))).count(),
                1
            );
        }
    }

    #[test]
    fn a_fader_close_ends_only_the_instances_the_fader_started() {
        let mut o = pad(0, "long.wav", "main");
        o.retrigger = Retrigger::Overlay;
        o.fader = fader_cfg();
        let (mut s, _d) = wall(vec![o]);
        let cfg = fader_cfg();
        s.press("w", 0, 0).unwrap(); // by hand
        s.pad_fader_open("w", 0, 0, &cfg).unwrap();
        s.pad_fader_open("w", 0, 0, &cfg).unwrap();
        assert_eq!(running(&s).len(), 3);
        s.pad_fader_close("w", 0, 0, &cfg).unwrap();
        assert_eq!(running(&s).len(), 1, "the hand-started instance plays on");
        assert!(!s.player("w").unwrap().active[0].by_fader);
        // «none» keeps what the fader started, «stop» ends it at once
        s.pad_fader_open("w", 0, 0, &cfg).unwrap();
        let keep = crate::events::FaderCfg {
            on_close: crate::events::OnClose::None,
            ..cfg.clone()
        };
        s.pad_fader_close("w", 0, 0, &keep).unwrap();
        assert_eq!(running(&s).len(), 2);
        let stop = crate::events::FaderCfg {
            on_close: crate::events::OnClose::Stop,
            ..cfg
        };
        s.pad_fader_close("w", 0, 0, &stop).unwrap();
        assert_eq!(running(&s).len(), 1);
    }

    #[test]
    fn the_fader_of_a_pad_is_checked_listed_and_part_of_the_show() {
        let (mut s, _d) = wall(vec![pad(0, "long.wav", "main"), pad(1, "long.wav", "main")]);
        let mut bad = fader_cfg();
        bad.on_close = crate::events::OnClose::Pause;
        assert!(matches!(
            s.set_pad_fader("w", 0, 0, bad),
            Err(Error::Invalid(_))
        ));
        let mut go = fader_cfg();
        go.on_open = crate::events::OnOpen::Go;
        assert!(matches!(
            s.set_pad_fader("w", 0, 0, go),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            s.set_pad_fader("w", 0, 9, fader_cfg()),
            Err(Error::NotFound(_))
        ));
        s.set_pad_fader("w", 0, 1, fader_cfg()).unwrap();
        let list = s.fader_pads();
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].0, "pad:w:0:1");
        assert_eq!(
            parse_pad_fader_id(&list[0].0),
            Some(("w".to_string(), 0, 1))
        );
        // a cue-list player cannot take a pad-only choice
        s.create_player("cl", "List").unwrap();
        let mut fade = fader_cfg();
        fade.on_close = crate::events::OnClose::Fade;
        assert!(matches!(s.set_fader("cl", fade), Err(Error::Invalid(_))));
        // the show keeps it and an old show without the field still loads
        let show = s.export_show();
        let json = serde_json::to_string(&show).unwrap();
        assert!(json.contains("\"fader\""));
        let back: ShowFile = serde_json::from_str(&json).unwrap();
        s.load_show(back).unwrap();
        assert_eq!(s.fader_pads().len(), 1);
        let old: serde_json::Value = serde_json::from_str(&json).unwrap();
        let mut old = old;
        for p in old["players"].as_array_mut().unwrap() {
            for b in p["banks"].as_array_mut().into_iter().flatten() {
                for pad in b["pads"].as_array_mut().unwrap() {
                    pad.as_object_mut().unwrap().remove("fader");
                }
            }
        }
        let back: ShowFile = serde_json::from_value(old).unwrap();
        s.load_show(back).unwrap();
        assert!(s.fader_pads().is_empty());
        // edit mode only
        s.set_mode(Mode::Show);
        assert!(s.set_pad_fader("w", 0, 1, fader_cfg()).is_err());
    }

    #[test]
    fn gate_plays_only_while_held_and_toggle_switches() {
        let mut gate = pad(0, "long.wav", "main");
        gate.mode = PadMode::Gate;
        let mut toggle = pad(1, "long.wav", "main");
        toggle.mode = PadMode::Toggle;
        let (mut s, _d) = wall(vec![gate, toggle]);
        s.press("w", 0, 0).unwrap();
        assert_eq!(running(&s).len(), 1);
        s.release("w", 0, 0).unwrap();
        assert!(running(&s).is_empty());
        s.press("w", 0, 1).unwrap();
        s.release("w", 0, 1).unwrap();
        assert_eq!(running(&s).len(), 1, "release does nothing to a toggle pad");
        s.press("w", 0, 1).unwrap();
        assert!(running(&s).is_empty());
    }

    #[test]
    fn a_group_chokes_its_other_pads() {
        let mut a = pad(0, "long.wav", "main");
        a.group = Some("jingles".into());
        let mut b = pad(1, "long.wav", "main");
        b.group = Some("jingles".into());
        let c = pad(2, "long.wav", "main");
        let (mut s, _d) = wall(vec![a, b, c]);
        s.press("w", 0, 0).unwrap();
        s.press("w", 0, 2).unwrap();
        s.press("w", 0, 1).unwrap();
        let r = running(&s);
        assert!(r.contains(&Some((0, 1))) && r.contains(&Some((0, 2))));
        assert!(!r.contains(&Some((0, 0))));
    }

    #[test]
    fn a_loop_pad_keeps_playing_past_its_length() {
        let mut l = pad(0, "short.wav", "main");
        l.mode = PadMode::Loop;
        l.retrigger = Retrigger::Stop;
        let (mut s, _d) = wall(vec![l]);
        s.press("w", 0, 0).unwrap();
        std::thread::sleep(Duration::from_millis(600));
        s.poll();
        assert_eq!(
            running(&s).len(),
            1,
            "10 ms long, still running after 600 ms"
        );
        s.press("w", 0, 0).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        s.poll();
        assert!(running(&s).is_empty());
    }

    #[test]
    fn pads_swap_places_in_one_call_and_never_while_one_runs() {
        let mut a = pad(0, "long.wav", "main");
        a.label = "A".into();
        a.color = "#2a9d8f".into();
        a.mode = PadMode::Loop;
        a.group = Some("g".into());
        a.fade_out_ms = 700;
        a.cue.layers[0].gain = 0.5;
        let b = pad(3, "short.wav", "main");
        let (mut s, _d) = wall(vec![a.clone(), b.clone()]);
        let mut banks = s.snapshot().players[0].banks.clone();
        banks[0].pads[0].index = 3;
        banks[0].pads[1].index = 0;
        s.press("w", 0, 0).unwrap();
        assert!(matches!(
            s.set_banks("w", banks.clone()),
            Err(Error::Conflict(_))
        ));
        assert_eq!(s.snapshot().players[0].banks[0].pads, [a.clone(), b]);
        s.stop("w").unwrap();
        s.set_banks("w", banks).unwrap();
        let moved = s.pad("w", 0, 3).unwrap();
        assert_eq!(moved, PadDef { index: 3, ..a });
        assert_eq!(s.pad("w", 0, 0).unwrap().cue.layers[0].file, "short.wav");
    }

    #[test]
    fn banks_are_validated_and_survive_a_show_round_trip() {
        let (mut s, _d) = wall(vec![pad(0, "long.wav", "main")]);
        let bank = |pads| Bank {
            name: "x".into(),
            rows: 1,
            cols: 2,
            pads,
        };
        assert!(s
            .set_banks("w", vec![bank(vec![pad(2, "long.wav", "main")])])
            .is_err());
        assert!(s
            .set_banks(
                "w",
                vec![bank(vec![
                    pad(0, "long.wav", "main"),
                    pad(0, "long.wav", "main")
                ])]
            )
            .is_err());
        let mut slow = pad(0, "long.wav", "main");
        slow.fade_out_ms = 99_999;
        assert!(s.set_banks("w", vec![bank(vec![slow])]).is_err());
        assert!(s
            .set_banks("w", vec![bank(vec![pad(0, "short.wav", "nope")])])
            .is_err());
        let show = s.export_show();
        let json = serde_json::to_string(&show).unwrap();
        let back: ShowFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back, show);
        assert_eq!(back.files(), ["long.wav"]);
        s.load_show(back).unwrap();
        assert_eq!(s.snapshot().players[0].banks[0].pads.len(), 1);
        // an output a pad uses cannot go
        assert!(matches!(
            s.apply_outputs(&[out("aux", 1)]),
            Err(Error::Conflict(_))
        ));
    }
}

#[cfg(test)]
mod timecode_tests {
    use super::tests::*;
    use super::*;

    fn ltc_out(key: &str, generator: usize) -> OutputDef {
        OutputDef {
            ltc: Some(generator),
            ..out(key, 1)
        }
    }

    fn cfg(mode: TcMode, start: &str) -> TimecodeCfg {
        TimecodeCfg {
            generator: 2,
            output: "p1-ltc".into(),
            fps: Fps::F25,
            start: start.into(),
            mode,
            on_panic: TcOnPanic::Stop,
            delay_ms: 0,
        }
    }

    fn with_ltc() -> (Session, tempfile::TempDir, Recorder) {
        let (mut s, d, r) = session();
        s.apply_outputs(&[out("main", 2), out("aux", 1), ltc_out("p1-ltc", 2)])
            .unwrap();
        s.create_player("p1", "P").unwrap();
        (s, d, r)
    }

    fn tc(s: &Session) -> (String, bool) {
        let t = s.snapshot().players[0]
            .timecode
            .as_ref()
            .map(|t| (t.value.clone(), t.running));
        t.unwrap()
    }

    fn wait(mut f: impl FnMut() -> bool) {
        let until = Instant::now() + Duration::from_secs(3);
        while Instant::now() < until {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timeout");
    }

    #[test]
    fn the_timecode_is_checked_against_outputs_and_players() {
        let (mut s, _d, _r) = with_ltc();
        // wrong output, wrong generator, bad label, unknown output
        let mut bad = cfg(TcMode::Free, "00:00:00:00");
        bad.output = "main".into();
        assert!(matches!(
            s.set_timecode("p1", Some(bad)),
            Err(Error::Invalid(_))
        ));
        let mut bad = cfg(TcMode::Free, "00:00:00:00");
        bad.generator = 3;
        assert!(matches!(
            s.set_timecode("p1", Some(bad)),
            Err(Error::Invalid(_))
        ));
        assert!(matches!(
            s.set_timecode("p1", Some(cfg(TcMode::Free, "00:00:00:25"))),
            Err(Error::Invalid(_))
        ));
        s.set_timecode("p1", Some(cfg(TcMode::Free, "10:00:00:00")))
            .unwrap();
        // a second player cannot take the same generator
        s.create_player("p2", "Q").unwrap();
        assert!(matches!(
            s.set_timecode("p2", Some(cfg(TcMode::Free, "00:00:00:00"))),
            Err(Error::Invalid(_))
        ));
        // audio may not go to the LTC output
        s.clips().load("long.wav").ok();
        let bad = cue("x", "long.wav", "p1-ltc");
        assert!(s.set_cues("p1", vec![bad]).is_err());
        // follow works for a cartwall too (the tile that starts drives the timecode)
        s.create_player_of("w", "Wall", PlayerKind::Cartwall)
            .unwrap();
        s.apply_outputs(&[
            out("main", 2),
            out("aux", 1),
            ltc_out("p1-ltc", 2),
            ltc_out("w-ltc", 4),
        ])
        .unwrap();
        let mut f = cfg(TcMode::Follow, "00:00:00:00");
        f.generator = 4;
        f.output = "w-ltc".into();
        s.set_timecode("w", Some(f)).unwrap();
    }

    #[test]
    fn every_cue_can_start_the_timecode_at_its_own_label() {
        let (mut s, _d, _r) = with_ltc();
        s.clips().load("long.wav").unwrap();
        let mut b = cue("b", "long.wav", "main");
        b.tc_start = Some("11:00:00:00".into());
        s.set_cues("p1", vec![cue("a", "long.wav", "main"), b])
            .unwrap();
        s.set_timecode("p1", Some(cfg(TcMode::Follow, "10:00:00:00")))
            .unwrap();
        // cue 1 starts at its own label, cue 0 at the start of the player
        s.start("p1", Some(1), false).unwrap();
        wait(|| tc(&s).1);
        assert!(tc(&s).0.starts_with("11:00:00:"), "{}", tc(&s).0);
        s.stop("p1").unwrap();
        wait(|| !tc(&s).1);
        s.start("p1", Some(0), false).unwrap();
        wait(|| tc(&s).1);
        assert!(tc(&s).0.starts_with("10:00:00:"), "{}", tc(&s).0);
        s.stop("p1").unwrap();
        wait(|| !tc(&s).1);
        // the label is kept in the show
        let json = serde_json::to_string(&s.export_show()).unwrap();
        assert!(json.contains("\"tc_start\":\"11:00:00:00\""));
    }

    #[test]
    fn a_bad_cue_label_is_refused_and_the_frame_rate_is_checked() {
        let (mut s, _d, _r) = with_ltc();
        s.clips().load("long.wav").unwrap();
        for bad in ["11:00:00", "25:00:00:00", "abc", "11:00:00:31"] {
            let mut c = cue("a", "long.wav", "main");
            c.tc_start = Some(bad.into());
            assert!(
                matches!(s.set_cues("p1", vec![c]), Err(Error::Invalid(_))),
                "{bad}"
            );
        }
        // frame 27 fits 30 fps but not the 25 fps of the player's timecode
        let mut c = cue("a", "long.wav", "main");
        c.tc_start = Some("11:00:00:27".into());
        s.set_cues("p1", vec![c.clone()]).unwrap();
        assert!(matches!(
            s.set_timecode("p1", Some(cfg(TcMode::Follow, "10:00:00:00"))),
            Err(Error::Invalid(_))
        ));
        s.set_timecode("p1", None).unwrap();
        s.set_timecode(
            "p1",
            Some(TimecodeCfg {
                fps: Fps::F30,
                ..cfg(TcMode::Follow, "10:00:00:00")
            }),
        )
        .unwrap();
        // with a 25 fps timecode in place, a cue label with frame 27 is refused
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        s.set_timecode("p1", Some(cfg(TcMode::Follow, "10:00:00:00")))
            .unwrap();
        assert!(matches!(s.set_cues("p1", vec![c]), Err(Error::Invalid(_))));
    }

    #[test]
    fn cues_with_the_same_start_label_are_reported() {
        let (mut s, _d, _r) = with_ltc();
        s.clips().load("long.wav").unwrap();
        let own = |label: Option<&str>| {
            let mut c = cue("x", "long.wav", "main");
            c.tc_start = label.map(Into::into);
            c
        };
        let dups = |s: &Session| {
            s.snapshot().players[0]
                .timecode
                .as_ref()
                .unwrap()
                .duplicate_starts
                .clone()
        };
        s.set_timecode("p1", Some(cfg(TcMode::Follow, "10:00:00:00")))
            .unwrap();
        // no own starts: every cue has the start of the player, nothing to report
        s.set_cues("p1", vec![own(None), own(None)]).unwrap();
        assert!(dups(&s).is_empty());
        // two cues with the same own label, and one that equals the player's start
        s.set_cues(
            "p1",
            vec![
                own(Some("11:00:00:00")),
                own(None),
                own(Some("11:00:00:00")),
                own(Some("12:00:00:00")),
            ],
        )
        .unwrap();
        assert_eq!(dups(&s), vec![vec![0, 2]]);
        s.set_cues("p1", vec![own(Some("10:00:00:00")), own(None)])
            .unwrap();
        assert_eq!(dups(&s), vec![vec![0, 1]], "own start equals the default");
        s.set_cues(
            "p1",
            vec![own(Some("10:00:00:00")), own(Some("10:00:01:00"))],
        )
        .unwrap();
        assert!(dups(&s).is_empty());
    }

    #[test]
    fn a_tile_starts_the_timecode_at_its_own_label() {
        let (mut s, _d, _r) = session();
        s.apply_outputs(&[out("main", 2), out("aux", 1), ltc_out("w-ltc", 4)])
            .unwrap();
        s.clips().load("long.wav").unwrap();
        s.create_player_of("w", "Wall", PlayerKind::Cartwall)
            .unwrap();
        let mk = |i: usize, label: Option<&str>| {
            let mut c = cue("t", "long.wav", "main");
            c.tc_start = label.map(Into::into);
            PadDef {
                index: i,
                label: format!("T{i}"),
                color: String::new(),
                cue: c,
                mode: PadMode::Oneshot,
                retrigger: Retrigger::Restart,
                group: None,
                fade_in_ms: 0,
                fade_out_ms: 10,
                fader: Default::default(),
            }
        };
        s.set_banks(
            "w",
            vec![Bank {
                name: "A".into(),
                rows: 1,
                cols: 2,
                pads: vec![mk(0, Some("09:00:00:00")), mk(1, None)],
            }],
        )
        .unwrap();
        let mut f = cfg(TcMode::Follow, "10:00:00:00");
        f.generator = 4;
        f.output = "w-ltc".into();
        s.set_timecode("w", Some(f)).unwrap();
        let val = |s: &Session| {
            let snap = s.snapshot();
            let t = snap.players[0].timecode.as_ref().unwrap();
            (t.value.clone(), t.running)
        };
        s.press("w", 0, 0).unwrap();
        wait(|| val(&s).1);
        assert!(val(&s).0.starts_with("09:00:00:"), "{}", val(&s).0);
        s.panic().unwrap();
        wait(|| !val(&s).1);
        s.press("w", 0, 1).unwrap();
        wait(|| val(&s).1);
        assert!(val(&s).0.starts_with("10:00:00:"), "{}", val(&s).0);
    }

    #[test]
    fn apply_keeps_the_ltc_output_of_a_player() {
        let (mut s, _d, _r) = with_ltc();
        s.set_timecode("p1", Some(cfg(TcMode::Free, "00:00:00:00")))
            .unwrap();
        let r = s.apply_outputs(&[out("main", 2), out("aux", 1)]);
        assert!(matches!(r, Err(Error::Conflict(_))));
        s.set_timecode("p1", None).unwrap();
        s.apply_outputs(&[out("main", 2), out("aux", 1)]).unwrap();
    }

    #[test]
    fn free_run_starts_at_its_label_stops_and_survives_a_show_round_trip() {
        let (mut s, _d, rec) = with_ltc();
        s.set_timecode("p1", Some(cfg(TcMode::Free, "01:00:00:00")))
            .unwrap();
        assert_eq!(
            tc(&s),
            ("01:00:00:00".to_string(), false),
            "shows the start label"
        );
        s.tc_start("p1", None).unwrap();
        wait(|| tc(&s).1);
        std::thread::sleep(Duration::from_millis(900));
        let (v, running) = tc(&s);
        assert!(running);
        assert!(v.starts_with("01:00:00:") && v != "01:00:00:00", "ran: {v}");
        // the LTC output is not silent
        assert!(rec.0.lock().unwrap().iter().any(|x| x.abs() > 0.4));
        s.tc_stop("p1").unwrap();
        wait(|| !tc(&s).1);
        let held = tc(&s).0;
        std::thread::sleep(Duration::from_millis(100));
        assert_eq!(tc(&s).0, held);
        // free-run: a start from a given label
        s.tc_start("p1", Some("10:00:00:00")).unwrap();
        wait(|| tc(&s).1 && tc(&s).0.starts_with("10:00:00"));
        // panic stops it (the default)
        s.panic().unwrap();
        wait(|| !tc(&s).1);
        // JSON round trip keeps the settings
        let show = s.export_show();
        let json = serde_json::to_string(&show).unwrap();
        let back: ShowFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back.players[0].timecode, show.players[0].timecode);
        assert!(json.contains("\"fps\":\"25\""));
    }

    #[test]
    fn a_following_timecode_runs_with_the_cue_pauses_with_it_and_stops_with_it() {
        let (mut s, _d, _r) = with_ltc();
        s.clips().load("long.wav").unwrap();
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        s.set_timecode("p1", Some(cfg(TcMode::Follow, "00:10:00:00")))
            .unwrap();
        assert!(matches!(s.tc_start("p1", None), Err(Error::Conflict(_))));
        s.start("p1", None, false).unwrap();
        wait(|| tc(&s).1);
        std::thread::sleep(Duration::from_millis(600));
        let (v, _) = tc(&s);
        assert!(v.starts_with("00:10:00:"), "{v}");
        s.pause("p1").unwrap();
        wait(|| !tc(&s).1);
        let held = tc(&s).0;
        std::thread::sleep(Duration::from_millis(150));
        assert_eq!(tc(&s).0, held, "held while paused");
        s.resume("p1").unwrap();
        wait(|| tc(&s).1);
        // a seek to 2 s moves the timecode with it
        s.seek("p1", 48_000 * 2).unwrap();
        wait(|| tc(&s).0.starts_with("00:10:02:") || tc(&s).0.starts_with("00:10:03:"));
        s.stop("p1").unwrap();
        wait(|| !tc(&s).1);
    }

    #[test]
    fn a_delayed_timecode_starts_before_its_start_label_and_reaches_it_after_the_delay() {
        let (mut s, _d, _r) = with_ltc();
        s.clips().load("long.wav").unwrap();
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        let mut c = cfg(TcMode::Follow, "10:00:00:00");
        c.delay_ms = 2_000;
        s.set_timecode("p1", Some(c)).unwrap();
        s.start("p1", None, false).unwrap();
        wait(|| tc(&s).1);
        // right after the start the code shows 09:59:58:xx (2 s before the label) or 09:59:59:xx
        let v = tc(&s).0;
        assert!(
            v.starts_with("09:59:58:") || v.starts_with("09:59:59:"),
            "{v}"
        );
        wait(|| tc(&s).0.starts_with("10:00:00:"));
        s.stop("p1").unwrap();
    }

    fn main_cfg(mode: TcMode, start: &str) -> TimecodeCfg {
        TimecodeCfg {
            generator: 3,
            output: crate::ownership::MAIN_LTC_KEY.into(),
            ..cfg(mode, start)
        }
    }

    #[test]
    fn players_share_the_main_ltc_and_the_last_started_drives_it() {
        let (mut s, _d, _r) = with_ltc();
        let main_ltc = OutputDef {
            ltc: Some(3),
            ..out(crate::ownership::MAIN_LTC_KEY, 1)
        };
        s.apply_outputs(&[
            out("main", 2),
            out("aux", 1),
            ltc_out("p1-ltc", 2),
            main_ltc,
        ])
        .unwrap();
        s.create_player("p2", "Q").unwrap();
        s.clips().load("long.wav").unwrap();
        for id in ["p1", "p2"] {
            s.set_cues(id, vec![cue("a", "long.wav", "main")]).unwrap();
        }
        s.set_timecode("p1", Some(main_cfg(TcMode::Follow, "10:00:00:00")))
            .unwrap();
        // the second player shares the generator
        s.set_timecode("p2", Some(main_cfg(TcMode::Follow, "20:00:00:00")))
            .unwrap();
        // but not with another frame rate
        let mut odd = main_cfg(TcMode::Follow, "20:00:00:00");
        odd.fps = Fps::F30;
        assert!(matches!(
            s.set_timecode("p2", Some(odd)),
            Err(Error::Invalid(_))
        ));
        s.start("p1", None, false).unwrap();
        wait(|| tc(&s).1);
        assert!(tc(&s).0.starts_with("10:00:"), "{}", tc(&s).0);
        s.start("p2", None, false).unwrap();
        wait(|| {
            s.snapshot().players[1]
                .timecode
                .as_ref()
                .is_some_and(|t| t.value.starts_with("20:00:"))
        });
        // the first player ends: the generator keeps running for the second
        s.stop("p1").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(300));
        let snap = s.snapshot();
        let t = snap.players[1].timecode.as_ref().unwrap();
        assert!(t.running && t.value.starts_with("20:00:"), "{}", t.value);
        s.stop("p2").unwrap();
        // leaving the main LTC does not reset it for the other player
        s.set_timecode("p1", None).unwrap();
        s.set_timecode("p2", None).unwrap();
    }

    #[test]
    fn the_gain_envelope_of_a_layer_is_checked_and_saved() {
        let (mut s, _d, _r) = with_ltc();
        s.clips().load("long.wav").unwrap();
        let with = |env: Vec<EnvKey>| {
            let mut c = cue("a", "long.wav", "main");
            c.layers[0].env = env;
            vec![c]
        };
        let k = |frame, db| EnvKey { frame, db };
        s.set_cues("p1", with(vec![k(0, -6.0), k(4800, 0.0)]))
            .unwrap();
        let bad =
            |s: &mut Session, env| matches!(s.set_cues("p1", with(env)), Err(Error::Invalid(_)));
        assert!(bad(&mut s, vec![k(10, 0.0), k(10, 0.0)]), "same time twice");
        assert!(bad(&mut s, vec![k(0, 20.0)]), "too loud");
        assert!(bad(&mut s, vec![k(0, f32::NAN)]));
        assert!(bad(&mut s, vec![k(u32::MAX, 0.0)]), "behind the end");
        assert!(bad(
            &mut s,
            (0..=MAX_ENV_KEYS as u32).map(|i| k(i, 0.0)).collect()
        ));
        // it survives a save and load
        s.set_cues("p1", with(vec![k(0, -6.0)])).unwrap();
        let json = serde_json::to_string(&s.snapshot().players[0].cues).unwrap();
        assert!(json.contains("\"env\""), "{json}");
    }

    #[test]
    fn a_layer_offset_is_checked_and_makes_the_cue_longer() {
        let (mut s, _d, _r) = with_ltc();
        s.clips().load("long.wav").unwrap();
        let with = |ms: u32| {
            let mut c = cue("a", "long.wav", "main");
            c.layers[0].offset_ms = ms;
            vec![c]
        };
        s.set_cues("p1", with(2_000)).unwrap();
        assert!(matches!(
            s.set_cues("p1", with(MAX_LAYER_OFFSET_MS + 1)),
            Err(Error::Invalid(_))
        ));
        let plain = s.build_cue(&with(0)[0]).unwrap().1;
        let late = s.build_cue(&with(2_000)[0]).unwrap().1;
        assert_eq!(late, plain + 2_000 * 48);
    }

    #[test]
    fn the_pan_curve_of_a_layer_is_checked() {
        let (mut s, _d, _r) = with_ltc();
        s.clips().load("long.wav").unwrap();
        let with = |bal: Vec<BalKey>, output: &str| {
            let mut c = cue("a", "long.wav", output);
            c.layers[0].balance = bal;
            vec![c]
        };
        let k = |frame, pos| BalKey { frame, pos };
        s.set_cues("p1", with(vec![k(0, -1.0), k(4800, 1.0)], "main"))
            .unwrap();
        let bad = |s: &mut Session, bal, out: &str| {
            matches!(s.set_cues("p1", with(bal, out)), Err(Error::Invalid(_)))
        };
        // a mono channel doubled to both sides («Both channels») takes a pan curve as well
        let mut doubled = with(vec![k(0, -1.0), k(4800, 1.0)], "main");
        doubled[0].layers[0].channels = Some(vec![0, 0]);
        s.set_cues("p1", doubled).unwrap();
        assert!(bad(&mut s, vec![k(0, 1.5)], "main"), "out of range");
        assert!(bad(&mut s, vec![k(5, 0.0), k(5, 0.0)], "main"), "order");
        assert!(
            bad(&mut s, vec![k(u32::MAX, 0.0)], "main"),
            "behind the end"
        );
        assert!(bad(&mut s, vec![k(0, 0.0)], "aux"), "not a stereo output");
        let json = serde_json::to_string(&with(vec![k(0, 0.5)], "main")).unwrap();
        assert!(json.contains("balance"), "{json}");
    }

    #[test]
    fn the_main_ltc_can_be_muted() {
        let (mut s, _d, _r) = with_ltc();
        // without a main LTC there is nothing to mute
        assert!(matches!(s.set_ltc_mute(true), Err(Error::Conflict(_))));
        let main_ltc = OutputDef {
            ltc: Some(3),
            ..out(crate::ownership::MAIN_LTC_KEY, 1)
        };
        s.apply_outputs(&[out("main", 2), ltc_out("p1-ltc", 2), main_ltc])
            .unwrap();
        assert!(!s.snapshot().ltc_mute);
        s.set_ltc_mute(true).unwrap();
        assert!(s.snapshot().ltc_mute);
        s.set_ltc_mute(false).unwrap();
        assert!(!s.snapshot().ltc_mute);
    }

    #[test]
    fn the_delay_wraps_below_midnight_and_is_checked() {
        let (mut s, _d, _r) = with_ltc();
        s.clips().load("long.wav").unwrap();
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        let mut c = cfg(TcMode::Follow, "00:00:00:00");
        c.delay_ms = 1_000;
        s.set_timecode("p1", Some(c)).unwrap();
        s.start("p1", None, false).unwrap();
        wait(|| tc(&s).1);
        assert!(tc(&s).0.starts_with("23:59:59:"), "{}", tc(&s).0);
        s.stop("p1").unwrap();
        let mut too_long = cfg(TcMode::Follow, "00:00:00:00");
        too_long.delay_ms = MAX_TC_DELAY_MS + 1;
        assert!(matches!(
            s.set_timecode("p1", Some(too_long)),
            Err(Error::Invalid(_))
        ));
        let mut free = cfg(TcMode::Free, "00:00:00:00");
        free.delay_ms = 1_000;
        assert!(matches!(
            s.set_timecode("p1", Some(free)),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn panic_can_let_the_timecode_run_on() {
        let (mut s, _d, _r) = with_ltc();
        s.clips().load("long.wav").unwrap();
        s.set_cues("p1", vec![cue("a", "long.wav", "main")])
            .unwrap();
        let mut c = cfg(TcMode::Follow, "00:00:00:00");
        c.on_panic = TcOnPanic::Run;
        s.set_timecode("p1", Some(c)).unwrap();
        s.start("p1", None, false).unwrap();
        wait(|| tc(&s).1);
        s.panic().unwrap();
        std::thread::sleep(Duration::from_millis(400));
        assert!(tc(&s).1, "still running after the fade tail is gone");
    }
}

#[cfg(test)]
mod channel_tests {
    use super::tests::*;
    use super::*;

    fn poly(dir: &std::path::Path) {
        // eight channels, every channel a constant: 0.1 * (channel + 1)
        let spec = hound::WavSpec {
            channels: 8,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut w = hound::WavWriter::create(dir.join("poly.wav"), spec).unwrap();
        for _ in 0..48_000 {
            for c in 0..8 {
                w.write_sample(0.1 * (c + 1) as f32).unwrap();
            }
        }
        w.finalize().unwrap();
    }

    fn layer(ch: Option<Vec<u8>>, output: &str) -> LayerDef {
        LayerDef {
            channels: ch,
            ..cue("x", "poly.wav", output).layers[0].clone()
        }
    }

    #[test]
    fn a_layer_keeps_the_name_of_its_group() {
        let (mut s, d, _rec) = session();
        poly(d.path());
        s.clips().load("poly.wav").unwrap();
        s.create_player("p1", "P").unwrap();
        let mut c = CueDef {
            name: "a".into(),
            layers: vec![layer(Some(vec![0, 1]), "main"), layer(Some(vec![2]), "aux")],
            ..Default::default()
        };
        c.layers[1].name = "Kommentar".into();
        s.set_cues("p1", vec![c.clone()]).unwrap();
        // in the show only when there is one, and a show without the field loads
        let show = serde_json::to_value(s.export_show()).unwrap();
        let layers = &show["players"][0]["cues"][0]["layers"];
        assert!(layers[0].get("name").is_none());
        assert_eq!(layers[1]["name"], "Kommentar");
        for bad in ["x".repeat(41), "a\nb".into()] {
            c.layers[1].name = bad;
            assert!(matches!(
                s.set_cues("p1", vec![c.clone()]),
                Err(Error::Invalid(_))
            ));
        }
    }

    #[test]
    fn a_layer_plays_the_channels_it_is_given_in_that_order() {
        let (mut s, d, rec) = session();
        poly(d.path());
        s.clips().load("poly.wav").unwrap();
        s.create_player("p1", "P").unwrap();
        // eight channels do not fit the stereo output, a pair does, in any order (the recorder sees the first channel of each output)
        let all = CueDef {
            name: "a".into(),
            layers: vec![layer(None, "main")],
            ..Default::default()
        };
        assert!(matches!(
            s.set_cues("p1", vec![all]),
            Err(Error::Invalid(_))
        ));
        for bad in [Some(vec![]), Some(vec![8]), Some(vec![0, 1, 2])] {
            let c = CueDef {
                name: "a".into(),
                layers: vec![layer(bad, "main")],
                ..Default::default()
            };
            assert!(matches!(s.set_cues("p1", vec![c]), Err(Error::Invalid(_))));
        }
        let c = CueDef {
            name: "a".into(),
            layers: vec![layer(Some(vec![6, 4]), "main"), layer(Some(vec![2]), "aux")],
            ..Default::default()
        };
        s.set_cues("p1", vec![c]).unwrap();
        s.start("p1", None, false).unwrap();
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            let got = rec.0.lock().unwrap().clone();
            if got.iter().any(|v| (v - 0.7).abs() < 1e-5) {
                assert!(
                    got.iter().any(|v| (v - 0.3).abs() < 1e-5),
                    "channel 3 on aux"
                );
                assert!(
                    !got.iter().any(|v| (v - 0.1).abs() < 1e-5),
                    "channel 1 is not played"
                );
                break;
            }
            assert!(Instant::now() < until, "no audio");
            std::thread::sleep(Duration::from_millis(10));
        }
    }
}

#[cfg(test)]
mod pan_tests {
    use super::tests::*;
    use super::*;

    fn pk(frame: u32, pos: f32) -> PanKey {
        PanKey {
            frame,
            azimuth_deg: pos * 180.0,
            elevation_deg: 0.0,
            spread_pct: 0.0,
            divergence_pct: 0.0,
            lfe_db: -100.0,
            lfe_only: false,
        }
    }

    fn panned(keys: Vec<PanKey>) -> CueDef {
        let mut c = cue("x", "short.wav", "main");
        c.layers[0].pan = Some(keys);
        c
    }

    #[test]
    fn panning_needs_the_player_option_a_fitting_output_and_sane_keys() {
        let (mut s, _d, _rec) = session();
        s.clips().load("short.wav").unwrap();
        s.create_player("p1", "P").unwrap();
        let one = vec![pk(0, 0.0)];
        // off by default
        assert!(matches!(
            s.set_cues("p1", vec![panned(one.clone())]),
            Err(Error::Invalid(_))
        ));
        s.set_panning("p1", PanMode::Static).unwrap();
        // the test output has two channels: no speaker ring
        assert!(matches!(
            s.set_cues("p1", vec![panned(one.clone())]),
            Err(Error::Invalid(_))
        ));
        // static: one key only; out of range and unordered keys
        let two = vec![pk(0, 0.0), pk(10, 1.0)];
        assert!(matches!(
            s.set_cues("p1", vec![panned(two)]),
            Err(Error::Invalid(_))
        ));
        s.set_panning("p1", PanMode::Timed).unwrap();
        let wrong = [vec![pk(0, 3.0)], vec![pk(5, 0.0), pk(5, 1.0)], vec![]];
        for k in wrong {
            assert!(matches!(
                s.set_cues("p1", vec![panned(k)]),
                Err(Error::Invalid(_))
            ));
        }
        // switching it off is refused while cues use it; here none does
        s.set_panning("p1", PanMode::Off).unwrap();
        assert!(matches!(
            s.set_panning("nope", PanMode::Off),
            Err(Error::NotFound(_))
        ));
    }
}

#[cfg(test)]
mod stream_player_tests {
    use super::tests::*;
    use super::*;
    use crate::stream::tests::{data, radio};

    fn wait(what: &str, mut f: impl FnMut() -> bool) {
        for _ in 0..400 {
            if f() {
                return;
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        panic!("timeout: {what}");
    }

    fn stream_state(s: &Session) -> StreamState {
        s.snapshot().players.remove(0).stream.unwrap()
    }

    fn cfg(url: &str) -> StreamCfg {
        StreamCfg {
            url: url.into(),
            output: "main".into(),
            gain: 1.0,
            buffer_ms: 500,
        }
    }

    #[test]
    fn a_stream_player_plays_and_stops_and_the_show_keeps_it() {
        let (mut s, _d, rec) = session();
        s.create_player_of("radio", "Radio", PlayerKind::Stream)
            .unwrap();
        assert_eq!(stream_state(&s).phase, "idle");
        // settings are checked
        assert!(s.set_stream("radio", cfg("ftp://example.com/x")).is_err());
        let mut bad = cfg("http://192.0.2.1/x");
        bad.output = "nope".into();
        assert!(s.set_stream("radio", bad).is_err());
        let mut bad = cfg("http://192.0.2.1/x");
        bad.buffer_ms = 10;
        assert!(s.set_stream("radio", bad).is_err());
        assert!(s.start("radio", None, true).is_err(), "no URL yet");

        let (url, _c) = radio(data("sine_44k.mp3"), "audio/mpeg", 200, true);
        s.set_stream("radio", cfg(&url)).unwrap();
        s.start("radio", None, true).unwrap();
        assert_eq!(s.snapshot().players[0].state, Transport::Playing);
        wait("playing", || stream_state(&s).phase == "playing");
        let st = stream_state(&s);
        assert_eq!(st.format, "MP3 44.1 kHz stereo");
        assert!(s.pause("radio").is_err(), "a stream cannot be paused");
        wait("audio on the output", || {
            rec.0.lock().unwrap().iter().any(|v| v.abs() > 0.05)
        });
        // the level of the stream is shown while it plays and falls back to silence after the stop
        assert_eq!(stream_state(&s).peak_db.len(), 2);
        wait("stream level", || stream_state(&s).peak_db[0] > -40.0);
        assert!(stream_state(&s).peak_db[0] <= 0.0);

        // the show keeps the settings; editing a running stream is refused
        assert_eq!(s.export_show().players[0].stream.url, url);
        assert!(s.set_stream("radio", cfg(&url)).is_err());
        // the level changes while it plays, also in show mode
        s.set_mode(Mode::Show);
        s.set_stream_gain("radio", 0.5).unwrap();
        assert!(s.set_stream("radio", cfg(&url)).is_err());
        assert!(s.set_stream_gain("radio", 9.0).is_err());
        s.set_mode(Mode::Edit);
        assert_eq!(stream_state(&s).cfg.gain, 0.5);

        s.stop("radio").unwrap();
        assert_eq!(stream_state(&s).phase, "idle");
        assert_eq!(s.snapshot().players[0].state, Transport::Stopped);
        wait("silence after stop", || {
            let v = rec.0.lock().unwrap();
            v.len() > 4800 && v[v.len() - 2400..].iter().all(|x| x.abs() < 1e-6)
        });
        assert_eq!(stream_state(&s).peak_db, [-120.0, -120.0]);
    }

    #[test]
    fn a_missing_stream_is_reported_and_panic_stops_it() {
        let (mut s, _d, _r) = session();
        s.create_player_of("radio", "Radio", PlayerKind::Stream)
            .unwrap();
        let (url, _c) = radio(Vec::new(), "audio/mpeg", 404, false);
        s.set_stream("radio", cfg(&url)).unwrap();
        s.start("radio", None, true).unwrap();
        wait("missing", || stream_state(&s).phase == "missing");
        assert!(stream_state(&s).error.starts_with("stream missing"));
        s.panic().unwrap();
        assert_eq!(stream_state(&s).phase, "idle");
        // a stream player is deleted while it runs
        s.start("radio", None, true).unwrap();
        s.delete_player("radio").unwrap();
        assert!(s.snapshot().players.is_empty());
    }
}

#[cfg(test)]
mod replaced_file_tests {
    use super::tests::*;
    use super::*;

    #[test]
    fn a_cue_is_checked_against_the_file_it_plays_now() {
        let (mut s, d, _rec) = session();
        s.create_player("p1", "P").unwrap();
        s.clips().load("long.wav").unwrap();
        s.clips().load("short.wav").unwrap();
        // a cue made for a long file, then the file was replaced by a short one
        let mut long = cue("a", "long.wav", "main");
        long.layers[0].in_frame = Some(10_000);
        long.layers[0].out_frame = Some(200_000);
        let mut other = cue("b", "long.wav", "aux");
        other.layers[0].channels = Some(vec![1]);
        s.set_cues("p1", vec![long, other]).unwrap();
        wav(d.path(), "long.wav", 1, 480, 0.5);
        s.clips().forget("long.wav");
        s.clips().load("long.wav").unwrap();
        let e = s.start("p1", Some(0), false).unwrap_err().to_string();
        assert!(e.contains("outside the file"), "{e}");
        // channel 1 does not exist in a mono file
        let e = s.start("p1", Some(1), false).unwrap_err().to_string();
        assert!(e.contains("do not exist"), "{e}");
        assert_eq!(s.snapshot().players[0].state, Transport::Stopped);
        // the engine still runs: it renders blocks
        let before = s.shared().blocks.load(std::sync::atomic::Ordering::Relaxed);
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(s.shared().blocks.load(std::sync::atomic::Ordering::Relaxed) > before);
    }
}

#[cfg(test)]
mod owner_tests {
    use super::tests::*;
    use super::*;
    use serde_json::json;

    fn owned(player: &str, kind: &str) -> OutputDef {
        serde_json::from_value(json!({"player": player, "kind": kind})).unwrap()
    }

    fn two_players() -> (Session, tempfile::TempDir) {
        let (mut s, d, _r) = session();
        for n in ["long.wav", "short.wav"] {
            s.clips().load(n).unwrap();
        }
        s.apply_outputs(&[]).unwrap();
        s.create_player("band", "Band Backing").unwrap();
        s.create_player("radio", "Radio").unwrap();
        s.apply_player_outputs(vec![
            owned("band", "5.1"),
            owned("band", "stereo"),
            owned("band", "stereo"),
            owned("radio", "stereo"),
        ])
        .unwrap();
        (s, d)
    }

    fn labels(s: &Session) -> Vec<String> {
        let mut v: Vec<String> = s.outputs().into_iter().map(|o| o.label).collect();
        v.sort();
        v
    }

    #[test]
    fn outputs_get_keys_channels_and_fixed_names_from_the_player() {
        let (s, _d) = two_players();
        assert_eq!(
            labels(&s),
            [
                "Band Backing 5.1",
                "Band Backing Stereo 1",
                "Band Backing Stereo 2",
                "Radio Stereo"
            ]
        );
        let six = s
            .outputs()
            .into_iter()
            .find(|o| o.label == "Band Backing 5.1")
            .unwrap();
        assert_eq!((six.channels, six.key.as_str()), (6, "band/5-1-1"));
    }

    #[test]
    fn a_player_cannot_use_the_output_of_another_player() {
        let (mut s, _d) = two_players();
        let e = s.set_cues("radio", vec![cue("x", "long.wav", "band/stereo-1")]);
        assert!(matches!(e, Err(Error::Conflict(m)) if m.contains("another player")));
        s.set_cues("band", vec![cue("x", "long.wav", "band/stereo-1")])
            .unwrap();
        // moving the output to the other player in an Apply is refused while a cue uses it
        let mut wanted = s.outputs();
        wanted
            .iter_mut()
            .find(|o| o.key == "band/stereo-1")
            .unwrap()
            .player = Some("radio".into());
        assert!(s.apply_player_outputs(wanted).is_err());
    }

    #[test]
    fn an_apply_without_a_player_or_with_an_unknown_kind_is_refused() {
        let (mut s, _d) = two_players();
        let mut wanted = s.outputs();
        wanted.push(OutputDef {
            player: None,
            ..owned("band", "stereo")
        });
        assert!(matches!(
            s.apply_player_outputs(wanted),
            Err(Error::Invalid(_))
        ));
        let mut wanted = s.outputs();
        wanted.push(owned("band", "quad"));
        assert!(matches!(
            s.apply_player_outputs(wanted),
            Err(Error::Invalid(_))
        ));
    }

    #[test]
    fn renaming_a_player_renames_its_outputs_and_deleting_it_removes_them() {
        let (mut s, _d) = two_players();
        let key = s
            .outputs()
            .into_iter()
            .find(|o| o.label == "Radio Stereo")
            .unwrap()
            .key;
        s.rename_player("radio", "Web Radio").unwrap();
        assert!(labels(&s).contains(&"Web Radio Stereo".to_string()));
        assert_eq!(
            s.outputs()
                .iter()
                .find(|o| o.label == "Web Radio Stereo")
                .unwrap()
                .key,
            key
        );
        s.delete_player("radio").unwrap();
        assert_eq!(s.outputs().len(), 3);
        assert!(s
            .outputs()
            .iter()
            .all(|o| o.player.as_deref() == Some("band")));
    }
}

#[cfg(test)]
mod platform_tests {
    use super::tests::*;
    use super::*;
    use crate::seed::parse;

    fn seeds() -> Vec<crate::seed::PlayerSeed> {
        parse(
            r#"[{"id":"p1","name":"Player 1","kind":"cuelist","outputs":["5.1","stereo"]},
                {"id":"cw","name":"Cartwall","kind":"cartwall","outputs":["stereo","stereo"]}]"#,
        )
        .unwrap()
    }

    fn keys(s: &Session) -> Vec<(String, String)> {
        let mut v: Vec<(String, String)> =
            s.outputs().into_iter().map(|o| (o.key, o.label)).collect();
        v.sort();
        v
    }

    #[test]
    fn players_and_outputs_are_made_with_the_keys_of_the_ui_and_made_only_once() {
        let (mut s, _d, _r) = session();
        let log = s.provision(&seeds()).unwrap();
        assert!(log.iter().any(|l| l.contains("made player p1")), "{log:?}");
        assert!(log.iter().any(|l| l.contains("dropped 2")), "{log:?}");
        assert_eq!(
            keys(&s),
            [
                ("cw/stereo-1".into(), "Cartwall Stereo 1".into()),
                ("cw/stereo-2".into(), "Cartwall Stereo 2".into()),
                ("p1/5-1-1".into(), "Player 1 5.1".into()),
                ("p1/stereo-1".into(), "Player 1 Stereo".into()),
            ]
        );
        let ch = |k: &str| s.outputs().iter().find(|o| o.key == k).unwrap().channels;
        assert_eq!((ch("p1/5-1-1"), ch("p1/stereo-1")), (6, 2));
        let again = s.provision(&seeds()).unwrap();
        assert!(again.is_empty(), "{again:?}");
        assert_eq!(keys(&s).len(), 4);
    }

    #[test]
    fn afterwards_everything_can_be_changed_like_any_player() {
        let (mut s, _d, _r) = session();
        s.provision(&seeds()).unwrap();
        s.rename_player("p1", "Band").unwrap();
        assert!(keys(&s).iter().any(|(_, l)| l == "Band 5.1"));
        // change the outputs of the player: remove the 5.1, add a 7.1
        let mut wanted = s.outputs();
        wanted.retain(|o| o.key != "p1/5-1-1");
        wanted.push(OutputDef {
            key: String::new(),
            label: String::new(),
            channels: 0,
            ltc: None,
            player: Some("p1".into()),
            kind: Some("7.1".into()),
        });
        s.apply_player_outputs(wanted).unwrap();
        assert!(keys(&s).iter().any(|(k, _)| k == "p1/7-1-1"));
        assert!(!keys(&s).iter().any(|(k, _)| k == "p1/5-1-1"));
        // delete a made player, make new ones
        s.delete_player("cw").unwrap();
        assert!(!keys(&s).iter().any(|(k, _)| k.starts_with("cw/")));
        s.create_player_of("extra", "Extra", PlayerKind::Cartwall)
            .unwrap();
    }

    #[test]
    fn it_works_in_show_mode_too() {
        let (mut s, _d, _r) = session();
        s.set_mode(Mode::Show);
        s.provision(&seeds()).unwrap();
        assert_eq!(s.snapshot().mode, Mode::Show);
        assert_eq!(keys(&s).len(), 4);
    }
}

#[cfg(test)]
mod routing_matrix_tests {
    use super::tests::*;
    use super::*;
    use serde_json::json;

    /// Eight channels, channel n is the constant 0.1 * (n + 1), `secs` seconds long.
    fn poly(dir: &std::path::Path, secs: usize) {
        let spec = hound::WavSpec {
            channels: 8,
            sample_rate: 48_000,
            bits_per_sample: 32,
            sample_format: hound::SampleFormat::Float,
        };
        let mut w = hound::WavWriter::create(dir.join("poly.wav"), spec).unwrap();
        for _ in 0..48_000 * secs {
            for c in 0..8 {
                w.write_sample(0.1 * (c + 1) as f32).unwrap();
            }
        }
        w.finalize().unwrap();
    }

    fn cell(file_ch: u8, output: &str, out_ch: u8, gain_db: f32) -> RouteCell {
        RouteCell {
            file_ch,
            output: output.into(),
            out_ch,
            gain_db,
        }
    }

    fn routed(cells: Vec<RouteCell>) -> CueDef {
        let mut c = cue("r", "poly.wav", "main");
        c.layers[0].routing = Some(cells);
        c
    }

    fn setup() -> (Session, tempfile::TempDir, Recorder) {
        let (s, d, rec) = session();
        poly(d.path(), 10);
        s.clips().load("poly.wav").unwrap();
        let mut s = s;
        s.create_player("p1", "P").unwrap();
        (s, d, rec)
    }

    fn invalid(s: &mut Session, c: CueDef) -> String {
        match s.set_cues("p1", vec![c]) {
            Err(Error::Invalid(m)) => m,
            other => panic!("expected Invalid, got {other:?}"),
        }
    }

    fn wait_for(rec: &Recorder, f: impl Fn(&[f32]) -> bool) {
        let until = Instant::now() + Duration::from_secs(3);
        loop {
            if f(&rec.0.lock().unwrap()) {
                return;
            }
            assert!(Instant::now() < until, "no audio");
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    fn has(v: &[f32], x: f32) -> bool {
        v.iter().any(|s| (s - x).abs() < 1e-4)
    }

    #[test]
    fn a_routing_is_checked_cell_by_cell() {
        let (mut s, _d, _r) = setup();
        let ok = vec![cell(0, "main", 0, 0.0)];
        s.set_cues("p1", vec![routed(ok.clone())]).unwrap();
        for (bad, what) in [
            (vec![], "no cell"),
            (vec![cell(0, "nope", 0, 0.0)], "does not exist"),
            (vec![cell(0, "main", 2, 0.0)], "no channel 3"),
            (vec![cell(8, "main", 0, 0.0)], "no channel 9"),
            (vec![cell(0, "main", 0, 24.5)], "dB"),
            (vec![cell(0, "main", 0, -121.0)], "dB"),
            (vec![cell(0, "main", 0, f32::NAN)], "dB"),
            (
                vec![cell(0, "main", 0, 0.0), cell(0, "main", 0, -6.0)],
                "twice",
            ),
        ] {
            let m = invalid(&mut s, routed(bad));
            assert!(m.contains(what), "{m:?} should mention {what:?}");
        }
        // -120 dB is the lower end and means off
        s.set_cues("p1", vec![routed(vec![cell(0, "main", 0, -120.0)])])
            .unwrap();
        // the limit of cells
        let many: Vec<RouteCell> = (0..=MAX_ROUTE_CELLS)
            .map(|i| cell((i % 8) as u8, "main", ((i / 8) % 2) as u8, 0.0))
            .collect();
        assert!(many.len() > MAX_ROUTE_CELLS);
        assert!(invalid(&mut s, routed(many)).contains("at most"));
    }

    #[test]
    fn a_routing_excludes_channels_pan_and_balance() {
        let (mut s, _d, _r) = setup();
        let one = vec![cell(0, "main", 0, 0.0)];
        let mut c = routed(one.clone());
        c.layers[0].channels = Some(vec![0]);
        assert!(invalid(&mut s, c).contains("routing matrix"));
        let mut c = routed(one.clone());
        c.layers[0].balance = vec![BalKey { frame: 0, pos: 0.0 }];
        assert!(invalid(&mut s, c).contains("routing matrix"));
        let mut c = routed(one);
        c.layers[0].pan = Some(Vec::new());
        assert!(invalid(&mut s, c).contains("routing matrix"));
    }

    #[test]
    fn a_routing_cannot_use_a_timecode_output() {
        let (mut s, _d, _r) = setup();
        let mut ltc = out("tc", 1);
        ltc.ltc = Some(3);
        s.apply_outputs(&[out("main", 2), out("aux", 1), ltc])
            .unwrap();
        let m = invalid(&mut s, routed(vec![cell(0, "tc", 0, 0.0)]));
        assert!(m.contains("timecode"));
    }

    #[test]
    fn the_file_channels_are_checked_again_when_the_cue_starts() {
        let (mut s, d, _r) = setup();
        s.set_cues("p1", vec![routed(vec![cell(7, "main", 0, 0.0)])])
            .unwrap();
        // the file is replaced by a stereo one
        wav(d.path(), "poly.wav", 2, 48_000 * 10, 0.5);
        s.clips().forget("poly.wav");
        s.clips().load("poly.wav").unwrap();
        let e = s.start("p1", None, false);
        assert!(
            matches!(&e, Err(Error::Invalid(m)) if m.contains("no channel 8")),
            "{e:?}"
        );
    }

    #[test]
    fn a_routing_layer_becomes_one_engine_layer_per_output_in_one_cue() {
        let (mut s, _d, _r) = setup();
        let def = routed(vec![
            cell(2, "main", 0, 0.0),
            cell(2, "main", 1, -6.0),
            cell(5, "aux", 0, 0.0),
            cell(1, "aux", 0, -120.0),
        ]);
        s.set_cues("p1", vec![def.clone()]).unwrap();
        let (cue, len) = s.build_cue(&def).unwrap();
        assert_eq!(cue.layers.len(), 2);
        assert_eq!(len, 480_000);
        let (a, b) = (&cue.layers[0], &cue.layers[1]);
        assert_eq!(a.matrix.as_ref().unwrap().len(), 2);
        assert_eq!(b.matrix.as_ref().unwrap().len(), 1, "-120 dB is off");
        assert_ne!(a.output, b.output);
        assert!((a.matrix.as_ref().unwrap()[1].2 - 0.501_187).abs() < 1e-4);
        assert_eq!(def.layers[0].engine_layers(), 2);
        // nothing audible: one silent layer, the length stays
        let quiet = routed(vec![cell(2, "main", 0, -120.0)]);
        let (cue, len) = s.build_cue(&quiet).unwrap();
        assert_eq!((cue.layers.len(), len), (1, 480_000));
        assert_eq!(cue.layers[0].matrix, Some(Vec::new()));
        // a layer without routing is as before
        let plain = cue_plain();
        let (cue, _) = s.build_cue(&plain).unwrap();
        assert_eq!(cue.layers.len(), 1);
        assert!(cue.layers[0].matrix.is_none());
    }

    fn cue_plain() -> CueDef {
        let mut c = cue("p", "poly.wav", "main");
        c.layers[0].channels = Some(vec![0, 1]);
        c
    }

    #[test]
    fn one_cue_with_a_routing_counts_once_and_plays_every_output() {
        let (mut s, _d, rec) = setup();
        // file channel 3 (0.3) to main, channel 6 (0.6) to aux
        s.set_cues(
            "p1",
            vec![routed(vec![
                cell(2, "main", 0, 0.0),
                cell(5, "aux", 0, 0.0),
            ])],
        )
        .unwrap();
        s.start("p1", None, false).unwrap();
        wait_for(&rec, |v| has(v, 0.3) && has(v, 0.6));
        let snap = s.snapshot();
        assert_eq!(snap.players[0].active.len(), 1);
        s.stop("p1").unwrap();
    }

    #[test]
    fn the_live_fader_of_a_later_layer_finds_its_engine_layer() {
        let (mut s, _d, rec) = setup();
        let mut c = routed(vec![cell(2, "main", 0, 0.0), cell(5, "aux", 0, 0.0)]);
        // second layer: file channel 1 (0.1) on aux
        let mut second = c.layers[0].clone();
        second.routing = None;
        second.output = "aux".into();
        second.channels = Some(vec![0]);
        c.layers.push(second);
        s.set_cues("p1", vec![c]).unwrap();
        s.start("p1", None, false).unwrap();
        wait_for(&rec, |v| has(v, 0.7));
        // layer 1 is engine layer 2: only the plain channel goes quiet
        s.set_layer("p1", 0, 1, 1.0, true).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        rec.0.lock().unwrap().clear();
        wait_for(&rec, |v| has(v, 0.6) && has(v, 0.3));
        let got = rec.0.lock().unwrap().clone();
        assert!(!has(&got, 0.7) && !has(&got, 0.1), "layer 1 is muted");
        // and layer 0 mutes both of its outputs
        s.set_layer("p1", 0, 0, 1.0, true).unwrap();
        std::thread::sleep(Duration::from_millis(300));
        rec.0.lock().unwrap().clear();
        std::thread::sleep(Duration::from_millis(300));
        let got = rec.0.lock().unwrap().clone();
        assert!(!has(&got, 0.6) && !has(&got, 0.3));
        s.stop("p1").unwrap();
    }

    #[test]
    fn the_show_keeps_the_routing_and_an_old_show_has_none() {
        let (mut s, _d, _r) = setup();
        let cells = vec![cell(0, "main", 1, -3.0), cell(1, "aux", 0, 0.0)];
        s.set_cues("p1", vec![routed(cells.clone())]).unwrap();
        let show = s.export_show();
        let json = serde_json::to_string(&show).unwrap();
        assert_eq!(show.version, SHOW_VERSION);
        let back: ShowFile = serde_json::from_str(&json).unwrap();
        assert_eq!(back, show);
        assert_eq!(back.players[0].cues[0].layers[0].routing, Some(cells));
        s.load_show(back).unwrap();
        // a layer without routing does not write the field, and a show from before loads
        let plain = serde_json::to_value(&cue("x", "short.wav", "main").layers[0]).unwrap();
        assert!(plain.get("routing").is_none());
        let old = json!({"file": "short.wav", "output": "main"});
        let l: LayerDef = serde_json::from_value(old).unwrap();
        assert_eq!(l.routing, None);
        let with = json!({"file": "poly.wav", "output": "main",
            "routing": [{"file_ch": 1, "output": "aux", "out_ch": 0}]});
        let l: LayerDef = serde_json::from_value(with).unwrap();
        assert_eq!(l.routing.unwrap()[0].gain_db, 0.0, "0 dB when left out");
    }

    #[test]
    fn a_show_with_too_many_cells_is_refused_before_anything_changes() {
        let (mut s, _d, _r) = setup();
        let mut show = s.export_show();
        let mut c = routed(vec![cell(0, "main", 0, 0.0)]);
        c.layers[0].routing = Some(vec![cell(0, "main", 0, 0.0); MAX_ROUTE_CELLS + 1]);
        show.players[0].cues = vec![c];
        assert!(matches!(s.load_show(show), Err(Error::Invalid(_))));
    }

    #[test]
    fn the_outputs_of_a_routing_belong_to_the_player() {
        let (mut s, d, _r) = setup();
        s.apply_outputs(&[]).unwrap();
        s.create_player("radio", "Radio").unwrap();
        let owned = |p: &str| -> OutputDef {
            serde_json::from_value(json!({"player": p, "kind": "stereo"})).unwrap()
        };
        s.apply_player_outputs(vec![owned("p1"), owned("p1"), owned("radio")])
            .unwrap();
        let _ = d;
        let keys: Vec<String> = s.outputs().into_iter().map(|o| o.key).collect();
        let (a, b, r) = (&keys[0], &keys[1], &keys[2]);
        let mut c = cue("r", "poly.wav", a);
        c.layers[0].routing = Some(vec![cell(0, a, 0, 0.0), cell(1, b, 0, 0.0)]);
        s.set_cues("p1", vec![c.clone()]).unwrap();
        // an output of another player is refused, also in a cell that is not the main output
        c.layers[0].routing = Some(vec![cell(0, a, 0, 0.0), cell(1, r, 0, 0.0)]);
        assert!(matches!(
            s.set_cues("p1", vec![c.clone()]),
            Err(Error::Conflict(m)) if m.contains("another player")
        ));
        // an output that a routing uses cannot be removed
        c.layers[0].routing = Some(vec![cell(0, a, 0, 0.0), cell(1, b, 0, 0.0)]);
        s.set_cues("p1", vec![c]).unwrap();
        let wanted: Vec<OutputDef> = s.outputs().into_iter().filter(|o| &o.key != b).collect();
        assert!(s.apply_player_outputs(wanted).is_err());
    }
}

#[cfg(test)]
mod save_memory_tests {
    use super::tests::{cue, session, wav};
    use super::*;

    fn wait(mut f: impl FnMut() -> bool) {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timeout");
    }

    /// Six cues, each with its own file `c0.wav` … `c5.wav` (1 s mono, 192 000 bytes decoded).
    fn six() -> (Session, tempfile::TempDir) {
        let (mut s, d, _r) = session();
        let mut cues = Vec::new();
        for i in 0..6 {
            let n = format!("c{i}.wav");
            wav(d.path(), &n, 1, 48_000, 0.1);
            s.clips().load(&n).unwrap();
            cues.push(cue(&format!("cue {i}"), &n, "aux"));
        }
        s.create_player("p1", "One").unwrap();
        s.set_cues("p1", cues).unwrap();
        (s, d)
    }

    fn loaded(s: &Session) -> Vec<usize> {
        (0..6)
            .filter(|i| s.clips().get(&format!("c{i}.wav")).is_some())
            .collect()
    }

    fn to_show(s: &mut Session) {
        s.trim_for_show();
        for f in s.preload_files() {
            s.clips().load(&f).unwrap();
        }
        s.set_mode(Mode::Show);
    }

    #[test]
    fn the_window_starts_at_the_standby_cue_and_wraps_with_repeat() {
        let (mut s, _d) = six();
        s.set_save_memory("p1", true, Some(3)).unwrap();
        assert_eq!(Session::resident_cues(s.player("p1").unwrap()), [0, 1, 2]);
        s.select("p1", 4).unwrap();
        assert_eq!(Session::resident_cues(s.player("p1").unwrap()), [4, 5]);
        s.set_repeat("p1", true).unwrap();
        assert_eq!(Session::resident_cues(s.player("p1").unwrap()), [4, 5, 0]);
        s.set_save_memory("p1", true, Some(1)).unwrap();
        assert_eq!(Session::resident_cues(s.player("p1").unwrap()), [4]);
        assert!(s.set_save_memory("p1", true, Some(0)).is_err());
        assert!(s.set_save_memory("p1", true, Some(65)).is_err());
    }

    #[test]
    fn the_preload_counts_only_the_window() {
        let (mut s, _d) = six();
        assert_eq!(s.preload_files().len(), 6, "without the option: all files");
        s.set_save_memory("p1", true, None).unwrap();
        let mut f = s.preload_files();
        f.sort();
        assert_eq!(f, ["c0.wav", "c1.wav", "c2.wav"]);
        let report = crate::preload::Report::estimate(s.clips(), &s.preload_files());
        assert_eq!(report.needed_bytes, 3 * 48_000 * 4);
        // the clips outside the window were loaded for editing: they go before the check
        assert_eq!(loaded(&s).len(), 6);
        s.trim_for_show();
        assert_eq!(loaded(&s), [0, 1, 2]);
    }

    #[test]
    fn go_moves_the_window_and_lets_go_of_what_is_behind() {
        let (mut s, _d) = six();
        s.set_save_memory("p1", true, Some(2)).unwrap();
        to_show(&mut s);
        assert_eq!(loaded(&s), [0, 1]);
        assert_eq!(
            s.start_checked("p1", None, true).unwrap(),
            Started::Voice(1)
        );
        // standby is 1: the window is 1 and 2, the running cue 0 and the one after it stay
        wait(|| {
            s.poll();
            loaded(&s) == [0, 1, 2]
        });
        s.stop("p1").unwrap();
        wait(|| {
            s.poll();
            s.player("p1").unwrap().active.is_empty() && loaded(&s) == [1, 2]
        });
    }

    #[test]
    fn a_cue_that_is_not_in_memory_waits_for_its_files_and_starts() {
        let (mut s, _d) = six();
        s.set_save_memory("p1", true, Some(2)).unwrap();
        to_show(&mut s);
        assert!(s.clips().get("c5.wav").is_none());
        assert_eq!(
            s.start_checked("p1", Some(5), false).unwrap(),
            Started::Loading
        );
        assert_eq!(s.snapshot().players[0].loading, Some(5));
        assert!(s.snapshot().players[0].active.is_empty());
        wait(|| {
            s.poll();
            !s.snapshot().players[0].active.is_empty()
        });
        let snap = s.snapshot();
        assert_eq!(snap.players[0].active[0].cue, 5);
        assert_eq!(snap.players[0].loading, None);
        assert_eq!(snap.players[0].load_error, None);
    }

    #[test]
    fn a_file_that_cannot_be_decoded_ends_the_wait_with_an_error() {
        let (mut s, d) = six();
        s.set_save_memory("p1", true, Some(2)).unwrap();
        to_show(&mut s);
        std::fs::write(d.path().join("c4.wav"), b"not audio").unwrap();
        assert_eq!(
            s.start_checked("p1", Some(4), false).unwrap(),
            Started::Loading
        );
        wait(|| {
            s.poll();
            s.snapshot().players[0].load_error.is_some()
        });
        let snap = s.snapshot();
        assert_eq!(snap.players[0].loading, None);
        assert!(snap.players[0].active.is_empty());
        // Stop ends a wait too
        let (mut s, _d) = six();
        s.set_save_memory("p1", true, Some(2)).unwrap();
        to_show(&mut s);
        s.start_checked("p1", Some(5), false).unwrap();
        s.stop("p1").unwrap();
        assert_eq!(s.snapshot().players[0].loading, None);
    }

    #[test]
    fn players_without_the_option_keep_everything_and_the_option_is_stored() {
        let (mut s, _d) = six();
        s.create_player("p2", "Two").unwrap();
        s.set_cues("p2", vec![cue("x", "c5.wav", "main")]).unwrap();
        s.set_save_memory("p1", true, Some(2)).unwrap();
        // c5 is also used by p2 (no option): it stays
        s.trim_for_show();
        assert_eq!(loaded(&s), [0, 1, 5]);
        let show = s.export_show();
        assert!(show.players[0].save_memory);
        assert_eq!(show.players[0].memory_window, 2);
        let json = serde_json::to_value(&show).unwrap();
        assert_eq!(json["players"][0]["memory_window"], 2);
        assert!(json["players"][1].get("save_memory").is_none());
        assert!(json["players"][1].get("memory_window").is_none());
        // an old show without the fields reads as off with the default window
        let p: ShowPlayer =
            serde_json::from_value(serde_json::json!({"id": "p3", "name": "Old"})).unwrap();
        assert!(!p.save_memory);
        assert_eq!(p.memory_window, DEFAULT_MEMORY_WINDOW);
    }
}

#[cfg(test)]
mod asrun_tests {
    use super::tests::{cue, session};
    use super::*;
    use crate::asrun::{AsRun, Settings};

    fn logged() -> (Session, tempfile::TempDir, Arc<AsRun>, tempfile::TempDir) {
        let (mut s, d, _r) = session();
        let state = tempfile::tempdir().unwrap();
        let log = AsRun::with_probe(state.path(), Box::new(|_| Some(u64::MAX)));
        log.set_settings(Settings {
            enabled: true,
            show_only: false,
            ..Settings::default()
        })
        .unwrap();
        s.set_asrun(log.clone());
        for n in ["long.wav", "short.wav"] {
            s.clips().load(n).unwrap();
        }
        s.create_player("p1", "Player 1").unwrap();
        s.set_cues(
            "p1",
            vec![
                cue("Intro", "long.wav", "main"),
                cue("Sting", "short.wav", "aux"),
            ],
        )
        .unwrap();
        (s, d, log, state)
    }

    fn events(log: &AsRun) -> Vec<(String, String, String, String)> {
        log.flush();
        log.read(None, None, None, 1000)
            .0
            .iter()
            .map(|v| {
                let g = |k: &str| v[k].as_str().unwrap_or_default().to_string();
                (g("event"), g("cue"), g("cue_name"), g("source"))
            })
            .collect()
    }

    fn wait(mut f: impl FnMut() -> bool) {
        let until = Instant::now() + Duration::from_secs(5);
        while Instant::now() < until {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("timeout");
    }

    #[test]
    fn show_only_logs_pads_and_cues_in_show_mode_only() {
        let (mut s, _d, log, _st) = logged();
        log.set_settings(Settings {
            enabled: true,
            show_only: true,
            ..Settings::default()
        })
        .unwrap();
        // edit mode: nothing is written
        s.start("p1", None, true).unwrap();
        s.stop("p1").unwrap();
        assert!(events(&log).is_empty());
        // show mode: written
        s.set_mode(Mode::Show);
        s.start("p1", None, true).unwrap();
        s.stop("p1").unwrap();
        let e: Vec<String> = events(&log).into_iter().map(|x| x.0).collect();
        assert_eq!(e, ["start", "stop"]);
        // the switch off writes in edit mode again
        log.set_settings(Settings {
            enabled: true,
            show_only: false,
            ..Settings::default()
        })
        .unwrap();
        s.set_mode(Mode::Edit);
        s.start("p1", None, true).unwrap();
        assert_eq!(events(&log).len(), 3);
    }

    #[test]
    fn start_stop_and_the_source_are_logged() {
        let (mut s, _d, log, _st) = logged();
        s.set_source("midi");
        s.start("p1", None, true).unwrap();
        s.set_source("ui");
        s.stop("p1").unwrap();
        let e = events(&log);
        assert_eq!(
            e,
            [
                ("start".into(), "1".into(), "Intro".into(), "midi".into()),
                ("stop".into(), "1".into(), "Intro".into(), "ui".into()),
            ]
        );
        let first = &log.read(None, None, None, 10).0[0];
        assert_eq!(first["player"], "p1");
        assert_eq!(first["player_name"], "Player 1");
        assert_eq!(first["files"], serde_json::json!(["long.wav"]));
        assert!(first["tc"].is_null());
    }

    #[test]
    fn a_cue_that_ends_on_its_own_is_logged_as_auto() {
        let (mut s, _d, log, _st) = logged();
        s.set_source("api");
        s.start("p1", Some(1), false).unwrap();
        wait(|| {
            s.poll();
            s.player("p1").unwrap().active.is_empty()
        });
        let e = events(&log);
        assert_eq!(e[0].0, "start");
        assert_eq!(
            e[1],
            ("end".into(), "2".into(), "Sting".into(), "auto".into())
        );
        assert_eq!(e.len(), 2);
    }

    #[test]
    fn panic_and_stop_of_one_cue_are_logged() {
        let (mut s, _d, log, _st) = logged();
        s.start("p1", Some(0), false).unwrap();
        s.stop_cue("p1", 0).unwrap();
        s.start("p1", Some(0), false).unwrap();
        s.panic().unwrap();
        let kinds: Vec<String> = events(&log).into_iter().map(|e| e.0).collect();
        assert_eq!(kinds, ["start", "stop", "start", "panic"]);
    }

    #[test]
    fn nothing_is_logged_while_the_log_is_off() {
        let (mut s, _d, log, _st) = logged();
        log.set_settings(Settings::default()).unwrap();
        s.start("p1", None, true).unwrap();
        assert!(events(&log).is_empty());
    }
}
