//! Analysis of decoded audio for the editor: peak, integrated loudness (LUFS) and
//! the min/max envelope for the waveform. Written for this project from
//! ITU-R BS.1770-4 / EBU R 128 (K-weighting, 400 ms blocks, two gates).

use crate::model::Clip;

#[derive(Debug, Clone, Copy, PartialEq)]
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
    let mut m = Meter::new(clip.channels);
    m.feed(&clip.data);
    m.finish()
}

/// Peak and loudness of audio that comes in pieces. It keeps one number per 100 ms, never a value
/// per sample: a long file with many channels would otherwise need several times its own size in
/// memory, and the container would be killed.
pub struct Meter {
    channels: usize,
    weights: Vec<f64>,
    filters: Vec<[Biquad; 2]>,
    peak: f32,
    /// Weighted energy of all channels per finished step.
    steps: Vec<f64>,
    energy: f64,
    frames_in_step: usize,
}

/// 100 ms: blocks of 400 ms overlap by 75 %.
const STEP: usize = 4_800;
const STEPS_PER_BLOCK: usize = 4;

impl Meter {
    pub fn new(channels: usize) -> Self {
        Self {
            channels,
            weights: weights(channels),
            filters: vec![k_weighting(); channels],
            peak: 0.0,
            steps: Vec::new(),
            energy: 0.0,
            frames_in_step: 0,
        }
    }

    /// Whole interleaved frames at 48 kHz.
    pub fn feed(&mut self, data: &[f32]) {
        for frame in data.chunks_exact(self.channels) {
            for ((x, stages), weight) in frame.iter().zip(&mut self.filters).zip(&self.weights) {
                self.peak = self.peak.max(x.abs());
                let mut v = f64::from(*x);
                for s in stages {
                    v = s.run(v);
                }
                self.energy += weight * v * v;
            }
            self.frames_in_step += 1;
            if self.frames_in_step == STEP {
                self.steps.push(self.energy);
                self.energy = 0.0;
                self.frames_in_step = 0;
            }
        }
    }

    pub fn finish(self) -> Stats {
        Stats {
            peak: self.peak,
            lufs: integrated_loudness(&self.steps),
        }
    }
}

