//! Data the engine plays: clips, layers and cues.
//!
//! All audio is decoded to 48 kHz float32 before it reaches the audio thread
//! (SPECIFICATION.md, "MXL-Fakten für Audio").

use std::path::Path;
use std::sync::Arc;

/// Largest channel count of one output.
pub const MAX_CHANNELS: usize = 64;

/// Decoded audio: interleaved float32 at 48 kHz.
#[derive(Debug)]
pub struct Clip {
    pub channels: usize,
    pub frames: usize,
    pub data: Vec<f32>,
}

impl Clip {
    pub fn new(channels: usize, data: Vec<f32>) -> Result<Self, String> {
        if channels == 0 || channels > MAX_CHANNELS {
            return Err(format!("channel count {channels} not supported"));
        }
        if !data.len().is_multiple_of(channels) {
            return Err("sample count is not a multiple of the channel count".into());
        }
        Ok(Self {
            channels,
            frames: data.len() / channels,
            data,
        })
    }

    /// Read an audio file (WAV, FLAC, MP3, AAC, Ogg Vorbis) and convert it to 48 kHz.
    pub fn from_file(path: &Path) -> Result<Self, String> {
        let (channels, data) = crate::decode::decode(path)?;
        Self::new(channels, data)
    }
}

/// Shape of a fade. Written for this project from the usual definitions.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Curve {
    /// Gain rises in a straight line.
    #[default]
    Linear,
    /// Straight in dB: equal steps in loudness (60 dB range).
    Log,
    /// Smooth start and end (smoothstep).
    Scurve,
}

impl Curve {
    /// Gain for the fade position `x` in 0..=1 (0 silent, 1 full).
    pub fn shape(self, x: f32) -> f32 {
        let x = x.clamp(0.0, 1.0);
        match self {
            Self::Linear => x,
            Self::Log => (10f32.powf(-3.0 * (1.0 - x)) - 0.001) / 0.999,
            Self::Scurve => x * x * (3.0 - 2.0 * x),
        }
    }
}

/// Routing cells of a layer: `(file channel, output channel, linear gain)`.
pub type Matrix = Vec<(u8, u8, f32)>;

/// One layer of a cue: a clip routed to one output slot of the player.
#[derive(Debug, Clone)]
pub struct LayerSpec {
    pub clip: Arc<Clip>,
    /// Output slot in the engine (see `Command::SetOutput`).
    pub output: usize,
    pub gain: f32,
    pub mute: bool,
    /// Level the engine applies right now: it follows `gain` (0 when muted) in a short ramp when
    /// that changes while the layer plays. Negative: not set yet, the first block takes the target.
    pub applied: f32,
    /// Played range of the clip in frames, `in_frame..out_frame` (non-destructive).
    pub in_frame: usize,
    pub out_frame: usize,
    /// Fades inside the played range, in samples (0: none).
    pub fade_in: u32,
    pub fade_out: u32,
    pub curve: Curve,
    /// Which channels of the clip the layer plays, in this order (`None`: all, as they are).
    /// A polyphonic file can feed several outputs, one layer per group of channels.
    pub channels: Option<Vec<u8>>,
    /// Place the layer (mono or stereo) between the pairs of its output instead of on the
    /// channels one to one.
    pub pan: Option<crate::panner::Pan>,
    /// Gain envelope: `(frame in the played range, dB)`, in time order (empty: none).
    pub env: Vec<(u32, f32)>,
    /// The layer starts this many frames after the start of the cue (silence before it).
    pub start: usize,
    /// Stereo pan curve: `(frame in the played range, position -1 (left) to 1 (right))`.
    pub bal: Vec<(u32, f32)>,
    /// Routing matrix of this part of a layer: `(file channel, output channel, linear gain)`, only
    /// the audible cells. `Some` replaces `channels`, `pan` and `bal`: every cell adds the file
    /// channel to the output channel of `output` (`Some(vec![])`: silence).
    pub matrix: Option<Matrix>,
    /// Crossfade at the jump of a looping cue, in frames before the end of the layer (see
    /// `Cue::join_loop`; 0: none, the default).
    pub loop_fade: usize,
}

impl LayerSpec {
    /// Channels the layer delivers to its output.
    pub fn width(&self) -> usize {
        self.channels.as_ref().map_or(self.clip.channels, Vec::len)
    }

    /// The whole clip, unity gain.
    pub fn new(clip: Arc<Clip>, output: usize) -> Self {
        let out_frame = clip.frames;
        Self {
            clip,
            output,
            gain: 1.0,
            mute: false,
            applied: -1.0,
            in_frame: 0,
            out_frame,
            fade_in: 0,
            fade_out: 0,
            curve: Curve::Linear,
            channels: None,
            pan: None,
            env: Vec::new(),
            start: 0,
            bal: Vec::new(),
            matrix: None,
            loop_fade: 0,
        }
    }

    /// Length of the played range (without the start offset).
    pub fn len(&self) -> usize {
        self.out_frame.saturating_sub(self.in_frame)
    }

    /// Frames from the start of the cue to the end of the layer.
    pub fn end(&self) -> usize {
        self.start + self.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

/// A cue: all layers start together from one common position.
#[derive(Debug, Clone, Default)]
pub struct Cue {
    pub layers: Vec<LayerSpec>,
}

impl Cue {
    /// Every layer reads inside its clip: the played range and the chosen channels exist.
    /// The audio thread relies on this and never checks again.
    pub fn is_sound(&self) -> bool {
        self.layers.iter().all(|l| {
            l.in_frame <= l.out_frame
                && l.out_frame <= l.clip.frames
                && l.channels.as_ref().is_none_or(|c| {
                    !c.is_empty() && c.iter().all(|&i| usize::from(i) < l.clip.channels)
                })
        })
    }

    /// Prepare the cue for playing in a circle: every layer that sounds up to the end of the cue
    /// gets a 2 ms crossfade there when the jump would click. Called where the cue is built, never
    /// in the audio thread.
    pub fn join_loop(&mut self) {
        use crate::engine::{loop_join, shape_gain, LOOP_FADE};
        let end = self.len();
        for l in &mut self.layers {
            l.loop_fade = 0;
            let len = l.len();
            if len < 2 || l.end() != end {
                continue;
            }
            let clip = &l.clip;
            let value = |c: usize, i: usize| {
                clip.data[(l.in_frame + i) * clip.channels + c]
                    * shape_gain(l, len as i64, i as i64)
            };
            let fade = (0..clip.channels)
                .map(|c| {
                    if l.start == 0 {
                        loop_join(len, |i| value(c, i))
                    } else if value(c, len - 1).abs() > 2e-4 {
                        // the layer is silent after the jump (start delay): it only fades out
                        LOOP_FADE.min(len / 2)
                    } else {
                        0
                    }
                })
                .max()
                .unwrap_or(0);
            l.loop_fade = fade;
        }
    }

    /// Length in frames: the longest layer.
    pub fn len(&self) -> usize {
        self.layers.iter().map(LayerSpec::end).max().unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
