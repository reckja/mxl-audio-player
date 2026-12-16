//! Analysis of decoded audio for the editor: peak, integrated loudness (LUFS) and
//! the min/max envelope for the waveform. Written for this project from
//! ITU-R BS.1770-4 / EBU R 128 (K-weighting, 400 ms blocks, two gates).

use crate::model::Clip;

#[derive(Debug, Clone, PartialEq)]
pub struct Stats {
    /// Largest absolute sample value (linear).
    pub peak: f32,
    /// Integrated loudness in LUFS, `None` when the file is silent or shorter
    /// than one 400 ms block.
    pub lufs: Option<f64>,
}

/// One biquad stage, direct form I.
#[derive(Clone, Copy)]
struct Biquad {
    b: [f64; 3],
    a: [f64; 2],
    x: [f64; 2],
    y: [f64; 2],
}

impl Biquad {
    fn new(b: [f64; 3], a: [f64; 2]) -> Self {
        Self {
            b,
            a,
            x: [0.0; 2],
            y: [0.0; 2],
        }
    }

    fn run(&mut self, x: f64) -> f64 {
        let y = self.b[0] * x + self.b[1] * self.x[0] + self.b[2] * self.x[1]
            - self.a[0] * self.y[0]
            - self.a[1] * self.y[1];
        self.x = [x, self.x[0]];
        self.y = [y, self.y[0]];
        y
    }
}

/// K-weighting at 48 kHz: a high shelf, then a high pass (BS.1770-4, tables 1 and 2).
fn k_weighting() -> [Biquad; 2] {
    [
        Biquad::new(
            [1.53512485958697, -2.69169618940638, 1.19839281085285],
            [-1.69065929318241, 0.73248077421585],
        ),
        Biquad::new([1.0, -2.0, 1.0], [-1.99004745483398, 0.99007225036621]),
    ]
}

/// Channel weights of BS.1770: surround channels +1.5 dB, LFE not counted. Known
/// orders are mono, stereo, 5.1 (L R C LFE Ls Rs) and 7.1 (L R C LFE Ls Rs Lrs
/// Rrs); anything else counts every channel with weight 1.
fn weights(channels: usize) -> Vec<f64> {
    const SURROUND: f64 = 1.412_537_5; // 10^(1.5/20)
    match channels {
        6 => vec![1.0, 1.0, 1.0, 0.0, SURROUND, SURROUND],
        8 => vec![1.0, 1.0, 1.0, 0.0, SURROUND, SURROUND, SURROUND, SURROUND],
        n => vec![1.0; n],
    }
}

pub fn analyze(clip: &Clip) -> Stats {
    let peak = clip.data.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    Stats {
        peak,
        lufs: integrated_loudness(clip),
    }
}

fn integrated_loudness(clip: &Clip) -> Option<f64> {
    const BLOCK: usize = 19_200; // 400 ms
    const STEP: usize = 4_800; // 100 ms, 75 % overlap
    let ch = clip.channels;
    if clip.frames < BLOCK {
        return None;
    }
    let w = weights(ch);
    // Squared, K-weighted samples per channel.
    let mut squares: Vec<Vec<f64>> = Vec::with_capacity(ch);
    for c in 0..ch {
        let mut stages = k_weighting();
        squares.push(
            (0..clip.frames)
                .map(|i| {
                    let mut v = f64::from(clip.data[i * ch + c]);
                    for s in &mut stages {
                        v = s.run(v);
                    }
                    v * v
                })
                .collect(),
        );
    }
    // Prefix sums make every block a subtraction.
    let prefix: Vec<Vec<f64>> = squares
        .iter()
        .map(|sq| {
            let mut acc = 0.0;
            let mut p = Vec::with_capacity(sq.len() + 1);
            p.push(0.0);
            for v in sq {
                acc += v;
                p.push(acc);
            }
            p
        })
        .collect();
    let mut blocks: Vec<f64> = Vec::new();
    let mut start = 0;
    while start + BLOCK <= clip.frames {
        let z: f64 = (0..ch)
            .map(|c| w[c] * (prefix[c][start + BLOCK] - prefix[c][start]) / BLOCK as f64)
            .sum();
        blocks.push(z);
        start += STEP;
    }
    let lufs = |z: f64| -0.691 + 10.0 * z.log10();
    let above_abs: Vec<f64> = blocks
        .iter()
        .copied()
        .filter(|z| *z > 0.0 && lufs(*z) > -70.0)
        .collect();
    if above_abs.is_empty() {
        return None;
    }
    let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
    let relative = lufs(mean(&above_abs)) - 10.0;
    let kept: Vec<f64> = above_abs
        .into_iter()
        .filter(|z| lufs(*z) > relative)
        .collect();
    if kept.is_empty() {
        None
    } else {
        Some(lufs(mean(&kept)))
    }
}

/// Min and max per bucket over all channels for the frames `from..to`, for drawing.
pub fn envelope(clip: &Clip, from: usize, to: usize, buckets: usize) -> Vec<[f32; 2]> {
    envelope_of(clip, None, from, to, buckets)
}

