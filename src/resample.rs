//! Sample rate conversion to 48 kHz, done once when a file is loaded.
//!
//! A windowed-sinc (Kaiser) polyphase resampler, written for this project. The
//! rates in practice (44.1, 32, 22.05, 96, 88.2 kHz ...) all give small
//! integer ratios, so one filter per output phase is computed once and the
//! conversion is a plain sum of products.

pub const TARGET: u32 = 48_000;
/// Zero crossings of the sinc on each side (more: sharper, slower).
const ZEROS: usize = 32;
const KAISER_BETA: f64 = 9.0;

fn gcd(a: u64, b: u64) -> u64 {
    if b == 0 {
        a
    } else {
        gcd(b, a % b)
    }
}

/// Zeroth-order modified Bessel function of the first kind.
fn bessel_i0(x: f64) -> f64 {
    let mut sum = 1.0;
    let mut term = 1.0;
    let q = x * x / 4.0;
    for k in 1..60 {
        term *= q / (k as f64 * k as f64);
        sum += term;
        if term < 1e-14 * sum {
            break;
        }
    }
    sum
}

fn sinc(x: f64) -> f64 {
    if x.abs() < 1e-12 {
        1.0
    } else {
        (std::f64::consts::PI * x).sin() / (std::f64::consts::PI * x)
    }
}

/// Frames after conversion from `from` Hz (rounded, the same for the library listing and the clip).
pub fn out_frames(frames: u64, from: u32) -> u64 {
    if from == TARGET {
        return frames;
    }
    (frames * u64::from(TARGET) + u64::from(from) / 2) / u64::from(from)
}

/// The filter bank for one input rate (one filter per output phase, computed once).
pub struct Plan {
    down: usize,
    up: usize,
    half: isize,
    filters: Vec<Vec<f32>>,
}

impl Plan {
    /// `None` when no conversion is needed (already 48 kHz) or the rate is nonsense.
    pub fn new(from: u32) -> Option<Self> {
        if from == TARGET || from == 0 {
            return None;
        }
        let g = gcd(u64::from(from), u64::from(TARGET));
        let (down, up) = (
            (u64::from(from) / g) as usize,
            (u64::from(TARGET) / g) as usize,
        );
        // an output frame k sits at the input position k * down / up
        // low-pass at the lower of the two Nyquist frequencies
        let cutoff = if up >= down {
            1.0
        } else {
            up as f64 / down as f64
        };
        let half = (ZEROS as f64 / cutoff).ceil() as isize; // taps each side
        let taps = (2 * half) as usize;
        let norm = bessel_i0(KAISER_BETA);
        // filters[phase][tap]
        let filters: Vec<Vec<f32>> = (0..up)
            .map(|phase| {
                let frac = phase as f64 / up as f64; // position between input samples
                let mut f: Vec<f64> = (0..taps as isize)
                    .map(|t| {
                        let x = (t - half + 1) as f64 - frac; // distance from the output position
                        let w = x / half as f64;
                        let win = if w.abs() >= 1.0 {
                            0.0
                        } else {
                            bessel_i0(KAISER_BETA * (1.0 - w * w).sqrt()) / norm
                        };
                        cutoff * sinc(cutoff * x) * win
                    })
                    .collect();
                let sum: f64 = f.iter().sum();
                f.iter_mut().for_each(|v| *v /= sum); // unity gain at DC for every phase
                f.into_iter().map(|v| v as f32).collect()
            })
            .collect();
        Some(Self {
            down,
            up,
            half,
            filters,
        })
    }

    /// Output frames `k0..k1` of the conversion of `data` (interleaved, `channels` wide).
    fn run(&self, data: &[f32], channels: usize, k0: usize, k1: usize) -> Vec<f32> {
        let frames = data.len() / channels;
        let mut out = vec![0.0f32; (k1 - k0) * channels];
        for k in k0..k1 {
            let pos = k * self.down;
            let base = (pos / self.up) as isize; // input sample at or before the output position
            let filter = &self.filters[pos % self.up];
            let first = base - self.half + 1;
            for c in 0..channels {
                let mut acc = 0.0f32;
                for (t, w) in filter.iter().enumerate() {
                    let i = first + t as isize;
                    if i >= 0 && (i as usize) < frames {
                        acc += w * data[i as usize * channels + c];
                    }
                }
                out[(k - k0) * channels + c] = acc;
            }
        }
        out
    }
}

/// Convert interleaved `data` from `from` Hz to 48 kHz. The result has exactly
/// `out_frames` frames.
pub fn to_48k(data: &[f32], channels: usize, from: u32) -> Vec<f32> {
    let Some(plan) = Plan::new(from) else {
        return data.to_vec();
    };
    if data.is_empty() || channels == 0 {
        return data.to_vec();
    }
    let n_out = out_frames((data.len() / channels) as u64, from) as usize;
    plan.run(data, channels, 0, n_out)
}

/// The same conversion for a stream that never ends: input comes in pieces, output goes
/// out in blocks of about 100 ms, delayed by one block (the filter needs the samples after
/// the ones it converts). The blocks are multiples of the rate ratio, so the filter phases
/// line up from block to block and the result equals the conversion of the whole signal.
pub struct StreamResampler {
    plan: Plan,
    channels: usize,
    /// Frames per block (a multiple of `down`) and of context kept before it.
    block: usize,
    ctx: usize,
    /// Interleaved: `ctx` frames before the block, then what has arrived since.
    buf: Vec<f32>,
}

