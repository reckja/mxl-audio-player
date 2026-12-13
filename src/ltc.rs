//! Timecode and LTC (SMPTE 12M linear timecode) as an audio signal.
//!
//! Everything here is a pure function of the sample position, so the audio
//! thread needs no state beyond "timecode position at the block start": the
//! signal for any block can be computed on its own and always matches the
//! neighbouring blocks.

use serde::{Deserialize, Serialize};

pub const SAMPLE_RATE: i128 = 48_000;
/// Peak of the LTC signal (about -6 dBFS, a usual line level for LTC).
pub const LEVEL: f32 = 0.5;

/// Frame rates LTC can carry.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum Fps {
    #[serde(rename = "24")]
    F24,
    #[default]
    #[serde(rename = "25")]
    F25,
    #[serde(rename = "29.97")]
    F2997,
    /// 29.97 with drop-frame counting.
    #[serde(rename = "29.97df")]
    F2997Df,
    #[serde(rename = "30")]
    F30,
}

impl Fps {
    /// Frames per second as a fraction.
    pub fn ratio(self) -> (i128, i128) {
        match self {
            Fps::F24 => (24, 1),
            Fps::F25 => (25, 1),
            Fps::F2997 | Fps::F2997Df => (30_000, 1001),
            Fps::F30 => (30, 1),
        }
    }

    /// Frames counted per second on the display (24, 25 or 30).
    pub fn nominal(self) -> u32 {
        match self {
            Fps::F24 => 24,
            Fps::F25 => 25,
            _ => 30,
        }
    }

    pub fn drop_frame(self) -> bool {
        self == Fps::F2997Df
    }

    pub fn code(self) -> u8 {
        match self {
            Fps::F24 => 1,
            Fps::F25 => 2,
            Fps::F2997 => 3,
            Fps::F2997Df => 4,
            Fps::F30 => 5,
        }
    }

    pub fn from_code(code: u8) -> Option<Self> {
        Some(match code {
            1 => Fps::F24,
            2 => Fps::F25,
            3 => Fps::F2997,
            4 => Fps::F2997Df,
            5 => Fps::F30,
            _ => return None,
        })
    }

    pub fn label(self) -> &'static str {
        match self {
            Fps::F24 => "24",
            Fps::F25 => "25",
            Fps::F2997 => "29.97",
            Fps::F2997Df => "29.97 DF",
            Fps::F30 => "30",
        }
    }

    /// The frame (counted from 00:00:00:00) that contains the sample position
    /// `pos` (samples at 48 kHz from 00:00:00:00).
    pub fn frame_at(self, pos: u64) -> u64 {
        let (n, d) = self.ratio();
        (pos as i128 * n / (SAMPLE_RATE * d)) as u64
    }

    /// First sample of `frame`.
    pub fn frame_start(self, frame: u64) -> u64 {
        let (n, d) = self.ratio();
        let num = frame as i128 * SAMPLE_RATE * d;
        ((num + n - 1) / n) as u64
    }

    /// Samples from 00:00:00:00 to the label `h:m:s:f` (the first frame with that label).
    pub fn frames_of(self, t: Tc) -> u64 {
        let nom = u64::from(self.nominal());
        let total_min = u64::from(t.h) * 60 + u64::from(t.m);
        let mut frames = ((total_min * 60) + u64::from(t.s)) * nom + u64::from(t.f);
        if self.drop_frame() {
            frames -= 2 * (total_min - total_min / 10);
        }
        frames
    }

    /// Samples in a day of labels (the labels wrap after 24 hours).
    pub fn day_samples(self) -> u64 {
        let frames = if self.drop_frame() {
            24 * 107_892
        } else {
            24 * 3600 * u64::from(self.nominal())
        };
        self.frame_start(frames)
    }

    /// The label of `frame` (hours wrap at 24).
    pub fn label_of(self, frame: u64) -> Tc {
        let nom = u64::from(self.nominal());
        let mut n = frame % (24 * 3600 * nom);
        if self.drop_frame() {
            // a day has 24 * 107 892 frames; every 10 minutes (17 982 frames) 18 labels are skipped
            n = frame % (24 * 107_892);
            let ten = n / 17_982;
            let r = n % 17_982;
            n += 18 * ten + if r > 1 { 2 * ((r - 2) / 1_798) } else { 0 };
        }
        Tc {
            h: (n / (nom * 3600) % 24) as u8,
            m: (n / (nom * 60) % 60) as u8,
            s: (n / nom % 60) as u8,
            f: (n % nom) as u8,
            drop: self.drop_frame(),
        }
    }
}

/// A timecode label.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Tc {
    pub h: u8,
    pub m: u8,
    pub s: u8,
    pub f: u8,
    pub drop: bool,
}

impl std::fmt::Display for Tc {
    fn fmt(&self, w: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let sep = if self.drop { ';' } else { ':' };
        write!(
            w,
            "{:02}:{:02}:{:02}{sep}{:02}",
            self.h, self.m, self.s, self.f
        )
    }
}

