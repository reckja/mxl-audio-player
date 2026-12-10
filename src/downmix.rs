//! Stereo downmix for monitoring in the browser: one gain per channel for the left and the right
//! ear, per channel count of the output. Defaults follow ITU-R BS.775 (centre and surrounds at
//! -3 dB, LFE left out); a JSON file or `PUT /api/v1/downmix` replaces any layout.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::engine::{Shared, DOWNMIX_CHANNELS};

pub const FORMAT: &str = "mxl-audio-player-downmix";
const K: f32 = std::f32::consts::FRAC_1_SQRT_2;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    /// Gain of each channel on the left ear.
    pub left: Vec<f32>,
    /// Gain of each channel on the right ear.
    pub right: Vec<f32>,
}

/// `{"format":"mxl-audio-player-downmix","version":1,"layouts":{"6":{"left":[..],"right":[..]}}}`
/// The keys of `layouts` are channel counts (1 to 16); counts that are not listed use the
/// defaults.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Downmix {
    pub format: String,
    pub version: u32,
    pub layouts: BTreeMap<String, Layout>,
}

fn layout(l: &[f32], r: &[f32]) -> Layout {
    Layout {
        left: l.to_vec(),
        right: r.to_vec(),
    }
}

/// Built-in layouts: 1 mono, 2 stereo, 6 (5.1: L R C LFE Ls Rs), 8 (7.1: L R C LFE Ls Rs Lb Rb),
/// 12 (7.1.4: L R C LFE Lss Rss Lrs Rrs Ltf Rtf Ltr Rtr). Any other count alternates left and
/// right at -3 dB.
pub fn defaults() -> Downmix {
    let h = 0.5;
    let mut layouts = BTreeMap::new();
    layouts.insert("1".into(), layout(&[1.0], &[1.0]));
    layouts.insert("2".into(), layout(&[1.0, 0.0], &[0.0, 1.0]));
    layouts.insert(
        "6".into(),
        layout(&[1.0, 0.0, K, 0.0, K, 0.0], &[0.0, 1.0, K, 0.0, 0.0, K]),
    );
    layouts.insert(
        "8".into(),
        layout(
            &[1.0, 0.0, K, 0.0, K, 0.0, K, 0.0],
            &[0.0, 1.0, K, 0.0, 0.0, K, 0.0, K],
        ),
    );
    layouts.insert(
        "12".into(),
        layout(
            &[1.0, 0.0, K, 0.0, K, 0.0, K, 0.0, h, 0.0, h, 0.0],
            &[0.0, 1.0, K, 0.0, 0.0, K, 0.0, K, 0.0, h, 0.0, h],
        ),
    );
    Downmix {
        format: FORMAT.into(),
        version: 1,
        layouts,
    }
}

impl Downmix {
    pub fn validate(&self) -> Result<(), String> {
        if self.format != FORMAT || self.version != 1 {
            return Err(format!("expected format {FORMAT} version 1"));
        }
        for (k, l) in &self.layouts {
            let n: usize = k
                .parse()
                .map_err(|_| format!("layout key {k:?} is not a channel count"))?;
            if !(1..=DOWNMIX_CHANNELS).contains(&n) {
                return Err(format!("channel count {n}: 1 to {DOWNMIX_CHANNELS}"));
            }
            if l.left.len() != n || l.right.len() != n {
                return Err(format!("layout {n}: left and right need {n} gains each"));
            }
            if l.left
                .iter()
                .chain(&l.right)
                .any(|g| !g.is_finite() || g.abs() > 4.0)
            {
                return Err(format!(
                    "layout {n}: gains must be numbers between -4 and 4"
                ));
            }
        }
        Ok(())
    }

    /// Hand the defaults and then these layouts to the audio thread.
    pub fn apply(&self, shared: &Shared) {
        for n in 3..=DOWNMIX_CHANNELS {
            // channel counts without a layout alternate left and right
            let left: Vec<f32> = (0..n).map(|c| if c % 2 == 0 { K } else { 0.0 }).collect();
            let right: Vec<f32> = (0..n).map(|c| if c % 2 == 1 { K } else { 0.0 }).collect();
            shared.set_downmix(n, &left, &right);
        }
        for (k, l) in &defaults().layouts {
            if let Ok(n) = k.parse() {
                shared.set_downmix(n, &l.left, &l.right);
            }
        }
        for (k, l) in &self.layouts {
            if let Ok(n) = k.parse() {
                shared.set_downmix(n, &l.left, &l.right);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_defaults_are_valid() {
        defaults().validate().unwrap();
    }

    #[test]
    fn wrong_layouts_are_refused() {
        let mut d = defaults();
        d.layouts.insert("6".into(), layout(&[1.0], &[1.0]));
        assert!(d.validate().is_err());
        let mut d = defaults();
        d.layouts.insert("x".into(), layout(&[1.0], &[1.0]));
        assert!(d.validate().is_err());
        let mut d = defaults();
        d.layouts
            .insert("20".into(), layout(&[0.0; 20], &[0.0; 20]));
        assert!(d.validate().is_err());
        let mut d = defaults();
        d.format = "x".into();
        assert!(d.validate().is_err());
    }
}
