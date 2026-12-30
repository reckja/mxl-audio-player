//! A simple tempo and beat-phase estimate for the beat grid of the waveform editor. Written for this
//! project: the loudness of short blocks, its rises (onsets), the autocorrelation of the onsets for the
//! tempo and a comb over the onsets for the place of the first beat.
//!
//! It is an estimate for steady recorded music (a drum machine, a clicktrack, a produced song) and says
//! nothing reliable about live music, rubato or very sparse material. The editor lets the user correct it.

use crate::model::Clip;

/// Frames per analysis block (2.67 ms at 48 kHz).
const HOP: usize = 128;
/// At most this much of the file (from its start) is analysed.
const MAX_FRAMES: usize = 150 * 48_000;
/// Tempo range searched.
const MIN_BPM: f64 = 60.0;
const MAX_BPM: f64 = 200.0;

#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    pub bpm: f64,
    /// 1.0 for the best candidate, lower for the others.
    pub score: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Estimate {
    /// Best first (at most three, at least 3 % apart).
    pub candidates: Vec<Candidate>,
    /// Frame of a beat near the start of the file, for the best candidate (`0` to one beat).
    pub first_beat: u64,
}

/// The rises of the loudness per block (the onset strength), mono mix of all channels, of audio
/// that comes in pieces.
pub struct Onsets {
    channels: usize,
    amp: Vec<f64>,
    energy: f64,
    frames: usize,
}

impl Onsets {
    pub fn new(channels: usize) -> Self {
        Self {
            channels: channels.max(1),
            amp: Vec::new(),
            energy: 0.0,
            frames: 0,
        }
    }

    /// Whole interleaved frames; `false` when enough of the file was heard.
    pub fn feed(&mut self, data: &[f32]) -> bool {
        for frame in data.chunks_exact(self.channels) {
            if self.amp.len() >= MAX_FRAMES / HOP {
                return false;
            }
            let m = frame.iter().map(|x| f64::from(*x)).sum::<f64>() / self.channels as f64;
            self.energy += m * m;
            self.frames += 1;
            if self.frames == HOP {
                self.amp.push((self.energy / HOP as f64).sqrt());
                self.energy = 0.0;
                self.frames = 0;
            }
        }
        true
    }

    fn rises(self) -> Vec<f64> {
        let next = self.amp.windows(2).map(|w| (w[1] - w[0]).max(0.0));
        // the first block has nothing before it
        let first = self.amp.first().map(|_| 0.0);
        first.into_iter().chain(next).collect()
    }
}

/// Estimate the tempo of a clip in memory (see [`estimate_onsets`]).
pub fn estimate(clip: &Clip) -> Option<Estimate> {
    let mut o = Onsets::new(clip.channels);
    o.feed(&clip.data);
    estimate_onsets(o)
}

