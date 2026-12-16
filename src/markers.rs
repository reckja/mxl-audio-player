//! Markers on an audio file («Refrain», «Einsatz»): positions in the file the user wants to see and to
//! jump to. They belong to the FILE, not to a cue: a hidden sidecar `.<file>.markers.json` next to the
//! audio file in the library (hidden files are skipped by the library scan). The audio file itself is never
//! changed and the markers do not change how anything plays.
//!
//! The sidecar remembers the frame count of the file it was made for; when the file is replaced by a file
//! of another length the markers are not offered any more (they would point to the wrong places).

use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

/// Most markers on one file.
pub const MAX_MARKERS: usize = 64;
/// Longest marker name in characters.
pub const MAX_NAME: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Marker {
    /// Frames (48 kHz) from the start of the file.
    pub position: u64,
    #[serde(default)]
    pub name: String,
}

/// A regular beat grid on a file: steady recorded music only (live music drifts). Optional part of the
/// sidecar; it only helps to see and to snap to beats, and to start a cue on the next beat or bar.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Grid {
    /// Beats per minute (20 to 400).
    pub bpm: f64,
    /// Frame (48 kHz) of the first beat (a downbeat).
    pub first_beat: u64,
    /// Beats in a bar (1 to 16).
    pub beats_per_bar: u32,
}

impl Grid {
    /// Frames from one beat to the next.
    pub fn period(&self) -> f64 {
        60.0 * 48_000.0 / self.bpm
    }
}

/// Check a grid for a file of `frames` frames.
pub fn check_grid(g: Grid, frames: u64) -> Result<Grid, String> {
    if !g.bpm.is_finite() || !(20.0..=400.0).contains(&g.bpm) {
        return Err("the tempo is between 20 and 400 bpm".into());
    }
    if !(1..=16).contains(&g.beats_per_bar) {
        return Err("a bar has 1 to 16 beats".into());
    }
    if g.first_beat > frames {
        return Err(format!(
            "the first beat is behind the end of the file ({frames} frames)"
        ));
    }
    Ok(Grid {
        bpm: (g.bpm * 1000.0).round() / 1000.0,
        ..g
    })
}

#[derive(Debug, Serialize, Deserialize)]
struct Sidecar {
    version: u32,
    frames: u64,
    #[serde(default)]
    markers: Vec<Marker>,
    /// Added later: old sidecars have none (version stays 1).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    grid: Option<Grid>,
}

fn read_sidecar(library: &Path, name: &str, frames: u64) -> Option<Sidecar> {
    let text = std::fs::read_to_string(sidecar_path(library, name)).ok()?;
    match serde_json::from_str::<Sidecar>(&text) {
        Ok(s) if s.version == 1 && s.frames == frames => Some(s),
        _ => None,
    }
}

fn write_sidecar(
    library: &Path,
    name: &str,
    frames: u64,
    markers: &[Marker],
    grid: Option<Grid>,
) -> std::io::Result<()> {
    let path = sidecar_path(library, name);
    if markers.is_empty() && grid.is_none() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let text = serde_json::to_string_pretty(&Sidecar {
        version: 1,
        frames,
        markers: markers.to_vec(),
        grid,
    })
    .map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.part");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)
}

/// The beat grid of a file made for a file of `frames` frames.
pub fn load_grid(library: &Path, name: &str, frames: u64) -> Option<Grid> {
    read_sidecar(library, name, frames)
        .and_then(|s| s.grid)
        .and_then(|g| check_grid(g, frames).ok())
}

/// Set (or with `None` remove) the beat grid; the markers stay.
pub fn save_grid(
    library: &Path,
    name: &str,
    frames: u64,
    grid: Option<Grid>,
) -> std::io::Result<()> {
    let markers = load(library, name, frames);
    write_sidecar(library, name, frames, &markers, grid)
}

/// `<dir of the file>/.<file name>.markers.json`
pub fn sidecar_path(library: &Path, name: &str) -> PathBuf {
    let p = library.join(name);
    let file = p
        .file_name()
        .map(|f| f.to_string_lossy().into_owned())
        .unwrap_or_default();
    p.with_file_name(format!(".{file}.markers.json"))
}

/// Check, trim and sort a list: positions inside the file, names short, no two markers on one frame.
pub fn check(mut list: Vec<Marker>, frames: u64) -> Result<Vec<Marker>, String> {
    if list.len() > MAX_MARKERS {
        return Err(format!("at most {MAX_MARKERS} markers per file"));
    }
    for m in &mut list {
        if m.position > frames {
            return Err(format!(
                "marker at frame {} is behind the end of the file ({frames} frames)",
                m.position
            ));
        }
        m.name = m.name.trim().to_string();
        if m.name.chars().count() > MAX_NAME {
            return Err(format!("a marker name has at most {MAX_NAME} characters"));
        }
        if m.name.chars().any(char::is_control) {
            return Err("a marker name has no control characters".into());
        }
    }
    list.sort_by_key(|m| m.position);
    if list.windows(2).any(|w| w[0].position == w[1].position) {
        return Err("two markers on the same position".into());
    }
    Ok(list)
}

/// The markers of a file made for a file of `frames` frames; none when there is no sidecar, it cannot be
/// read, or it was made for a file of another length.
pub fn load(library: &Path, name: &str, frames: u64) -> Vec<Marker> {
    read_sidecar(library, name, frames)
        .map(|s| check(s.markers, frames).unwrap_or_default())
        .unwrap_or_default()
}

