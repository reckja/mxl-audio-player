//! Presets of the routing matrix of a layer (cells for `LayerDef::routing`).
//!
//! Pure functions: they only compute the sparse cell list; the session checks it like any other
//! routing when the cue is saved or played. Channel orders: the ITU/SMPTE order of an output and
//! of a file is `L R C LFE Ls Rs`; the film order of a file is `L C R Ls Rs LFE`.

use crate::session::RouteCell;

/// The preset names the API knows.
pub const PRESETS: [&str; 5] = [
    "one_to_one",
    "itu_5_1",
    "film_5_1",
    "mono_to_stereo",
    "stereo_to_mono",
];

/// Level of a channel that is split or summed (about −3 dB).
const HALF_DB: f32 = -3.0;

fn cell(file_ch: usize, output: &str, out_ch: usize, gain_db: f32) -> RouteCell {
    RouteCell {
        file_ch: file_ch as u8,
        output: output.to_string(),
        out_ch: out_ch as u8,
        gain_db,
    }
}

/// Cells for `preset` for a file with `file_channels` channels onto `output` that has
/// `out_channels` channels.
///
/// * `one_to_one`: channel n to channel n (as far as both have one)
/// * `itu_5_1`: a 5.1 file in the order L R C LFE Ls Rs onto an output of that order
/// * `film_5_1`: a 5.1 file in the film order L C R Ls Rs LFE onto the output order L R C LFE Ls Rs
/// * `mono_to_stereo`: the one channel on both sides, −3 dB each
/// * `stereo_to_mono`: both channels summed on the one channel, −3 dB each
pub fn cells(
    preset: &str,
    file_channels: usize,
    output: &str,
    out_channels: usize,
) -> Result<Vec<RouteCell>, String> {
    let need = |fc: usize, oc: usize, what: &str| -> Result<(), String> {
        if file_channels != fc {
            return Err(format!(
                "preset {preset} is for a file with {fc} channels ({what}), this one has {file_channels}"
            ));
        }
        if out_channels < oc {
            return Err(format!(
                "preset {preset} needs an output with at least {oc} channels, {output} has {out_channels}"
            ));
        }
        Ok(())
    };
    if file_channels == 0 {
        return Err("a file has at least one channel".into());
    }
    match preset {
        "one_to_one" => Ok((0..file_channels.min(out_channels))
            .map(|i| cell(i, output, i, 0.0))
            .collect()),
        "itu_5_1" => {
            need(6, 6, "L R C LFE Ls Rs")?;
            Ok((0..6).map(|i| cell(i, output, i, 0.0)).collect())
        }
        "film_5_1" => {
            need(6, 6, "L C R Ls Rs LFE")?;
            // file L C R Ls Rs LFE -> output channel L R C LFE Ls Rs
            Ok([0usize, 2, 1, 4, 5, 3]
                .iter()
                .enumerate()
                .map(|(f, &o)| cell(f, output, o, 0.0))
                .collect())
        }
        "mono_to_stereo" => {
            need(1, 2, "mono")?;
            Ok(vec![
                cell(0, output, 0, HALF_DB),
                cell(0, output, 1, HALF_DB),
            ])
        }
        "stereo_to_mono" => {
            need(2, 1, "stereo")?;
            Ok(vec![
                cell(0, output, 0, HALF_DB),
                cell(1, output, 0, HALF_DB),
            ])
        }
        other => Err(format!(
            "unknown preset {other:?} (one of {})",
            PRESETS.join(", ")
        )),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pairs(c: &[RouteCell]) -> Vec<(u8, u8)> {
        c.iter().map(|c| (c.file_ch, c.out_ch)).collect()
    }

    #[test]
    fn one_to_one_stops_at_the_shorter_side() {
        let c = cells("one_to_one", 8, "main", 6).unwrap();
        assert_eq!(c.len(), 6);
        assert!(c.iter().all(|c| c.file_ch == c.out_ch && c.gain_db == 0.0));
        assert_eq!(cells("one_to_one", 2, "main", 6).unwrap().len(), 2);
    }

    #[test]
    fn the_film_order_is_put_into_the_itu_order_of_the_output() {
        let c = cells("film_5_1", 6, "main", 6).unwrap();
        // L C R Ls Rs LFE -> L R C LFE Ls Rs
        assert_eq!(pairs(&c), [(0, 0), (1, 2), (2, 1), (3, 4), (4, 5), (5, 3)]);
        assert_eq!(
            pairs(&cells("itu_5_1", 6, "main", 8).unwrap()),
            [(0, 0), (1, 1), (2, 2), (3, 3), (4, 4), (5, 5)]
        );
    }

    #[test]
    fn mono_and_stereo_presets_use_minus_3_db() {
        let m = cells("mono_to_stereo", 1, "main", 2).unwrap();
        assert_eq!(pairs(&m), [(0, 0), (0, 1)]);
        assert!(m.iter().all(|c| c.gain_db == -3.0));
        let s = cells("stereo_to_mono", 2, "aux", 1).unwrap();
        assert_eq!(pairs(&s), [(0, 0), (1, 0)]);
        assert!(s.iter().all(|c| c.output == "aux"));
    }

    #[test]
    fn a_preset_that_does_not_fit_says_why() {
        assert!(cells("film_5_1", 2, "main", 6).is_err());
        assert!(cells("itu_5_1", 6, "main", 2).is_err());
        assert!(cells("mono_to_stereo", 1, "aux", 1).is_err());
        assert!(cells("nope", 1, "main", 2).is_err());
        assert!(cells("one_to_one", 0, "main", 2).is_err());
    }
}