/// Like [`envelope`], but only for one channel (`Some(index)`, 0-based; an index beyond the file gives a flat line).
pub fn envelope_of(
    clip: &Clip,
    channel: Option<usize>,
    from: usize,
    to: usize,
    buckets: usize,
) -> Vec<[f32; 2]> {
    let to = to.min(clip.frames);
    let from = from.min(to);
    let buckets = buckets.clamp(1, 20_000);
    let span = to - from;
    if span == 0 || channel.is_some_and(|c| c >= clip.channels) {
        return vec![[0.0, 0.0]; buckets];
    }
    let ch = clip.channels;
    (0..buckets)
        .map(|b| {
            let a = from + span * b / buckets;
            let z = (from + span * (b + 1) / buckets).max(a + 1).min(to);
            let mut lo = f32::MAX;
            let mut hi = f32::MIN;
            let mut take = |x: f32| {
                lo = lo.min(x);
                hi = hi.max(x);
            };
            match channel {
                None => clip.data[a * ch..z * ch].iter().for_each(|x| take(*x)),
                Some(c) => (a..z).for_each(|f| take(clip.data[f * ch + c])),
            }
            if lo > hi {
                [0.0, 0.0]
            } else {
                [lo, hi]
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, amp: f64, seconds: usize, channels: usize) -> Clip {
        let frames = 48_000 * seconds;
        let mut data = Vec::with_capacity(frames * channels);
        for i in 0..frames {
            let v = (amp * (2.0 * std::f64::consts::PI * freq * i as f64 / 48_000.0).sin()) as f32;
            for _ in 0..channels {
                data.push(v);
            }
        }
        Clip::new(channels, data).unwrap()
    }

    #[test]
    fn a_full_scale_997_hz_sine_is_minus_3_lufs_mono_and_zero_in_stereo() {
        // BS.1770 calibration: 0 dBFS, 997 Hz, one channel = -3.01 LKFS.
        let mono = analyze(&sine(997.0, 1.0, 5, 1));
        assert!((mono.lufs.unwrap() + 3.01).abs() < 0.1, "{:?}", mono.lufs);
        assert!((mono.peak - 1.0).abs() < 1e-3);
        let stereo = analyze(&sine(997.0, 1.0, 5, 2));
        assert!(stereo.lufs.unwrap().abs() < 0.1, "{:?}", stereo.lufs);
    }

    #[test]
    fn level_changes_move_loudness_by_the_same_amount() {
        let a = analyze(&sine(997.0, 0.5, 5, 2)).lufs.unwrap();
        let b = analyze(&sine(997.0, 0.25, 5, 2)).lufs.unwrap();
        assert!((a - b - 6.02).abs() < 0.05);
    }

    #[test]
    fn silence_and_short_files_have_no_loudness() {
        assert_eq!(
            analyze(&Clip::new(1, vec![0.0; 96_000]).unwrap()).lufs,
            None
        );
        assert_eq!(analyze(&sine(997.0, 1.0, 0, 1)).lufs, None);
        let short = Clip::new(1, vec![0.5; 10_000]).unwrap();
        assert_eq!(analyze(&short).lufs, None);
        assert_eq!(analyze(&short).peak, 0.5);
    }

    #[test]
    fn the_lfe_channel_does_not_count() {
        let mut data = vec![0.0f32; 48_000 * 3 * 6];
        for i in 0..48_000 * 3 {
            data[i * 6 + 3] =
                (0.9 * (2.0 * std::f64::consts::PI * 100.0 * i as f64 / 48_000.0).sin()) as f32;
        }
        assert_eq!(analyze(&Clip::new(6, data).unwrap()).lufs, None);
    }

    #[test]
    fn the_envelope_has_min_and_max_per_bucket_and_zooms() {
        let mut data = vec![0.0f32; 1000];
        data[250] = 0.8;
        data[750] = -0.6;
        let clip = Clip::new(1, data).unwrap();
        let env = envelope(&clip, 0, 1000, 4);
        assert_eq!(env.len(), 4);
        assert_eq!(env[1], [0.0, 0.8]);
        assert_eq!(env[3], [-0.6, 0.0]);
        let zoom = envelope(&clip, 240, 260, 20);
        assert_eq!(zoom.iter().filter(|b| b[1] > 0.7).count(), 1);
        assert_eq!(envelope(&clip, 5000, 6000, 3), vec![[0.0, 0.0]; 3]);
    }

    #[test]
    fn envelope_of_one_channel() {
        // Channel 0 is silent, channel 1 is full scale.
        let frames = 4800;
        let mut data = Vec::new();
        for _ in 0..frames {
            data.push(0.0);
            data.push(0.5);
        }
        let clip = Clip {
            channels: 2,
            frames,
            data,
        };
        assert_eq!(
            envelope_of(&clip, Some(0), 0, frames, 4),
            vec![[0.0, 0.0]; 4]
        );
        assert_eq!(
            envelope_of(&clip, Some(1), 0, frames, 4),
            vec![[0.5, 0.5]; 4]
        );
        assert_eq!(
            envelope_of(&clip, Some(5), 0, frames, 4),
            vec![[0.0, 0.0]; 4]
        );
        assert_eq!(envelope_of(&clip, None, 0, frames, 4), vec![[0.0, 0.5]; 4]);
    }
}
