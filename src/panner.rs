//! Surround panner of a layer, after the panner of the platform's audio mixer: a position on the
//! ring of speakers (azimuth, C = 0, L = -30, Ls = -110, clockwise towards R), elevation for
//! layouts with height speakers, spread, divergence and an LFE send.
//!
//! The panning law is written for this project: constant power between the two speakers next to
//! the source, spread as a fan of sources around the azimuth, divergence as a blend towards equal
//! power on all speakers of the ring, elevation as a power split between the ear-level ring and
//! the height ring.

/// Output channels we can pan into.
pub const MAX_PAN_CHANNELS: usize = 12;

/// Speakers of an output: `(channel, azimuth in degrees)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Layout {
    pub channels: usize,
    pub ear: Vec<(usize, f32)>,
    pub height: Vec<(usize, f32)>,
    pub lfe: Option<usize>,
}

/// The layout of an output with `channels` channels: 3 (L R C), 6 (5.1 L R C LFE Ls Rs), 8 (7.1
/// L R C LFE Lss Rss Lrs Rrs), 10 (5.1.4 L R C LFE Ls Rs Ltf Rtf Ltr Rtr), 12 (7.1.4 L R C LFE Lss
/// Rss Lrs Rrs Ltf Rtf Ltr Rtr).
type Speakers = Vec<(usize, f32)>;

pub fn layout(channels: usize) -> Option<Layout> {
    let (mut ear, height, lfe): (Speakers, Speakers, Option<usize>) = match channels {
        3 => (vec![(0, -30.0), (1, 30.0), (2, 0.0)], vec![], None),
        6 => (
            vec![(0, -30.0), (1, 30.0), (2, 0.0), (4, -110.0), (5, 110.0)],
            vec![],
            Some(3),
        ),
        8 => (
            vec![
                (0, -30.0),
                (1, 30.0),
                (2, 0.0),
                (4, -90.0),
                (5, 90.0),
                (6, -135.0),
                (7, 135.0),
            ],
            vec![],
            Some(3),
        ),
        10 => (
            vec![(0, -30.0), (1, 30.0), (2, 0.0), (4, -110.0), (5, 110.0)],
            vec![(6, -45.0), (7, 45.0), (8, -135.0), (9, 135.0)],
            Some(3),
        ),
        12 => (
            vec![
                (0, -30.0),
                (1, 30.0),
                (2, 0.0),
                (4, -90.0),
                (5, 90.0),
                (6, -135.0),
                (7, 135.0),
            ],
            vec![(8, -45.0), (9, 45.0), (10, -135.0), (11, 135.0)],
            Some(3),
        ),
        _ => return None,
    };
    ear.sort_by(|a, b| a.1.total_cmp(&b.1));
    Some(Layout {
        channels,
        ear,
        height,
        lfe,
    })
}

/// One key point of the panner of a layer; `frame` counts in the played range.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PanKey {
    pub frame: u32,
    pub azimuth: f32,
    pub elevation: f32,
    pub spread: f32,
    pub divergence: f32,
    /// -100 is off.
    pub lfe_db: f32,
    pub lfe_only: bool,
}

