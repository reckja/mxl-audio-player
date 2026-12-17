//! Export and import of the whole configuration (V10): one JSON document, and a ZIP package
//! with the audio files. Checksums are SHA-256; nothing secret is ever exported.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::outputs::OutputDef;
use crate::session::{Error, Mode, ShowFile, ShowPlayer, SHOW_VERSION};

pub const FORMAT: &str = "mxl-audio-player-config";
pub const VERSION: u32 = 1;
/// More entries than this in a package are refused.
pub const MAX_ZIP_ENTRIES: usize = 10_000;
/// One unpacked file and all of them together (a zip bomb stays far below the disk).
#[cfg(not(test))]
pub const MAX_ZIP_ENTRY_BYTES: u64 = 4 << 30;
#[cfg(not(test))]
pub const MAX_ZIP_TOTAL_BYTES: u64 = 32 << 30;
#[cfg(test)]
pub const MAX_ZIP_ENTRY_BYTES: u64 = 8 << 20;
#[cfg(test)]
pub const MAX_ZIP_TOTAL_BYTES: u64 = 24 << 20;
/// Name of the hidden directory in the library for uploads and packages in flight.
pub const UPLOADS: &str = ".uploads";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FileRef {
    /// Relative path in the library.
    pub name: String,
    pub size: u64,
    /// Hex SHA-256; empty when the file was missing at export.
    pub sha256: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub struct ConfigDoc {
    pub format: String,
    pub version: u32,
    /// Read-only facts about the instance that matter for a show. Never secrets.
    #[serde(default)]
    pub settings: Value,
    pub outputs: Vec<OutputDef>,
    pub players: Vec<ShowPlayer>,
    #[serde(default)]
    pub files: Vec<FileRef>,
}

type Cache = HashMap<(PathBuf, u64, Option<SystemTime>), String>;

/// SHA-256 of a file, remembered per (path, size, modification time).
pub fn sha256_file(path: &Path) -> std::io::Result<String> {
    static CACHE: LazyLock<Mutex<Cache>> = LazyLock::new(Default::default);
    let meta = std::fs::metadata(path)?;
    let key = (path.to_path_buf(), meta.len(), meta.modified().ok());
    if let Some(h) = CACHE.lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        return Ok(h.clone());
    }
    let h = sha256_reader(&mut std::fs::File::open(path)?)?;
    CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, h.clone());
    Ok(h)
}

fn sha256_reader(r: &mut impl Read) -> std::io::Result<String> {
    let mut hasher = Sha256::new();
    let mut buf = vec![0u8; 1 << 20];
    loop {
        let n = r.read(&mut buf)?;
        if n == 0 {
            break;
        }
        hasher.update(&buf[..n]);
    }
    Ok(hasher
        .finalize()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect())
}

/// The references of `names` (missing files get size 0 and an empty checksum).
pub fn file_refs(dir: &Path, names: &[String]) -> Vec<FileRef> {
    names
        .iter()
        .map(|name| {
            let path = dir.join(name);
            match (std::fs::metadata(&path), sha256_file(&path)) {
                (Ok(m), Ok(sha256)) => FileRef {
                    name: name.clone(),
                    size: m.len(),
                    sha256,
                },
                _ => FileRef {
                    name: name.clone(),
                    size: 0,
                    sha256: String::new(),
                },
            }
        })
        .collect()
}

pub fn export_doc(show: ShowFile, dir: &Path) -> ConfigDoc {
    let files = file_refs(dir, &show.files());
    ConfigDoc {
        format: FORMAT.into(),
        version: VERSION,
        settings: serde_json::json!({}),
        outputs: show.outputs,
        players: show.players,
        files,
    }
}

/// Accept the export document or the old bare show.
pub fn parse_doc(v: Value) -> Result<(ShowFile, Vec<FileRef>), Error> {
    let invalid = |e: serde_json::Error| Error::Invalid(format!("not a valid configuration: {e}"));
    if v.get("format").is_some() {
        if v["format"] != FORMAT {
            return Err(Error::Invalid(format!("format must be {FORMAT:?}")));
        }
        let version = v["version"].as_u64().unwrap_or(0);
        if version == 0 || version > u64::from(VERSION) {
            return Err(Error::Invalid(format!(
                "configuration version {version} is not supported (this player reads version {VERSION})"
            )));
        }
        let doc: ConfigDoc = serde_json::from_value(v).map_err(invalid)?;
        Ok((
            ShowFile {
                version: SHOW_VERSION,
                mode: Mode::Edit,
                outputs: doc.outputs,
                players: doc.players,
            },
            doc.files,
        ))
    } else {
        let show: ShowFile = serde_json::from_value(v).map_err(invalid)?;
        Ok((show, Vec::new()))
    }
}