impl StreamResampler {
    /// A converter that passes 48 kHz input through unchanged.
    pub fn passthrough(channels: usize) -> Self {
        Self {
            plan: Plan {
                down: 1,
                up: 1,
                half: 0,
                filters: Vec::new(),
            },
            channels,
            block: 0,
            ctx: 0,
            buf: Vec::new(),
        }
    }

    /// `None` for 48 kHz (nothing to do).
    pub fn new(from: u32, channels: usize) -> Option<Self> {
        let plan = Plan::new(from)?;
        let ctx = plan.half as usize;
        let ctx = ctx.div_ceil(plan.down) * plan.down;
        let block = (4800usize).div_ceil(plan.down) * plan.down;
        Some(Self {
            buf: vec![0.0; ctx * channels],
            plan,
            channels,
            block,
            ctx,
        })
    }

    /// Feed interleaved input; the converted frames that are ready are appended to `out`.
    pub fn push(&mut self, input: &[f32], out: &mut Vec<f32>) {
        if self.block == 0 {
            out.extend_from_slice(input);
            return;
        }
        self.buf.extend_from_slice(input);
        let ch = self.channels;
        // context + block + lookahead (as much as the context)
        while self.buf.len() / ch >= self.ctx + self.block + self.ctx {
            let k0 = self.ctx * self.plan.up / self.plan.down;
            let k1 = (self.ctx + self.block) * self.plan.up / self.plan.down;
            out.extend(self.plan.run(&self.buf, ch, k0, k1));
            self.buf.drain(..self.block * ch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_stream_converts_like_the_whole_signal() {
        for from in [44_100u32, 32_000, 96_000, 22_050] {
            let n = from as usize * 2;
            let sig: Vec<f32> = (0..n * 2)
                .map(|i| {
                    let t = (i / 2) as f64 / f64::from(from);
                    let f = if i % 2 == 0 { 1000.0 } else { 3000.0 };
                    (0.5 * (2.0 * std::f64::consts::PI * f * t).sin()) as f32
                })
                .collect();
            let whole = to_48k(&sig, 2, from);
            let mut sr = StreamResampler::new(from, 2).unwrap();
            let mut got = Vec::new();
            // odd piece sizes: the result must not depend on how the input is cut
            for piece in sig.chunks(2 * 1237) {
                sr.push(piece, &mut got);
            }
            assert!(
                got.len() > whole.len() / 2,
                "{from}: {} of {}",
                got.len(),
                whole.len()
            );
            // skip the first block (the stream starts with silence as context)
            let skip = 2 * 4800;
            let worst = got[skip..]
                .iter()
                .zip(&whole[skip..])
                .map(|(a, b)| (a - b).abs())
                .fold(0.0f32, f32::max);
            assert!(worst < 1e-4, "{from}: worst difference {worst}");
        }
        assert!(StreamResampler::new(48_000, 2).is_none());
    }

    fn sine(freq: f64, rate: u32, frames: usize, channels: usize) -> Vec<f32> {
        (0..frames * channels)
            .map(|i| {
                (2.0 * std::f64::consts::PI * freq * (i / channels) as f64 / f64::from(rate)).sin()
                    as f32
                    * 0.5
            })
            .collect()
    }

    /// Error of the converted sine against the ideal one, away from the edges.
    fn error(freq: f64, from: u32) -> f64 {
        let frames = from as usize / 2;
        let out = to_48k(&sine(freq, from, frames, 1), 1, from);
        let ideal = sine(freq, TARGET, out.len(), 1);
        let (a, b) = (2_000, out.len() - 2_000);
        let e: f64 = (a..b)
            .map(|i| f64::from(out[i] - ideal[i]).powi(2))
            .sum::<f64>()
            / (b - a) as f64;
        10.0 * (e / 0.125).log10() // dB relative to the signal power
    }

    #[test]
    fn lengths_are_exact() {
        assert_eq!(out_frames(44_100, 44_100), 48_000);
        assert_eq!(out_frames(1, 44_100), 1);
        assert_eq!(to_48k(&vec![0.0; 44_100 * 2], 2, 44_100).len(), 48_000 * 2);
        assert_eq!(to_48k(&vec![0.0; 96_000], 1, 96_000).len(), 48_000);
        assert_eq!(to_48k(&[1.0, 2.0], 1, 48_000), vec![1.0, 2.0]);
    }

    #[test]
    fn a_sine_keeps_its_shape_up_and_down() {
        for (f, rate) in [
            (1_000.0, 44_100),
            (5_000.0, 32_000),
            (10_000.0, 96_000),
            (440.0, 22_050),
            (3_000.0, 88_200),
        ] {
            let e = error(f, rate);
            assert!(e < -80.0, "{f} Hz at {rate}: error {e:.1} dB");
        }
    }

    #[test]
    fn dc_and_channels_stay_separate() {
        let mut d = Vec::new();
        for _ in 0..4_410 {
            d.extend([0.25f32, -0.5]);
        }
        let out = to_48k(&d, 2, 44_100);
        let mid = (out.len() / 2) & !1;
        assert!((out[mid] - 0.25).abs() < 1e-3 && (out[mid + 1] + 0.5).abs() < 1e-3);
    }

    #[test]
    fn content_above_the_new_nyquist_is_removed_when_downsampling() {
        // 30 kHz at 96 kHz must not alias into the 48 kHz result
        let out = to_48k(&sine(30_000.0, 96_000, 48_000, 1), 1, 96_000);
        let rms = (out[2_000..out.len() - 2_000]
            .iter()
            .map(|v| f64::from(*v).powi(2))
            .sum::<f64>()
            / (out.len() - 4_000) as f64)
            .sqrt();
        assert!(rms < 1e-3, "alias rms {rms}");
    }
}
