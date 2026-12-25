//! The audio engine: one real-time thread on the TAI block clock.
//!
//! Block n covers the sample indices `[start, start + commit)`. The thread sleeps
//! until the TAI time of the end of the block, applies the pending commands,
//! renders every output and writes the block. A cue that starts in block n starts
//! at the same index `S = start` in every layer and in every output, so all
//! layers are sample-aligned in all flows (SPECIFICATION.md, "Sample-genau über
//! alle Layer auf der Plattform-Uhr"). The engine has no clock of its own.
//!
//! The control side talks to the thread through lock-free rings. The thread does
//! not allocate, lock or touch files; objects it is done with go back to the
//! control side through the garbage ring and are dropped there.

use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use crate::model::{Cue, LayerSpec, MAX_CHANNELS};
use crate::timing;

pub const MAX_OUTPUTS: usize = 128;
pub const MAX_VOICES: usize = 64;
/// Timecode generators (one per player that has timecode).
pub const MAX_TC: usize = 64;
/// Monitor groups (one per player): a stereo downmix of a group's voices that the browser can
/// listen to, see `preview::monitor`.
pub const MAX_GROUPS: usize = 64;
/// Channel counts with a downmix row of their own (1 to 16).
pub const DOWNMIX_CHANNELS: usize = 16;
const MON_RING: usize = 48_000;
/// Ring of the monitor of one output (interleaved stereo): 250 ms.
const MON_OUT_RING: usize = 24_000;
const COMMAND_RING: usize = 256;
const GARBAGE_RING: usize = 256;

/// Destination of one output's blocks, normally an MXL flow writer.
pub trait Sink: Send {
    /// Write `count` samples per channel for the indices `[start, start + count)`.
    /// `planar` holds the channels one after the other, `count` samples each.
    fn write(&mut self, start: u64, count: usize, planar: &[f32]) -> Result<(), String>;
}

/// One output of the player: a fixed channel count and a sink.
pub struct Output {
    sink: Box<dyn Sink>,
    channels: usize,
    buf: Vec<f32>,
    /// Channel 0 carries the LTC of this timecode generator instead of cue audio.
    ltc: Option<usize>,
}

impl Output {
    /// An output whose only channel is the LTC signal of timecode generator `tc`.
    pub fn ltc(sink: Box<dyn Sink>, tc: usize, commit: usize) -> Result<Self, String> {
        if tc >= MAX_TC {
            return Err(format!("timecode generator {tc} does not exist"));
        }
        let mut o = Self::new(sink, 1, commit)?;
        o.ltc = Some(tc);
        Ok(o)
    }

    pub fn new(sink: Box<dyn Sink>, channels: usize, commit: usize) -> Result<Self, String> {
        if channels == 0 || channels > MAX_CHANNELS {
            return Err(format!("channel count {channels} not supported"));
        }
        Ok(Self {
            sink,
            channels,
            buf: vec![0.0; channels * commit],
            ltc: None,
        })
    }
}

/// A message from the control side to the audio thread.
pub enum Command {
    /// Install (or with `None` remove) the output in `slot`.
    SetOutput {
        slot: usize,
        output: Option<Box<Output>>,
    },
    /// Start `cue` as voice `id` at its position `start_pos` (frames). A voice with
    /// the same id is replaced.
    Play {
        id: u64,
        cue: Box<Cue>,
        start_pos: u64,
        opts: PlayOpts,
        /// Start on the next beat, bar or marker of another voice that plays (the box goes back as
        /// garbage once the audio thread has used it).
        quant: Option<Box<Quant>>,
    },
    Stop {
        id: u64,
    },
    StopAll,
    Pause {
        id: u64,
    },
    Resume {
        id: u64,
    },
    Seek {
        id: u64,
        pos: u64,
    },
    /// Fade voice `id` out over `samples` and remove it.
    FadeOut {
        id: u64,
        samples: u32,
    },
    /// Fade every voice out over `samples` (panic).
    FadeAll {
        samples: u32,
    },
    /// Run timecode generator `tc` from the sample position `pos` (samples from
    /// 00:00:00:00) at the start of the block.
    TcRun {
        tc: usize,
        pos: u64,
        fps: crate::ltc::Fps,
    },
    /// The voice stops driving its generator, which keeps running (panic with
    /// "timecode keeps running").
    TcUnlink {
        id: u64,
    },
    /// Forget generator `tc`: stopped and without a position (after its settings changed).
    TcReset {
        tc: usize,
    },
    /// Stop generator `tc` (the LTC output goes silent, the position is held).
    TcStop {
        tc: usize,
    },
    /// Start a stream source as stream voice `id` (an existing one with that id is replaced).
    PlayStream {
        id: u64,
        src: Box<StreamSrc>,
    },
    /// Fade stream voice `id` out over `samples` and remove it.
    StopStream {
        id: u64,
        samples: u32,
    },
    /// Change level and mute of one layer of voice `id`, while it plays.
    SetLayer {
        id: u64,
        layer: usize,
        gain: f32,
        mute: bool,
    },
}

/// Length of the ramp for a live level change, in samples (15 ms at 48 kHz): a change from 0 to 1
/// takes this long. Bigger levels ramp with the same time per unit of level above 1.
pub const GAIN_RAMP: f32 = 720.0;

/// `cur` moved toward `target` by one block of `n` samples: linear, at most `1/GAIN_RAMP` per
/// sample (times the larger level when that is above 1), so the step stays small.
pub fn ramp_to(cur: f32, target: f32, n: usize) -> f32 {
    let slope = cur.max(target).max(1.0) / GAIN_RAMP;
    let max = slope * n as f32;
    let d = target - cur;
    if d.abs() <= max {
        target
    } else {
        cur + max.copysign(d)
    }
}

/// How a voice plays beyond the cue itself.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PlayOpts {
    /// Start again at the beginning when the longest layer has ended.
    pub looping: bool,
    /// Fade-in in samples (0: none).
    pub fade_in: u32,
    /// Let a timecode generator follow this voice.
    pub tc: Option<TcLink>,
    /// Monitor group (player slot) of the voice, for listening in the browser and «Live stumm».
    pub group: Option<u8>,
}

/// Longest wait of a quantised start (30 s); a later place starts at once.
pub const QUANT_MAX_WAIT: i64 = 30 * 48_000;
/// Most marker places in a `Quant`.
pub const QUANT_MARKS: usize = 64;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum QuantKind {
    Beat,
    Bar,
    Marker,
}

/// «Start on the next beat / bar / marker of the voice `reference`»: places in the time of the cue of
/// the reference voice (frames from its start). The audio thread looks at the reference when the command
/// arrives; the new voice then starts at that frame, inside the render block, sample-aligned with it.
/// Nothing found (the reference does not play, loops, is paused, or the next place is behind its end or
/// too far away): the start is immediate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Quant {
    pub reference: u64,
    pub kind: QuantKind,
    /// A beat of the grid in cue time (may be negative).
    pub first: i64,
    /// Frames of a beat times 1000.
    pub period_milli: u64,
    pub per_bar: u32,
    /// Marker places in cue time, ascending (`Marker`).
    pub marks: [i64; QUANT_MARKS],
    pub n_marks: u8,
    /// Hand-over: the reference voice ends at the place where the new voice starts. `Some(n)` fades it
    /// out over the `n` samples before that place (0: a hard cut, the last sound is the frame before),
    /// `None` lets it play on. Only when a place was found (otherwise the start is immediate and
    /// nothing ends).
    pub end_fade: Option<u32>,
}

impl Quant {
    /// Frames from `cur` (position of the reference in its cue) to the next place at or after it, or
    /// `None` when there is none before `ref_len` or within `QUANT_MAX_WAIT`.
    pub fn wait(&self, cur: i64, ref_len: i64) -> Option<i64> {
        let line = match self.kind {
            QuantKind::Marker => self.marks[..usize::from(self.n_marks).min(QUANT_MARKS)]
                .iter()
                .copied()
                .find(|m| *m >= cur)?,
            QuantKind::Beat | QuantKind::Bar => {
                if self.period_milli == 0 {
                    return None;
                }
                let step = if self.kind == QuantKind::Bar {
                    i128::from(self.period_milli) * i128::from(self.per_bar.max(1))
                } else {
                    i128::from(self.period_milli)
                };
                let rel = i128::from(cur - self.first) * 1000;
                let k = (rel + step - 1).div_euclid(step); // ceil
                let milli = k * step;
                self.first + ((milli + 500).div_euclid(1000)) as i64
            }
        };
        let wait = line - cur;
        (0..=QUANT_MAX_WAIT)
            .contains(&wait)
            .then_some(wait)
            .filter(|_| line < ref_len)
    }
}

/// A voice drives a timecode generator: the generator shows `offset` plus the
/// position of the voice, starts with it, pauses with it, jumps with a seek and
/// stops when the voice ends. All in the same block as the voice itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcLink {
    pub tc: usize,
    pub fps: crate::ltc::Fps,
    /// Timecode position (samples from 00:00:00:00) of the start of the cue.
    pub offset: u64,
}

/// What the audio thread hands back for dropping on the control side.
pub enum Garbage {
    Cue(Box<Cue>),
    Output(Box<Output>),
    Stream(Box<StreamSrc>),
    Quant(Box<Quant>),
}

/// Maximum number of stream voices.
pub const MAX_STREAMS: usize = 16;

/// Length of the fades of a stream voice (start after a gap, end of the data): short, no click.
pub const STREAM_FADE: usize = 2400;

/// What the stream worker and the audio thread tell each other, without locks.
#[derive(Debug, Default)]
pub struct StreamCtl {
    /// Level (f32 bits), changeable while it plays.
    pub gain: AtomicU32,
    /// The worker has enough in the buffer: the audio thread may play.
    pub go: AtomicBool,
    /// The connection is gone and nothing more will come: play out the buffer, fade, stop.
    pub ended: AtomicBool,
    /// Written by the audio thread: 0 waiting, 1 playing, 2 emptied after the end.
    pub state: AtomicU32,
    /// Frames the audio thread could not get (the buffer ran dry while the connection lived).
    pub underruns: AtomicU64,
    /// Written by the audio thread: level (f32 bits, linear) of the left and right channel, with a
    /// slow decay. Mono is shown on both.
    pub peak: [AtomicU32; 2],
}

/// A stream as the audio thread plays it: interleaved 48 kHz samples from a ring.
pub struct StreamSrc {
    pub rx: rtrb::Consumer<f32>,
    pub channels: usize,
    /// Output slot in the engine.
    pub output: usize,
    pub group: Option<u8>,
    pub ctl: Arc<StreamCtl>,
}

impl std::fmt::Debug for StreamSrc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StreamSrc")
            .field("channels", &self.channels)
            .field("output", &self.output)
            .finish()
    }
}

struct StreamVoice {
    id: u64,
    src: Box<StreamSrc>,
    /// Gain now (0..1) of the fade-in after a gap.
    ramp: f32,
    /// Remaining stop fade in frames, once stopping.
    stopping: Option<(u32, u32)>,
}

/// What `Engine::drain_garbage` dropped.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct Drained {
    pub cues: usize,
    pub outputs: usize,
    pub streams: usize,
}

/// Counters and meters, readable from any thread.
pub struct Shared {
    pub blocks: AtomicU64,
    /// Blocks where the thread woke up too late and re-synchronised.
    pub late_blocks: AtomicU64,
    /// Longest `render` since the last read (`swap(0)` by the reader), in ns.
    pub render_ns_peak: AtomicU64,
    /// Times the TAI clock was found to have jumped back and the thread re-synchronised.
    pub clock_jumps: AtomicU64,
    /// Sink write errors.
    pub write_errors: AtomicU64,
    /// Commands that could not run (no free voice slot, bad slot).
    pub rejected_commands: AtomicU64,
    /// Garbage that did not fit the ring and was leaked.
    pub leaked: AtomicU64,
    pub voices: AtomicU32,
    pub realtime: AtomicBool,
    /// First CPU the audio thread is pinned to, -1 when it is not pinned.
    pub audio_cpu: AtomicI32,
    /// Preload checks that refused the show mode (metric `errors_total`).
    pub preload_refused: AtomicU64,
    /// Peak of the last blocks per output slot and channel, f32 bits. Reset by
    /// `take_peak`.
    peaks: Vec<AtomicU32>,
    voice_ids: Vec<AtomicU64>,
    voice_pos: Vec<AtomicU64>,
    voice_state: Vec<AtomicU32>,
    tc_pos: Vec<AtomicU64>,
    tc_state: Vec<AtomicU32>,
    /// Somebody listens to this group: the audio thread writes its downmix to the ring.
    pub mon_on: Vec<AtomicBool>,
    /// «Live stumm»: the voices of the group stay off the outputs (still monitored).
    pub live_mute: Vec<AtomicBool>,
    /// «LTC stumm»: the LTC output of this generator stays silent (the generator runs on).
    pub tc_mute: Vec<AtomicBool>,
    /// Downmix coefficients, f32 bits: `[channels - 1][left 16, right 16]`.
    downmix: Vec<AtomicU32>,
    /// Somebody listens to this output: the audio thread writes its stereo downmix to the ring.
    pub mon_out_on: Vec<AtomicBool>,
    /// The consumer ends of the monitor rings of the outputs, taken once by the monitor hub.
    mon_out_rx: Mutex<Option<Vec<rtrb::Consumer<f32>>>>,
    /// The consumer ends of the monitor rings, taken once by the monitor hub.
    mon_rx: Mutex<Option<Vec<rtrb::Consumer<f32>>>>,
}

/// Where a timecode generator is, as the audio thread last saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TcInfo {
    /// Samples from 00:00:00:00 at the end of the last block.
    pub pos: u64,
    pub running: bool,
    pub fps: crate::ltc::Fps,
}

/// Where a voice is, as the audio thread last saw it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct VoiceInfo {
    /// Position in frames from the start of the cue.
    pub pos: u64,
    pub paused: bool,
    pub fading: bool,
}

impl Shared {
    fn new() -> Self {
        let shared = Self {
            blocks: AtomicU64::new(0),
            late_blocks: AtomicU64::new(0),
            render_ns_peak: AtomicU64::new(0),
            clock_jumps: AtomicU64::new(0),
            write_errors: AtomicU64::new(0),
            rejected_commands: AtomicU64::new(0),
            leaked: AtomicU64::new(0),
            voices: AtomicU32::new(0),
            realtime: AtomicBool::new(false),
            audio_cpu: AtomicI32::new(-1),
            preload_refused: AtomicU64::new(0),
            peaks: (0..MAX_OUTPUTS * MAX_CHANNELS)
                .map(|_| AtomicU32::new(0))
                .collect(),
            voice_ids: (0..MAX_VOICES).map(|_| AtomicU64::new(0)).collect(),
            voice_pos: (0..MAX_VOICES).map(|_| AtomicU64::new(0)).collect(),
            voice_state: (0..MAX_VOICES).map(|_| AtomicU32::new(0)).collect(),
            tc_pos: (0..MAX_TC).map(|_| AtomicU64::new(0)).collect(),
            tc_state: (0..MAX_TC).map(|_| AtomicU32::new(0)).collect(),
            mon_on: (0..MAX_GROUPS).map(|_| AtomicBool::new(false)).collect(),
            live_mute: (0..MAX_GROUPS).map(|_| AtomicBool::new(false)).collect(),
            tc_mute: (0..MAX_TC).map(|_| AtomicBool::new(false)).collect(),
            downmix: (0..DOWNMIX_CHANNELS * 2 * DOWNMIX_CHANNELS)
                .map(|_| AtomicU32::new(0))
                .collect(),
            mon_out_on: (0..MAX_OUTPUTS).map(|_| AtomicBool::new(false)).collect(),
            mon_out_rx: Mutex::new(None),
            mon_rx: Mutex::new(None),
        };
        crate::downmix::defaults().apply(&shared);
        shared
    }

