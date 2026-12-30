//! What is on the channels of a file («channel layout»): a name per channel and groups of channels, each
//! with the kind of output it is made for (`stereo`, `5.1`, …). It belongs to the FILE and is kept in its
//! sidecar (see [`crate::markers`]), so it is set once and holds for every player.
//!
//! [`Scan`] looks at the whole file in one pass, block by block (a fixed amount of memory, whatever the
//! length), and [`suggest`] makes a proposal from it. It is only a proposal: a person confirms it.

use serde::{Deserialize, Serialize};

use crate::ownership::kind_channels;

/// Most groups of one file.
pub const MAX_GROUPS: usize = 32;
/// Points of the small waveform of a channel.
pub const BUCKETS: usize = 600;
/// A channel whose peak stays below this (−60 dBFS) counts as silent.
const SILENT: f32 = 0.001;
/// Neighbours that are at least this alike are taken for a stereo pair.
const PAIR: f64 = 0.4;
/// Two channels with a correlation below this are unrelated, ...
const UNRELATED: f64 = 0.15;
/// ... and when their levels differ by this much (dB RMS), they are no stereo pair.
const APART_DB: f64 = 4.0;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Group {
    pub name: String,
    /// Channels of the file, counted from 1, in the order of the channels of the kind.
    pub channels: Vec<u16>,
    /// `mono`, `stereo`, `3.0`, `5.1`, `7.1`, `5.1.4`, `7.1.4` or `<n>ch`.
    pub kind: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Layout {
    /// Name per channel of the file (empty: none).
    #[serde(default)]
    pub names: Vec<String>,
    #[serde(default)]
    pub groups: Vec<Group>,
}

fn clean(name: &str) -> Result<String, String> {
    let n = name.trim();
    if n.chars().count() > crate::markers::MAX_NAME {
        return Err(format!(
            "a name has at most {} characters",
            crate::markers::MAX_NAME
        ));
    }
    if n.chars().any(char::is_control) {
        return Err("a name has no control characters".into());
    }
    Ok(n.to_string())
}

/// Check and tidy a layout for a file with `channels` channels.
pub fn check(l: Layout, channels: usize) -> Result<Layout, String> {
    if l.names.len() > channels {
        return Err(format!("the file has {channels} channels"));
    }
    let mut names = l
        .names
        .iter()
        .map(|n| clean(n))
        .collect::<Result<Vec<_>, _>>()?;
    names.resize(channels, String::new());
    if l.groups.len() > MAX_GROUPS {
        return Err(format!("at most {MAX_GROUPS} groups per file"));
    }
    let mut groups = Vec::with_capacity(l.groups.len());
    for g in l.groups {
        let name = clean(&g.name)?;
        if name.is_empty() {
            return Err("a group needs a name".into());
        }
        let width = Some(g.kind.as_str())
            .filter(|k| *k != "ltc")
            .and_then(kind_channels)
            .ok_or_else(|| format!("group «{name}»: unknown kind {:?}", g.kind))?;
        if g.channels.len() != width {
            return Err(format!(
                "group «{name}»: {} has {width} channels, not {}",
                g.kind,
                g.channels.len()
            ));
        }
        if let Some(c) = g
            .channels
            .iter()
            .find(|c| !(1..=channels).contains(&usize::from(**c)))
        {
            return Err(format!(
                "group «{name}»: the file has {channels} channels, there is no channel {c}"
            ));
        }
        groups.push(Group { name, ..g });
    }
    Ok(Layout { names, groups })
}

/// One pass over a file: a small waveform, level, bass share and fingerprint per channel, and how much
/// each channel is like the next one.
pub struct Scan {
    channels: usize,
    frames: usize,
    buckets: usize,
    at: usize,
    out: Vec<Vec<[f32; 2]>>,
    ch: Vec<Acc>,
    pairs: Vec<Pair>,
}

#[derive(Clone)]
struct Acc {
    now: [f32; 2],
    peak: f32,
    energy: f64,
    /// Two low passes one after the other, and the energy behind them.
    low: [f64; 2],
    bass: f64,
    print: u64,
}

#[derive(Clone, Copy, Default)]
struct Pair {
    product: f64,
    difference: f64,
}

const EMPTY: [f32; 2] = [f32::MAX, f32::MIN];
/// One-pole low pass at 300 Hz: 1 − e^(−2π·300/48000).
const LOW: f64 = 0.038_51;

/// What [`Scan`] found on one channel.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Level {
    /// dBFS, `None` for digital silence.
    pub peak_db: Option<f64>,
    pub rms_db: Option<f64>,
    pub silent: bool,
    /// The first channel (from 1) with exactly the same audio.
    pub same_as: Option<usize>,
    /// Share of the energy in the bass (0 to 1).
    #[serde(skip)]
    bass: f64,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Report {
    pub channels: usize,
    pub frames: usize,
    /// Min and max per bucket, per channel.
    pub envelopes: Vec<Vec<[f32; 2]>>,
    pub levels: Vec<Level>,
    /// How much channel n is like channel n+1 (−1 to 1; 0 with a silent one).
    pub correlation: Vec<f64>,
}

impl Scan {
    /// `frames`: length of the file at 48 kHz.
    pub fn new(channels: usize, frames: usize) -> Self {
        let buckets = BUCKETS.min(frames.max(1));
        let acc = Acc {
            now: EMPTY,
            peak: 0.0,
            energy: 0.0,
            low: [0.0; 2],
            bass: 0.0,
            print: 0xcbf2_9ce4_8422_2325,
        };
        Self {
            channels,
            frames,
            buckets,
            at: 0,
            out: vec![Vec::with_capacity(buckets); channels],
            ch: vec![acc; channels],
            pairs: vec![Pair::default(); channels.saturating_sub(1)],
        }
    }

    /// Whole interleaved frames at 48 kHz.
    pub fn feed(&mut self, data: &[f32]) {
        for frame in data.chunks_exact(self.channels) {
            for (x, a) in frame.iter().zip(&mut self.ch) {
                a.now = [a.now[0].min(*x), a.now[1].max(*x)];
                a.peak = a.peak.max(x.abs());
                let v = f64::from(*x);
                a.energy += v * v;
                a.low[0] += LOW * (v - a.low[0]);
                a.low[1] += LOW * (a.low[0] - a.low[1]);
                a.bass += a.low[1] * a.low[1];
                a.print = (a.print ^ u64::from(x.to_bits())).wrapping_mul(0x0100_0000_01b3);
            }
            for (xy, p) in frame.windows(2).zip(&mut self.pairs) {
                let (x, y) = (f64::from(xy[0]), f64::from(xy[1]));
                p.product += x * y;
                p.difference += (x - y) * (x - y);
            }
            self.at += 1;
            let done = self.out.first().map_or(0, Vec::len);
            if done < self.buckets && self.at == self.frames * (done + 1) / self.buckets {
                self.close();
            }
        }
    }

    fn close(&mut self) {
        for (a, out) in self.ch.iter_mut().zip(&mut self.out) {
            let c = std::mem::replace(&mut a.now, EMPTY);
            let short = |x: f32| (x * 1000.0).round() / 1000.0; // it is only a picture
            out.push(if c[0] > c[1] {
                [0.0, 0.0]
            } else {
                [short(c[0]), short(c[1])]
            });
        }
    }

    pub fn finish(mut self) -> Report {
        // the file was shorter than it said
        for o in &mut self.out {
            o.resize(self.buckets, [0.0, 0.0]);
        }
        let silent: Vec<bool> = self.ch.iter().map(|a| a.peak < SILENT).collect();
        let same = |a: usize, b: usize| {
            !silent[a]
                && (self.ch[a].print == self.ch[b].print
                    // neighbours: also with the rounding of a codec or of dither
                    || (b == a + 1
                        && self.pairs[a].difference
                            < 1e-6 * self.ch[a].energy.min(self.ch[b].energy)))
        };
        let db = |x: f64| (x > 0.0).then(|| (200.0 * x.log10()).round() / 10.0);
        let levels = (0..self.channels)
            .map(|c| {
                let a = &self.ch[c];
                Level {
                    peak_db: db(f64::from(a.peak)),
                    rms_db: db((a.energy / self.at.max(1) as f64).sqrt()),
                    silent: silent[c],
                    same_as: (0..c).find(|b| same(*b, c)).map(|b| b + 1),
                    bass: if a.energy > 0.0 {
                        a.bass / a.energy
                    } else {
                        0.0
                    },
                }
            })
            .collect();
        let correlation = self
            .pairs
            .iter()
            .enumerate()
            .map(|(c, p)| {
                let e = (self.ch[c].energy * self.ch[c + 1].energy).sqrt();
                if silent[c] || silent[c + 1] || e <= 0.0 {
                    0.0
                } else {
                    (p.product / e * 1000.0).round() / 1000.0
                }
            })
            .collect();
        Report {
            channels: self.channels,
            frames: self.frames,
            envelopes: self.out,
            levels,
            correlation,
        }
    }
}

/// Short name of a speaker bit of a WAV channel mask.
fn speaker(bit: u32) -> &'static str {
    const NAMES: [&str; 18] = [
        "L", "R", "C", "LFE", "Lrs", "Rrs", "Lc", "Rc", "Cs", "Lss", "Rss", "Ts", "Ltf", "Ctf",
        "Rtf", "Ltr", "Ctr", "Rtr",
    ];
    NAMES.get(bit as usize).copied().unwrap_or("")
}

