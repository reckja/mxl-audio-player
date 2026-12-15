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

#[derive(Debug, Serialize, Deserialize)]
struct Sidecar {
    version: u32,
    frames: u64,
    markers: Vec<Marker>,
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
    let Ok(text) = std::fs::read_to_string(sidecar_path(library, name)) else {
        return Vec::new();
    };
    match serde_json::from_str::<Sidecar>(&text) {
        Ok(s) if s.version == 1 && s.frames == frames => {
            check(s.markers, frames).unwrap_or_default()
        }
        _ => Vec::new(),
    }
}

/// Replace the markers of a file (an empty list removes the sidecar). Written to a temporary file first.
pub fn save(library: &Path, name: &str, frames: u64, list: &[Marker]) -> std::io::Result<()> {
    let path = sidecar_path(library, name);
    if list.is_empty() {
        return match std::fs::remove_file(&path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let text = serde_json::to_string_pretty(&Sidecar {
        version: 1,
        frames,
        markers: list.to_vec(),
    })
    .map_err(std::io::Error::other)?;
    let tmp = path.with_extension("json.part");
    std::fs::write(&tmp, text)?;
    std::fs::rename(&tmp, &path)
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
}