fn integrated_loudness(steps: &[f64]) -> Option<f64> {
    let blocks: Vec<f64> = steps
        .windows(STEPS_PER_BLOCK)
        .map(|b| b.iter().sum::<f64>() / (STEPS_PER_BLOCK * STEP) as f64)
        .collect();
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

/// The envelope of audio that comes in pieces (a file that is not in memory): the same result as
/// [`envelope_of`] for the whole clip.
pub struct EnvelopeStream {
    channels: usize,
    channel: Option<usize>,
    from: usize,
    to: usize,
    buckets: usize,
    /// Frames seen so far.
    at: usize,
    out: Vec<[f32; 2]>,
    current: [f32; 2],
    /// Fewer frames than buckets: the few frames are kept, buckets share them.
    short: Option<Vec<f32>>,
}

const EMPTY: [f32; 2] = [f32::MAX, f32::MIN];

impl EnvelopeStream {
    /// `frames`: length of the file at 48 kHz.
    pub fn new(
        channels: usize,
        channel: Option<usize>,
        frames: usize,
        from: usize,
        to: usize,
        buckets: usize,
    ) -> Self {
        let to = to.min(frames);
        let from = from.min(to);
        let buckets = buckets.clamp(1, 20_000);
        Self {
            channels,
            channel,
            from,
            to,
            buckets,
            at: 0,
            out: Vec::with_capacity(buckets),
            current: EMPTY,
            short: (to - from < buckets).then(Vec::new),
        }
    }

    pub fn feed(&mut self, data: &[f32]) {
        let frames = data.len() / self.channels;
        let start = self.at;
        self.at += frames;
        let a = self.from.clamp(start, start + frames);
        let z = self.to.clamp(start, start + frames);
        if a >= z {
            return;
        }
        let part = &data[(a - start) * self.channels..(z - start) * self.channels];
        if let Some(s) = &mut self.short {
            s.extend_from_slice(part);
            return;
        }
        let span = self.to - self.from;
        for (i, frame) in part.chunks_exact(self.channels).enumerate() {
            let one = self
                .channel
                .map(|c| frame.get(c).map_or(&[] as &[f32], std::slice::from_ref));
            for x in one.unwrap_or(frame) {
                self.current = [self.current[0].min(*x), self.current[1].max(*x)];
            }
            // the last frame of the bucket
            if a + i + 1 == self.from + span * (self.out.len() + 1) / self.buckets {
                self.close();
            }
        }
    }

    fn close(&mut self) {
        let c = std::mem::replace(&mut self.current, EMPTY);
        self.out.push(if c[0] > c[1] { [0.0, 0.0] } else { c });
    }

    /// Nothing after this point of the file matters.
    pub fn done(&self) -> bool {
        self.at >= self.to
    }

    pub fn finish(mut self) -> Vec<[f32; 2]> {
        if let Some(data) = self.short {
            let frames = data.len() / self.channels;
            let clip = Clip {
                channels: self.channels,
                frames,
                data,
            };
            return envelope_of(&clip, self.channel, 0, frames, self.buckets);
        }
        // the file was shorter than it said
        self.out.resize(self.buckets, [0.0, 0.0]);
        self.out
    }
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
    fn an_eight_channel_file_counts_its_surrounds_louder_and_no_lfe() {
        // the same sine on all channels of a 7.1 file: L R C + 4 surrounds at +1.5 dB, no LFE
        let one = analyze(&sine(997.0, 0.1, 5, 1)).lufs.unwrap();
        let eight = analyze(&sine(997.0, 0.1, 5, 8)).lufs.unwrap();
        let want = 10.0 * (3.0 + 4.0 * 10f64.powf(0.15)).log10();
        assert!((eight - one - want).abs() < 0.01, "{eight} {one} {want}");
    }

    /// The loudness as it was computed before: every filtered and squared sample and its prefix sums in
    /// memory (16 bytes per sample). Simple, so it is the reference for the one-pass meter.
    fn loudness_of_everything_at_once(clip: &Clip) -> Option<f64> {
        const BLOCK: usize = 19_200;
        let ch = clip.channels;
        if clip.frames < BLOCK {
            return None;
        }
        let w = weights(ch);
        let prefix: Vec<Vec<f64>> = (0..ch)
            .map(|c| {
                let mut stages = k_weighting();
                let mut acc = 0.0;
                let mut p = vec![0.0];
                for i in 0..clip.frames {
                    let mut v = f64::from(clip.data[i * ch + c]);
                    for s in &mut stages {
                        v = s.run(v);
                    }
                    acc += v * v;
                    p.push(acc);
                }
                p
            })
            .collect();
        let blocks: Vec<f64> = (0..=clip.frames - BLOCK)
            .step_by(4_800)
            .map(|a| {
                (0..ch)
                    .map(|c| w[c] * (prefix[c][a + BLOCK] - prefix[c][a]) / BLOCK as f64)
                    .sum()
            })
            .collect();
        let lufs = |z: f64| -0.691 + 10.0 * z.log10();
        let mean = |v: &[f64]| v.iter().sum::<f64>() / v.len() as f64;
        let loud: Vec<f64> = blocks.into_iter().filter(|z| lufs(*z) > -70.0).collect();
        if loud.is_empty() {
            return None;
        }
        let gate = lufs(mean(&loud)) - 10.0;
        let kept: Vec<f64> = loud.into_iter().filter(|z| lufs(*z) > gate).collect();
        (!kept.is_empty()).then(|| lufs(mean(&kept)))
    }

    #[test]
    fn the_one_pass_loudness_equals_the_old_one() {
        let noise = |seed: u32, amp: f32, frames: usize, ch: usize| -> Vec<f32> {
            let mut x = seed;
            (0..frames * ch)
                .map(|_| {
                    x ^= x << 13;
                    x ^= x >> 17;
                    x ^= x << 5;
                    amp * (x as f32 / u32::MAX as f32 * 2.0 - 1.0)
                })
                .collect()
        };
        for ch in [1, 2, 6, 8, 12] {
            // quiet and loud parts: both gates have something to throw away
            let mut parts = noise(1, 0.3, 100_000, ch);
            parts.extend(vec![0.0; 60_000 * ch]);
            parts.extend(noise(2, 0.01, 70_001, ch));
            parts.extend(noise(3, 0.0001, 50_000, ch));
            parts.extend(noise(4, 0.6, 33_333, ch));
            for (name, clip) in [
                ("sine", sine(440.0, 0.4, 3, ch)),
                ("noise", Clip::new(ch, noise(9, 0.5, 123_457, ch)).unwrap()),
                ("parts", Clip::new(ch, parts).unwrap()),
                ("silence", Clip::new(ch, vec![0.0; 48_000 * ch]).unwrap()),
                ("19199", Clip::new(ch, noise(5, 0.5, 19_199, ch)).unwrap()),
                ("19200", Clip::new(ch, noise(5, 0.5, 19_200, ch)).unwrap()),
                ("23999", Clip::new(ch, noise(5, 0.5, 23_999, ch)).unwrap()),
            ] {
                let old = loudness_of_everything_at_once(&clip);
                let new = analyze(&clip).lufs;
                match (old, new) {
                    (Some(a), Some(b)) => {
                        assert!(((a - b) / a).abs() < 1e-9, "{name}, {ch} ch: {a} {b}");
                    }
                    _ => assert_eq!(old, new, "{name}, {ch} ch"),
                }
            }
        }
    }

    #[test]
    fn audio_in_pieces_gives_the_same_numbers_and_the_same_picture() {
        for ch in [1, 3, 8, 12] {
            let frames = 30_011;
            let data: Vec<f32> = (0..frames * ch)
                .map(|i| ((i * 7919) % 2001) as f32 / 1000.0 - 1.0)
                .collect();
            let clip = Clip::new(ch, data).unwrap();
            let mut m = Meter::new(ch);
            clip.data.chunks(ch * 777).for_each(|p| m.feed(p));
            assert_eq!(m.finish(), analyze(&clip));
            for (from, to, buckets) in [
                (0, frames, 300),
                (1234, 20_000, 1000),
                (100, 150, 400), // fewer frames than buckets
                (0, frames, 20_000),
                (frames + 5, frames + 9, 3),
                (5, usize::MAX, 7),
            ] {
                for channel in [None, Some(ch - 1), Some(ch)] {
                    let mut e = EnvelopeStream::new(ch, channel, frames, from, to, buckets);
                    clip.data.chunks(ch * 777).for_each(|p| e.feed(p));
                    assert_eq!(
                        e.finish(),
                        envelope_of(&clip, channel, from, to, buckets),
                        "{ch} ch, {from}..{to}, {buckets}, {channel:?}"
                    );
                }
            }
        }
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
