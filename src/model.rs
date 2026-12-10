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

/// Position of a layer between the pairs of an output, front to back, constant power.
///
/// `pairs` are the output channels of each pair from the front to the back (for 5.1: front L R,
/// surround Ls Rs). A position of 0 is the first pair, 1 the last, in between the sound is shared
/// between two neighbouring pairs with cos/sin gains, so the power stays the same. The position
/// moves linearly between `keys` (frame in the played range, position), before the first and after
/// the last it stays.
#[derive(Debug, Clone, PartialEq)]
pub struct Pan {
    pub pairs: Vec<[u8; 2]>,
    pub keys: Vec<(u32, f32)>,
}

impl Pan {
    /// Position 0..=1 at `frame` of the played range.
    pub fn position(&self, frame: u32) -> f32 {
        let k = &self.keys;
        match k.iter().position(|(f, _)| *f > frame) {
            None => k.last().map_or(0.0, |x| x.1),
            Some(0) => k[0].1,
            Some(i) => {
                let (f0, p0) = k[i - 1];
                let (f1, p1) = k[i];
                p0 + (p1 - p0) * (frame - f0) as f32 / (f1 - f0).max(1) as f32
            }
        }
    }

    /// The two pairs a position falls between and their gains: `(pair, gain, pair, gain)`.
    pub fn weights(&self, pos: f32) -> (usize, f32, usize, f32) {
        let last = self.pairs.len() - 1;
        let x = pos.clamp(0.0, 1.0) * last as f32;
        let i = (x.floor() as usize).min(last);
        let f = x - i as f32;
        let (s, c) = (f * std::f32::consts::FRAC_PI_2).sin_cos();
        (i, c, (i + 1).min(last), if i == last { 0.0 } else { s })
    }
}

/// The pairs of an output with `channels` channels along the front to back axis, if it has them
/// (SMPTE order: 4 quad, 6 for 5.1, 8 for 7.1, 12 for 7.1.4 without the height channels).
pub fn pan_pairs(channels: usize) -> Option<Vec<[u8; 2]>> {
    match channels {
        4 => Some(vec![[0, 1], [2, 3]]),
        6 => Some(vec![[0, 1], [4, 5]]),
        8 | 12 => Some(vec![[0, 1], [4, 5], [6, 7]]),
        _ => None,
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
    /// Which channels of the clip the layer plays, in this order (`None`: all, as they are).
    /// A polyphonic file can feed several outputs, one layer per group of channels.
    pub channels: Option<Vec<u8>>,
    /// Place the layer (mono or stereo) between the pairs of its output instead of on the
    /// channels one to one.
    pub pan: Option<Pan>,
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
            in_frame: 0,
            out_frame,
            fade_in: 0,
            fade_out: 0,
            curve: Curve::Linear,
            channels: None,
            pan: None,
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

#[cfg(test)]
mod tests {
    use super::*;

    fn pan(keys: &[(u32, f32)]) -> Pan {
        Pan {
            pairs: vec![[0, 1], [4, 5], [6, 7]],
            keys: keys.to_vec(),
        }
    }

    #[test]
    fn the_position_follows_the_keys_and_holds_at_the_ends() {
        let p = pan(&[(100, 0.0), (200, 1.0)]);
        assert_eq!(p.position(0), 0.0);
        assert_eq!(p.position(150), 0.5);
        assert_eq!(p.position(200), 1.0);
        assert_eq!(p.position(9999), 1.0);
        assert_eq!(pan(&[(0, 0.25)]).position(5), 0.25);
    }

    #[test]
    fn the_power_stays_constant_over_the_whole_way() {
        let p = pan(&[(0, 0.0)]);
        for n in 0..=100 {
            let (_, a, _, b) = p.weights(n as f32 / 100.0);
            assert!((a * a + b * b - 1.0).abs() < 1e-5, "at {n}");
        }
        assert_eq!(p.weights(0.0).0, 0);
        let (i, a, j, b) = p.weights(1.0);
        assert_eq!((i, j), (2, 2));
        assert!((a - 1.0).abs() < 1e-6 && b == 0.0);
        let (i, _, j, _) = p.weights(0.5);
        assert_eq!((i, j), (1, 2));
    }

    #[test]
    fn only_outputs_with_a_front_and_a_back_can_pan() {
        assert!(pan_pairs(2).is_none() && pan_pairs(1).is_none() && pan_pairs(5).is_none());
        assert_eq!(pan_pairs(6).unwrap(), vec![[0, 1], [4, 5]]);
    }
}
