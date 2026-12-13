//! Files under `STATE_DIR` (V11): written atomically, never half.

use std::io::Write;
use std::path::Path;

use mxl_nmos::SavedConnection;

use crate::outputs::OutputDef;

/// Write `bytes` to `path` through a temporary file and a rename.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let tmp = path.with_extension("tmp");
    let mut file = std::fs::File::create(&tmp).map_err(|e| format!("{}: {e}", tmp.display()))?;
    file.write_all(bytes)
        .and_then(|()| file.sync_all())
        .map_err(|e| format!("{}: {e}", tmp.display()))?;
    std::fs::rename(&tmp, path).map_err(|e| format!("{}: {e}", path.display()))
}

/// The state directory must exist and be writable (else exit 78).
pub fn check_dir(dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(dir).map_err(|e| format!("STATE_DIR {}: {e}", dir.display()))?;
    let probe = dir.join(".write-test");
    write_atomic(&probe, b"ok").map_err(|e| format!("STATE_DIR is not writable: {e}"))?;
    let _ = std::fs::remove_file(probe);
    Ok(())
}

pub fn save_connections(dir: &Path, all: &[SavedConnection]) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(all).map_err(|e| e.to_string())?;
    write_atomic(&dir.join("nmos-connections.json"), &json)
}

pub fn load_connections(dir: &Path) -> Vec<SavedConnection> {
    std::fs::read(dir.join("nmos-connections.json"))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

/// The show: outputs, players, cues, mode. Written after every change.
pub fn save_show(dir: &Path, show: &crate::session::ShowFile) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(show).map_err(|e| e.to_string())?;
    write_atomic(&dir.join("show.json"), &json)
}

/// `Ok(None)` when there is no show yet.
pub fn load_show(dir: &Path) -> Result<Option<crate::session::ShowFile>, String> {
    match std::fs::read(dir.join("show.json")) {
        Ok(bytes) => {
            let mut show: crate::session::ShowFile =
                serde_json::from_slice(&bytes).map_err(|e| format!("show.json: {e}"))?;
            // a show from before 0.2.0 shares outputs between players: give every output one player
            crate::ownership::migrate(&mut show).map_err(|e| format!("show.json: {e}"))?;
            Ok(Some(show))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!("show.json: {e}")),
    }
}

/// The outputs of the player. Until the show is stored (step 5) this file is the
/// only place that keeps them (deviation D3 in IMPLEMENTATION_PLAN.md).
pub fn save_outputs(dir: &Path, outputs: &[OutputDef]) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(outputs).map_err(|e| e.to_string())?;
    write_atomic(&dir.join("outputs.json"), &json)
}

pub fn load_outputs(dir: &Path) -> Result<Vec<OutputDef>, String> {
    match std::fs::read(dir.join("outputs.json")) {
        Ok(bytes) => serde_json::from_slice(&bytes).map_err(|e| format!("outputs.json: {e}")),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(e) => Err(format!("outputs.json: {e}")),
    }
}

/// The stereo downmix of the monitor; `None` when there is none (the defaults apply).
pub fn load_downmix(dir: &Path) -> Option<crate::downmix::Downmix> {
    let d: crate::downmix::Downmix =
        serde_json::from_slice(&std::fs::read(dir.join("downmix.json")).ok()?).ok()?;
    d.validate().ok()?;
    Some(d)
}

pub fn save_downmix(dir: &Path, d: &crate::downmix::Downmix) -> Result<(), String> {
    let json = serde_json::to_vec_pretty(d).map_err(|e| e.to_string())?;
    write_atomic(&dir.join("downmix.json"), &json)
}