impl PanKey {
    fn mix(a: &Self, b: &Self, t: f32) -> Self {
        let l = |x: f32, y: f32| x + (y - x) * t;
        Self {
            frame: a.frame,
            azimuth: l(a.azimuth, b.azimuth),
            elevation: l(a.elevation, b.elevation),
            spread: l(a.spread, b.spread),
            divergence: l(a.divergence, b.divergence),
            lfe_db: l(a.lfe_db, b.lfe_db),
            lfe_only: a.lfe_only,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Pan {
    pub layout: Layout,
    pub keys: Vec<PanKey>,
}

/// Gains of one source into the output channels.
pub type Gains = [f32; MAX_PAN_CHANNELS];

fn wrap(a: f32) -> f32 {
    let mut a = a % 360.0;
    if a > 180.0 {
        a -= 360.0;
    } else if a <= -180.0 {
        a += 360.0;
    }
    a
}

/// Power on the speakers of a ring for a source at `az`: constant power between the neighbours.
fn ring_power(ring: &[(usize, f32)], az: f32, power: &mut Gains, weight: f32) {
    let n = ring.len();
    if n == 0 {
        return;
    }
    let az = wrap(az);
    for i in 0..n {
        let (_, a) = ring[i];
        let (_, b) = ring[(i + 1) % n];
        let span = (wrap(b - a) + 360.0) % 360.0;
        let span = if span == 0.0 { 360.0 } else { span };
        let off = (az - a + 360.0) % 360.0;
        if off <= span + 1e-4 {
            let t = (off / span).clamp(0.0, 1.0);
            let (s, c) = (t * std::f32::consts::FRAC_PI_2).sin_cos();
            power[ring[i].0] += weight * c * c;
            power[ring[(i + 1) % n].0] += weight * s * s;
            return;
        }
    }
}

impl Pan {
    /// The key point values at `frame` (linear between key points, held at the ends).
    pub fn at(&self, frame: u32) -> PanKey {
        let k = &self.keys;
        match k.iter().position(|x| x.frame > frame) {
            None => k.last().copied().unwrap_or(PanKey {
                frame: 0,
                azimuth: 0.0,
                elevation: 0.0,
                spread: 0.0,
                divergence: 0.0,
                lfe_db: -100.0,
                lfe_only: false,
            }),
            Some(0) => k[0],
            Some(i) => {
                let (a, b) = (&k[i - 1], &k[i]);
                PanKey::mix(
                    a,
                    b,
                    (frame - a.frame) as f32 / (b.frame - a.frame).max(1) as f32,
                )
            }
        }
    }

    /// Gains of one source at `azimuth` with the other values of `p`, into every output channel.
    fn source(&self, azimuth: f32, p: &PanKey) -> Gains {
        let lay = &self.layout;
        let mut power: Gains = [0.0; MAX_PAN_CHANNELS];
        let lfe = if p.lfe_db <= -99.9 {
            0.0
        } else {
            10f32.powf(p.lfe_db / 20.0)
        };
        if !p.lfe_only {
            let (el, hi) = {
                let e = (p.elevation.clamp(0.0, 90.0) / 90.0) * std::f32::consts::FRAC_PI_2;
                if lay.height.is_empty() {
                    (1.0, 0.0)
                } else {
                    (e.cos() * e.cos(), e.sin() * e.sin())
                }
            };
            // spread: a fan of sources around the azimuth, their powers averaged
            let fan = if p.spread > 0.5 { 9 } else { 1 };
            let reach = p.spread.clamp(0.0, 100.0) / 100.0 * 90.0;
            for i in 0..fan {
                let off = if fan == 1 {
                    0.0
                } else {
                    (i as f32 / (fan - 1) as f32 * 2.0 - 1.0) * reach
                };
                let w = 1.0 / fan as f32;
                ring_power(&lay.ear, azimuth + off, &mut power, w * el);
                ring_power(&lay.height, azimuth + off, &mut power, w * hi);
            }
            // divergence: towards equal power on all speakers of each ring
            let d = p.divergence.clamp(0.0, 100.0) / 100.0;
            if d > 0.0 {
                for (ring, share) in [(&lay.ear, el), (&lay.height, hi)] {
                    for (ch, _) in ring.iter() {
                        power[*ch] = (1.0 - d) * power[*ch] + d * share / ring.len() as f32;
                    }
                }
            }
        }
        let mut g: Gains = [0.0; MAX_PAN_CHANNELS];
        for (c, p) in power.iter().enumerate() {
            g[c] = p.sqrt();
        }
        if let Some(l) = lay.lfe {
            g[l] = lfe;
        }
        g
    }

    /// Gains of the source channels of a layer at `frame`: one source for mono; for stereo the
    /// left and right at 30 degrees to either side of the azimuth (so a stereo pair keeps its
    /// sides when it moves to the back). An LFE send of a stereo pair is summed at -3 dB each.
    pub fn gains(&self, frame: u32, stereo: bool) -> [Gains; 2] {
        let p = self.at(frame);
        let mut out = [[0.0; MAX_PAN_CHANNELS]; 2];
        if stereo {
            // the pair keeps its left and right when it moves to the back; passing the side the
            // image narrows to a point and opens again mirrored
            let side = (2.0 * p.azimuth.to_radians().cos()).clamp(-1.0, 1.0) * 30.0;
            out[0] = self.source(wrap(p.azimuth - side), &p);
            out[1] = self.source(wrap(p.azimuth + side), &p);
            if let Some(l) = self.layout.lfe {
                out[0][l] *= std::f32::consts::FRAC_1_SQRT_2;
                out[1][l] *= std::f32::consts::FRAC_1_SQRT_2;
            }
        } else {
            out[0] = self.source(p.azimuth, &p);
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(az: f32) -> PanKey {
        PanKey {
            frame: 0,
            azimuth: az,
            elevation: 0.0,
            spread: 0.0,
            divergence: 0.0,
            lfe_db: -100.0,
            lfe_only: false,
        }
    }

    fn pan(ch: usize, keys: Vec<PanKey>) -> Pan {
        Pan {
            layout: layout(ch).unwrap(),
            keys,
        }
    }

    fn power(g: &Gains) -> f32 {
        g.iter().map(|x| x * x).sum()
    }

    #[test]
    fn a_source_on_a_speaker_feeds_only_that_speaker() {
        let p = pan(6, vec![key(0.0)]);
        let g = p.gains(0, false)[0];
        assert!((g[2] - 1.0).abs() < 1e-5);
        assert!(g[0] < 1e-5 && g[1] < 1e-5 && g[4] < 1e-5);
        let g = pan(6, vec![key(-110.0)]).gains(0, false)[0];
        assert!((g[4] - 1.0).abs() < 1e-5);
    }

    #[test]
    fn the_power_is_constant_around_the_ring_with_and_without_spread_and_divergence() {
        for ch in [3, 6, 8, 10, 12] {
            for (spread, div, el) in [
                (0.0, 0.0, 0.0),
                (60.0, 0.0, 0.0),
                (0.0, 50.0, 0.0),
                (0.0, 100.0, 0.0),
                (40.0, 100.0, 0.0),
                (30.0, 30.0, 45.0),
            ] {
                for az in (-180..180).step_by(7) {
                    let mut k = key(az as f32);
                    k.spread = spread;
                    k.divergence = div;
                    k.elevation = el;
                    let g = pan(ch, vec![k]).gains(0, false)[0];
                    assert!(
                        (power(&g) - 1.0).abs() < 1e-3,
                        "{ch} ch az {az}: {}",
                        power(&g)
                    );
                }
            }
        }
    }

    #[test]
    fn full_divergence_is_equal_on_the_ring_and_height_moves_to_the_tops() {
        let mut k = key(40.0);
        k.divergence = 100.0;
        let g = pan(6, vec![k]).gains(0, false)[0];
        assert!((g[0] - g[2]).abs() < 1e-5 && (g[2] - g[4]).abs() < 1e-5 && g[3] == 0.0);
        let mut k = key(20.0);
        k.elevation = 90.0;
        let g = pan(12, vec![k]).gains(0, false)[0];
        assert!(g[0] < 1e-5 && g[2] < 1e-5 && g[8] + g[9] > 0.9);
        // without height speakers the elevation changes nothing
        let g = pan(6, vec![k]).gains(0, false)[0];
        assert!((power(&g) - 1.0).abs() < 1e-3);
    }

    #[test]
    fn full_divergence_gives_every_speaker_of_a_ring_the_same_power_for_any_layout() {
        for ch in [3, 6, 8, 10, 12] {
            for az in [-170.0, -90.0, 0.0, 33.0, 120.0] {
                let mut k = key(az);
                k.divergence = 100.0;
                let g = pan(ch, vec![k]).gains(0, false)[0];
                let lay = layout(ch).expect("layout");
                let first = g[lay.ear[0].0];
                for (c, _) in lay.ear.iter() {
                    assert!((g[*c] - first).abs() < 1e-5, "{ch} ch az {az}");
                }
                assert!((power(&g) - 1.0).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn lfe_send_and_lfe_only() {
        let mut k = key(0.0);
        k.lfe_db = -6.0;
        let g = pan(6, vec![k]).gains(0, false)[0];
        assert!((g[3] - 0.501_187).abs() < 1e-4);
        k.lfe_only = true;
        let g = pan(6, vec![k]).gains(0, false)[0];
        assert!(g[2] == 0.0 && g[0] == 0.0 && g[3] > 0.5);
    }

    #[test]
    fn a_stereo_pair_keeps_its_sides_at_the_back_and_the_azimuth_moves_over_time() {
        let p = pan(6, vec![key(180.0)]);
        let g = p.gains(0, true);
        // left channel on the left surround, right on the right
        assert!(g[0][4] > g[0][5] && g[1][5] > g[1][4]);
        let mut a = key(-90.0);
        a.frame = 0;
        let mut b = key(90.0);
        b.frame = 100;
        let p = pan(6, vec![a, b]);
        assert_eq!(p.at(50).azimuth, 0.0);
        assert_eq!(p.at(500).azimuth, 90.0);
        assert!(layout(2).is_none() && layout(4).is_none());
    }
}