#[derive(Debug, Default, PartialEq, Eq, Serialize)]
pub struct Mismatch {
    pub name: String,
    pub expected: String,
    pub found: String,
}

#[derive(Debug, Default)]
pub struct FileReport {
    pub missing: Vec<String>,
    pub mismatch: Vec<Mismatch>,
}

/// Which files the show needs are not in the library, and which differ from the checksum.
pub fn check_files(dir: &Path, needed: &[String], refs: &[FileRef], checksums: bool) -> FileReport {
    let mut r = FileReport::default();
    for name in needed {
        let path = dir.join(name);
        if !path.is_file() {
            r.missing.push(name.clone());
            continue;
        }
        let expected = refs.iter().find(|f| &f.name == name).map(|f| &f.sha256);
        if let (true, Some(exp)) = (checksums, expected) {
            if !exp.is_empty() {
                let found = sha256_file(&path).unwrap_or_default();
                if &found != exp {
                    r.mismatch.push(Mismatch {
                        name: name.clone(),
                        expected: exp.clone(),
                        found,
                    });
                }
            }
        }
    }
    r
}

/// Remove everything left in the upload directory (nothing is in flight at start-up).
pub fn cleanup_uploads(library: &Path) {
    let _ = std::fs::remove_dir_all(library.join(UPLOADS));
}

pub fn uploads_dir(library: &Path) -> std::io::Result<PathBuf> {
    let d = library.join(UPLOADS);
    std::fs::create_dir_all(&d)?;
    Ok(d)
}

/// Rewrite the file names in a show (after files were stored under another name).
pub fn rename_files(show: &mut ShowFile, map: &HashMap<String, String>) {
    for p in &mut show.players {
        let banks = p
            .banks
            .iter_mut()
            .flat_map(|b| b.pads.iter_mut().map(|d| &mut d.cue));
        for cue in p.cues.iter_mut().chain(banks) {
            for l in &mut cue.layers {
                if let Some(n) = map.get(&l.file) {
                    l.file = n.clone();
                }
            }
        }
    }
}

/// A free name next to `name`: `a.wav` becomes `a-2.wav`, `a-3.wav`, …
pub(crate) fn free_name(dir: &Path, name: &str) -> String {
    let p = Path::new(name);
    let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("file");
    let ext = p.extension().and_then(|s| s.to_str());
    let parent = p.parent().filter(|d| !d.as_os_str().is_empty());
    for n in 2.. {
        let file = match ext {
            Some(e) => format!("{stem}-{n}.{e}"),
            None => format!("{stem}-{n}"),
        };
        let cand = parent.map_or(file.clone(), |d| format!("{}/{file}", d.display()));
        if !dir.join(&cand).exists() {
            return cand;
        }
    }
    unreachable!()
}

/// Build the package ZIP at `out`: `config.json` and `audio/<name>` for every used file.
pub fn build_package(doc: &ConfigDoc, dir: &Path, out: &Path) -> Result<(), String> {
    use zip::write::SimpleFileOptions;
    use zip::CompressionMethod;
    let file = std::fs::File::create(out).map_err(|e| e.to_string())?;
    let mut zip = zip::ZipWriter::new(std::io::BufWriter::new(file));
    let json = serde_json::to_vec_pretty(doc).map_err(|e| e.to_string())?;
    zip.start_file(
        "config.json",
        SimpleFileOptions::default().compression_method(CompressionMethod::Deflated),
    )
    .map_err(|e| e.to_string())?;
    zip.write_all(&json).map_err(|e| e.to_string())?;
    for f in &doc.files {
        let path = dir.join(&f.name);
        let mut src = std::fs::File::open(&path).map_err(|e| format!("{}: {e}", f.name))?;
        zip.start_file(
            format!("audio/{}", f.name),
            SimpleFileOptions::default()
                .compression_method(CompressionMethod::Stored)
                .large_file(true),
        )
        .map_err(|e| e.to_string())?;
        std::io::copy(&mut src, &mut zip).map_err(|e| e.to_string())?;
    }
    zip.finish().map_err(|e| e.to_string())?;
    Ok(())
}

/// What a package import did to the library.
#[derive(Debug, Default)]
pub struct Extracted {
    pub show: Option<ShowFile>,
    /// Files newly stored (to remove again when the import fails afterwards).
    pub created: Vec<PathBuf>,
    pub skipped: usize,
    pub renamed: HashMap<String, String>,
    pub conflicts: Vec<String>,
}

#[derive(Debug)]
pub enum PackageError {
    /// 400
    Invalid(String),
    /// 409 with names
    Conflicts(Vec<String>),
}

