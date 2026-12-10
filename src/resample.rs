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

/// Convert interleaved `data` from `from` Hz to 48 kHz. The result has exactly
/// `out_frames` frames.
pub fn to_48k(data: &[f32], channels: usize, from: u32) -> Vec<f32> {
    if from == TARGET || data.is_empty() || channels == 0 || from == 0 {
        return data.to_vec();
    }
    let frames = data.len() / channels;
    let n_out = out_frames(frames as u64, from) as usize;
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
    let mut out = vec![0.0f32; n_out * channels];
    for k in 0..n_out {
        let pos = k * down;
        let base = (pos / up) as isize; // input sample at or before the output position
        let filter = &filters[pos % up];
        let first = base - half + 1;
        for c in 0..channels {
            let mut acc = 0.0f32;
            for (t, w) in filter.iter().enumerate() {
                let i = first + t as isize;
                if i >= 0 && (i as usize) < frames {
                    acc += w * data[i as usize * channels + c];
                }
            }
            out[k * channels + c] = acc;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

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