impl Tc {
    /// Parse `HH:MM:SS:FF` (also `;` or `.` before the frames).
    pub fn parse(text: &str, fps: Fps) -> Option<Tc> {
        let parts: Vec<&str> = text.trim().split([':', ';', '.']).collect();
        if parts.len() != 4 {
            return None;
        }
        let v: Vec<u8> = parts
            .iter()
            .map(|p| p.parse::<u8>().ok())
            .collect::<Option<_>>()?;
        let t = Tc {
            h: v[0],
            m: v[1],
            s: v[2],
            f: v[3],
            drop: fps.drop_frame(),
        };
        let bad_drop = fps.drop_frame() && t.s == 0 && t.f < 2 && !t.m.is_multiple_of(10);
        (t.h < 24 && t.m < 60 && t.s < 60 && u32::from(t.f) < fps.nominal() && !bad_drop)
            .then_some(t)
    }
}

/// The 80 bits of the LTC word for `t` (bit `i` of the result is LTC bit `i`).
pub fn word(t: Tc, fps: Fps) -> u128 {
    let mut w: u128 = 0;
    let mut put = |at: u32, width: u32, value: u32| {
        w |= u128::from(value & ((1 << width) - 1)) << at;
    };
    put(0, 4, u32::from(t.f) % 10);
    put(8, 2, u32::from(t.f) / 10);
    put(10, 1, u32::from(fps.drop_frame()));
    put(16, 4, u32::from(t.s) % 10);
    put(24, 3, u32::from(t.s) / 10);
    put(32, 4, u32::from(t.m) % 10);
    put(40, 3, u32::from(t.m) / 10);
    put(48, 4, u32::from(t.h) % 10);
    put(56, 2, u32::from(t.h) / 10);
    // sync word: 0011 1111 1111 1101 (bit 64 first)
    for i in 66..78 {
        w |= 1u128 << i;
    }
    w |= 1u128 << 79;
    // polarity correction: an even number of ones, so every frame starts with
    // the same polarity. Bit 27 at 24/30 fps, bit 59 at 25 fps.
    if w.count_ones() % 2 == 1 {
        w |= 1u128 << if fps == Fps::F25 { 59 } else { 27 };
    }
    w
}