/// Replace the markers of a file (an empty list removes the sidecar, unless there is a beat grid).
/// Written to a temporary file first.
pub fn save(library: &Path, name: &str, frames: u64, list: &[Marker]) -> std::io::Result<()> {
    let grid = load_grid(library, name, frames);
    write_sidecar(library, name, frames, list, grid)
}

/// Remove the sidecar of a deleted file.
pub fn remove(library: &Path, name: &str) {
    let _ = std::fs::remove_file(sidecar_path(library, name));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn m(position: u64, name: &str) -> Marker {
        Marker {
            position,
            name: name.into(),
        }
    }

    #[test]
    fn markers_are_sorted_trimmed_and_checked() {
        let ok = check(vec![m(500, " Refrain "), m(10, "")], 1000).unwrap();
        assert_eq!(ok, vec![m(10, ""), m(500, "Refrain")]);
        assert!(check(vec![m(1001, "")], 1000).is_err());
        assert!(check(vec![m(1000, "")], 1000).is_ok());
        assert!(check(vec![m(5, ""), m(5, "x")], 1000).is_err());
        assert!(check(vec![m(5, &"x".repeat(41))], 1000).is_err());
        assert!(check(vec![m(5, "a\nb")], 1000).is_err());
        let many: Vec<Marker> = (0..65).map(|i| m(i, "")).collect();
        assert!(check(many, 1000).is_err());
    }

    #[test]
    fn the_sidecar_survives_a_reload_and_follows_its_file() {
        let d = tempfile::tempdir().unwrap();
        std::fs::create_dir(d.path().join("sub")).unwrap();
        let name = "sub/song.wav";
        assert!(load(d.path(), name, 1000).is_empty());
        save(d.path(), name, 1000, &[m(10, "Intro"), m(700, "Refrain")]).unwrap();
        assert!(d.path().join("sub/.song.wav.markers.json").exists());
        assert_eq!(load(d.path(), name, 1000).len(), 2);
        assert_eq!(load(d.path(), name, 1000)[1], m(700, "Refrain"));
        // the file was replaced by a longer one: the markers are not offered
        assert!(load(d.path(), name, 2000).is_empty());
        // an empty list removes the sidecar
        save(d.path(), name, 1000, &[]).unwrap();
        assert!(!d.path().join("sub/.song.wav.markers.json").exists());
        save(d.path(), name, 1000, &[m(1, "")]).unwrap();
        remove(d.path(), name);
        assert!(load(d.path(), name, 1000).is_empty());
        // garbage is ignored
        std::fs::write(sidecar_path(d.path(), name), "not json").unwrap();
        assert!(load(d.path(), name, 1000).is_empty());
    }

    #[test]
    fn the_beat_grid_lives_in_the_sidecar_next_to_the_markers() {
        let d = tempfile::tempdir().unwrap();
        let name = "song.wav";
        let g = Grid {
            bpm: 120.0,
            first_beat: 480,
            beats_per_bar: 4,
        };
        assert!(load_grid(d.path(), name, 100_000).is_none());
        save_grid(d.path(), name, 100_000, Some(g)).unwrap();
        assert_eq!(load_grid(d.path(), name, 100_000), Some(g));
        // markers keep the grid and the grid keeps the markers
        save(d.path(), name, 100_000, &[m(10, "A")]).unwrap();
        assert_eq!(load_grid(d.path(), name, 100_000), Some(g));
        save_grid(d.path(), name, 100_000, None).unwrap();
        assert_eq!(load(d.path(), name, 100_000), vec![m(10, "A")]);
        save_grid(d.path(), name, 100_000, Some(g)).unwrap();
        save(d.path(), name, 100_000, &[]).unwrap();
        assert!(sidecar_path(d.path(), name).exists());
        save_grid(d.path(), name, 100_000, None).unwrap();
        assert!(!sidecar_path(d.path(), name).exists());
        // a sidecar of the old kind (no grid) still loads
        std::fs::write(
            sidecar_path(d.path(), name),
            r#"{"version":1,"frames":1000,"markers":[{"position":5,"name":"x"}]}"#,
        )
        .unwrap();
        assert_eq!(load(d.path(), name, 1000), vec![m(5, "x")]);
        assert!(load_grid(d.path(), name, 1000).is_none());
        // another length: nothing is offered
        save_grid(d.path(), name, 1000, Some(g)).unwrap();
        assert!(load_grid(d.path(), name, 2000).is_none());
    }

    #[test]
    fn a_grid_is_checked() {
        let g = |bpm, first_beat, beats_per_bar| Grid {
            bpm,
            first_beat,
            beats_per_bar,
        };
        assert!(check_grid(g(120.0, 0, 4), 1000).is_ok());
        assert!(check_grid(g(19.0, 0, 4), 1000).is_err());
        assert!(check_grid(g(401.0, 0, 4), 1000).is_err());
        assert!(check_grid(g(f64::NAN, 0, 4), 1000).is_err());
        assert!(check_grid(g(120.0, 1001, 4), 1000).is_err());
        assert!(check_grid(g(120.0, 0, 0), 1000).is_err());
        assert!(check_grid(g(120.0, 0, 17), 1000).is_err());
        assert_eq!(check_grid(g(120.00049, 0, 4), 1000).unwrap().bpm, 120.0);
    }
}