/// Estimate the tempo and the place of a beat; `None` when the file is too short or has no onsets.
pub fn estimate_onsets(onsets: Onsets) -> Option<Estimate> {
    let o = onsets.rises();
    let n = o.len();
    let lag_of = |bpm: f64| 60.0 * 48_000.0 / (bpm * HOP as f64);
    let (lmin, lmax) = (
        lag_of(MAX_BPM).floor() as usize,
        lag_of(MIN_BPM).ceil() as usize,
    );
    // at least eight beats of the slowest tempo
    if n < lmax * 8 {
        return None;
    }
    let mean = o.iter().sum::<f64>() / n as f64;
    if o.iter().all(|v| *v < 1e-6) {
        return None;
    }
    // a little smoothing, so that a beat between two blocks counts for both (periods are rarely whole blocks)
    let sm: Vec<f64> = (0..n)
        .map(|i| {
            let mut s = 0.0;
            for (k, w) in [1.0, 2.0, 3.0, 2.0, 1.0].iter().enumerate() {
                let j = (i + k).saturating_sub(2).min(n - 1);
                s += w * o[j];
            }
            s / 9.0
        })
        .collect();
    let z: Vec<f64> = sm.iter().map(|v| v - mean).collect();
    let mut r = vec![0.0; lmax + 2];
    for (lag, slot) in r
        .iter_mut()
        .enumerate()
        .take(lmax + 2)
        .skip(lmin.saturating_sub(1))
    {
        let mut s = 0.0;
        for i in 0..n - lag {
            s += z[i] * z[i + lag];
        }
        *slot = s / (n - lag) as f64;
    }
    // a mild preference for tempi near 120 bpm
    let weighted = |lag: usize| -> f64 {
        let bpm = 60.0 * 48_000.0 / (lag as f64 * HOP as f64);
        r[lag] * (-0.5 * (bpm / 120.0).log2().powi(2)).exp()
    };
    let mut peaks: Vec<(usize, f64)> = (lmin.max(1)..=lmax)
        .filter(|&l| r[l] > r[l - 1] && r[l] >= r[l + 1] && r[l] > 0.0)
        .map(|l| (l, weighted(l)))
        .collect();
    peaks.sort_by(|a, b| b.1.total_cmp(&a.1));
    let best = peaks.first()?.1;
    if best <= 0.0 {
        return None;
    }
    let mut candidates: Vec<Candidate> = Vec::new();
    for (l, w) in peaks {
        // parabolic interpolation of the peak
        let (a, b, c) = (r[l - 1], r[l], r[l + 1]);
        let d = a - 2.0 * b + c;
        let lag = l as f64
            + if d.abs() > 1e-12 {
                0.5 * (a - c) / d
            } else {
                0.0
            };
        let bpm = ((60.0 * 48_000.0 / (lag * HOP as f64)) * 10.0).round() / 10.0;
        if candidates.iter().any(|k| (k.bpm / bpm - 1.0).abs() < 0.03) {
            continue;
        }
        candidates.push(Candidate {
            bpm,
            score: w / best,
        });
        if candidates.len() == 3 {
            break;
        }
    }
    let period = 60.0 * 48_000.0 / candidates[0].bpm / HOP as f64; // in blocks
    let steps = period.ceil() as usize;
    let mut best_phase = (0usize, -1.0f64);
    for ph in 0..steps {
        let mut s = 0.0;
        let mut k = 0usize;
        loop {
            let at = (ph as f64 + k as f64 * period).round() as usize;
            if at >= n {
                break;
            }
            s += o[at];
            k += 1;
        }
        // the same number of beats for every phase is not needed: the comb is normalised
        s /= k.max(1) as f64;
        if s > best_phase.1 {
            best_phase = (ph, s);
        }
    }
    Some(Estimate {
        candidates,
        first_beat: (best_phase.0 * HOP) as u64,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A click track: a short burst every beat, the first one at `offset` frames.
    fn clicks(bpm: f64, offset: usize, seconds: usize) -> Clip {
        let frames = seconds * 48_000;
        let mut data = vec![0.0f32; frames];
        let period = 60.0 * 48_000.0 / bpm;
        let mut k = 0;
        loop {
            let at = offset + (k as f64 * period).round() as usize;
            if at + 240 >= frames {
                break;
            }
            for i in 0..240 {
                // a decaying burst
                let v = if i % 2 == 0 { 1.0 } else { -1.0 };
                data[at + i] = v * (1.0 - i as f32 / 240.0);
            }
            k += 1;
        }
        Clip::new(1, data).unwrap()
    }

    #[test]
    fn a_click_track_gives_its_tempo_and_beat_place() {
        for (bpm, off) in [(120.0, 7000usize), (100.0, 1000), (140.0, 20_000)] {
            let e = estimate(&clicks(bpm, off, 40)).unwrap();
            assert!(
                (e.candidates[0].bpm - bpm).abs() <= 1.0,
                "{bpm}: {:?}",
                e.candidates
            );
            let period = (60.0 * 48_000.0 / bpm) as i64;
            let d = (e.first_beat as i64 - off as i64).rem_euclid(period);
            let d = d.min(period - d);
            assert!(
                d <= 300,
                "{bpm}: first beat {} vs {off} (period {period})",
                e.first_beat
            );
            assert!(e.first_beat < period as u64 + 128);
        }
    }

    #[test]
    fn silence_and_short_files_give_nothing() {
        assert!(estimate(&Clip::new(2, vec![0.0; 2 * 48_000 * 30]).unwrap()).is_none());
        assert!(estimate(&clicks(120.0, 0, 2)).is_none());
    }

    #[test]
    fn candidates_are_distinct_and_best_first() {
        let e = estimate(&clicks(120.0, 0, 40)).unwrap();
        assert!(!e.candidates.is_empty() && e.candidates.len() <= 3);
        assert!((e.candidates[0].score - 1.0).abs() < 1e-9);
        for w in e.candidates.windows(2) {
            assert!(w[0].score >= w[1].score);
            assert!((w[0].bpm / w[1].bpm - 1.0).abs() >= 0.03);
        }
    }
}