/// Fill `out` with the LTC signal for the sample positions
/// `[pos, pos + out.len())` (samples from 00:00:00:00, plus the frame offset
/// `first_frame`, the label of the position 0).
pub fn render(out: &mut [f32], pos: u64, fps: Fps, first_frame: u64) {
    let mut frame = u64::MAX;
    let mut w = 0u128;
    let mut start = 0u64;
    let mut len = 1u64;
    for (k, o) in out.iter_mut().enumerate() {
        let p = pos + k as u64;
        let f = fps.frame_at(p);
        if f != frame {
            frame = f;
            w = word(fps.label_of(first_frame + f), fps);
            start = fps.frame_start(f);
            len = fps.frame_start(f + 1) - start;
        }
        // bit index and half within the bit, in exact arithmetic
        let into = (p - start) as i128;
        let pos2 = into * 160 / len as i128; // half-bit slots 0..159
        let bit = (pos2 / 2) as u32;
        let second_half = pos2 % 2 == 1;
        let value = (w >> bit) & 1 == 1;
        // transitions so far: one at the start of every bit up to this one, one in
        // the middle of every earlier "1", and one in the middle of this bit
        let ones_before = (w & ((1u128 << bit) - 1)).count_ones();
        let mut flips = bit + 1 + ones_before;
        if second_half && value {
            flips += 1;
        }
        *o = if flips % 2 == 1 { LEVEL } else { -LEVEL };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A small LTC decoder for the tests: finds the sync word from the edges.
    fn decode(samples: &[f32], fps: Fps) -> Vec<Tc> {
        let mut edges = vec![];
        for i in 1..samples.len() {
            if (samples[i] > 0.0) != (samples[i - 1] > 0.0) {
                edges.push(i);
            }
        }
        // bit period in samples
        let (n, d) = fps.ratio();
        let period = 48_000.0 * d as f64 / (n as f64 * 80.0);
        // decode into half-bit "short" and "long" intervals
        let mut bits: Vec<bool> = vec![];
        let mut i = 1;
        while i < edges.len() {
            let dt = (edges[i] - edges[i - 1]) as f64;
            if dt > period * 0.75 {
                bits.push(false);
                i += 1;
            } else if i + 1 < edges.len() {
                bits.push(true);
                i += 2;
            } else {
                break;
            }
        }
        let sync = [
            false, false, true, true, true, true, true, true, true, true, true, true, true, true,
            false, true,
        ];
        let mut out = vec![];
        let mut at = 0;
        while at + 80 <= bits.len() {
            let w = &bits[at..at + 80];
            if w[64..80] == sync {
                let b = |s: usize, n: usize| (0..n).map(|k| u32::from(w[s + k]) << k).sum::<u32>();
                out.push(Tc {
                    f: (b(0, 4) + 10 * b(8, 2)) as u8,
                    s: (b(16, 4) + 10 * b(24, 3)) as u8,
                    m: (b(32, 4) + 10 * b(40, 3)) as u8,
                    h: (b(48, 4) + 10 * b(56, 2)) as u8,
                    drop: fps.drop_frame(),
                });
                at += 80;
            } else {
                at += 1;
            }
        }
        out
    }

    #[test]
    fn labels_round_trip_at_every_rate() {
        for fps in [Fps::F24, Fps::F25, Fps::F2997, Fps::F2997Df, Fps::F30] {
            for frame in (0..200_000)
                .step_by(97)
                .chain([1_798, 1_799, 1_800, 1_801, 17_981, 17_982])
            {
                let t = fps.label_of(frame);
                assert_eq!(fps.frames_of(t), frame, "{fps:?} {frame} {t}");
            }
        }
    }

    #[test]
    fn drop_frame_skips_frames_zero_and_one_except_every_tenth_minute() {
        let f = Fps::F2997Df;
        assert_eq!(f.label_of(1799).to_string(), "00:00:59;29");
        assert_eq!(f.label_of(1800).to_string(), "00:01:00;02");
        assert_eq!(f.label_of(17_981).to_string(), "00:09:59;29");
        assert_eq!(f.label_of(17_982).to_string(), "00:10:00;00");
        // one hour of drop-frame is 107 892 frames
        assert_eq!(f.label_of(107_892).to_string(), "01:00:00;00");
        assert!(Tc::parse("00:01:00;00", f).is_none());
        assert!(Tc::parse("00:10:00;00", f).is_some());
    }

    #[test]
    fn frames_have_the_exact_length() {
        assert_eq!(Fps::F25.frame_start(1), 1920);
        assert_eq!(Fps::F30.frame_start(1), 1600);
        assert_eq!(Fps::F24.frame_start(1), 2000);
        // 29.97: 30 000 frames last 1001 s
        assert_eq!(Fps::F2997.frame_start(30_000), 1001 * 48_000);
        assert_eq!(Fps::F2997.frame_at(1001 * 48_000), 30_000);
        assert_eq!(Fps::F2997.frame_at(1001 * 48_000 - 1), 29_999);
    }

    #[test]
    fn the_word_has_an_even_number_of_ones_and_the_sync_word() {
        for fps in [Fps::F24, Fps::F25, Fps::F30, Fps::F2997Df] {
            for frame in 0..5_000 {
                let w = word(fps.label_of(frame), fps);
                assert_eq!(w.count_ones() % 2, 0, "{fps:?} {frame}");
                assert_eq!((w >> 64) & 0xFFFF, 0b1011_1111_1111_1100, "sync");
            }
        }
    }

    #[test]
    fn the_signal_decodes_back_to_the_labels_at_every_rate() {
        for fps in [Fps::F24, Fps::F25, Fps::F2997, Fps::F2997Df, Fps::F30] {
            let start = fps.frames_of(
                Tc::parse(
                    if fps.drop_frame() {
                        "10:59:58;00"
                    } else {
                        "10:59:58:00"
                    },
                    fps,
                )
                .unwrap(),
            );
            let mut s = vec![0.0f32; 48_000 * 3];
            let mut it = [240usize, 97, 1000, 333].iter().cycle();
            // rendered in odd block sizes: blocks must join without a seam
            let mut at = 0;
            while at < s.len() {
                let end = (at + it.next().unwrap()).min(s.len());
                render(&mut s[at..end], at as u64, fps, start);
                at = end;
            }
            let got = decode(&s, fps);
            assert!(
                got.len() >= fps.nominal() as usize * 3 - 3,
                "{fps:?}: {} frames",
                got.len()
            );
            let base = fps.frames_of(got[0]);
            assert!(
                base >= start && base <= start + 2,
                "{fps:?} first {}",
                got[0]
            );
            for (i, t) in got.iter().enumerate() {
                assert_eq!(fps.frames_of(*t), base + i as u64, "{fps:?} frame {i}: {t}");
            }
            let peak = s.iter().fold(0.0f32, |m, v| m.max(v.abs()));
            assert!((peak - LEVEL).abs() < 1e-6);
        }
    }

    #[test]
    fn parse_rejects_bad_labels() {
        assert!(Tc::parse("00:00:00:25", Fps::F25).is_none());
        assert!(Tc::parse("24:00:00:00", Fps::F25).is_none());
        assert!(Tc::parse("01:02:03", Fps::F25).is_none());
        assert_eq!(
            Tc::parse("01:02:03:04", Fps::F25).unwrap().to_string(),
            "01:02:03:04"
        );
    }
}