    /// Set the stereo downmix of outputs with `channels` channels (1 to 16): one gain per
    /// channel for the left and one for the right ear.
    pub fn set_downmix(&self, channels: usize, left: &[f32], right: &[f32]) {
        if !(1..=DOWNMIX_CHANNELS).contains(&channels)
            || left.len() != channels
            || right.len() != channels
        {
            return;
        }
        let base = (channels - 1) * 2 * DOWNMIX_CHANNELS;
        for c in 0..DOWNMIX_CHANNELS {
            let (l, r) = (
                left.get(c).copied().unwrap_or(0.0),
                right.get(c).copied().unwrap_or(0.0),
            );
            self.downmix[base + c].store(l.to_bits(), Ordering::Relaxed);
            self.downmix[base + DOWNMIX_CHANNELS + c].store(r.to_bits(), Ordering::Relaxed);
        }
    }

    /// Gains of the downmix for an output of `channels` channels.
    fn downmix_of(&self, channels: usize) -> ([f32; MAX_CHANNELS], [f32; MAX_CHANNELS]) {
        let mut l = [0.0f32; MAX_CHANNELS];
        let mut r = [0.0f32; MAX_CHANNELS];
        if (1..=DOWNMIX_CHANNELS).contains(&channels) {
            let base = (channels - 1) * 2 * DOWNMIX_CHANNELS;
            for c in 0..channels {
                l[c] = f32::from_bits(self.downmix[base + c].load(Ordering::Relaxed));
                r[c] = f32::from_bits(
                    self.downmix[base + DOWNMIX_CHANNELS + c].load(Ordering::Relaxed),
                );
            }
        } else {
            for c in 0..channels.min(MAX_CHANNELS) {
                if c % 2 == 0 {
                    l[c] = std::f32::consts::FRAC_1_SQRT_2;
                } else {
                    r[c] = std::f32::consts::FRAC_1_SQRT_2;
                }
            }
        }
        (l, r)
    }