fn is_audio_name(name: &str) -> bool {
    crate::decode::is_audio(Path::new(name))
}

/// Read a package: the configuration and the audio files. Files that are already in the
/// library with the same checksum are skipped; one with the same name and another checksum is
/// a conflict (refused, or stored under a free name with `rename`).
pub fn extract_package(
    zip_path: &Path,
    library: &Path,
    rename: bool,
) -> Result<Extracted, PackageError> {
    let bad = |m: String| PackageError::Invalid(m);
    let file = std::fs::File::open(zip_path).map_err(|e| bad(e.to_string()))?;
    let mut zip = zip::ZipArchive::new(std::io::BufReader::new(file))
        .map_err(|e| bad(format!("not a ZIP package: {e}")))?;
    if zip.len() > MAX_ZIP_ENTRIES {
        return Err(bad(format!("more than {MAX_ZIP_ENTRIES} entries")));
    }
    let doc: Value = {
        let mut entry = zip
            .by_name("config.json")
            .map_err(|_| bad("the package has no config.json".into()))?;
        if entry.size() > 64 << 20 {
            return Err(bad("config.json is too large".into()));
        }
        let mut buf = Vec::new();
        (&mut entry)
            .take((64 << 20) + 1)
            .read_to_end(&mut buf)
            .map_err(|e| bad(e.to_string()))?;
        if buf.len() > 64 << 20 {
            return Err(bad("config.json is too large".into()));
        }
        serde_json::from_slice(&buf).map_err(|e| bad(format!("config.json: {e}")))?
    };
    let (mut show, refs) = parse_doc(doc).map_err(|e| bad(e.to_string()))?;
    let tmp_dir = uploads_dir(library).map_err(|e| bad(e.to_string()))?;
    let mut out = Extracted::default();
    let mut result: Result<(), PackageError> = Ok(());
    let mut unpacked = 0u64;
    for i in 0..zip.len() {
        let mut entry = match zip.by_index(i) {
            Ok(e) => e,
            Err(e) => {
                result = Err(bad(e.to_string()));
                break;
            }
        };
        let Some(name) = entry.name().strip_prefix("audio/").map(str::to_string) else {
            continue;
        };
        if name.is_empty() || entry.is_dir() {
            continue;
        }
        if crate::session::ClipCache::check_name(&name).is_err() || !is_audio_name(&name) {
            result = Err(bad(format!("file name {name:?} is not allowed")));
            break;
        }
        if entry.size() > MAX_ZIP_ENTRY_BYTES || unpacked + entry.size() > MAX_ZIP_TOTAL_BYTES {
            result = Err(bad(format!("{name}: unpacks to more than the limit")));
            break;
        }
        // extract to a temp file while hashing; the real size counts, not the declared one
        let tmp = tmp_dir.join(format!("extract-{}.part", uuid::Uuid::new_v4()));
        let mut entry_bytes = 0u64;
        let hash = (|| -> std::io::Result<String> {
            let mut f = std::fs::File::create(&tmp)?;
            let mut hasher = Sha256::new();
            let mut buf = vec![0u8; 1 << 20];
            loop {
                let n = entry.read(&mut buf)?;
                if n == 0 {
                    break;
                }
                entry_bytes += n as u64;
                if entry_bytes > MAX_ZIP_ENTRY_BYTES || unpacked + entry_bytes > MAX_ZIP_TOTAL_BYTES
                {
                    return Err(std::io::Error::other("unpacks to more than the limit"));
                }
                hasher.update(&buf[..n]);
                f.write_all(&buf[..n])?;
            }
            f.sync_all()?;
            Ok(hasher
                .finalize()
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect())
        })();
        let hash = match hash {
            Ok(h) => h,
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                result = Err(bad(format!("{name}: {e}")));
                break;
            }
        };
        unpacked += entry_bytes;
        if let Some(r) = refs.iter().find(|r| r.name == name) {
            if !r.sha256.is_empty() && r.sha256 != hash {
                let _ = std::fs::remove_file(&tmp);
                result = Err(bad(format!(
                    "{name}: the checksum does not match config.json"
                )));
                break;
            }
        }
        let target = library.join(&name);
        let mut final_name = name.clone();
        if target.exists() {
            if sha256_file(&target).map(|h| h == hash).unwrap_or(false) {
                let _ = std::fs::remove_file(&tmp);
                out.skipped += 1;
                continue;
            }
            if rename {
                final_name = free_name(library, &name);
                out.renamed.insert(name.clone(), final_name.clone());
            } else {
                let _ = std::fs::remove_file(&tmp);
                out.conflicts.push(name);
                continue;
            }
        }
        let target = library.join(&final_name);
        if let Some(parent) = target.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match std::fs::rename(&tmp, &target) {
            Ok(()) => out.created.push(target),
            Err(e) => {
                let _ = std::fs::remove_file(&tmp);
                result = Err(bad(format!("{final_name}: {e}")));
                break;
            }
        }
    }
    if result.is_ok() && !out.conflicts.is_empty() {
        result = Err(PackageError::Conflicts(std::mem::take(&mut out.conflicts)));
    }
    if let Err(e) = result {
        for p in &out.created {
            let _ = std::fs::remove_file(p);
        }
        return Err(e);
    }
    rename_files(&mut show, &out.renamed);
    out.show = Some(show);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn free_names_count_up() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.wav"), b"x").unwrap();
        assert_eq!(free_name(d.path(), "a.wav"), "a-2.wav");
        std::fs::write(d.path().join("a-2.wav"), b"x").unwrap();
        assert_eq!(free_name(d.path(), "a.wav"), "a-3.wav");
    }

    #[test]
    fn checksum_is_the_sha256_and_cached() {
        let d = tempfile::tempdir().unwrap();
        let p = d.path().join("a.bin");
        std::fs::write(&p, b"abc").unwrap();
        let want = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        assert_eq!(sha256_file(&p).unwrap(), want);
        assert_eq!(sha256_file(&p).unwrap(), want);
    }

    #[test]
    fn documents_are_checked_for_format_and_version() {
        let ok = serde_json::json!({"format": FORMAT, "version": 1, "outputs": [], "players": []});
        assert!(parse_doc(ok).is_ok());
        let newer =
            serde_json::json!({"format": FORMAT, "version": 2, "outputs": [], "players": []});
        assert!(parse_doc(newer).is_err());
        let wrong =
            serde_json::json!({"format": "other", "version": 1, "outputs": [], "players": []});
        assert!(parse_doc(wrong).is_err());
        let old = serde_json::json!({"version": 1, "mode": "edit", "outputs": [], "players": []});
        assert!(parse_doc(old).is_ok());
    }

    #[test]
    fn file_report_lists_missing_and_changed() {
        let d = tempfile::tempdir().unwrap();
        std::fs::write(d.path().join("a.wav"), b"abc").unwrap();
        let refs = vec![FileRef {
            name: "a.wav".into(),
            size: 3,
            sha256: "00".into(),
        }];
        let needed = vec!["a.wav".to_string(), "b.wav".to_string()];
        let r = check_files(d.path(), &needed, &refs, true);
        assert_eq!(r.missing, vec!["b.wav"]);
        assert_eq!(r.mismatch.len(), 1);
        assert!(check_files(d.path(), &needed, &refs, false)
            .mismatch
            .is_empty());
    }

    #[test]
    fn a_zip_bomb_is_stopped_by_the_size_limits() {
        use std::io::Write;
        let make = |files: &[(&str, usize)]| {
            let d = tempfile::tempdir().unwrap();
            let zp = d.path().join("p.zip");
            let mut w = zip::ZipWriter::new(std::fs::File::create(&zp).unwrap());
            let o = zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Deflated);
            w.start_file("config.json", o).unwrap();
            w.write_all(br#"{"format":"mxl-audio-player-config","version":1,"outputs":[],"players":[],"files":[]}"#)
                .unwrap();
            for (n, size) in files {
                w.start_file(format!("audio/{n}"), o).unwrap();
                w.write_all(&vec![0u8; *size]).unwrap();
            }
            w.finish().unwrap();
            (d, zp)
        };
        let lib = tempfile::tempdir().unwrap();
        // one entry over the limit (the zip itself is a few KB)
        let (_d, zp) = make(&[("big.wav", 10 << 20)]);
        let e = format!("{:?}", extract_package(&zp, lib.path(), false).unwrap_err());
        assert!(e.contains("limit"), "{e}");
        // each below the limit, together over it
        let (_d, zp) = make(&[
            ("a.wav", 7 << 20),
            ("b.wav", 7 << 20),
            ("c.wav", 7 << 20),
            ("d.wav", 7 << 20),
        ]);
        let e = format!("{:?}", extract_package(&zp, lib.path(), false).unwrap_err());
        assert!(e.contains("limit"), "{e}");
        let left: Vec<_> = std::fs::read_dir(lib.path())
            .unwrap()
            .flatten()
            .filter(|f| f.file_name() != "uploads")
            .collect();
        assert!(
            left.iter()
                .all(|f| !f.file_name().to_string_lossy().ends_with(".wav")),
            "{left:?}"
        );
    }
}
