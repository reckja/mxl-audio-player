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

    /// Decode a WAV file (16, 24 or 32 bit integer, or float). Only 48 kHz for now:
    /// other rates are rejected until the resampler of the preload step exists.
    pub fn from_wav(path: &Path) -> Result<Self, String> {
        let mut reader = hound::WavReader::open(path).map_err(|e| e.to_string())?;
        let spec = reader.spec();
        if spec.sample_rate != 48_000 {
            return Err(format!(
                "sample rate {} Hz not supported yet (48000 only)",
                spec.sample_rate
            ));
        }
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
        Self::new(usize::from(spec.channels), data)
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

/// One layer of a cue: a clip routed to one output slot of the player.
#[derive(Debug, Clone)]
pub struct LayerSpec {
    pub clip: Arc<Clip>,
    /// Output slot in the engine (see `Command::SetOutput`).
    pub output: usize,
    pub gain: f32,
    pub mute: bool,
    /// Played range of the clip in frames, `in_frame..out_frame` (non-destructive).
    pub in_frame: usize,
    pub out_frame: usize,
    /// Fades inside the played range, in samples (0: none).
    pub fade_in: u32,
    pub fade_out: u32,
    pub curve: Curve,
}

impl LayerSpec {
    /// The whole clip, unity gain.
    pub fn new(clip: Arc<Clip>, output: usize) -> Self {
        let out_frame = clip.frames;
        Self {
            clip,
            output,
            gain: 1.0,
            mute: false,
            in_frame: 0,
            out_frame,
            fade_in: 0,
            fade_out: 0,
            curve: Curve::Linear,
        }
    }

    pub fn len(&self) -> usize {
        self.out_frame.saturating_sub(self.in_frame)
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
    /// Length in frames: the longest layer.
    pub fn len(&self) -> usize {
        self.layers.iter().map(LayerSpec::len).max().unwrap_or(0)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