/// Channel names of a kind, in the order of its output.
fn kind_names(kind: &str) -> &'static [&'static str] {
    match kind {
        "stereo" => &["L", "R"],
        "3.0" => &["L", "R", "C"],
        "5.1" => &["L", "R", "C", "LFE", "Ls", "Rs"],
        "7.1" => &["L", "R", "C", "LFE", "Lss", "Rss", "Lrs", "Rrs"],
        "5.1.4" => &["L", "R", "C", "LFE", "Ls", "Rs", "Ltf", "Rtf", "Ltr", "Rtr"],
        "7.1.4" => &[
            "L", "R", "C", "LFE", "Lss", "Rss", "Lrs", "Rrs", "Ltf", "Rtf", "Ltr", "Rtr",
        ],
        _ => &[],
    }
}

/// The kind and the names per channel of the FILE that its channel mask stands for. A mask that only
/// says «the first n bits» with a count that is no such layout is what many programs write when they
/// know nothing: no information.
fn from_mask(mask: u32, channels: usize) -> Option<(&'static str, Vec<&'static str>)> {
    if mask.count_ones() as usize != channels {
        return None;
    }
    let kind = match mask {
        0x3 => "stereo",
        0x7 => "3.0",
        0x3F | 0x60F => "5.1",
        0x63F => "7.1",
        0x2_D03F | 0x2_D60F => "5.1.4",
        0x2_D63F => "7.1.4",
        _ => return None,
    };
    let names = (0..18)
        .filter(|b| mask & (1 << b) != 0)
        .map(|b| match (speaker(b), kind) {
            ("Lrs" | "Lss", "5.1" | "5.1.4") => "Ls",
            ("Rrs" | "Rss", "5.1" | "5.1.4") => "Rs",
            (n, _) => n,
        })
        .collect();
    Some((kind, names))
}

