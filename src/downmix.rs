//! Stereo downmix for monitoring in the browser, in the format of the platform's audio mixer (AMX):
//! one preset with a matrix per pair of formats, `gains_db[output channel][input channel]`, muted
//! cells as the string `"-inf"`. The monitor needs the matrices into `stereo`; for formats the
//! preset does not list, the ITU-R BS.775 reference applies (centre and surrounds at -3 dB, LFE
//! left out). A preset exported from the mixer can be loaded as it is.

use serde::{Deserialize, Serialize};

use crate::engine::{Shared, DOWNMIX_CHANNELS};

const K: f32 = std::f32::consts::FRAC_1_SQRT_2;

/// A gain in dB: a number, or the string `"-inf"` for muted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Db(pub f64);

impl Db {
    pub fn linear(self) -> f32 {
        if self.0 == f64::NEG_INFINITY {
            0.0
        } else {
            10f64.powf(self.0 / 20.0) as f32
        }
    }

    fn of(lin: f32) -> Self {
        if lin <= 0.0 {
            Self(f64::NEG_INFINITY)
        } else {
            Self(20.0 * f64::from(lin).log10())
        }
    }
}

impl Serialize for Db {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        if self.0 == f64::NEG_INFINITY {
            s.serialize_str("-inf")
        } else {
            s.serialize_f64(self.0)
        }
    }
}

impl<'de> Deserialize<'de> for Db {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        #[serde(untagged)]
        enum V {
            N(f64),
            S(String),
        }
        match V::deserialize(d)? {
            V::N(n) => Ok(Self(n)),
            V::S(s) if s.eq_ignore_ascii_case("-inf") => Ok(Self(f64::NEG_INFINITY)),
            V::S(s) => Err(serde::de::Error::custom(format!(
                "gain {s:?}: a number in dB or \"-inf\""
            ))),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Matrix {
    pub from: String,
    pub to: String,
    /// `[output channel (to)][input channel (from)]`
    pub gains_db: Vec<Vec<Db>>,
}

/// A downmix preset as the mixer exports it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Downmix {
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub name: String,
    /// Kept for the round trip; the monitor does not normalise.
    #[serde(default)]
    pub normalise: bool,
    #[serde(default = "reference")]
    pub rules: String,
    #[serde(default)]
    pub matrices: Vec<Matrix>,
}

fn reference() -> String {
    "reference".into()
}

/// Channel count of a format name (`mono`, `stereo`, `3.0`, `5.1`, `7.1`, `5.1.4`, `7.1.4`).
pub fn channels_of(format: &str) -> Option<usize> {
    Some(match format {
        "mono" => 1,
        "stereo" => 2,
        "3.0" => 3,
        "5.1" => 6,
        "7.1" => 8,
        "5.1.4" => 10,
        "7.1.4" => 12,
        _ => return None,
    })
}

/// Reference gains (linear) of a format into left and right.
/// Orders: 5.1 `L R C LFE Ls Rs`; 7.1 `L R C LFE Lss Rss Lrs Rrs`; 5.1.4 `L R C LFE Ls Rs Ltf Rtf Ltr Rtr`;
/// 7.1.4 `L R C LFE Lss Rss Lrs Rrs Ltf Rtf Ltr Rtr`.
fn reference_rows(n: usize) -> (Vec<f32>, Vec<f32>) {
    let h = 0.5;
    let (l, r): (&[f32], &[f32]) = match n {
        1 => (&[1.0], &[1.0]),
        2 => (&[1.0, 0.0], &[0.0, 1.0]),
        3 => (&[1.0, 0.0, K], &[0.0, 1.0, K]),
        6 => (&[1.0, 0.0, K, 0.0, K, 0.0], &[0.0, 1.0, K, 0.0, 0.0, K]),
        8 => (
            &[1.0, 0.0, K, 0.0, K, 0.0, K, 0.0],
            &[0.0, 1.0, K, 0.0, 0.0, K, 0.0, K],
        ),
        10 => (
            &[1.0, 0.0, K, 0.0, K, 0.0, h, 0.0, h, 0.0],
            &[0.0, 1.0, K, 0.0, 0.0, K, 0.0, h, 0.0, h],
        ),
        12 => (
            &[1.0, 0.0, K, 0.0, K, 0.0, K, 0.0, h, 0.0, h, 0.0],
            &[0.0, 1.0, K, 0.0, 0.0, K, 0.0, K, 0.0, h, 0.0, h],
        ),
        // unknown layouts alternate left and right
        _ => {
            let l: Vec<f32> = (0..n).map(|c| if c % 2 == 0 { K } else { 0.0 }).collect();
            let r: Vec<f32> = (0..n).map(|c| if c % 2 == 1 { K } else { 0.0 }).collect();
            return (l, r);
        }
    };
    (l.to_vec(), r.to_vec())
}

/// The reference preset (what applies where a preset has no matrix).
pub fn defaults() -> Downmix {
    let formats = ["mono", "stereo", "3.0", "5.1", "7.1", "5.1.4", "7.1.4"];
    let matrices = formats
        .iter()
        .map(|f| {
            let (l, r) = reference_rows(channels_of(f).unwrap_or(2));
            Matrix {
                from: (*f).into(),
                to: "stereo".into(),
                gains_db: vec![
                    l.into_iter().map(Db::of).collect(),
                    r.into_iter().map(Db::of).collect(),
                ],
            }
        })
        .collect();
    Downmix {
        id: "reference".into(),
        name: "Reference (ITU-R BS.775)".into(),
        normalise: false,
        rules: reference(),
        matrices,
    }
}

impl Downmix {
    /// Accept a preset, or the mixer's whole settings: `{"presets": [...], "settings":
    /// {"downmix_set": id}}` (the preset with that id, else the first).
    pub fn from_json(v: serde_json::Value) -> Result<Self, String> {
        let preset = match v.get("presets").and_then(|p| p.as_array()) {
            Some(list) => {
                let want = v
                    .pointer("/settings/downmix_set")
                    .and_then(|s| s.as_str())
                    .unwrap_or("");
                list.iter()
                    .find(|p| p.get("id").and_then(|i| i.as_str()) == Some(want))
                    .or_else(|| list.first())
                    .cloned()
                    .ok_or("no preset in the file")?
            }
            None => v,
        };
        let d: Self = serde_json::from_value(preset).map_err(|e| e.to_string())?;
        d.validate()?;
        Ok(d)
    }