    /// The monitor rings (interleaved stereo, one per group); only the first call gets them.
    pub fn take_monitor_rings(&self) -> Option<Vec<rtrb::Consumer<f32>>> {
        self.mon_rx.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// The monitor rings of the outputs (interleaved stereo, one per output slot); only the first call gets them.
    pub fn take_output_monitor_rings(&self) -> Option<Vec<rtrb::Consumer<f32>>> {
        self.mon_out_rx
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    /// Position and state of timecode generator `tc` (`None` before it ever ran).
    pub fn tc(&self, tc: usize) -> Option<TcInfo> {
        let state = self.tc_state.get(tc)?.load(Ordering::Acquire);
        let fps = crate::ltc::Fps::from_code((state >> 8) as u8)?;
        Some(TcInfo {
            pos: self.tc_pos[tc].load(Ordering::Relaxed),
            running: state & 1 != 0,
            fps,
        })
    }

    /// Position and state of voice `id`, or `None` when it does not play (any more).
    pub fn voice(&self, id: u64) -> Option<VoiceInfo> {
        for slot in 0..MAX_VOICES {
            let state = self.voice_state[slot].load(Ordering::Acquire);
            if state != 0 && self.voice_ids[slot].load(Ordering::Relaxed) == id {
                return Some(VoiceInfo {
                    pos: self.voice_pos[slot].load(Ordering::Relaxed),
                    paused: state & 2 != 0,
                    fading: state & 4 != 0,
                });
            }
        }
        None
    }

    /// The peak (linear, 0..) of one output channel since the last call.
    pub fn take_peak(&self, slot: usize, channel: usize) -> f32 {
        f32::from_bits(self.peaks[slot * MAX_CHANNELS + channel].swap(0, Ordering::Relaxed))
    }
}

#[derive(Clone, Copy)]
enum Transport {
    Playing,
    Paused(u64),
}

struct Voice {
    id: u64,
    cue: Box<Cue>,
    len: u64,
    /// Index of position 0 of the cue (while playing).
    base: i64,
    transport: Transport,
    fade: Option<Fade>,
    looping: bool,
    fade_in: Option<Fade>,
    tc: Option<TcLink>,
    group: Option<u8>,
}

/// One timecode generator: the position at an index, running or held.
#[derive(Clone, Copy, Default)]
struct Tc {
    fps: Option<crate::ltc::Fps>,
    running: bool,
    /// Held position (stopped) or index of position 0 (running).
    pos: u64,
    base: i64,
    /// The voice that drives it (0: nobody, started by a command).
    owner: u64,
}

impl Tc {
    fn at(&self, index: i64) -> u64 {
        if self.running {
            (index - self.base).max(0) as u64
        } else {
            self.pos
        }
    }
}

#[derive(Clone, Copy)]
struct Fade {
    /// Index where the ramp starts (gain 1) and its length in samples.
    start: i64,
    len: i64,
}

/// The engine state the audio thread owns. Public so tests can drive it block by
/// block without a thread.
pub struct Core {
    commit: usize,
    outputs: Vec<Option<Box<Output>>>,
    voices: Vec<Option<Voice>>,
    streams: Vec<Option<StreamVoice>>,
    tcs: Vec<Tc>,
    /// Index of the block being handled (for stopping a generator in `remove_voice`).
    now: i64,
    garbage: rtrb::Producer<Garbage>,
    shared: Arc<Shared>,
    /// Producer ends of the monitor rings and the block being summed (left, right per group).
    mon_tx: Vec<rtrb::Producer<f32>>,
    /// Producer ends of the output monitor rings (the stereo downmix of an output as it is written).
    mon_out_tx: Vec<rtrb::Producer<f32>>,
    mon_buf: Vec<f32>,
}

impl Core {
    fn new(commit: usize, garbage: rtrb::Producer<Garbage>, shared: Arc<Shared>) -> Self {
        let mut mon_tx = Vec::with_capacity(MAX_GROUPS);
        let mut mon_rx = Vec::with_capacity(MAX_GROUPS);
        for _ in 0..MAX_GROUPS {
            let (tx, rx) = rtrb::RingBuffer::new(MON_RING);
            mon_tx.push(tx);
            mon_rx.push(rx);
        }
        *shared.mon_rx.lock().unwrap_or_else(|e| e.into_inner()) = Some(mon_rx);
        let mut mon_out_tx = Vec::with_capacity(MAX_OUTPUTS);
        let mut mon_out_rx = Vec::with_capacity(MAX_OUTPUTS);
        for _ in 0..MAX_OUTPUTS {
            let (tx, rx) = rtrb::RingBuffer::new(MON_OUT_RING);
            mon_out_tx.push(tx);
            mon_out_rx.push(rx);
        }
        *shared.mon_out_rx.lock().unwrap_or_else(|e| e.into_inner()) = Some(mon_out_rx);
        Self {
            mon_tx,
            mon_out_tx,
            mon_buf: vec![0.0; MAX_GROUPS * 2 * commit],
            commit,
            outputs: (0..MAX_OUTPUTS).map(|_| None).collect(),
            voices: (0..MAX_VOICES).map(|_| None).collect(),
            streams: (0..MAX_STREAMS).map(|_| None).collect(),
            tcs: (0..MAX_TC).map(|_| Tc::default()).collect(),
            now: 0,
            garbage,
            shared,
        }
    }

    fn discard(&mut self, item: Garbage) {
        if self.garbage.push(item).is_err() {
            // Dropping here would free memory in the audio thread; leak instead.
            self.shared.leaked.fetch_add(1, Ordering::Relaxed);
        }
    }

    fn reject(&self) {
        self.shared
            .rejected_commands
            .fetch_add(1, Ordering::Relaxed);
    }

    fn find(&self, id: u64) -> Option<usize> {
        self.voices
            .iter()
            .position(|v| v.as_ref().is_some_and(|v| v.id == id))
    }

    /// Run generator `tc` from `pos` at index `at`, driven by voice `owner`.
    fn tc_run(&mut self, link: TcLink, pos: u64, at: i64, owner: u64) {
        if let Some(t) = self.tcs.get_mut(link.tc) {
            *t = Tc {
                fps: Some(link.fps),
                running: true,
                pos,
                base: at - pos as i64,
                owner,
            };
        }
    }

    /// Hold generator `tc` at index `at`, only when `owner` drives it.
    fn tc_hold(&mut self, tc: usize, at: i64, owner: u64) {
        if let Some(t) = self.tcs.get_mut(tc) {
            if t.owner == owner && t.running {
                t.pos = t.at(at);
                t.running = false;
            }
        }
    }

    fn remove_voice(&mut self, i: usize) {
        if let Some(voice) = self.voices[i].take() {
            if let Some(link) = voice.tc {
                self.tc_hold(link.tc, self.now, voice.id);
            }
            self.discard(Garbage::Cue(voice.cue));
        }
    }

    /// Start the fade-out of voice slot `i`. A paused voice has nothing to fade: it
    /// is removed. A voice that already fades keeps its ramp.
    fn fade_voice(&mut self, i: usize, samples: u32, start: u64) {
        let Some(v) = self.voices[i].as_mut() else {
            return;
        };
        match v.transport {
            Transport::Paused(_) => self.remove_voice(i),
            Transport::Playing if v.fade.is_none() => {
                v.fade = Some(Fade {
                    start: start as i64,
                    len: i64::from(samples.max(1)),
                });
            }
            Transport::Playing => {}
        }
    }

    /// Let voice slot `i` end at index `at`: a ramp over the `len` samples before it (shortened to what is
    /// left from `now`), the first silent frame is `at`. `len` 0 is a hard cut: the last sound is `at - 1`.
    /// A voice that already fades keeps its ramp.
    fn end_voice_at(&mut self, i: usize, at: i64, len: u32, now: i64) {
        let Some(v) = self.voices[i].as_mut() else {
            return;
        };
        if v.fade.is_some() || !matches!(v.transport, Transport::Playing) {
            return;
        }
        let from = (at - i64::from(len)).max(now);
        v.fade = Some(if at > from {
            Fade {
                start: from,
                len: at - from,
            }
        } else {
            Fade {
                start: at - 1,
                len: 1,
            }
        });
    }

    /// Apply one command for the block that starts at index `start`.
    pub fn apply(&mut self, command: Command, start: u64) {
        self.now = start as i64;
        match command {
            Command::SetOutput { slot, output } => {
                if slot >= MAX_OUTPUTS {
                    return self.reject();
                }
                if let Some(old) = std::mem::replace(&mut self.outputs[slot], output) {
                    self.discard(Garbage::Output(old));
                }
            }
            Command::Play {
                id,
                cue,
                start_pos,
                opts,
                quant,
            } => {
                if let Some(i) = self.find(id) {
                    self.remove_voice(i);
                }
                let Some(free) = self.voices.iter().position(Option::is_none) else {
                    self.discard(Garbage::Cue(cue));
                    if let Some(q) = quant {
                        self.discard(Garbage::Quant(q));
                    }
                    return self.reject();
                };
                if !cue.is_sound() {
                    self.discard(Garbage::Cue(cue));
                    if let Some(q) = quant {
                        self.discard(Garbage::Quant(q));
                    }
                    return self.reject();
                }
                let len = cue.len() as u64;
                // a quantised start waits for the next place of another voice (silence until then)
                let found = quant.as_ref().and_then(|q| {
                    let r = self.voices.iter().flatten().find(|v| v.id == q.reference)?;
                    if !matches!(r.transport, Transport::Playing) || r.looping {
                        return None;
                    }
                    let wait = q.wait(start as i64 - r.base, r.len as i64)?;
                    Some((q.reference, wait, q.end_fade))
                });
                let wait = found.map_or(0, |(_, w, _)| w);
                if let Some(q) = quant {
                    self.discard(Garbage::Quant(q));
                }
                let at = start as i64 + wait;
                // hand-over: the old voice ends at the very frame where the new one starts
                if let Some((reference, _, Some(len))) = found {
                    if let Some(i) = self.find(reference) {
                        self.end_voice_at(i, at, len, start as i64);
                    }
                }
                self.voices[free] = Some(Voice {
                    id,
                    cue,
                    len,
                    base: at - start_pos as i64,
                    transport: Transport::Playing,
                    fade: None,
                    looping: opts.looping,
                    fade_in: (opts.fade_in > 0).then_some(Fade {
                        start: at,
                        len: i64::from(opts.fade_in),
                    }),
                    tc: opts.tc,
                    group: opts.group.filter(|g| usize::from(*g) < MAX_GROUPS),
                });
                if let Some(link) = opts.tc {
                    self.tc_run(link, link.offset + start_pos, at, id);
                }
            }
            Command::Stop { id } => {
                if let Some(i) = self.find(id) {
                    self.remove_voice(i);
                }
            }
            Command::PlayStream { id, src } => {
                if let Some(i) = self
                    .streams
                    .iter()
                    .position(|s| s.as_ref().is_some_and(|s| s.id == id))
                {
                    if let Some(old) = self.streams[i].take() {
                        self.discard(Garbage::Stream(old.src));
                    }
                }
                let Some(free) = self.streams.iter().position(Option::is_none) else {
                    self.discard(Garbage::Stream(src));
                    return self.reject();
                };
                self.streams[free] = Some(StreamVoice {
                    id,
                    src,
                    ramp: 0.0,
                    stopping: None,
                });
            }
            Command::StopStream { id, samples } => {
                if let Some(v) = self.streams.iter_mut().flatten().find(|s| s.id == id) {
                    let n = samples.max(1);
                    v.stopping.get_or_insert((n, n));
                }
            }
            Command::StopAll => {
                for i in 0..self.voices.len() {
                    self.remove_voice(i);
                }
                for v in self.streams.iter_mut().flatten() {
                    v.stopping
                        .get_or_insert((STREAM_FADE as u32, STREAM_FADE as u32));
                }
            }
            Command::Pause { id } => {
                if let Some(i) = self.find(id) {
                    let mut hold = None;
                    if let Some(v) = self.voices[i].as_mut() {
                        if let Transport::Playing = v.transport {
                            let pos = (start as i64 - v.base).max(0) as u64;
                            v.transport = Transport::Paused(pos);
                            hold = v.tc;
                        }
                    }
                    if let Some(link) = hold {
                        self.tc_hold(link.tc, start as i64, id);
                    }
                }
            }
            Command::Resume { id } => {
                if let Some(i) = self.find(id) {
                    let mut run = None;
                    if let Some(v) = self.voices[i].as_mut() {
                        if let Transport::Paused(pos) = v.transport {
                            v.base = start as i64 - pos as i64;
                            v.transport = Transport::Playing;
                            run = v.tc.map(|l| (l, pos));
                        }
                    }
                    if let Some((link, pos)) = run {
                        self.tc_run(link, link.offset + pos, start as i64, id);
                    }
                }
            }
            Command::FadeOut { id, samples } => {
                if let Some(i) = self.find(id) {
                    self.fade_voice(i, samples, start);
                }
            }
            Command::FadeAll { samples } => {
                for i in 0..self.voices.len() {
                    self.fade_voice(i, samples, start);
                }
            }
            Command::SetLayer {
                id,
                layer,
                gain,
                mute,
            } => {
                if let Some(i) = self.find(id) {
                    match self.voices[i]
                        .as_mut()
                        .and_then(|v| v.cue.layers.get_mut(layer))
                    {
                        Some(l) => {
                            l.gain = gain;
                            l.mute = mute;
                        }
                        None => self.reject(),
                    }
                }
            }
            Command::TcRun { tc, pos, fps } => {
                if tc < MAX_TC {
                    let link = TcLink { tc, fps, offset: 0 };
                    self.tc_run(link, pos, start as i64, 0);
                } else {
                    self.reject();
                }
            }
            Command::TcReset { tc } => match self.tcs.get_mut(tc) {
                Some(t) => {
                    *t = Tc::default();
                    self.shared.tc_state[tc].store(0, Ordering::Release);
                }
                None => self.reject(),
            },
            Command::TcStop { tc } => match self.tcs.get_mut(tc) {
                Some(t) => {
                    if t.running {
                        t.pos = t.at(start as i64);
                        t.running = false;
                    }
                    t.owner = 0;
                }
                None => self.reject(),
            },
            Command::Seek { id, pos } => {
                if let Some(i) = self.find(id) {
                    let mut tc = None;
                    if let Some(v) = self.voices[i].as_mut() {
                        match v.transport {
                            Transport::Playing => {
                                v.base = start as i64 - pos as i64;
                                tc = v.tc.map(|l| (l, true));
                            }
                            Transport::Paused(_) => {
                                v.transport = Transport::Paused(pos);
                                tc = v.tc.map(|l| (l, false));
                            }
                        }
                    }
                    if let Some((link, playing)) = tc {
                        if playing {
                            self.tc_run(link, link.offset + pos, start as i64, id);
                        } else if let Some(t) = self.tcs.get_mut(link.tc) {
                            if t.owner == id {
                                t.pos = link.offset + pos;
                            }
                        }
                    }
                }
            }
            Command::TcUnlink { id } => {
                if let Some(i) = self.find(id) {
                    if let Some(v) = self.voices[i].as_mut() {
                        v.tc = None;
                    }
                }
            }
        }
    }

    /// Render and write the block `[start, start + commit)`.
    /// Mix the stream voices into the block. Never allocates, locks or waits: a stream that
    /// has nothing to play is silent, and ramps in and out so a gap is not a click.
    fn render_streams(&mut self, commit: usize, mon_active: &[bool; MAX_GROUPS]) {
        for i in 0..self.streams.len() {
            let Some(v) = self.streams[i].as_mut() else {
                continue;
            };
            let ch = v.src.channels;
            let avail = v.src.rx.slots() / ch;
            let ended = v.src.ctl.ended.load(Ordering::Acquire);
            let go = v.src.ctl.go.load(Ordering::Acquire);
            let gain = f32::from_bits(v.src.ctl.gain.load(Ordering::Relaxed));
            let mut take = 0usize;
            let mut target = 0.0f32;
            // Frames after which the data ends (the end of the connection, or a dry buffer).
            let mut tail: Option<usize> = None;
            // Playing needs a guard of STREAM_FADE frames in the ring: when the buffer gets that
            // low, the stream fades out over the frames that are still there, so a dry buffer is
            // never a step. The worker then refills it before it says go again.
            let low = !ended && avail < commit + STREAM_FADE;
            if v.stopping.is_none() && (go || ended || v.ramp > 0.0) {
                if ended {
                    take = avail.min(commit);
                    target = 1.0;
                    tail = Some(avail);
                } else if low {
                    if go {
                        v.src.ctl.go.store(false, Ordering::Release);
                        v.src.ctl.underruns.fetch_add(1, Ordering::Relaxed);
                    }
                    take = avail.min(commit);
                    target = 0.0;
                } else if go {
                    take = commit;
                    target = 1.0;
                }
            } else if v.stopping.is_some() {
                take = avail.min(commit);
            }
            let slot = v.src.output;
            let group = v.src.group.map(usize::from);
            let monitored = group.is_some_and(|g| mon_active[g]);
            let live_muted =
                group.is_some_and(|g| self.shared.live_mute[g].load(Ordering::Relaxed));
            let step = 1.0 / STREAM_FADE as f32;
            let mut state_playing = false;
            if let Some(Some(out)) = self.outputs.get_mut(slot) {
                let (dml, dmr) = if monitored {
                    self.shared.downmix_of(out.channels)
                } else {
                    ([0.0; MAX_CHANNELS], [0.0; MAX_CHANNELS])
                };
                let mon_at = group.map_or(0, |g| g * 2 * commit);
                let (mon_l, mon_r) = self.mon_buf[mon_at..mon_at + 2 * commit].split_at_mut(commit);
                let mut left = take;
                let mut k = 0usize;
                let mut pk = [0.0f32; 2];
                let mut stop_done = false;
                let mut tail_from: Option<f32> = None;
                while left > 0 {
                    left -= 1;
                    // a start, a gap and the end are all short fades
                    let mut r = v.ramp;
                    if let Some((remaining, total)) = v.stopping.as_mut() {
                        r = r.min(*remaining as f32 / *total as f32);
                        *remaining = remaining.saturating_sub(1);
                        if *remaining == 0 {
                            stop_done = true;
                        }
                    } else if let Some(t) = tail.filter(|t| t - k <= (*t).min(STREAM_FADE)) {
                        let len = t.min(STREAM_FADE);
                        let from = *tail_from.get_or_insert(v.ramp);
                        r = from * (t - k) as f32 / len as f32;
                    } else if r < target {
                        r = (r + step).min(target);
                    } else if r > target {
                        r = (r - step).max(target);
                    }
                    v.ramp = r;
                    for c in 0..ch {
                        let s = v.src.rx.pop().unwrap_or(0.0);
                        let s = s * gain * r;
                        if c < 2 {
                            pk[c] = pk[c].max(s.abs());
                        }
                        if c < out.channels {
                            if !live_muted {
                                out.buf[c * commit + k] += s;
                            }
                            if monitored {
                                mon_l[k] += s * dml[c];
                                mon_r[k] += s * dmr[c];
                            }
                        }
                    }
                    k += 1;
                    if stop_done {
                        // the rest of what was queued stays unplayed
                        break;
                    }
                }
                if ch == 1 {
                    pk[1] = pk[0];
                }
                for (c, new) in pk.iter().enumerate() {
                    let old = f32::from_bits(v.src.ctl.peak[c].load(Ordering::Relaxed));
                    v.src.ctl.peak[c].store(new.max(old * 0.95).to_bits(), Ordering::Relaxed);
                }
                state_playing = k > 0 && v.ramp > 0.0;
                if stop_done {
                    v.stopping = Some((0, 1));
                }
            } else {
                // no output: drain, so the worker is not stalled by a full ring
                for _ in 0..take * ch {
                    let _ = v.src.rx.pop();
                }
            }
            if ended && avail <= commit {
                v.ramp = 0.0;
                v.src.ctl.state.store(2, Ordering::Release);
            } else {
                v.src
                    .ctl
                    .state
                    .store(u32::from(state_playing), Ordering::Release);
            }
            if v.stopping.is_some_and(|(r, _)| r == 0) {
                if let Some(v) = self.streams[i].take() {
                    self.discard(Garbage::Stream(v.src));
                }
            }
        }
    }

    /// A block of silence on every output, for the time the thread did not run (V7). The
    /// readers must not hear what was in the ring from a lap ago.
    pub fn silence(&mut self, start: u64) {
        let commit = self.commit;
        for out in self.outputs.iter_mut().flatten() {
            out.buf.fill(0.0);
            if out.sink.write(start, commit, &out.buf).is_err() {
                self.shared.write_errors.fetch_add(1, Ordering::Relaxed);
            }
        }
    }

    pub fn render(&mut self, start: u64) {
        let commit = self.commit;
        for out in self.outputs.iter_mut().flatten() {
            out.buf.fill(0.0);
        }
        let mut mon_active = [false; MAX_GROUPS];
        for (g, on) in mon_active.iter_mut().enumerate() {
            *on = self.shared.mon_on[g].load(Ordering::Relaxed);
        }
        if mon_active.iter().any(|a| *a) {
            self.mon_buf.fill(0.0);
        }
        for voice in self.voices.iter().flatten() {
            let group = voice.group.map(usize::from);
            let monitored = group.is_some_and(|g| mon_active[g]);
            let live_muted =
                group.is_some_and(|g| self.shared.live_mute[g].load(Ordering::Relaxed));
            if !matches!(voice.transport, Transport::Playing) {
                continue;
            }
            // The block is cut where a looping cue wraps; each part is mixed from a
            // position inside the cue.
            let cue_len = voice.len as i64;
            let mut done = 0i64;
            while done < commit as i64 {
                let abs = start as i64 + done - voice.base;
                let (pos, end) = if voice.looping && cue_len > 0 {
                    let p = abs.rem_euclid(cue_len);
                    (p, (done + cue_len - p).min(commit as i64))
                } else {
                    (abs, commit as i64)
                };
                for layer in &voice.cue.layers {
                    // level of the layer: constant ramp from what was applied to the target,
                    // so a live change does not step (see `ramp_to`)
                    let target = if layer.mute { 0.0 } else { layer.gain };
                    let lg0 = if layer.applied < 0.0 {
                        target
                    } else {
                        layer.applied
                    };
                    let lg1 = ramp_to(lg0, target, commit);
                    let dg = (lg1 - lg0) / commit as f32;
                    let Some(Some(out)) = self.outputs.get_mut(layer.output) else {
                        continue;
                    };
                    let len = layer.len() as i64;
                    let lstart = layer.start as i64;
                    // positions in the cue of this part: pos + (k - done); the layer sounds
                    // from `lstart` on
                    let k0 = done + (lstart - pos).max(0);
                    let k1 = end.min(done + lstart + len - pos);
                    if (lg0 == 0.0 && lg1 == 0.0) || k1 <= k0 {
                        continue;
                    }
                    // the last frames before a looping cue jumps back (0: no crossfade there)
                    let join = if voice.looping {
                        layer.loop_fade as i64
                    } else {
                        0
                    };
                    let clip_ch = layer.clip.channels;
                    let (dml, dmr) = if monitored {
                        self.shared.downmix_of(out.channels)
                    } else {
                        ([0.0; MAX_CHANNELS], [0.0; MAX_CHANNELS])
                    };
                    let mon_at = group.map_or(0, |g| g * 2 * commit);
                    let (mon_l, mon_r) =
                        self.mon_buf[mon_at..mon_at + 2 * commit].split_at_mut(commit);
                    if let Some(matrix) = &layer.matrix {
                        // routing matrix: every cell adds one file channel to one output channel
                        for &(s, c, w) in matrix {
                            let (src, c) = (usize::from(s), usize::from(c));
                            if src >= clip_ch || c >= out.channels || w == 0.0 {
                                continue;
                            }
                            let dst = &mut out.buf[c * commit..(c + 1) * commit];
                            for k in k0..k1 {
                                let off = pos + k - done - lstart;
                                let frame = layer.in_frame + off as usize;
                                let g = layer_mix(
                                    voice,
                                    layer,
                                    lg0 + dg * k as f32,
                                    len,
                                    off,
                                    start as i64 + k,
                                    join,
                                );
                                let v = g.sample(layer, frame, src) * w;
                                if !live_muted {
                                    dst[k as usize] += v;
                                }
                                if monitored {
                                    mon_l[k as usize] += v * dml[c];
                                    mon_r[k as usize] += v * dmr[c];
                                }
                            }
                        }
                        continue;
                    }
                    if !layer.bal.is_empty() && out.channels == 2 {
                        // pan curve on a stereo output: a mono layer is panned (constant power,
                        // -3 dB in the middle), a stereo layer gets a balance (the far side is
                        // turned down, the near side stays)
                        let stereo = layer.width() >= 2;
                        let src =
                            |c: usize| layer.channels.as_ref().map_or(c, |m| usize::from(m[c]));
                        for k in k0..k1 {
                            let off = pos + k - done - lstart;
                            let frame = layer.in_frame + off as usize;
                            let g = layer_mix(
                                voice,
                                layer,
                                lg0 + dg * k as f32,
                                len,
                                off,
                                start as i64 + k,
                                join,
                            );
                            let mut p = bal_pos(&layer.bal, off);
                            if g.w > 0.0 {
                                // the position moves to the one after the jump
                                p += (bal_pos(&layer.bal, 0) - p) * g.w;
                            }
                            let (l, r) = if stereo {
                                (
                                    g.sample(layer, frame, src(0)) * (1.0 - p).min(1.0),
                                    g.sample(layer, frame, src(1)) * (1.0 + p).min(1.0),
                                )
                            } else {
                                let (s, c) = ((p + 1.0) * std::f32::consts::FRAC_PI_4).sin_cos();
                                let v = g.sample(layer, frame, src(0));
                                (v * c, v * s)
                            };
                            if !live_muted {
                                out.buf[k as usize] += l;
                                out.buf[commit + k as usize] += r;
                            }
                            if monitored {
                                mon_l[k as usize] += l * dml[0] + r * dml[1];
                                mon_r[k as usize] += l * dmr[0] + r * dmr[1];
                            }
                        }
                        continue;
                    }
                    if let Some(pan) = &layer.pan {
                        // placed on the speakers: gains at the start and the end of this part of
                        // the block, in between they move linearly
                        let width = layer.width().min(2);
                        let stereo = width == 2;
                        let (o0, o1) = (
                            (pos + k0 - done - lstart) as u32,
                            (pos + k1 - done - lstart) as u32,
                        );
                        let (g0, g1) = (pan.gains(o0, stereo), pan.gains(o1, stereo));
                        let span = (k1 - k0).max(1) as f32;
                        // gains after the jump of a loop, when this part reaches the crossfade
                        let after = if i64::from(o1) > len - join {
                            pan.gains(0, stereo)
                        } else {
                            g1
                        };
                        for k in k0..k1 {
                            let off = pos + k - done - lstart;
                            let frame = layer.in_frame + off as usize;
                            let g = layer_mix(
                                voice,
                                layer,
                                lg0 + dg * k as f32,
                                len,
                                off,
                                start as i64 + k,
                                join,
                            );
                            let t = (k - k0) as f32 / span;
                            for s in 0..width {
                                let src = layer.channels.as_ref().map_or(s, |m| usize::from(m[s]));
                                let v = g.sample(layer, frame, src);
                                for c in 0..pan.layout.channels.min(out.channels) {
                                    let mut w = g0[s][c] + (g1[s][c] - g0[s][c]) * t;
                                    if g.w > 0.0 {
                                        w += (after[s][c] - w) * g.w;
                                    }
                                    if w == 0.0 {
                                        continue;
                                    }
                                    if !live_muted {
                                        out.buf[c * commit + k as usize] += v * w;
                                    }
                                    if monitored {
                                        mon_l[k as usize] += v * w * dml[c];
                                        mon_r[k as usize] += v * w * dmr[c];
                                    }
                                }
                            }
                        }
                        continue;
                    }
                    for c in 0..layer.width().min(out.channels) {
                        let src = layer.channels.as_ref().map_or(c, |m| usize::from(m[c]));
                        let dst = &mut out.buf[c * commit..(c + 1) * commit];
                        for k in k0..k1 {
                            let off = pos + k - done - lstart;
                            let frame = layer.in_frame + off as usize;
                            let g = layer_mix(
                                voice,
                                layer,
                                lg0 + dg * k as f32,
                                len,
                                off,
                                start as i64 + k,
                                join,
                            );
                            let v = g.sample(layer, frame, src);
                            if !live_muted {
                                dst[k as usize] += v;
                            }
                            if monitored {
                                mon_l[k as usize] += v * dml[c];
                                mon_r[k as usize] += v * dmr[c];
                            }
                        }
                    }
                }
                done = end;
            }
        }
        // the ramps move on by one block; what does not play takes its target at once
        for voice in self.voices.iter_mut().flatten() {
            let playing = matches!(voice.transport, Transport::Playing);
            for l in &mut voice.cue.layers {
                let target = if l.mute { 0.0 } else { l.gain };
                l.applied = if playing && l.applied >= 0.0 {
                    ramp_to(l.applied, target, commit)
                } else {
                    target
                };
            }
        }
        self.render_streams(commit, &mon_active);
        for (g, active) in mon_active.iter().enumerate() {
            if !active {
                continue;
            }
            let at = g * 2 * commit;
            let (l, r) = self.mon_buf[at..at + 2 * commit].split_at(commit);
            for k in 0..commit {
                // a full ring (nobody reads) drops samples
                let _ = self.mon_tx[g].push(l[k]);
                let _ = self.mon_tx[g].push(r[k]);
            }
        }
        for out in self.outputs.iter_mut().flatten() {
            let Some(t) = out.ltc.and_then(|i| self.tcs.get(i)) else {
                continue;
            };
            let muted = out
                .ltc
                .is_some_and(|i| self.shared.tc_mute[i].load(Ordering::Relaxed));
            if let (true, false, Some(fps)) = (t.running, muted, t.fps) {
                crate::ltc::render(&mut out.buf[..commit], t.at(start as i64), fps, 0);
            }
        }
        for (i, t) in self.tcs.iter().enumerate() {
            if let Some(fps) = t.fps {
                let s = &self.shared;
                s.tc_pos[i].store(t.at((start + commit as u64) as i64), Ordering::Relaxed);
                s.tc_state[i].store(
                    u32::from(fps.code()) << 8 | u32::from(t.running),
                    Ordering::Release,
                );
            }
        }
        for (slot, out) in self.outputs.iter_mut().enumerate() {
            let Some(out) = out else { continue };
            for c in 0..out.channels {
                let peak = out.buf[c * commit..(c + 1) * commit]
                    .iter()
                    .fold(0.0f32, |m, s| m.max(s.abs()));
                self.shared.peaks[slot * MAX_CHANNELS + c]
                    .fetch_max(peak.to_bits(), Ordering::Relaxed);
            }
            if self.shared.mon_out_on[slot].load(Ordering::Relaxed) {
                // listening to this output: its stereo downmix as it goes out (a full ring drops)
                let (dl, dr) = self.shared.downmix_of(out.channels);
                for k in 0..commit {
                    let (mut l, mut r) = (0.0f32, 0.0f32);
                    for c in 0..out.channels.min(MAX_CHANNELS) {
                        let v = out.buf[c * commit + k];
                        l += v * dl[c];
                        r += v * dr[c];
                    }
                    let _ = self.mon_out_tx[slot].push(l);
                    let _ = self.mon_out_tx[slot].push(r);
                }
            }
            if out.sink.write(start, commit, &out.buf).is_err() {
                self.shared.write_errors.fetch_add(1, Ordering::Relaxed);
            }
        }
        // Voices that played to their end leave.
        let next = (start + commit as u64) as i64;
        self.now = next;
        for i in 0..self.voices.len() {
            let done = self.voices[i].as_ref().is_some_and(|v| {
                matches!(v.transport, Transport::Playing)
                    && ((!v.looping && v.base + v.len as i64 <= next)
                        || v.fade.is_some_and(|f| f.start + f.len <= next))
            });
            if done {
                self.remove_voice(i);
            }
        }
        for (i, voice) in self.voices.iter().enumerate() {
            let s = &self.shared;
            match voice {
                None => s.voice_state[i].store(0, Ordering::Release),
                Some(v) => {
                    let (pos, flags) = match v.transport {
                        Transport::Playing if v.looping && v.len > 0 => {
                            ((next - v.base).rem_euclid(v.len as i64) as u64, 1)
                        }
                        Transport::Playing => ((next - v.base).clamp(0, v.len as i64) as u64, 1),
                        Transport::Paused(p) => (p, 3),
                    };
                    s.voice_ids[i].store(v.id, Ordering::Relaxed);
                    s.voice_pos[i].store(pos, Ordering::Relaxed);
                    let fading = if v.fade.is_some() { 4 } else { 0 };
                    s.voice_state[i].store(flags | fading, Ordering::Release);
                }
            }
        }
        let active = self.voices.iter().flatten().count() as u32;
        self.shared.voices.store(active, Ordering::Relaxed);
        self.shared.blocks.fetch_add(1, Ordering::Relaxed);
    }
}

/// How one frame of a layer is mixed: its own gain and, in the crossfade before a looping cue jumps
/// back, a second frame of the file with the audio that leads to the start.
struct Mix {
    gain: f32,
    /// Weight of what comes after the jump, 0 outside the crossfade.
    w: f32,
    lead: usize,
    lead_gain: f32,
}

impl Mix {
    #[inline]
    fn sample(&self, layer: &LayerSpec, frame: usize, ch: usize) -> f32 {
        let n = layer.clip.channels;
        let v = layer.clip.data[frame * n + ch] * self.gain;
        if self.w > 0.0 {
            v + layer.clip.data[self.lead * n + ch] * self.lead_gain
        } else {
            v
        }
    }
}

/// `layer_gain` with the crossfade over the last `join` frames of a looping layer (0: none). The
/// lead keeps the length of the loop exact and its first sound untouched.
#[inline]
fn layer_mix(
    voice: &Voice,
    layer: &LayerSpec,
    gain: f32,
    len: i64,
    off: i64,
    at: i64,
    join: i64,
) -> Mix {
    let mut m = Mix {
        gain: layer_gain(voice, layer, gain, len, off, at),
        w: 0.0,
        lead: 0,
        lead_gain: 0.0,
    };
    let left = len - off;
    if left <= join {
        m.w = (join - left + 1) as f32 / join as f32;
        m.gain *= 1.0 - m.w;
        // a layer with a start delay is silent after the jump: it only fades out
        if layer.start == 0 {
            m.lead = loop_lead(layer.in_frame, left as usize);
            m.lead_gain = layer_gain(voice, layer, gain, len, 0, at) * m.w;
        }
    }
    m
}

/// Gain of a layer at the position `off` of its played range (`at` is the block clock index):
/// layer level, fade-out of the voice, the layer's own fades and the fade-in of the voice.
fn layer_gain(voice: &Voice, layer: &LayerSpec, gain: f32, len: i64, off: i64, at: i64) -> f32 {
    let mut g = gain;
    if let Some(f) = voice.fade {
        g *= (1.0 - (at - f.start) as f32 / f.len as f32).clamp(0.0, 1.0);
    }
    g *= shape_gain(layer, len, off);
    if let Some(f) = voice.fade_in {
        g *= ((at - f.start + 1) as f32 / f.len as f32).min(1.0);
    }
    g
}

/// Gain of the layer's own fades and gain envelope at the position `off` of its played range of
/// `len` frames (1.0 where there are none). The export renders with the same function.
pub fn shape_gain(layer: &LayerSpec, len: i64, off: i64) -> f32 {
    shape_gain_of(
        layer.fade_in,
        layer.fade_out,
        layer.curve,
        &layer.env,
        len,
        off,
    )
}

/// `shape_gain` from the parts: fades (in frames), fade curve and gain envelope. The preview of
/// the editor uses it, too, so that what is heard is what the layer plays.
pub fn shape_gain_of(
    fade_in: u32,
    fade_out: u32,
    curve: crate::model::Curve,
    env: &[(u32, f32)],
    len: i64,
    off: i64,
) -> f32 {
    let mut g = 1.0;
    if fade_in > 0 || fade_out > 0 {
        let off = off as f32;
        if fade_in > 0 && off < fade_in as f32 {
            g *= curve.shape((off + 1.0) / fade_in as f32);
        }
        let left = len as f32 - off;
        if fade_out > 0 && left <= fade_out as f32 {
            g *= curve.shape(left / fade_out as f32);
        }
    }
    if !env.is_empty() {
        g *= env_gain(env, off);
    }
    g
}

/// Length of the crossfade where a loop jumps back to its start (2 ms at 48 kHz).
pub const LOOP_FADE: usize = 96;

/// How many frames the jump of a loop of `len` frames is crossfaded, for one channel whose value at
/// a frame of the loop is `value` (fades and level curve applied). 0 when the end already runs into
/// the start without a step, for example in music that was cut to loop: it stays bit-exact.
/// Runs on the control side, never in the audio thread.
pub fn loop_join(len: usize, value: impl Fn(usize) -> f32) -> usize {
    let n = LOOP_FADE.min(len / 2);
    if n == 0 {
        return 0;
    }
    // the jump is a click when it is bigger than the movement of the audio on both sides of it
    let look = 32.min(len - 1);
    let moves = |from: usize| {
        (from..from + look)
            .map(|i| (value(i + 1) - value(i)).abs())
            .fold(0.0f32, f32::max)
    };
    let step = (value(0) - value(len - 1)).abs();
    if step <= 1.5 * moves(0).min(moves(len - 1 - look)) + 2e-4 {
        0
    } else {
        n
    }
}

/// The file frame `d` frames before `start`: what fades in ahead of the jump of a loop. In front of
/// the file it is mirrored, so that it always runs into `start` without a step.
pub fn loop_lead(start: usize, d: usize) -> usize {
    start.abs_diff(d)
}

/// Position (-1 left to 1 right) of a pan curve at frame `off` of the played range: a straight
/// line between the points, the first and last value outside. No allocation.
fn bal_pos(bal: &[(u32, f32)], off: i64) -> f32 {
    let i = bal.partition_point(|k| i64::from(k.0) <= off);
    if i == 0 {
        return bal[0].1;
    }
    if i == bal.len() {
        return bal[i - 1].1;
    }
    let (a, b) = (bal[i - 1], bal[i]);
    a.1 + (b.1 - a.1) * (off - i64::from(a.0)) as f32 / (b.0 - a.0) as f32
}

/// Gain (linear) of an envelope at frame `off` of the played range: a straight line in dB
/// between the points, the first and last value outside. No allocation.
fn env_gain(env: &[(u32, f32)], off: i64) -> f32 {
    let db = |d: f32| {
        if d <= crate::session::ENV_MIN_DB {
            0.0
        } else {
            (d * 0.115_129_25).exp()
        }
    };
    let i = env.partition_point(|k| i64::from(k.0) <= off);
    if i == 0 {
        return db(env[0].1);
    }
    if i == env.len() {
        return db(env[i - 1].1);
    }
    let (a, b) = (env[i - 1], env[i]);
    let t = (off - i64::from(a.0)) as f32 / (b.0 - a.0) as f32;
    // silence is a real zero, so between a value and silence the dB line is cut at the floor
    if a.1 <= crate::session::ENV_MIN_DB && b.1 <= crate::session::ENV_MIN_DB {
        return 0.0;
    }
    db(a.1 + (b.1 - a.1) * t)
}

/// Settings of the audio thread.
#[derive(Debug, Clone)]
pub struct EngineConfig {
    /// Commit size in samples (48 to 240 recommended).
    pub commit_samples: usize,
    /// SCHED_FIFO priority (1 to 49), or `None` for normal scheduling.
    pub rt_priority: Option<u8>,
    /// CPUs to pin the audio thread to (see `rt::CpuPlan`); empty: no pinning.
    pub audio_cpus: Vec<usize>,
}

impl Default for EngineConfig {
    fn default() -> Self {
        Self {
            commit_samples: 240,
            rt_priority: None,
            audio_cpus: Vec::new(),
        }
    }
}

/// Control-side handle of the running engine.
pub struct Engine {
    commands: rtrb::Producer<Command>,
    garbage: rtrb::Consumer<Garbage>,
    shared: Arc<Shared>,
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    commit: usize,
}

impl Engine {
    pub fn start(config: EngineConfig) -> Result<Self, String> {
        if config.commit_samples == 0 || config.commit_samples > 4800 {
            return Err("commit size must be 1 to 4800 samples".into());
        }
        if config.rt_priority.is_some_and(|p| p == 0 || p > 49) {
            return Err("real-time priority must be 1 to 49".into());
        }
        let (commands, command_rx) = rtrb::RingBuffer::new(COMMAND_RING);
        let (garbage_tx, garbage) = rtrb::RingBuffer::new(GARBAGE_RING);
        let shared = Arc::new(Shared::new());
        let stop = Arc::new(AtomicBool::new(false));
        let core = Core::new(config.commit_samples, garbage_tx, shared.clone());
        let thread = {
            let stop = stop.clone();
            let config = config.clone();
            std::thread::Builder::new()
                .name("audio".into())
                .spawn(move || run(core, command_rx, stop, config))
                .map_err(|e| format!("cannot start the audio thread: {e}"))?
        };
        // Real time and CPU are set from this side, so a failure can be logged
        // (never in the audio thread). The caller holds CAP_SYS_NICE (`rt::raise_sys_nice`).
        let handle = std::os::unix::thread::JoinHandleExt::as_pthread_t(&thread);
        if let Some(priority) = config.rt_priority {
            match crate::rt::set_thread_fifo(handle, priority) {
                Ok(()) => shared.realtime.store(true, Ordering::Relaxed),
                Err(e) => tracing::warn!(
                    "SCHED_FIFO {priority} not available ({e}); the audio thread runs with SCHED_OTHER"
                ),
            }
        }
        if !config.audio_cpus.is_empty() {
            match crate::rt::set_thread_cpus(handle, &config.audio_cpus) {
                Ok(()) => shared
                    .audio_cpu
                    .store(config.audio_cpus[0] as i32, Ordering::Relaxed),
                Err(e) => tracing::warn!(
                    "cannot pin the audio thread to CPU {:?}: {e}",
                    config.audio_cpus
                ),
            }
        }
        Ok(Self {
            commands,
            garbage,
            shared,
            stop,
            thread: Some(thread),
            commit: config.commit_samples,
        })
    }

    pub fn commit_samples(&self) -> usize {
        self.commit
    }

    pub fn shared(&self) -> &Arc<Shared> {
        &self.shared
    }

    /// Queue a command. Fails when the ring is full.
    pub fn send(&mut self, command: Command) -> Result<(), String> {
        self.commands
            .push(command)
            .map_err(|_| "command ring full".to_string())
    }

    /// Drop what the audio thread has handed back and count it. Dropping an
    /// output releases its MXL writer. Call this regularly from the control side.
    pub fn drain_garbage(&mut self) -> Drained {
        let mut drained = Drained::default();
        while let Ok(item) = self.garbage.pop() {
            match &item {
                Garbage::Cue(_) => drained.cues += 1,
                Garbage::Output(_) => drained.outputs += 1,
                Garbage::Stream(_) => drained.streams += 1,
                Garbage::Quant(_) => {}
            }
            drop(item);
        }
        drained
    }

    /// Stop the thread and wait for it.
    pub fn shutdown(mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.drain_garbage();
    }
}

/// More than this ahead of the clock (200 ms) is a clock that went back.
const CLOCK_JUMP_NS: u64 = 200_000_000;
/// After a stall at most this much silence is written (1 s: more than any ring holds).
const SILENCE_SAMPLES: u64 = 48_000;

/// The thread woke up late at sample index `now` (block `start` was due): write silence for
/// the missed blocks (the last second of them), so that readers do not hear old audio from the
/// ring, and return the start of the next block to render.
fn catch_up(core: &mut Core, start: u64, now: u64, commit: u64) -> u64 {
    let wanted = now.saturating_sub(commit);
    let mut s = start;
    if wanted > start + SILENCE_SAMPLES {
        s = start + (wanted - SILENCE_SAMPLES - start).div_ceil(commit) * commit;
    }
    while s < wanted {
        core.silence(s);
        s += commit;
    }
    s
}

fn run(
    mut core: Core,
    mut commands: rtrb::Consumer<Command>,
    stop: Arc<AtomicBool>,
    config: EngineConfig,
) {
    let commit = config.commit_samples as u64;
    // The first block starts one commit ahead of now.
    let mut start = timing::index_at(timing::tai_ns()) + commit;
    // Late by more than this (a block and a half) means resynchronising.
    let tolerance = commit * 3 / 2;
    while !stop.load(Ordering::Relaxed) {
        // The block is never further ahead than a few commits. Far ahead means the clock
        // jumped back: sleeping until the old time would be silence as long as the jump.
        let target = timing::time_of(start + commit);
        if target.saturating_sub(timing::tai_ns()) > CLOCK_JUMP_NS {
            core.shared.clock_jumps.fetch_add(1, Ordering::Relaxed);
            start = timing::index_at(timing::tai_ns()) + commit;
            continue;
        }
        timing::sleep_until_tai(target);
        let now = timing::index_at(timing::tai_ns());
        if now > start + commit + tolerance {
            core.shared.late_blocks.fetch_add(1, Ordering::Relaxed);
            start = catch_up(&mut core, start, now, commit);
        }
        while let Ok(command) = commands.pop() {
            core.apply(command, start);
        }
        // Time of one block: a monotonic clock read and two atomics, no allocation, no lock.
        let t0 = std::time::Instant::now();
        core.render(start);
        let used = u64::try_from(t0.elapsed().as_nanos()).unwrap_or(u64::MAX);
        core.shared
            .render_ns_peak
            .fetch_max(used, Ordering::Relaxed);
        start += commit;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{Clip, LayerSpec};
    use std::sync::Mutex;

    type Blocks = Arc<Mutex<Vec<(u64, Vec<f32>)>>>;

    struct VecSink(Blocks);

    impl Sink for VecSink {
        fn write(&mut self, start: u64, _count: usize, planar: &[f32]) -> Result<(), String> {
            self.0.lock().unwrap().push((start, planar.to_vec()));
            Ok(())
        }
    }

    const COMMIT: usize = 8;

    fn core() -> (Core, rtrb::Consumer<Garbage>) {
        let (tx, rx) = rtrb::RingBuffer::new(16);
        (Core::new(COMMIT, tx, Arc::new(Shared::new())), rx)
    }

    fn output(core: &mut Core, slot: usize, channels: usize) -> Blocks {
        let blocks: Blocks = Arc::default();
        let out = Output::new(Box::new(VecSink(blocks.clone())), channels, COMMIT).unwrap();
        core.apply(
            Command::SetOutput {
                slot,
                output: Some(Box::new(out)),
            },
            0,
        );
        blocks
    }

    /// A click of 1.0 at frame `at` in a clip of `frames` frames.
    fn click(channels: usize, frames: usize, at: usize) -> Arc<Clip> {
        let mut data = vec![0.0; channels * frames];
        for c in 0..channels {
            data[at * channels + c] = 1.0;
        }
        Arc::new(Clip::new(channels, data).unwrap())
    }

    /// The indices where channel `c` of the written blocks is non-zero.
    fn hits(blocks: &Blocks, channels: usize, c: usize) -> Vec<u64> {
        let mut found = Vec::new();
        for (start, planar) in blocks.lock().unwrap().iter() {
            for k in 0..COMMIT {
                if planar[c * COMMIT + k] != 0.0 {
                    found.push(start + k as u64);
                }
            }
            assert_eq!(planar.len(), channels * COMMIT);
        }
        found
    }

    #[test]
    fn after_a_stall_the_missed_blocks_are_silent_and_the_grid_goes_on() {
        let (mut core, _rx) = core();
        let blocks = output(&mut core, 0, 1);
        let commit = COMMIT as u64;
        // a short stall: every missed block is written, in order, without a hole
        let next = catch_up(&mut core, 80, 80 + 10 * commit, commit);
        let starts: Vec<u64> = blocks.lock().unwrap().iter().map(|b| b.0).collect();
        assert_eq!(starts, (0..9).map(|k| 80 + k * commit).collect::<Vec<_>>());
        assert_eq!(next, 80 + 9 * commit);
        assert!(blocks
            .lock()
            .unwrap()
            .iter()
            .all(|b| b.1.iter().all(|s| *s == 0.0)));
        // a long stall: only the last second is written, on the same grid
        blocks.lock().unwrap().clear();
        let now = 80 + 100_000_000;
        let next = catch_up(&mut core, 80, now, commit);
        let got = blocks.lock().unwrap();
        assert!(got.len() as u64 <= SILENCE_SAMPLES / commit + 1);
        assert!(got.iter().all(|b| (b.0 - 80) % commit == 0));
        assert!(got.windows(2).all(|w| w[1].0 == w[0].0 + commit));
        assert!(next >= now - commit && next < now);
        assert_eq!(got.last().unwrap().0 + commit, next);
    }

    #[test]
    fn an_ltc_output_follows_its_generator_and_goes_quiet_when_stopped() {
        use crate::ltc::{Fps, LEVEL};
        let (mut core, _rx) = core();
        let blocks: Blocks = Arc::default();
        let out = Output::ltc(Box::new(VecSink(blocks.clone())), 3, COMMIT).unwrap();
        core.apply(
            Command::SetOutput {
                slot: 0,
                output: Some(Box::new(out)),
            },
            0,
        );
        core.render(0);
        assert!(core.shared.tc(3).is_none(), "never ran");
        assert!(hits(&blocks, 1, 0).is_empty(), "silent before it runs");
        // start at the sample position of 00:00:10:00 in block 8
        let pos = Fps::F25.frame_start(250);
        core.apply(
            Command::TcRun {
                tc: 3,
                pos,
                fps: Fps::F25,
            },
            8,
        );
        core.render(8);
        core.render(16);
        let info = core.shared.tc(3).unwrap();
        assert!(info.running);
        assert_eq!(info.pos, pos + 16);
        let mut want = vec![0.0; 16];
        crate::ltc::render(&mut want, pos, Fps::F25, 0);
        let got: Vec<f32> = blocks.lock().unwrap()[1..]
            .iter()
            .flat_map(|(_, b)| b.clone())
            .collect();
        assert_eq!(got, want);
        assert!(got.iter().all(|v| v.abs() == LEVEL));
        core.apply(Command::TcStop { tc: 3 }, 24);
        core.render(24);
        core.render(32);
        let info = core.shared.tc(3).unwrap();
        assert!(!info.running);
        assert_eq!(info.pos, pos + 16, "the position is held");
        let last = blocks.lock().unwrap().last().unwrap().1.clone();
        assert!(last.iter().all(|v| *v == 0.0));
    }

    #[test]
    fn a_muted_ltc_output_is_silent_while_its_generator_runs_on() {
        use crate::ltc::Fps;
        let (mut core, _g) = core();
        let blocks: Blocks = Arc::default();
        let out = Output::ltc(Box::new(VecSink(blocks.clone())), 3, COMMIT).unwrap();
        core.apply(
            Command::SetOutput {
                slot: 0,
                output: Some(Box::new(out)),
            },
            0,
        );
        let pos = Fps::F25.frame_start(250);
        core.apply(
            Command::TcRun {
                tc: 3,
                pos,
                fps: Fps::F25,
            },
            8,
        );
        core.shared.tc_mute[3].store(true, Ordering::Relaxed);
        core.render(8);
        core.render(16);
        let info = core.shared.tc(3).unwrap();
        assert!(
            info.running && info.pos == pos + 16,
            "the generator runs on"
        );
        let last = blocks.lock().unwrap().last().unwrap().1.clone();
        assert!(last.iter().all(|v| *v == 0.0), "but nothing is sent");
        core.shared.tc_mute[3].store(false, Ordering::Relaxed);
        core.render(24);
        let last = blocks.lock().unwrap().last().unwrap().1.clone();
        assert!(
            last.iter().any(|v| v.abs() > 0.0),
            "unmuted: the code is back"
        );
    }

    #[test]
    fn a_monitored_group_gets_a_stereo_downmix_and_live_mute_keeps_it_off_the_outputs() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 6);
        let rings = core.shared.take_monitor_rings().unwrap();
        let mut ring = rings.into_iter().nth(3).unwrap();
        // 5.1 clip: L R C LFE Ls Rs
        let mut data = Vec::new();
        for _ in 0..40 {
            data.extend_from_slice(&[0.1f32, 0.2, 0.4, 0.9, 0.2, 0.3]);
        }
        let clip = Arc::new(Clip::new(6, data).unwrap());
        let cue = Cue {
            layers: vec![LayerSpec::new(clip, 0)],
        };
        core.shared.mon_on[3].store(true, Ordering::Relaxed);
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(cue),
                start_pos: 0,
                opts: PlayOpts {
                    group: Some(3),
                    ..PlayOpts::default()
                },
                quant: None,
            },
            0,
        );
        core.render(0);
        let k = std::f32::consts::FRAC_1_SQRT_2;
        let mut got = Vec::new();
        while let Ok(v) = ring.pop() {
            got.push(v);
        }
        assert_eq!(got.len(), COMMIT * 2);
        assert!((got[0] - (0.1 + k * 0.4 + k * 0.2)).abs() < 1e-5);
        assert!((got[1] - (0.2 + k * 0.4 + k * 0.3)).abs() < 1e-5);
        assert!(
            (out.lock().unwrap()[0].1[0] - 0.1).abs() < 1e-6,
            "live on the output"
        );
        // live mute: nothing on the output, still in the monitor
        core.shared.live_mute[3].store(true, Ordering::Relaxed);
        core.render(COMMIT as u64);
        assert!(out.lock().unwrap()[1].1.iter().all(|v| *v == 0.0));
        let mut again = 0;
        let mut first = 0.0;
        while let Ok(v) = ring.pop() {
            if again == 0 {
                first = v;
            }
            again += 1;
        }
        assert_eq!(again, COMMIT * 2);
        assert!((first - (0.1 + k * 0.4 + k * 0.2)).abs() < 1e-5);
        // nobody listens: nothing is written
        core.shared.mon_on[3].store(false, Ordering::Relaxed);
        core.render(2 * COMMIT as u64);
        assert!(ring.pop().is_err());
    }

    #[test]
    fn an_edited_downmix_matrix_changes_what_the_monitor_renders() {
        use crate::downmix::{defaults, Db};
        let (mut core, _g) = core();
        let _out = output(&mut core, 0, 6);
        let rings = core.shared.take_monitor_rings().unwrap();
        let mut ring = rings.into_iter().nth(3).unwrap();
        // the LFE (index 3) into the left ear at 0 dB and nothing else there; right: only R
        let mut d = defaults();
        let off = Db(f64::NEG_INFINITY);
        let m = d.matrices.iter_mut().find(|m| m.from == "5.1").unwrap();
        m.gains_db[0] = vec![off, off, off, Db(0.0), off, off];
        m.gains_db[1] = vec![off, Db(0.0), off, off, off, off];
        d.apply(&core.shared);
        let mut data = Vec::new();
        for _ in 0..40 {
            data.extend_from_slice(&[0.1f32, 0.2, 0.4, 0.9, 0.2, 0.3]);
        }
        let clip = Arc::new(Clip::new(6, data).unwrap());
        core.shared.mon_on[3].store(true, Ordering::Relaxed);
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue {
                    layers: vec![LayerSpec::new(clip, 0)],
                }),
                start_pos: 0,
                opts: PlayOpts {
                    group: Some(3),
                    ..PlayOpts::default()
                },
                quant: None,
            },
            0,
        );
        core.render(0);
        let mut got = Vec::new();
        while let Ok(v) = ring.pop() {
            got.push(v);
        }
        assert_eq!(got.len(), COMMIT * 2);
        assert!(
            (got[0] - 0.9).abs() < 1e-5,
            "left is the LFE now: {}",
            got[0]
        );
        assert!((got[1] - 0.2).abs() < 1e-5, "right is R only: {}", got[1]);
        // back to the reference: the first test's numbers again
        defaults().apply(&core.shared);
        core.render(COMMIT as u64);
        let k = std::f32::consts::FRAC_1_SQRT_2;
        let mut first = Vec::new();
        while let Ok(v) = ring.pop() {
            first.push(v);
        }
        assert!((first[0] - (0.1 + k * 0.4 + k * 0.2)).abs() < 1e-5);
    }

    #[test]
    fn a_monitored_output_gets_its_own_stereo_downmix_whoever_plays() {
        let (mut core, _g) = core();
        let _o0 = output(&mut core, 0, 6);
        let _o1 = output(&mut core, 1, 2);
        let rings = core.shared.take_output_monitor_rings().unwrap();
        assert!(core.shared.take_output_monitor_rings().is_none());
        let mut ring = rings.into_iter().next().unwrap();
        let mut data = Vec::new();
        for _ in 0..40 {
            data.extend_from_slice(&[0.1f32, 0.2, 0.4, 0.9, 0.2, 0.3]);
        }
        let clip = Arc::new(Clip::new(6, data).unwrap());
        let play = |core: &mut Core| {
            core.apply(
                Command::Play {
                    id: 1,
                    cue: Box::new(Cue {
                        layers: vec![LayerSpec::new(clip.clone(), 0)],
                    }),
                    start_pos: 0,
                    opts: PlayOpts::default(),
                    quant: None,
                },
                0,
            );
        };
        play(&mut core);
        core.render(0);
        assert!(ring.pop().is_err(), "nobody listens: nothing is written");
        core.shared.mon_out_on[0].store(true, Ordering::Relaxed);
        core.render(COMMIT as u64);
        let k = std::f32::consts::FRAC_1_SQRT_2;
        let mut got = Vec::new();
        while let Ok(v) = ring.pop() {
            got.push(v);
        }
        assert_eq!(got.len(), COMMIT * 2);
        assert!((got[0] - (0.1 + k * 0.4 + k * 0.2)).abs() < 1e-5);
        assert!((got[1] - (0.2 + k * 0.4 + k * 0.3)).abs() < 1e-5);
    }

    #[test]
    fn a_panned_stereo_layer_moves_from_the_front_to_the_back() {
        use crate::panner::{layout, Pan, PanKey};
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 6);
        let mut data = Vec::new();
        for _ in 0..64 {
            data.extend_from_slice(&[1.0f32, 0.5]);
        }
        let mut layer = LayerSpec::new(Arc::new(Clip::new(2, data).unwrap()), 0);
        let key = |frame, azimuth| PanKey {
            frame,
            azimuth,
            elevation: 0.0,
            spread: 0.0,
            divergence: 0.0,
            lfe_db: -100.0,
            lfe_only: false,
        };
        // front (L at -30, R at +30) at frame 0, back (left at -150, right at 150) at frame 16
        layer.pan = Some(Pan {
            layout: layout(6).unwrap(),
            keys: vec![key(0, 0.0), key(16, 180.0)],
        });
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue {
                    layers: vec![layer],
                }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            0,
        );
        for n in 0..3 {
            core.render(n * COMMIT as u64);
        }
        let b = out.lock().unwrap();
        let at = |blk: usize, c: usize, k: usize| b[blk].1[c * COMMIT + k];
        // the first frame: left channel on L, right channel on R, nothing at the back
        assert!((at(0, 0, 0) - 1.0).abs() < 1e-4 && (at(0, 1, 0) - 0.5).abs() < 1e-4);
        assert!(at(0, 4, 0).abs() < 1e-4 && at(0, 5, 0).abs() < 1e-4);
        // from frame 16 on: all at the back, the left channel still on the left side
        assert!(at(2, 0, 0).abs() < 0.05 && at(2, 1, 0).abs() < 0.05);
        assert!(at(2, 4, 4) > 0.8 && at(2, 5, 4) > 0.35);
        // on the way (the image narrows at the side: both channels meet on one speaker pair)
        let p: f32 = (0..6).map(|c| at(1, c, 0).powi(2)).sum();
        assert!(p > 0.7 && p < 2.5, "{p}");
    }

    #[test]
    fn layers_in_different_outputs_start_at_the_same_index() {
        let (mut core, _g) = core();
        let a = output(&mut core, 0, 6);
        let b = output(&mut core, 1, 2);
        let c = output(&mut core, 2, 1);
        let cue = Cue {
            layers: vec![
                LayerSpec::new(click(6, 20, 3), 0),
                LayerSpec::new(click(2, 20, 3), 1),
                LayerSpec::new(click(1, 20, 3), 2),
            ],
        };
        core.render(1000);
        let start = 1000 + COMMIT as u64;
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(cue),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            start,
        );
        for n in 0..4 {
            core.render(start + n * COMMIT as u64);
        }
        let expect = vec![start + 3];
        assert_eq!(hits(&a, 6, 0), expect);
        assert_eq!(hits(&a, 6, 5), expect);
        assert_eq!(hits(&b, 2, 1), expect);
        assert_eq!(hits(&c, 1, 0), expect);
    }

    /// A quantised start: a reference voice plays (silent, output 0), a second one with a click at its
    /// first frame is started at block `at` and must sound on the next place of the reference.
    fn quant_hit(q: impl Fn(u64) -> Option<Quant>, at: u64) -> Vec<u64> {
        let (mut core, _g) = core();
        let _r = output(&mut core, 0, 1);
        let b = output(&mut core, 1, 1);
        let silent = Arc::new(Clip::new(1, vec![0.0; 2000]).unwrap());
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue {
                    layers: vec![LayerSpec::new(silent, 0)],
                }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            0,
        );
        for n in 0..(at / COMMIT as u64) {
            core.render(n * COMMIT as u64);
        }
        core.apply(
            Command::Play {
                id: 2,
                cue: Box::new(Cue {
                    layers: vec![LayerSpec::new(click(1, 20, 0), 1)],
                }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: q(1).map(Box::new),
            },
            at,
        );
        for n in (at / COMMIT as u64)..(700 / COMMIT as u64) {
            core.render(n * COMMIT as u64);
        }
        hits(&b, 1, 0)
    }

    fn grid_quant(kind: QuantKind, reference: u64) -> Option<Quant> {
        Some(Quant {
            reference,
            kind,
            first: 0,
            period_milli: 100_000,
            per_bar: 4,
            marks: {
                let mut m = [0; QUANT_MARKS];
                m[0] = 150;
                m[1] = 500;
                m
            },
            n_marks: 2,
            end_fade: None,
        })
    }

    #[test]
    fn a_quantised_start_waits_for_the_next_beat_bar_or_marker_sample_accurately() {
        // started at 104: the next beat is at 200, the next bar at 400, the next marker at 150
        assert_eq!(
            quant_hit(|r| grid_quant(QuantKind::Beat, r), 104),
            vec![200]
        );
        assert_eq!(quant_hit(|r| grid_quant(QuantKind::Bar, r), 104), vec![400]);
        assert_eq!(
            quant_hit(|r| grid_quant(QuantKind::Marker, r), 104),
            vec![150]
        );
        // exactly on a beat: no wait
        assert_eq!(
            quant_hit(|r| grid_quant(QuantKind::Beat, r), 200),
            vec![200]
        );
        // no reference voice: at once
        assert_eq!(
            quant_hit(|_| grid_quant(QuantKind::Beat, 99), 104),
            vec![104]
        );
    }

    /// A hand-over: voice 1 (steady, output 0) plays; at block `at` voice 2 (steady, output 1) starts on
    /// the next beat (every 100 frames) of voice 1 and voice 1 ends there with the fade `end_fade`.
    /// Returns the samples of both outputs from 0 to 400.
    fn handover(end_fade: Option<u32>, at: u64) -> (Vec<f32>, Vec<f32>) {
        let (mut core, _g) = core();
        let a = output(&mut core, 0, 1);
        let b = output(&mut core, 1, 1);
        play_steady(&mut core, 1, 2000, 0);
        for n in 0..(at / COMMIT as u64) {
            core.render(n * COMMIT as u64);
        }
        core.apply(
            Command::Play {
                id: 2,
                cue: Box::new(Cue {
                    layers: vec![LayerSpec::new(steady(2000), 1)],
                }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: Some(Box::new(Quant {
                    reference: 1,
                    kind: QuantKind::Beat,
                    first: 0,
                    period_milli: 100_000,
                    per_bar: 4,
                    marks: [0; QUANT_MARKS],
                    n_marks: 0,
                    end_fade,
                })),
            },
            at,
        );
        for n in (at / COMMIT as u64)..(400 / COMMIT as u64) {
            core.render(n * COMMIT as u64);
        }
        let flat = |blocks: &Blocks| -> Vec<f32> {
            blocks
                .lock()
                .unwrap()
                .iter()
                .flat_map(|(_, p)| p[..COMMIT].to_vec())
                .collect()
        };
        (flat(&a), flat(&b))
    }

    #[test]
    fn a_handover_ends_the_old_voice_on_the_frame_where_the_new_one_starts() {
        // started at 104: the next beat is at 200
        for fade in [0u32, 2, 16, 96] {
            let (old, new) = handover(Some(fade), 104 / COMMIT as u64 * COMMIT as u64);
            let last_old = old.iter().rposition(|s| *s != 0.0).unwrap();
            let first_new = new.iter().position(|s| *s != 0.0).unwrap();
            assert_eq!(last_old + 1, 200, "fade {fade}: the old voice ends at 200");
            assert_eq!(first_new, 200, "fade {fade}: the new voice starts at 200");
            // the ramp: full level before it, falling towards the place
            let len = (fade as usize).min(200 - 104 / COMMIT * COMMIT);
            if len > 0 {
                assert_eq!(
                    old[200 - len - 1],
                    1.0,
                    "fade {fade}: full level before the ramp"
                );
                assert!(
                    old[200 - len..200].windows(2).all(|w| w[1] < w[0]),
                    "fade {fade}: falls {:?}",
                    &old[200 - len..200]
                );
            } else {
                assert_eq!(
                    old[199], 1.0,
                    "a hard cut keeps full level to the last frame"
                );
            }
            assert_eq!(new[200], 1.0);
        }
    }

    #[test]
    fn a_handover_without_end_lets_the_old_voice_play_on_and_a_start_on_the_place_cuts_hard() {
        let (old, new) = handover(None, 104 / COMMIT as u64 * COMMIT as u64);
        assert_eq!(old[399], 1.0, "the old voice plays on");
        assert_eq!(new.iter().position(|s| *s != 0.0), Some(200));
        // started exactly on the beat: the old voice's last sound is the frame before
        let (old, new) = handover(Some(96), 200);
        assert_eq!(old.iter().rposition(|s| *s != 0.0), Some(199));
        assert_eq!(new.iter().position(|s| *s != 0.0), Some(200));
    }

    #[test]
    fn the_quantised_wait_maths() {
        let q = |kind, first, period_milli, per_bar| Quant {
            reference: 1,
            kind,
            first,
            period_milli,
            per_bar,
            marks: [0; QUANT_MARKS],
            n_marks: 0,
            end_fade: None,
        };
        // 120 bpm = 24000 frames a beat
        let beat = q(QuantKind::Beat, 7000, 24_000_000, 4);
        assert_eq!(beat.wait(0, 1_000_000), Some(7000));
        assert_eq!(beat.wait(7000, 1_000_000), Some(0));
        assert_eq!(beat.wait(7001, 1_000_000), Some(23_999));
        let bar = q(QuantKind::Bar, 7000, 24_000_000, 4);
        assert_eq!(bar.wait(7001, 1_000_000), Some(95_999));
        // a first beat before the start of the cue (negative) is the same grid
        let neg = q(QuantKind::Beat, -10_000, 24_000_000, 4);
        assert_eq!(neg.wait(0, 1_000_000), Some(14_000));
        // a beat that is not a whole number of frames is rounded, not accumulated
        let odd = q(QuantKind::Beat, 0, 24_000_500, 4);
        assert_eq!(odd.wait(24_001, 10_000_000), Some(24_000));
        // behind the end of the reference or too far away: none
        assert_eq!(beat.wait(7001, 30_000), None);
        assert_eq!(
            q(QuantKind::Bar, 0, 3_000_000_000, 4).wait(1, 1 << 40),
            None
        );
        // markers: the first at or after the position
        let mut m = q(QuantKind::Marker, 0, 0, 1);
        m.marks[..3].copy_from_slice(&[100, 200, 300]);
        m.n_marks = 3;
        assert_eq!(m.wait(150, 1000), Some(50));
        assert_eq!(m.wait(200, 1000), Some(0));
        assert_eq!(m.wait(301, 1000), None);
    }

    #[test]
    fn gain_mute_and_in_out_apply() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 1);
        let clip = Arc::new(Clip::new(1, (0..16).map(|i| i as f32 / 16.0).collect()).unwrap());
        let mut layer = LayerSpec::new(clip.clone(), 0);
        layer.in_frame = 4;
        layer.out_frame = 10;
        layer.gain = 0.5;
        let mut muted = LayerSpec::new(clip, 0);
        muted.mute = true;
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue {
                    layers: vec![layer, muted],
                }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            0,
        );
        core.render(0);
        core.render(COMMIT as u64);
        let blocks = out.lock().unwrap();
        let samples: Vec<f32> = blocks.iter().flat_map(|(_, p)| p.clone()).collect();
        let expect: Vec<f32> = (4..10).map(|i| i as f32 / 16.0 * 0.5).collect();
        assert_eq!(&samples[..6], &expect[..]);
        assert!(samples[6..].iter().all(|s| *s == 0.0));
    }

    #[test]
    fn a_layer_with_a_start_offset_is_silent_first_and_the_cue_gets_longer() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 1);
        let clip = Arc::new(Clip::new(1, vec![1.0; 6]).unwrap());
        let mut layer = LayerSpec::new(clip, 0);
        layer.start = 4;
        // a fade-in of 2 frames counts from the start of the layer, not of the cue
        layer.fade_in = 2;
        let cue = Cue {
            layers: vec![layer],
        };
        assert_eq!(cue.len(), 10);
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(cue),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            0,
        );
        core.render(0);
        core.render(COMMIT as u64);
        let blocks = out.lock().unwrap();
        let s: Vec<f32> = blocks.iter().flat_map(|(_, p)| p.clone()).collect();
        assert!(s[..4].iter().all(|v| *v == 0.0), "{s:?}");
        assert!(s[4] > 0.0 && s[4] < 1.0, "fade starts at the layer: {s:?}");
        assert!(s[6..10].iter().all(|v| (*v - 1.0).abs() < 1e-6), "{s:?}");
        assert!(s[10..].iter().all(|v| *v == 0.0));
    }

    #[test]
    fn a_mono_layer_with_channels_0_0_plays_on_both_sides_of_a_stereo_output() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 2);
        let mut layer = LayerSpec::new(steady(COMMIT), 0);
        layer.channels = Some(vec![0, 0]);
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue {
                    layers: vec![layer],
                }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            0,
        );
        core.render(0);
        let blocks = out.lock().unwrap();
        let (l, r) = blocks[0].1.split_at(COMMIT);
        assert!((l[0] - 1.0).abs() < 1e-5 && (r[0] - 1.0).abs() < 1e-5);
        assert_eq!(l, r);
    }

    /// A clip with one constant value per channel.
    fn levels(values: &[f32], frames: usize) -> Arc<Clip> {
        let mut data = Vec::new();
        for _ in 0..frames {
            data.extend_from_slice(values);
        }
        Arc::new(Clip::new(values.len(), data).unwrap())
    }

    fn play_layers(core: &mut Core, layers: Vec<LayerSpec>) {
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue { layers }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            0,
        );
        core.render(0);
    }

    #[test]
    fn a_routing_matrix_doubles_a_mono_file_onto_both_sides() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 2);
        let mut layer = LayerSpec::new(levels(&[0.5], COMMIT), 0);
        layer.matrix = Some(vec![(0, 0, 1.0), (0, 1, 1.0)]);
        play_layers(&mut core, vec![layer]);
        let blocks = out.lock().unwrap();
        let (l, r) = blocks[0].1.split_at(COMMIT);
        assert!((l[0] - 0.5).abs() < 1e-6 && (r[0] - 0.5).abs() < 1e-6);
        assert_eq!(l, r);
    }

    #[test]
    fn a_routing_matrix_crosses_channels_lcr_to_lrc() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 3);
        // file L C R = 1 2 3; output order L R C
        let mut layer = LayerSpec::new(levels(&[1.0, 2.0, 3.0], COMMIT), 0);
        layer.matrix = Some(vec![(0, 0, 1.0), (1, 2, 1.0), (2, 1, 1.0)]);
        play_layers(&mut core, vec![layer]);
        let blocks = out.lock().unwrap();
        let b = &blocks[0].1;
        assert_eq!((b[0], b[COMMIT], b[2 * COMMIT]), (1.0, 3.0, 2.0));
    }

    #[test]
    fn one_file_channel_to_two_outputs_is_sample_aligned() {
        let (mut core, _g) = core();
        let a = output(&mut core, 0, 2);
        let b = output(&mut core, 1, 1);
        let clip = click(1, COMMIT, 5);
        let mut la = LayerSpec::new(clip.clone(), 0);
        la.matrix = Some(vec![(0, 1, 1.0)]);
        let mut lb = LayerSpec::new(clip, 1);
        lb.matrix = Some(vec![(0, 0, 1.0)]);
        play_layers(&mut core, vec![la, lb]);
        assert_eq!(hits(&a, 2, 1), vec![5]);
        assert!(hits(&a, 2, 0).is_empty());
        assert_eq!(hits(&b, 1, 0), vec![5]);
    }

    #[test]
    fn a_routing_cell_has_its_own_level() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 2);
        let mut layer = LayerSpec::new(levels(&[1.0], COMMIT), 0);
        layer.gain = 0.5;
        layer.matrix = Some(vec![(0, 0, 1.0), (0, 1, 10f32.powf(-6.0 / 20.0))]);
        play_layers(&mut core, vec![layer]);
        let blocks = out.lock().unwrap();
        let (l, r) = blocks[0].1.split_at(COMMIT);
        assert!((l[0] - 0.5).abs() < 1e-6);
        assert!((r[0] - 0.5 * 0.501_187).abs() < 1e-4);
    }

    #[test]
    fn an_empty_or_out_of_range_matrix_is_silent_and_the_cue_still_runs() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 2);
        let mut empty = LayerSpec::new(levels(&[1.0], 4 * COMMIT), 0);
        empty.matrix = Some(Vec::new());
        let mut wild = LayerSpec::new(levels(&[1.0], 4 * COMMIT), 0);
        wild.matrix = Some(vec![(3, 0, 1.0), (0, 7, 1.0)]);
        play_layers(&mut core, vec![empty, wild]);
        assert!(hits(&out, 2, 0).is_empty() && hits(&out, 2, 1).is_empty());
        assert_eq!(core.voices.iter().flatten().count(), 1);
    }

    #[test]
    fn a_muted_routing_layer_writes_nothing() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 2);
        let mut layer = LayerSpec::new(levels(&[1.0], COMMIT), 0);
        layer.mute = true;
        layer.matrix = Some(vec![(0, 0, 1.0), (0, 1, 1.0)]);
        play_layers(&mut core, vec![layer]);
        assert!(hits(&out, 2, 0).is_empty() && hits(&out, 2, 1).is_empty());
    }

    #[test]
    fn a_pan_curve_moves_a_mono_layer_from_left_to_right_with_constant_power() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 2);
        let mut layer = LayerSpec::new(steady(COMMIT), 0);
        layer.bal = vec![(0, -1.0), (COMMIT as u32 - 1, 1.0)];
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue {
                    layers: vec![layer],
                }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            0,
        );
        core.render(0);
        let blocks = out.lock().unwrap();
        let b = &blocks[0].1;
        let (l, r) = b.split_at(COMMIT);
        assert!(
            (l[0] - 1.0).abs() < 1e-5 && r[0].abs() < 1e-5,
            "starts on the left"
        );
        assert!(
            l[COMMIT - 1].abs() < 1e-5 && (r[COMMIT - 1] - 1.0).abs() < 1e-5,
            "ends on the right"
        );
        for k in 0..COMMIT {
            assert!(
                (l[k] * l[k] + r[k] * r[k] - 1.0).abs() < 1e-4,
                "constant power at {k}"
            );
            if k > 0 {
                assert!(l[k] < l[k - 1] && r[k] > r[k - 1], "it moves");
            }
        }
    }

    #[test]
    fn a_pan_curve_works_on_a_mono_file_doubled_to_both_sides() {
        // «Both channels» of the mono dialog: channels [0, 0]; the layer is two wide, so the pan
        // curve acts as a balance: left at -1, both sides at the middle, right at +1
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 2);
        let mut layer = LayerSpec::new(steady(COMMIT), 0);
        layer.channels = Some(vec![0, 0]);
        layer.bal = vec![(0, -1.0), (COMMIT as u32 - 1, 1.0)];
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue {
                    layers: vec![layer],
                }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            0,
        );
        core.render(0);
        let blocks = out.lock().unwrap();
        let (l, r) = blocks[0].1.split_at(COMMIT);
        assert!(
            (l[0] - 1.0).abs() < 1e-5 && r[0].abs() < 1e-5,
            "starts on the left"
        );
        assert!(
            l[COMMIT - 1].abs() < 1e-5 && (r[COMMIT - 1] - 1.0).abs() < 1e-5,
            "ends on the right"
        );
        let mid = COMMIT / 2;
        assert!(
            l[mid] > 0.8 && r[mid] > 0.8,
            "both sides sound in the middle: {} {} (COMMIT {COMMIT})",
            l[mid],
            r[mid]
        );
        for k in 1..COMMIT {
            assert!(
                l[k] <= l[k - 1] + 1e-6 && r[k] >= r[k - 1] - 1e-6,
                "it moves"
            );
        }
        assert!(
            l[COMMIT - 1] < l[mid] && r[0] < r[mid],
            "and really leaves the middle"
        );
    }

    #[test]
    fn a_pan_curve_on_a_stereo_layer_is_a_balance() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 2);
        let clip = Arc::new(Clip::new(2, vec![1.0; 2 * COMMIT]).unwrap());
        let mut layer = LayerSpec::new(clip, 0);
        layer.bal = vec![(0, 0.5)];
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue {
                    layers: vec![layer],
                }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            0,
        );
        core.render(0);
        let blocks = out.lock().unwrap();
        let (l, r) = blocks[0].1.split_at(COMMIT);
        assert!((l[0] - 0.5).abs() < 1e-6, "the left side is turned down");
        assert!((r[0] - 1.0).abs() < 1e-6, "the right side stays");
    }

    #[test]
    fn a_gain_envelope_moves_in_a_line_in_db_between_its_points() {
        let near = |a: f32, b: f32| (a - b).abs() < 1e-4;
        let env = [(100, -20.0), (300, 0.0)];
        assert!(near(env_gain(&env, 0), 0.1), "before the first point");
        assert!(near(env_gain(&env, 100), 0.1));
        assert!(
            near(env_gain(&env, 200), 10f32.powf(-10.0 / 20.0)),
            "-10 dB in the middle"
        );
        assert!(near(env_gain(&env, 300), 1.0));
        assert!(near(env_gain(&env, 999), 1.0), "after the last point");
        // the floor is silence
        let mute = [(0, -100.0), (100, -100.0)];
        assert_eq!(env_gain(&mute, 50), 0.0);
        // a single point is a constant gain
        assert!(near(env_gain(&[(10, -6.0)], 3), 10f32.powf(-6.0 / 20.0)));
    }

    #[test]
    fn a_layer_with_an_envelope_is_rendered_with_it() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 1);
        let clip = Arc::new(Clip::new(1, vec![1.0; 16]).unwrap());
        let mut layer = LayerSpec::new(clip, 0);
        // silence for the first 4 frames, then up to 0 dB at frame 8
        layer.env = vec![(0, -100.0), (4, -100.0), (8, 0.0)];
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue {
                    layers: vec![layer],
                }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            0,
        );
        core.render(0);
        core.render(COMMIT as u64);
        let blocks = out.lock().unwrap();
        let samples: Vec<f32> = blocks.iter().flat_map(|(_, p)| p.clone()).collect();
        assert!(samples[..4].iter().all(|v| *v == 0.0), "{samples:?}");
        assert!(samples[4] < 1e-3 && samples[6] > samples[5] && samples[5] > samples[4]);
        assert!((samples[8] - 1.0).abs() < 1e-4 && (samples[12] - 1.0).abs() < 1e-4);
    }

    #[test]
    fn pause_resume_and_seek_move_all_layers_together() {
        let (mut core, _g) = core();
        let a = output(&mut core, 0, 1);
        let b = output(&mut core, 1, 1);
        // Clicks at frame 12 in both layers.
        let cue = Cue {
            layers: vec![
                LayerSpec::new(click(1, 24, 12), 0),
                LayerSpec::new(click(1, 24, 12), 1),
            ],
        };
        core.apply(
            Command::Play {
                id: 7,
                cue: Box::new(cue),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            0,
        );
        core.render(0); // position 0..8
        core.apply(Command::Pause { id: 7 }, 8);
        core.render(8);
        core.render(16);
        core.apply(Command::Resume { id: 7 }, 24);
        core.render(24); // position 8..16: click at position 12 = index 28
        core.apply(Command::Seek { id: 7, pos: 0 }, 32);
        core.render(32); // position 0..8
        core.render(40); // position 8..16: click again, index 44
        assert_eq!(hits(&a, 1, 0), vec![28, 44]);
        assert_eq!(hits(&b, 1, 0), vec![28, 44]);
    }

    fn stream(frames: usize, ch: usize) -> (StreamSrc, rtrb::Producer<f32>) {
        let (mut tx, rx) = rtrb::RingBuffer::new(frames * ch + 64);
        for _ in 0..frames * ch {
            tx.push(1.0).unwrap();
        }
        let ctl = Arc::new(StreamCtl::default());
        ctl.gain.store(0.5f32.to_bits(), Ordering::Relaxed);
        (
            StreamSrc {
                rx,
                channels: ch,
                output: 0,
                group: None,
                ctl,
            },
            tx,
        )
    }

    fn channel(blocks: &Blocks, c: usize) -> Vec<f32> {
        blocks
            .lock()
            .unwrap()
            .iter()
            .flat_map(|(_, p)| p[c * COMMIT..(c + 1) * COMMIT].to_vec())
            .collect()
    }

    #[test]
    fn a_stream_waits_for_go_ramps_in_and_fades_out_when_the_connection_ends() {
        let (mut core, _g) = core();
        let blocks = output(&mut core, 0, 2);
        let frames = 8 * 1500;
        let (src, _tx) = stream(frames, 2);
        let ctl = src.ctl.clone();
        core.apply(
            Command::PlayStream {
                id: 1,
                src: Box::new(src),
            },
            0,
        );
        core.render(0);
        assert_eq!(ctl.state.load(Ordering::Relaxed), 0);
        assert!(
            channel(&blocks, 0).iter().all(|v| *v == 0.0),
            "silent until the worker says go"
        );
        // go: ramps up to the level (0.5) over STREAM_FADE frames
        ctl.go.store(true, Ordering::Release);
        for b in 1..=400 {
            core.render(b * COMMIT as u64);
        }
        let ch0 = channel(&blocks, 0);
        let played: Vec<f32> = ch0[COMMIT..].to_vec();
        assert!(
            played[0] > 0.0 && played[0] < 0.001,
            "starts with a ramp: {}",
            played[0]
        );
        assert!(played.windows(2).all(|w| w[1] >= w[0] - 1e-6), "rising");
        assert!(
            (played[played.len() - 1] - 0.5).abs() < 1e-4,
            "reaches the level"
        );
        assert_eq!(ctl.state.load(Ordering::Relaxed), 1);
        // the same on both channels
        assert_eq!(ch0, channel(&blocks, 1));
        // the connection ends: the buffer plays out and fades, then it is silent and state 2
        ctl.ended.store(true, Ordering::Release);
        for b in 401..1700 {
            core.render(b * COMMIT as u64);
        }
        let all = channel(&blocks, 0);
        let tail = &all[all.len() - 8 * 100..];
        let nz = all.iter().rposition(|v| *v != 0.0).unwrap();
        assert!(
            tail.iter().all(|v| *v == 0.0),
            "last non-zero at {nz} of {}, value {}",
            all.len(),
            all[nz]
        );
        assert_eq!(ctl.state.load(Ordering::Relaxed), 2);
        let fade_end = all.iter().rposition(|v| *v != 0.0).unwrap();
        let fade = &all[fade_end.saturating_sub(STREAM_FADE)..=fade_end];
        assert!(
            fade.windows(2).all(|w| w[1] <= w[0] + 1e-6),
            "falling to zero"
        );
        assert!(
            fade_end + 1 >= frames - 4,
            "the whole buffer was played: {fade_end} of {frames}"
        );
    }

    #[test]
    fn a_dry_buffer_fades_out_without_a_step_and_stops_asking_for_audio_until_go_again() {
        let (mut core, _g) = core();
        let blocks = output(&mut core, 0, 1);
        let (src, mut tx) = stream(8 * 1000, 1);
        let ctl = src.ctl.clone();
        ctl.go.store(true, Ordering::Release);
        core.apply(
            Command::PlayStream {
                id: 1,
                src: Box::new(src),
            },
            0,
        );
        for b in 0..1000 {
            core.render(b * COMMIT as u64);
        }
        // the ring ran low: it faded out while data was still there, and asks for more
        assert!(
            !ctl.go.load(Ordering::Acquire),
            "the worker has to fill up first"
        );
        assert_eq!(ctl.underruns.load(Ordering::Relaxed), 1);
        let all = channel(&blocks, 0);
        let steps = all
            .windows(2)
            .map(|w| (w[1] - w[0]).abs())
            .fold(0.0f32, f32::max);
        assert!(steps < 0.01, "no step: {steps}");
        assert_eq!(*all.last().unwrap(), 0.0);
        // filled again and go: it comes back with a ramp
        for _ in 0..8 * 1000 {
            tx.push(1.0).unwrap();
        }
        ctl.go.store(true, Ordering::Release);
        core.render(1000 * COMMIT as u64);
        let all = channel(&blocks, 0);
        assert!(all[all.len() - COMMIT] < 0.01, "comes back with a ramp");
    }

    #[test]
    fn stopping_a_stream_fades_and_hands_the_source_back() {
        let (mut core, mut garbage) = core();
        output(&mut core, 0, 1);
        let (src, _tx) = stream(8 * 1000, 1);
        src.ctl.go.store(true, Ordering::Release);
        core.apply(
            Command::PlayStream {
                id: 7,
                src: Box::new(src),
            },
            0,
        );
        for b in 0..400 {
            core.render(b * COMMIT as u64);
        }
        core.apply(
            Command::StopStream {
                id: 7,
                samples: 160,
            },
            3200,
        );
        for b in 400..430 {
            core.render(b * COMMIT as u64);
        }
        assert!(
            matches!(garbage.pop(), Ok(Garbage::Stream(_))),
            "source given back for dropping"
        );
        assert!(core.streams.iter().all(Option::is_none));
    }

    #[test]
    fn finished_voices_leave_and_go_to_garbage() {
        let (mut core, mut garbage) = core();
        output(&mut core, 0, 1);
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue {
                    layers: vec![LayerSpec::new(click(1, 4, 0), 0)],
                }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            0,
        );
        core.render(0);
        assert_eq!(core.shared.voices.load(Ordering::Relaxed), 0);
        assert!(matches!(garbage.pop(), Ok(Garbage::Cue(_))));
    }

    #[test]
    fn a_full_voice_table_rejects_and_keeps_running() {
        let (mut core, _g) = {
            let (tx, rx) = rtrb::RingBuffer::new(MAX_VOICES * 2 + 8);
            (Core::new(COMMIT, tx, Arc::new(Shared::new())), rx)
        };
        output(&mut core, 0, 1);
        for id in 0..=MAX_VOICES as u64 {
            core.apply(
                Command::Play {
                    id,
                    cue: Box::new(Cue {
                        layers: vec![LayerSpec::new(click(1, 1000, 0), 0)],
                    }),
                    start_pos: 0,
                    opts: PlayOpts::default(),
                    quant: None,
                },
                0,
            );
        }
        assert_eq!(core.shared.rejected_commands.load(Ordering::Relaxed), 1);
    }

    fn steady(frames: usize) -> Arc<Clip> {
        Arc::new(Clip::new(1, vec![1.0; frames]).unwrap())
    }

    fn play_steady(core: &mut Core, id: u64, frames: usize, at: u64) {
        core.apply(
            Command::Play {
                id,
                cue: Box::new(Cue {
                    layers: vec![LayerSpec::new(steady(frames), 0)],
                }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            at,
        );
    }

    #[test]
    fn fade_out_ramps_to_zero_and_removes_the_voice() {
        let (mut core, mut garbage) = core();
        let out = output(&mut core, 0, 1);
        play_steady(&mut core, 1, 1000, 0);
        core.render(0);
        core.apply(Command::FadeOut { id: 1, samples: 16 }, 8);
        core.render(8);
        core.render(16);
        core.render(24);
        let blocks = out.lock().unwrap();
        let tail: Vec<f32> = blocks[1..].iter().flat_map(|(_, p)| p.clone()).collect();
        assert_eq!(tail[0], 1.0);
        assert!(tail.windows(2).take(15).all(|w| w[1] < w[0]), "{tail:?}");
        assert!(tail[16..].iter().all(|s| *s == 0.0));
        assert_eq!(core.shared.voices.load(Ordering::Relaxed), 0);
        assert!(matches!(garbage.pop(), Ok(Garbage::Cue(_))));
    }

    #[test]
    fn fade_all_leaves_paused_voices_removed_and_keeps_positions_of_none() {
        let (mut core, _g) = core();
        output(&mut core, 0, 1);
        play_steady(&mut core, 1, 1000, 0);
        play_steady(&mut core, 2, 1000, 0);
        core.render(0);
        core.apply(Command::Pause { id: 2 }, 8);
        core.apply(Command::FadeAll { samples: 8 }, 8);
        core.render(8);
        assert!(
            core.shared.voice(2).is_none(),
            "paused voice is gone at once"
        );
        assert!(
            core.shared.voice(1).is_none(),
            "fade of 8 samples ended in one block"
        );
    }

    #[test]
    fn set_layer_changes_a_playing_cue() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 1);
        play_steady(&mut core, 1, 2000, 0);
        core.render(0);
        let set = |core: &mut Core, gain, mute, layer, at| {
            core.apply(
                Command::SetLayer {
                    id: 1,
                    layer,
                    gain,
                    mute,
                },
                at,
            )
        };
        set(&mut core, 0.5, false, 0, 8);
        // the ramp takes about 15 ms (720 samples): 100 blocks of 8 are plenty
        for i in 1..=100u64 {
            core.render(8 * i);
        }
        set(&mut core, 0.5, true, 0, 808);
        for i in 101..=200u64 {
            core.render(8 * i);
        }
        set(&mut core, 1.0, false, 9, 1608);
        assert_eq!(core.shared.rejected_commands.load(Ordering::Relaxed), 1);
        let blocks = out.lock().unwrap();
        assert_eq!(blocks[0].1[0], 1.0);
        assert_eq!(blocks[100].1[7], 0.5);
        assert_eq!(blocks[200].1[7], 0.0);
    }

    #[test]
    fn a_live_level_change_ramps_without_a_step() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 1);
        play_steady(&mut core, 1, 4000, 0);
        core.render(0);
        core.apply(
            Command::SetLayer {
                id: 1,
                layer: 0,
                gain: 0.0,
                mute: false,
            },
            8,
        );
        for i in 1..=120u64 {
            core.render(8 * i);
        }
        let blocks = out.lock().unwrap();
        let s: Vec<f32> = blocks.iter().flat_map(|b| b.1.iter().copied()).collect();
        let slope = 1.0 / GAIN_RAMP;
        let mut falling = 0;
        for w in s.windows(2) {
            assert!(w[0] - w[1] <= slope * 1.01, "step {} -> {}", w[0], w[1]);
            assert!(w[1] <= w[0] + 1e-6, "no rise");
            if w[0] > w[1] {
                falling += 1;
            }
        }
        assert!(
            falling >= 700,
            "it ramps over about {GAIN_RAMP} samples, took {falling}"
        );
        assert_eq!(*s.last().unwrap(), 0.0);
        // a change that is not larger than one block's slope arrives at once
        assert_eq!(
            ramp_to(1.0, 1.0 - 0.5 * 8.0 / GAIN_RAMP, 8),
            1.0 - 0.5 * 8.0 / GAIN_RAMP
        );
        // louder than 1: the slope grows with the level, the ramp time stays
        assert!(ramp_to(8.0, 0.0, 8) > 8.0 - 8.0 * 8.0 / GAIN_RAMP - 1e-4);
    }

    #[test]
    fn voice_info_reports_position_and_state() {
        let (mut core, _g) = core();
        output(&mut core, 0, 1);
        play_steady(&mut core, 5, 100, 0);
        assert!(core.shared.voice(5).is_none(), "not before the first block");
        core.render(0);
        assert_eq!(
            core.shared.voice(5),
            Some(VoiceInfo {
                pos: 8,
                paused: false,
                fading: false
            })
        );
        core.apply(Command::Pause { id: 5 }, 8);
        core.render(8);
        let info = core.shared.voice(5).unwrap();
        assert!(info.paused);
        assert_eq!(info.pos, 8);
        core.apply(Command::Seek { id: 5, pos: 40 }, 16);
        core.render(16);
        assert_eq!(core.shared.voice(5).unwrap().pos, 40);
    }

    #[test]
    fn a_looping_cue_starts_again_with_the_same_spacing_across_blocks() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 1);
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue {
                    // 6 frames long, click on frame 1
                    layers: vec![LayerSpec::new(click(1, 6, 1), 0)],
                }),
                start_pos: 0,
                opts: PlayOpts {
                    looping: true,
                    fade_in: 0,
                    ..PlayOpts::default()
                },
                quant: None,
            },
            0,
        );
        for b in 0..4 {
            core.render(b * 8);
        }
        assert_eq!(hits(&out, 1, 0), vec![1, 7, 13, 19, 25, 31]);
        assert_eq!(core.shared.voices.load(Ordering::Relaxed), 1);
        let pos = core.shared.voice(1).unwrap().pos;
        assert_eq!(pos, 32 % 6);
        core.apply(Command::FadeOut { id: 1, samples: 8 }, 32);
        core.render(32);
        core.render(40);
        assert!(
            core.shared.voice(1).is_none(),
            "a loop ends with its fade-out"
        );
    }

    /// Play a looping cue of one layer for `blocks` blocks of 8 frames; all channels of output 0.
    fn play_loop(layers: Vec<LayerSpec>, channels: usize, blocks: u64) -> Vec<Vec<f32>> {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, channels);
        let mut cue = Cue { layers };
        cue.join_loop();
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(cue),
                start_pos: 0,
                opts: PlayOpts {
                    looping: true,
                    ..PlayOpts::default()
                },
                quant: None,
            },
            0,
        );
        for b in 0..blocks {
            core.render(b * 8);
        }
        let blocks = out.lock().unwrap();
        (0..channels)
            .map(|c| {
                blocks
                    .iter()
                    .flat_map(|b| b.1[c * 8..(c + 1) * 8].to_vec())
                    .collect()
            })
            .collect()
    }

    fn tone(channels: usize, frames: usize) -> Arc<Clip> {
        let mut data = Vec::new();
        for i in 0..frames {
            let v = 0.8 * (std::f32::consts::TAU * i as f32 / 48.0).sin();
            data.extend(std::iter::repeat_n(v, channels));
        }
        Arc::new(Clip::new(channels, data).unwrap())
    }

    fn biggest_step(v: &[f32]) -> f32 {
        v.windows(2).fold(0.0, |m, w| m.max((w[1] - w[0]).abs()))
    }

    /// Largest step of `tone` by itself, with some room for the crossfade.
    const NATURAL: f32 = 1.5 * 0.8 * std::f32::consts::TAU / 48.0;

    #[test]
    fn a_loop_that_would_click_is_crossfaded_and_keeps_its_length() {
        // 492 frames: a quarter period too many, without the fade the jump is a step of 0.8
        for (a, routed) in [(0, false), (480, false), (480, true)] {
            let mut l = LayerSpec::new(tone(1, 2000), 0);
            (l.in_frame, l.out_frame) = (a, a + 492);
            if routed {
                l.matrix = Some(vec![(0, 0, 1.0)]);
            }
            let v = play_loop(vec![l], 1, 200).remove(0);
            assert!(biggest_step(&v) < NATURAL, "{}", biggest_step(&v));
            assert_eq!(v[..396], v[492..888], "the start of the loop is untouched");
            assert_eq!(v[492..984], v[984..1476], "every round is the same");
        }
    }

    #[test]
    fn a_loop_without_a_step_stays_bit_exact() {
        let mut l = LayerSpec::new(tone(1, 2000), 0);
        (l.in_frame, l.out_frame) = (480, 960);
        let clip = l.clip.clone();
        let v = play_loop(vec![l], 1, 120).remove(0);
        for (i, s) in v.iter().enumerate() {
            assert_eq!(*s, clip.data[480 + i % 480], "frame {i}");
        }
        // with a fade at both ends there is nothing to join either
        let mut l = LayerSpec::new(tone(1, 492), 0);
        (l.fade_in, l.fade_out) = (100, 100);
        let mut cue = Cue { layers: vec![l] };
        cue.join_loop();
        assert_eq!(cue.layers[0].loop_fade, 0);
    }

    #[test]
    fn pan_curves_and_surround_positions_do_not_click_at_the_jump() {
        // the position runs from one side to the other and jumps back with the loop
        let mut l = LayerSpec::new(tone(1, 2000), 0);
        (l.in_frame, l.out_frame) = (480, 972);
        l.bal = vec![(0, -1.0), (491, 1.0)];
        for ch in play_loop(vec![l.clone()], 2, 200) {
            assert!(biggest_step(&ch) < NATURAL, "{}", biggest_step(&ch));
        }
        l.bal.clear();
        let key = |frame, azimuth| crate::panner::PanKey {
            frame,
            azimuth,
            elevation: 0.0,
            spread: 0.0,
            divergence: 0.0,
            lfe_db: -100.0,
            lfe_only: false,
        };
        l.pan = crate::panner::layout(6).map(|layout| crate::panner::Pan {
            layout,
            keys: vec![key(0, -30.0), key(491, 30.0)],
        });
        for ch in play_loop(vec![l], 6, 200) {
            assert!(biggest_step(&ch) < NATURAL, "{}", biggest_step(&ch));
        }
    }

    #[test]
    fn layers_of_a_loop_are_joined_only_where_they_reach_its_end() {
        let steady = Arc::new(Clip::new(1, vec![0.5; 2000]).unwrap());
        let mut long = LayerSpec::new(steady.clone(), 0);
        long.start = 200;
        long.out_frame = 800;
        let mut short = LayerSpec::new(steady, 0);
        short.out_frame = 400;
        let mut cue = Cue {
            layers: vec![long.clone(), short],
        };
        cue.join_loop();
        assert_eq!(cue.layers[0].loop_fade, LOOP_FADE);
        assert_eq!(cue.layers[1].loop_fade, 0);
        // the delayed layer is silent after the jump, so it fades out before it
        let v = play_loop(vec![long], 1, 200).remove(0);
        assert!(v[903] > 0.49 && v[999].abs() < 1e-6 && v[1000] == 0.0);
        assert!(biggest_step(&v[300..1100]) < 0.01);
    }

    #[test]
    fn layer_fades_shape_both_ends_of_the_played_range() {
        use crate::model::Curve;
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 1);
        let mut l = LayerSpec::new(steady(40), 0);
        l.in_frame = 8;
        l.out_frame = 40; // 32 frames played
        l.fade_in = 8;
        l.fade_out = 8;
        l.curve = Curve::Linear;
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue { layers: vec![l] }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            0,
        );
        for b in 0..4 {
            core.render(b * 8);
        }
        let all: Vec<f32> = out
            .lock()
            .unwrap()
            .iter()
            .flat_map(|(_, p)| p.clone())
            .collect();
        assert_eq!(all.len(), 32);
        assert!(
            all[0] > 0.0 && all[0] < all[7] && all[7] == 1.0,
            "fade-in {:?}",
            &all[..8]
        );
        assert!(all[8..24].iter().all(|v| *v == 1.0));
        assert!(
            all[24] == 1.0 && all[31] > 0.0 && all[31] < 0.2,
            "fade-out {:?}",
            &all[24..]
        );
        assert!(all[24..].windows(2).all(|w| w[1] < w[0]));
    }

    #[test]
    fn curves_start_at_zero_end_at_one_and_rise() {
        use crate::model::Curve;
        for c in [Curve::Linear, Curve::Log, Curve::Scurve] {
            assert!(c.shape(0.0).abs() < 1e-6, "{c:?}");
            assert!((c.shape(1.0) - 1.0).abs() < 1e-6, "{c:?}");
            let xs: Vec<f32> = (0..=20).map(|i| c.shape(i as f32 / 20.0)).collect();
            assert!(xs.windows(2).all(|w| w[1] >= w[0]), "{c:?}");
        }
        assert!(Curve::Log.shape(0.5) < Curve::Linear.shape(0.5));
        assert!((Curve::Scurve.shape(0.5) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn fade_in_ramps_up_from_silence() {
        let (mut core, _g) = core();
        let out = output(&mut core, 0, 1);
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue {
                    layers: vec![LayerSpec::new(steady(100), 0)],
                }),
                start_pos: 0,
                opts: PlayOpts {
                    looping: false,
                    fade_in: 16,
                    ..PlayOpts::default()
                },
                quant: None,
            },
            0,
        );
        core.render(0);
        core.render(8);
        core.render(16);
        let all: Vec<f32> = out
            .lock()
            .unwrap()
            .iter()
            .flat_map(|(_, p)| p.clone())
            .collect();
        assert!(all[0] > 0.0 && all[0] < 0.1);
        assert!(all[..16].windows(2).all(|w| w[1] > w[0]));
        assert!(all[16..24].iter().all(|v| *v == 1.0));
    }

    #[test]
    fn peak_is_reported_per_channel() {
        let (mut core, _g) = core();
        output(&mut core, 0, 2);
        core.apply(
            Command::Play {
                id: 1,
                cue: Box::new(Cue {
                    layers: vec![{
                        let mut l = LayerSpec::new(click(1, 4, 0), 0);
                        l.gain = 0.25;
                        l
                    }],
                }),
                start_pos: 0,
                opts: PlayOpts::default(),
                quant: None,
            },
            0,
        );
        core.render(0);
        assert_eq!(core.shared.take_peak(0, 0), 0.25);
        assert_eq!(core.shared.take_peak(0, 1), 0.0);
        assert_eq!(core.shared.take_peak(0, 0), 0.0);
    }
}