/// Does the audio speak against a surround mix with these channel names? The LFE of a mix holds
/// bass only, and centre and LFE are not the same track.
fn no_surround(names: &[&str], r: &Report) -> bool {
    if r.levels.iter().filter(|l| l.silent).count() * 2 >= r.channels {
        return true;
    }
    names.iter().position(|n| *n == "LFE").is_some_and(|i| {
        let l = &r.levels[i];
        !l.silent && (l.bass < 0.5 || l.same_as.is_some())
    })
}

/// Two channels that are no stereo pair: one is silent (the other is mono), both are the same (one mono), or
/// they are unrelated (correlation near 0) and clearly different in level (commentary left, atmosphere right).
/// Both silent, or in doubt: no.
fn not_a_pair(r: &Report) -> bool {
    let [a, b] = [&r.levels[0], &r.levels[1]];
    if a.silent && b.silent {
        return false;
    }
    if a.silent || b.silent || b.same_as.is_some() {
        return true;
    }
    let apart = match (a.rms_db, b.rms_db) {
        (Some(x), Some(y)) => (x - y).abs() >= APART_DB,
        _ => false,
    };
    r.correlation[0].abs() < UNRELATED && apart
}

/// A proposal: from the channel mask of a WAV file (else the usual layout for the number of channels), the
/// track names of the file, and, when the file was scanned, from its audio: silent channels go into no
/// group, of equal channels only the first one does, and neighbours that are alike become a stereo pair.
pub fn suggest(
    channels: usize,
    mask: Option<u32>,
    tracks: &[String],
    report: Option<&Report>,
) -> Layout {
    let track = |c: usize| tracks.get(c).map_or("", |t| t.trim());
    let short = |s: &str| {
        let clean: String = s.chars().filter(|c| !c.is_control()).collect();
        clean
            .chars()
            .take(crate::markers::MAX_NAME)
            .collect::<String>()
    };
    let named = tracks.iter().any(|t| !t.trim().is_empty());
    let whole = mask.and_then(|m| from_mask(m, channels)).or_else(|| {
        // named tracks are a recording of single tracks, not a mix
        let kind = crate::ownership::kind_for(channels, false);
        let names = kind_names(&kind);
        (!names.is_empty() && !(named && channels > 2)).then(|| {
            let kind = ["stereo", "3.0", "5.1", "7.1", "5.1.4", "7.1.4"]
                .into_iter()
                .find(|k| *k == kind)
                .unwrap_or("stereo");
            (kind, names.to_vec())
        })
    });
    // two channels: «stereo» unless the audio says clearly that it is no stereo pair
    let whole = whole.filter(|_| !(channels == 2 && report.is_some_and(not_a_pair)));
    let mut names = vec![String::new(); channels];
    let mut groups = Vec::new();
    let mut from = 0;
    let whole = whole.filter(|(k, n)| *k == "stereo" || !report.is_some_and(|r| no_surround(n, r)));
    if let Some((kind, in_file)) = whole {
        // the order of the file may differ from the order of the output (7.1: rear before side)
        let order = kind_names(kind)
            .iter()
            .filter_map(|n| in_file.iter().position(|f| f == n))
            .map(|c| c as u16 + 1)
            .collect();
        names = in_file.iter().map(|n| (*n).to_string()).collect();
        groups.push(Group {
            name: crate::ownership::kind_name(kind),
            channels: order,
            kind: kind.into(),
        });
        from = channels;
    } else if let Some(r) = report {
        // a 5.1 mix followed by single tracks: channel 4 holds bass only
        let five = kind_names("5.1");
        if channels > 6
            && !r.levels[3].silent
            && r.levels[3].bass > 0.8
            && r.levels[..3].iter().all(|l| l.bass < 0.8 && !l.silent)
        {
            names[..6]
                .iter_mut()
                .zip(five)
                .for_each(|(n, s)| *n = (*s).into());
            groups.push(Group {
                name: "5.1".into(),
                channels: (1..=6).collect(),
                kind: "5.1".into(),
            });
            from = 6;
        }
    }
    let mut c = from;
    while c < channels {
        let skip = report
            .is_some_and(|r| r.levels[c].silent || r.levels[c].same_as.is_some_and(|s| s > from));
        if skip {
            c += 1;
            continue;
        }
        let pair = c + 1 < channels
            && match report {
                Some(r) => r.correlation[c] >= PAIR && r.levels[c + 1].same_as.is_none(),
                None => !named,
            };
        if pair {
            names[c] = "L".into();
            names[c + 1] = "R".into();
            groups.push(Group {
                name: format!("Stereo {}-{}", c + 1, c + 2),
                channels: vec![c as u16 + 1, c as u16 + 2],
                kind: "stereo".into(),
            });
            c += 2;
        } else {
            let t = short(track(c));
            groups.push(Group {
                name: if t.is_empty() {
                    format!("Mono {}", c + 1)
                } else {
                    t
                },
                channels: vec![c as u16 + 1],
                kind: "mono".into(),
            });
            c += 1;
        }
    }
    groups.truncate(MAX_GROUPS);
    for (c, n) in names.iter_mut().enumerate() {
        if !track(c).is_empty() {
            *n = short(track(c));
        }
    }
    Layout { names, groups }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(freq: f64, amp: f64, i: usize) -> f32 {
        (amp * (2.0 * std::f64::consts::PI * freq * i as f64 / 48_000.0).sin()) as f32
    }

    fn noise(seed: u32) -> impl FnMut() -> f32 {
        let mut x = seed;
        move || {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            x as f32 / u32::MAX as f32 - 0.5
        }
    }

    /// `f(channel, frame, noises)` for one second, fed in odd pieces.
    fn scan(channels: usize, mut f: impl FnMut(usize, usize, &[f32]) -> f32) -> Report {
        let mut n: Vec<_> = (1..=channels as u32 + 1).map(|s| noise(s * 7919)).collect();
        let mut data = Vec::new();
        for i in 0..48_000 {
            let v: Vec<f32> = n.iter_mut().map(|n| n()).collect();
            data.extend((0..channels).map(|c| f(c, i, &v)));
        }
        let mut s = Scan::new(channels, 48_000);
        data.chunks(channels * 777).for_each(|p| s.feed(p));
        s.finish()
    }

    fn groups(l: &Layout) -> Vec<(&str, Vec<u16>)> {
        l.groups
            .iter()
            .map(|g| (g.kind.as_str(), g.channels.clone()))
            .collect()
    }

    #[test]
    fn a_layout_is_checked_and_tidied() {
        let g = |kind: &str, channels: &[u16]| Group {
            name: " Mix ".into(),
            channels: channels.to_vec(),
            kind: kind.into(),
        };
        let l = |g: Group| Layout {
            names: vec![" L ".into()],
            groups: vec![g],
        };
        let ok = check(l(g("stereo", &[1, 2])), 8).unwrap();
        assert_eq!(ok.names.len(), 8);
        assert_eq!(
            (ok.names[0].as_str(), ok.groups[0].name.as_str()),
            ("L", "Mix")
        );
        assert!(check(l(g("4ch", &[1, 2, 3, 4])), 8).is_ok());
        // one channel on both sides, on purpose
        assert!(check(l(g("stereo", &[3, 3])), 8).is_ok());
        for bad in [
            g("stereo", &[1]),
            g("stereo", &[0, 1]),
            g("stereo", &[8, 9]),
            g("ltc", &[1]),
            g("quad", &[1, 2, 3, 4]),
            g("0ch", &[]),
        ] {
            assert!(check(l(bad.clone()), 8).is_err(), "{bad:?}");
        }
        let mut nameless = l(g("mono", &[1]));
        nameless.groups[0].name = " ".into();
        assert!(check(nameless, 8).is_err());
        let names = |n: Vec<String>| Layout {
            names: n,
            groups: vec![],
        };
        assert!(check(names(vec![String::new(); 9]), 8).is_err());
        assert!(check(names(vec!["x".repeat(41)]), 8).is_err());
        assert!(check(names(vec!["a\nb".into()]), 8).is_err());
        let many = Layout {
            names: vec![],
            groups: vec![g("mono", &[1]); MAX_GROUPS + 1],
        };
        assert!(check(many, 8).is_err());
    }

    #[test]
    fn the_scan_draws_the_same_picture_as_the_analysis() {
        let data: Vec<f32> = (0..30_011 * 3)
            .map(|i| ((i * 7919) % 2001) as f32 / 1000.0 - 1.0)
            .collect();
        let clip = crate::model::Clip::new(3, data).unwrap();
        let mut s = Scan::new(3, clip.frames);
        clip.data.chunks(3 * 777).for_each(|p| s.feed(p));
        let r = s.finish();
        for (c, got) in r.envelopes.iter().enumerate() {
            let want = crate::analysis::envelope_of(&clip, Some(c), 0, clip.frames, BUCKETS);
            assert_eq!(got.len(), BUCKETS);
            for (a, b) in got.iter().zip(&want) {
                assert!((a[0] - b[0]).abs() < 0.001 && (a[1] - b[1]).abs() < 0.001);
            }
        }
        // a short, an empty and a cut file
        let mut s = Scan::new(2, 5);
        s.feed(&[0.5; 6]);
        assert_eq!(s.finish().envelopes[1].len(), 5);
        assert_eq!(Scan::new(2, 0).finish().envelopes[0].len(), 1);
    }

    #[test]
    fn stereo_mix_commentary_dual_mono_and_a_silent_channel_are_found() {
        // 1-2 stereo mix, 3 commentary, 4 = 3, 5 atmosphere, 6 silent, 7-8 a second stereo pair
        let r = scan(8, |c, _, n| match c {
            0 => 0.6 * n[0] + 0.2 * n[1],
            1 => 0.6 * n[0] + 0.2 * n[2],
            2 | 3 => 0.5 * n[3],
            4 => 0.3 * n[4],
            5 => 0.0,
            6 => 0.4 * n[5] + 0.1 * n[6],
            _ => 0.4 * n[5] + 0.1 * n[7],
        });
        assert!(r.levels[5].silent && r.levels[5].peak_db.is_none());
        assert_eq!(r.levels[3].same_as, Some(3));
        assert!(r.correlation[0] > 0.8 && r.correlation[1].abs() < 0.1);
        let want = vec![
            ("stereo", vec![1, 2]),
            ("mono", vec![3]),
            ("mono", vec![5]),
            ("stereo", vec![7, 8]),
        ];
        // the mask claims 7.1, but the «LFE» is no bass: the audio wins
        for mask in [None, Some(0x63F)] {
            let l = suggest(8, mask, &[], Some(&r));
            assert_eq!(groups(&l), want, "{mask:?}");
            assert_eq!((l.names[0].as_str(), l.names[5].as_str()), ("L", ""));
            assert_eq!(l, check(l.clone(), 8).unwrap());
        }
        // the track names of the recorder are kept
        let tracks: Vec<String> = ["", "", "Kommentar"].iter().map(|s| (*s).into()).collect();
        let l = suggest(8, None, &tracks, Some(&r));
        assert_eq!(l.groups[1].name, "Kommentar");
        assert_eq!(
            (l.names[1].as_str(), l.names[2].as_str()),
            ("R", "Kommentar")
        );
    }

    #[test]
    fn a_surround_mix_keeps_its_mask_and_its_order() {
        // the LFE is a 50 Hz tone
        let r = scan(8, |c, i, n| {
            if c == 3 {
                sine(50.0, 0.5, i)
            } else {
                0.4 * n[c]
            }
        });
        // a WAV 7.1 file has the rear pair before the side pair, the output the side pair first
        let l = suggest(8, Some(0x63F), &[], Some(&r));
        assert_eq!(groups(&l), vec![("7.1", vec![1, 2, 3, 4, 7, 8, 5, 6])]);
        assert_eq!(l.names[4], "Lrs");
        assert_eq!(l.names[6], "Lss");
        // no mask, or one that says nothing: the usual order
        for mask in [None, Some(0xFF)] {
            let l = suggest(8, mask, &[], Some(&r));
            assert_eq!(groups(&l), vec![("7.1", (1..=8).collect())]);
            assert_eq!(l.names[4], "Lss");
        }
        assert_eq!(groups(&suggest(6, Some(0x3F), &[], None))[0].0, "5.1");
        assert_eq!(suggest(6, Some(0x60F), &[], None).names[4], "Ls");
        assert_eq!(
            groups(&suggest(12, Some(0x2_D63F), &[], None))[0].1[4..8],
            [7, 8, 5, 6]
        );
        assert_eq!(
            groups(&suggest(2, Some(0x3), &[], None)),
            [("stereo", vec![1, 2])]
        );
    }

    #[test]
    fn a_5_1_mix_with_more_tracks_behind_it_and_files_that_were_not_scanned() {
        let r = scan(9, |c, i, n| match c {
            3 => sine(50.0, 0.5, i),
            6 => 0.5 * n[6] + 0.1 * n[7],
            7 => 0.5 * n[6] + 0.1 * n[8],
            c => 0.4 * n[c],
        });
        assert_eq!(
            groups(&suggest(9, None, &[], Some(&r))),
            vec![
                ("5.1", (1..=6).collect()),
                ("stereo", vec![7, 8]),
                ("mono", vec![9])
            ]
        );
        // only the header is known: pairs, or single tracks when they have names
        assert_eq!(
            groups(&suggest(5, None, &[], None)),
            vec![
                ("stereo", vec![1, 2]),
                ("stereo", vec![3, 4]),
                ("mono", vec![5])
            ]
        );
        let tracks = vec!["Boom".to_string(), "Lav".into(), "Atmo".into()];
        let l = suggest(3, None, &tracks, None);
        assert_eq!(l.groups.len(), 3);
        assert_eq!(l.groups[1].name, "Lav");
        // nothing but silence: no group
        assert!(suggest(8, Some(0x63F), &[], Some(&scan(8, |_, _, _| 0.0)))
            .groups
            .is_empty());
    }

    #[test]
    fn two_channels_are_stereo_unless_the_audio_says_otherwise() {
        let mono = |c: usize| ("mono", vec![c as u16]);
        // a stereo mix, also with a mask or without a scan
        let mix = scan(2, |c, _, n| 0.5 * n[0] + 0.2 * n[c + 1]);
        let stereo = vec![("stereo", vec![1, 2])];
        for mask in [None, Some(0x3)] {
            assert_eq!(groups(&suggest(2, mask, &[], Some(&mix))), stereo);
            assert_eq!(groups(&suggest(2, mask, &[], None)), stereo);
        }
        // one channel silent: the other one is mono
        let r = scan(2, |c, _, n| if c == 0 { 0.4 * n[0] } else { 0.0 });
        assert_eq!(groups(&suggest(2, None, &[], Some(&r))), [mono(1)]);
        let r = scan(2, |c, _, n| if c == 1 { 0.4 * n[0] } else { 0.0 });
        assert_eq!(groups(&suggest(2, None, &[], Some(&r))), [mono(2)]);
        // both silent: in doubt, stereo
        let r = scan(2, |_, _, _| 0.0);
        assert_eq!(groups(&suggest(2, None, &[], Some(&r))), stereo);
        // the same audio twice: one mono layer, the first channel
        let r = scan(2, |_, _, n| 0.4 * n[0]);
        assert_eq!(groups(&suggest(2, None, &[], Some(&r))), [mono(1)]);
        // commentary left, a quiet atmosphere right: two mono groups
        let r = scan(2, |c, _, n| if c == 0 { 0.5 * n[0] } else { 0.1 * n[1] });
        assert_eq!(groups(&suggest(2, None, &[], Some(&r))), [mono(1), mono(2)]);
        let l = suggest(2, None, &[], Some(&r));
        assert_eq!(l, check(l.clone(), 2).unwrap());
        // unrelated, but as loud as each other (a wide stereo ambience): in doubt, stereo
        let r = scan(2, |c, _, n| 0.3 * n[c]);
        assert_eq!(groups(&suggest(2, None, &[], Some(&r))), stereo);
    }

    #[test]
    fn a_stereo_file_keeps_two_mono_groups_and_a_stereo_group() {
        let g = |name: &str, kind: &str, channels: &[u16]| Group {
            name: name.into(),
            channels: channels.to_vec(),
            kind: kind.into(),
        };
        let two = Layout {
            names: vec!["Kommentar".into(), "Atmo".into()],
            groups: vec![g("Kommentar", "mono", &[1]), g("Atmo", "mono", &[2])],
        };
        assert_eq!(check(two.clone(), 2).unwrap(), two);
        // a swapped pair is allowed, a third channel is not
        let swapped = Layout {
            names: vec![],
            groups: vec![g("R", "stereo", &[2, 1])],
        };
        assert!(check(swapped, 2).is_ok());
        let bad = Layout {
            names: vec![],
            groups: vec![g("x", "mono", &[3])],
        };
        assert!(check(bad, 2).is_err());
    }
}