    pub fn validate(&self) -> Result<(), String> {
        for m in &self.matrices {
            let from =
                channels_of(&m.from).ok_or_else(|| format!("unknown format {:?}", m.from))?;
            let to = channels_of(&m.to).ok_or_else(|| format!("unknown format {:?}", m.to))?;
            if m.gains_db.len() != to || m.gains_db.iter().any(|r| r.len() != from) {
                return Err(format!(
                    "{} to {}: {to} rows of {from} gains each",
                    m.from, m.to
                ));
            }
            let bad = m
                .gains_db
                .iter()
                .flatten()
                .any(|g| g.0.is_nan() || g.0 == f64::INFINITY || g.0 > 24.0);
            if bad {
                return Err(format!(
                    "{} to {}: gains are -inf or up to +24 dB",
                    m.from, m.to
                ));
            }
        }
        Ok(())
    }

    /// Hand the reference and then this preset's matrices into stereo to the audio thread.
    pub fn apply(&self, shared: &Shared) {
        for n in 1..=DOWNMIX_CHANNELS {
            let (l, r) = reference_rows(n);
            shared.set_downmix(n, &l, &r);
        }
        for m in &self.matrices {
            if m.to != "stereo" {
                continue;
            }
            let Some(n) = channels_of(&m.from) else {
                continue;
            };
            let row = |i: usize| m.gains_db[i].iter().map(|g| g.linear()).collect::<Vec<_>>();
            shared.set_downmix(n, &row(0), &row(1));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AMX: &str = r#"{"id":"parametric","name":"BS.775","normalise":false,"rules":"reference","matrices":[
      {"from":"7.1.4","to":"stereo","gains_db":[
        [0.0,"-inf",-3.0102999566398116,"-inf",-6.0205999132796215,"-inf",-6.0205999132796215,"-inf",-3.0102999566398116,"-inf",-6.0205999132796215,"-inf"],
        ["-inf",0.0,-3.0102999566398116,"-inf","-inf",-6.0205999132796215,"-inf",-6.0205999132796215,"-inf",-3.0102999566398116,"-inf",-6.0205999132796215]]}]}"#;

    #[test]
    fn the_defaults_are_valid_and_round_trip() {
        let d = defaults();
        d.validate().unwrap();
        let back: Downmix = serde_json::from_str(&serde_json::to_string(&d).unwrap()).unwrap();
        assert_eq!(back.matrices.len(), d.matrices.len());
        assert_eq!(back.matrices[0].gains_db[0][0].linear(), 1.0);
    }

    #[test]
    fn a_preset_of_the_mixer_loads_and_its_gains_are_linear() {
        let d = Downmix::from_json(serde_json::from_str(AMX).unwrap()).unwrap();
        assert_eq!((d.id.as_str(), d.matrices.len()), ("parametric", 1));
        let g = &d.matrices[0].gains_db[0];
        assert_eq!(g[1].linear(), 0.0, "-inf is silent");
        assert!((g[2].linear() - K).abs() < 1e-6);
        assert!((g[4].linear() - 0.5).abs() < 1e-6);
        // the whole settings with the active preset chosen by id
        let whole = serde_json::json!({"presets":[{"id":"a","name":"A"},serde_json::from_str::<serde_json::Value>(AMX).unwrap()],"settings":{"downmix_set":"parametric"}});
        assert_eq!(Downmix::from_json(whole).unwrap().id, "parametric");
    }

    #[test]
    fn an_edited_preset_survives_export_and_import_unchanged() {
        let mut d = defaults();
        d.id = "mine".into();
        d.name = "Mine".into();
        // 5.1: the LFE into the left ear at -6 dB, the centre muted on the right
        let m = d.matrices.iter_mut().find(|m| m.from == "5.1").unwrap();
        m.gains_db[0][3] = Db(-6.0);
        m.gains_db[1][2] = Db(f64::NEG_INFINITY);
        let text = serde_json::to_string_pretty(&d).unwrap();
        assert!(text.contains("\"-inf\""), "muted cells are the string -inf");
        let back = Downmix::from_json(serde_json::from_str(&text).unwrap()).unwrap();
        assert_eq!(back, d);
        // inside the mixer's whole settings as well
        let whole = serde_json::json!({"presets":[serde_json::to_value(&d).unwrap()],"settings":{"downmix_set":"mine"}});
        assert_eq!(Downmix::from_json(whole).unwrap(), d);
    }

    #[test]
    fn gains_that_are_too_loud_or_not_numbers_are_refused() {
        let bad = |g: &str| {
            let s = format!(
                r#"{{"matrices":[{{"from":"mono","to":"stereo","gains_db":[[{g}],[0]]}}]}}"#
            );
            Downmix::from_json(serde_json::from_str(&s).unwrap()).is_err()
        };
        assert!(bad("24.5"));
        assert!(bad("\"inf\""));
        assert!(bad("\"loud\""));
        assert!(!bad("24"));
        assert!(!bad("\"-INF\""));
    }

    #[test]
    fn wrong_presets_are_refused() {
        let bad = |s: &str| Downmix::from_json(serde_json::from_str(s).unwrap()).is_err();
        assert!(bad(
            r#"{"matrices":[{"from":"9.9","to":"stereo","gains_db":[[0],[0]]}]}"#
        ));
        assert!(bad(
            r#"{"matrices":[{"from":"5.1","to":"stereo","gains_db":[[0],[0]]}]}"#
        ));
        assert!(bad(
            r#"{"matrices":[{"from":"mono","to":"stereo","gains_db":[["x"],[0]]}]}"#
        ));
    }
}
