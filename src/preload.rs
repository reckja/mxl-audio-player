//! Preload check for the show mode (SPECIFICATION.md, "Show-Mode" and V12).
//!
//! Before the show mode is released, every file the cues and pads use must exist,
//! be decodable and fit in memory. The budget is the memory limit of the
//! container (cgroup), not the memory of the host, minus a reserve.

use std::path::PathBuf;

use serde::Serialize;
use serde_json::{json, Value};

use crate::session::ClipCache;

/// Where the limit comes from (injectable for tests).
#[derive(Debug, Clone)]
pub struct MemPaths {
    pub cgroup_v2: PathBuf,
    pub cgroup_v1: PathBuf,
    pub meminfo: PathBuf,
}

impl Default for MemPaths {
    fn default() -> Self {
        Self {
            cgroup_v2: "/sys/fs/cgroup/memory.max".into(),
            cgroup_v1: "/sys/fs/cgroup/memory/memory.limit_in_bytes".into(),
            meminfo: "/proc/meminfo".into(),
        }
    }
}

/// cgroup v1 reports "no limit" as a huge number (page-aligned 2^63 - 1).
const V1_UNLIMITED: u64 = 1 << 60;

/// The memory limit in bytes and where it came from: cgroup v2 `memory.max`
/// (`max` is unlimited), cgroup v1 `memory.limit_in_bytes`, else `MemTotal`.
pub fn memory_limit(paths: &MemPaths) -> Option<(u64, &'static str)> {
    if let Ok(text) = std::fs::read_to_string(&paths.cgroup_v2) {
        if let Ok(n) = text.trim().parse::<u64>() {
            return Some((n, "cgroup v2"));
        }
    }
    if let Ok(text) = std::fs::read_to_string(&paths.cgroup_v1) {
        if let Ok(n) = text.trim().parse::<u64>() {
            if n < V1_UNLIMITED {
                return Some((n, "cgroup v1"));
            }
        }
    }
    let text = std::fs::read_to_string(&paths.meminfo).ok()?;
    let kib = text
        .lines()
        .find_map(|l| l.strip_prefix("MemTotal:"))?
        .split_whitespace()
        .next()?
        .parse::<u64>()
        .ok()?;
    Some((kib.saturating_mul(1024), "meminfo"))
}

/// Budget of the preload: the limit (`None`: unknown, no check) and the reserve.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    pub limit: Option<u64>,
    pub reserve: u64,
}

impl Limits {
    pub const NONE: Self = Self {
        limit: None,
        reserve: 0,
    };

    pub fn detect(paths: &MemPaths, reserve_mb: u64) -> (Self, Option<&'static str>) {
        let found = memory_limit(paths);
        (
            Self {
                limit: found.map(|f| f.0),
                reserve: reserve_mb.saturating_mul(1024 * 1024),
            },
            found.map(|f| f.1),
        )
    }
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct FileSize {
    pub name: String,
    /// Decoded size in RAM (48 kHz, float32).
    pub bytes: u64,
    /// Already decoded and in memory.
    pub loaded: bool,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct Report {
    /// RAM of all files of the show (each once), decoded: loaded or not.
    pub needed_bytes: u64,
    /// Part of `needed_bytes` that is not decoded yet.
    pub to_load_bytes: u64,
    /// Decoded clips in memory now.
    pub loaded_bytes: u64,
    /// Clips in memory that the show does not use (they count against the budget).
    pub other_bytes: u64,
    /// The budget: limit minus reserve. `None` when the limit is unknown.
    pub available_bytes: Option<u64>,
    pub limit_bytes: Option<u64>,
    pub reserve_bytes: u64,
    /// Every file of the show once, the largest first.
    pub files: Vec<FileSize>,
    pub missing: Vec<String>,
    pub unsupported: Vec<String>,
}

/// Decoded size of `frames` 48 kHz frames of `channels` channels.
pub fn decoded_bytes(frames: u64, channels: usize) -> u64 {
    frames
        .saturating_mul(channels as u64)
        .saturating_mul(std::mem::size_of::<f32>() as u64)
}

impl Report {
    /// Estimate for `files` (names in the library; duplicates count once).
    pub fn estimate(clips: &ClipCache, files: &[String]) -> Self {
        let limits = clips.limits();
        let mut names: Vec<&String> = files.iter().collect();
        names.sort();
        names.dedup();
        let (mut sizes, mut missing, mut unsupported) = (Vec::new(), Vec::new(), Vec::new());
        for name in names {
            if let Some(clip) = clips.get(name) {
                sizes.push(FileSize {
                    name: name.clone(),
                    bytes: decoded_bytes(clip.frames as u64, clip.channels),
                    loaded: true,
                });
                continue;
            }
            if ClipCache::check_name(name).is_err() {
                unsupported.push(name.clone());
                continue;
            }
            let path = clips.dir().join(name);
            if !path.is_file() {
                missing.push(name.clone());
                continue;
            }
            match crate::decode::info(&path) {
                Ok(i) if (1..=crate::model::MAX_CHANNELS).contains(&i.channels) => {
                    sizes.push(FileSize {
                        name: name.clone(),
                        bytes: decoded_bytes(i.frames_48k(), i.channels),
                        loaded: false,
                    });
                }
                _ => unsupported.push(name.clone()),
            }
        }
        sizes.sort_by(|a, b| b.bytes.cmp(&a.bytes).then_with(|| a.name.cmp(&b.name)));
        let needed_bytes = sizes.iter().map(|f| f.bytes).sum();
        let to_load_bytes = sizes.iter().filter(|f| !f.loaded).map(|f| f.bytes).sum();
        let loaded_bytes = clips.loaded_bytes();
        let loaded_show: u64 = sizes.iter().filter(|f| f.loaded).map(|f| f.bytes).sum();
        Self {
            needed_bytes,
            to_load_bytes,
            loaded_bytes,
            other_bytes: loaded_bytes.saturating_sub(loaded_show),
            available_bytes: limits.limit.map(|l| l.saturating_sub(limits.reserve)),
            limit_bytes: limits.limit,
            reserve_bytes: limits.reserve,
            files: sizes,
            missing,
            unsupported,
        }
    }

    pub fn enough_memory(&self) -> bool {
        // The show's files plus clips in memory that the show does not use.
        self.available_bytes
            .is_none_or(|a| self.needed_bytes.saturating_add(self.other_bytes) <= a)
    }

    /// `true` when the show mode may be released.
    pub fn passes(&self) -> bool {
        self.missing.is_empty() && self.unsupported.is_empty() && self.enough_memory()
    }

    /// JSON with the largest `top` files.
    pub fn to_json(&self, top: usize) -> Value {
        let mut v = serde_json::to_value(self).unwrap_or_default();
        v["files"] = json!(self.files.iter().take(top).collect::<Vec<_>>());
        v["files_total"] = json!(self.files.len());
        v["ok"] = json!(self.passes());
        v
    }

    /// The body of the 409 answer, or `None` when the check passes. Missing and
    /// unsupported files come first; the memory message follows.
    pub fn refusal(&self) -> Option<Value> {
        if self.passes() {
            return None;
        }
        let message = if !self.missing.is_empty() || !self.unsupported.is_empty() {
            "files are missing or not supported"
        } else {
            "not enough memory for the preload"
        };
        let mut v = self.to_json(10);
        v["error"] = json!(message);
        Some(v)
    }
}

/// The check for the switch to show mode: estimate, and when it passes decode
/// every file that is not in memory yet. A file that fails to decode is reported
/// as unsupported (the header looked fine, the data did not).
pub fn check_and_load(clips: &ClipCache, files: &[String]) -> Report {
    let mut report = Report::estimate(clips, files);
    if !report.passes() {
        return report;
    }
    for f in report.files.iter().filter(|f| !f.loaded) {
        if let Err(e) = clips.load_checked(&f.name) {
            tracing::warn!("preload: {e}");
            report.unsupported.push(f.name.clone());
        }
    }
    report.unsupported.sort();
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::tests::wav;

    fn fixture(
        v2: Option<&str>,
        v1: Option<&str>,
        mem: Option<&str>,
    ) -> (tempfile::TempDir, MemPaths) {
        let dir = tempfile::tempdir().unwrap();
        let p = MemPaths {
            cgroup_v2: dir.path().join("memory.max"),
            cgroup_v1: dir.path().join("memory.limit_in_bytes"),
            meminfo: dir.path().join("meminfo"),
        };
        for (path, text) in [(&p.cgroup_v2, v2), (&p.cgroup_v1, v1), (&p.meminfo, mem)] {
            if let Some(t) = text {
                std::fs::write(path, t).unwrap();
            }
        }
        (dir, p)
    }

    const MEMINFO: &str = "MemTotal:       16384000 kB\nMemFree:  1 kB\n";

    #[test]
    fn cgroup_v2_limit_wins() {
        let (_d, p) = fixture(Some("2147483648\n"), Some("1"), Some(MEMINFO));
        assert_eq!(memory_limit(&p), Some((2_147_483_648, "cgroup v2")));
    }

    #[test]
    fn v2_max_falls_through_to_v1_then_meminfo() {
        let (_d, p) = fixture(Some("max\n"), Some("1073741824"), Some(MEMINFO));
        assert_eq!(memory_limit(&p), Some((1_073_741_824, "cgroup v1")));
        let (_d, p) = fixture(Some("max\n"), Some("9223372036854771712\n"), Some(MEMINFO));
        assert_eq!(memory_limit(&p), Some((16_384_000 * 1024, "meminfo")));
        let (_d, p) = fixture(None, None, Some(MEMINFO));
        assert_eq!(memory_limit(&p), Some((16_384_000 * 1024, "meminfo")));
    }

    #[test]
    fn nothing_readable_means_unknown() {
        let (_d, p) = fixture(None, None, None);
        assert_eq!(memory_limit(&p), None);
        let (_d, p) = fixture(Some("junk"), None, Some("nothing here"));
        assert_eq!(memory_limit(&p), None);
    }

    fn cache(limit: Option<u64>, reserve: u64) -> (ClipCache, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let c = ClipCache::new(dir.path().to_path_buf()).with_limits(Limits { limit, reserve });
        (c, dir)
    }

    #[test]
    fn estimate_counts_each_file_once_and_finds_problems() {
        let (c, dir) = cache(Some(10_000_000), 0);
        wav(dir.path(), "a.wav", 2, 48_000, 0.1); // 384000 bytes
        wav(dir.path(), "b.wav", 1, 24_000, 0.1); // 96000 bytes
        std::fs::write(dir.path().join("bad.wav"), b"not audio").unwrap();
        let files: Vec<String> = ["a.wav", "b.wav", "a.wav", "gone.wav", "bad.wav", "../x.wav"]
            .map(String::from)
            .to_vec();
        let r = Report::estimate(&c, &files);
        assert_eq!(r.needed_bytes, 384_000 + 96_000);
        assert_eq!(r.to_load_bytes, 384_000 + 96_000);
        assert_eq!(r.files.len(), 2);
        assert_eq!(r.files[0].name, "a.wav");
        assert_eq!(r.missing, vec!["gone.wav"]);
        assert_eq!(r.unsupported, vec!["../x.wav", "bad.wav"]);
        assert!(!r.passes());
        assert!(r.enough_memory());
        assert_eq!(
            r.refusal().unwrap()["error"],
            "files are missing or not supported"
        );
    }

    #[test]
    fn loaded_clips_count_as_used_not_as_needed() {
        let (c, dir) = cache(Some(1_000_000), 100_000);
        wav(dir.path(), "a.wav", 2, 48_000, 0.1);
        wav(dir.path(), "b.wav", 1, 48_000, 0.1);
        c.load("a.wav").unwrap();
        let r = Report::estimate(&c, &["a.wav".into(), "b.wav".into()]);
        assert_eq!(r.loaded_bytes, 384_000);
        assert_eq!(r.needed_bytes, 384_000 + 192_000);
        assert_eq!(r.to_load_bytes, 192_000);
        assert_eq!(r.other_bytes, 0);
        assert_eq!(r.available_bytes, Some(900_000));
        assert!(r.passes() && r.refusal().is_none());
        assert!(r.files.iter().find(|f| f.name == "a.wav").unwrap().loaded);
    }

    #[test]
    fn too_much_is_refused_with_the_numbers() {
        let (c, dir) = cache(Some(600_000), 100_000);
        wav(dir.path(), "a.wav", 2, 48_000, 0.1);
        wav(dir.path(), "b.wav", 2, 24_000, 0.1);
        let r = Report::estimate(&c, &["a.wav".into(), "b.wav".into()]);
        assert_eq!(r.needed_bytes, 384_000 + 192_000);
        let body = r.refusal().unwrap();
        assert_eq!(body["error"], "not enough memory for the preload");
        assert_eq!(body["needed_bytes"], 576_000);
        assert_eq!(body["available_bytes"], 500_000);
        assert_eq!(body["limit_bytes"], 600_000);
        assert_eq!(body["reserve_bytes"], 100_000);
        assert_eq!(body["files"][0]["name"], "a.wav");
        assert_eq!(body["missing"], json!([]));
    }

    #[test]
    fn check_and_load_fills_the_cache_and_reports_a_broken_file() {
        let (c, dir) = cache(Some(10_000_000), 0);
        wav(dir.path(), "a.wav", 2, 4800, 0.1);
        let r = check_and_load(&c, &["a.wav".into()]);
        assert!(r.passes());
        assert!(c.get("a.wav").is_some());
        // a valid header, cut data
        let bytes = std::fs::read(dir.path().join("a.wav")).unwrap();
        std::fs::write(dir.path().join("cut.wav"), &bytes[..bytes.len() / 2]).unwrap();
        let r = check_and_load(&c, &["a.wav".into(), "cut.wav".into()]);
        assert_eq!(r.unsupported, vec!["cut.wav"], "{r:?}");
        assert!(!r.passes());
    }

    #[test]
    fn clips_the_show_does_not_use_count_against_the_budget() {
        let (c, dir) = cache(None, 0);
        wav(dir.path(), "a.wav", 2, 24_000, 0.1); // 192000, used by the show
        wav(dir.path(), "old.wav", 2, 48_000, 0.1); // 384000, loaded but not used
        c.load("a.wav").unwrap();
        c.load("old.wav").unwrap();
        c.set_limits(Limits {
            limit: Some(500_000),
            reserve: 100_000,
        }); // budget 400000
        let r = Report::estimate(&c, &["a.wav".into()]);
        assert_eq!((r.needed_bytes, r.other_bytes), (192_000, 384_000));
        assert!(!r.enough_memory());
        assert_eq!(
            r.refusal().unwrap()["error"],
            "not enough memory for the preload"
        );
        c.retain(&["a.wav".into()]);
        assert!(Report::estimate(&c, &["a.wav".into()]).passes());
    }

    #[test]
    fn a_file_that_does_not_fit_is_not_decoded() {
        let (c, dir) = cache(Some(1_000_000), 100_000);
        wav(dir.path(), "a.wav", 2, 48_000, 0.1); // 384000
        wav(dir.path(), "b.wav", 8, 20_000, 0.1); // 640000
        c.load("a.wav").unwrap();
        let e = c.load("b.wav").unwrap_err();
        assert!(matches!(e, crate::session::Error::Conflict(_)), "{e}");
        assert!(e.to_string().contains("not enough memory for b.wav"), "{e}");
        // the refusal takes no memory: with room again it loads
        c.retain(&[]);
        c.load("b.wav").unwrap();
        // the reserve counts at most a quarter, so a small container is not locked out
        c.retain(&[]);
        c.set_limits(Limits {
            limit: Some(1_000_000),
            reserve: 5_000_000,
        });
        c.load("b.wav").unwrap();
    }

    #[test]
    fn the_same_file_asked_for_by_many_is_decoded_once() {
        let (c, dir) = cache(Some(1_000_000), 0);
        wav(dir.path(), "a.wav", 8, 20_000, 0.1); // 640000: a second copy would not fit
        std::thread::scope(|s| {
            for _ in 0..8 {
                s.spawn(|| c.load("a.wav").unwrap());
            }
        });
        assert_eq!(c.loaded_bytes(), 640_000);
    }

    #[test]
    fn an_unknown_limit_does_not_refuse() {
        let (c, dir) = cache(None, 0);
        wav(dir.path(), "a.wav", 2, 48_000, 0.1);
        let r = Report::estimate(&c, &["a.wav".into()]);
        assert!(r.passes());
        assert_eq!(r.available_bytes, None);
    }

    #[test]
    fn json_lists_only_the_largest_files() {
        let (c, dir) = cache(None, 0);
        for i in 0..5 {
            wav(dir.path(), &format!("f{i}.wav"), 1, 100 * (i + 1), 0.1);
        }
        let names: Vec<String> = (0..5).map(|i| format!("f{i}.wav")).collect();
        let v = Report::estimate(&c, &names).to_json(2);
        assert_eq!(v["files"].as_array().unwrap().len(), 2);
        assert_eq!(v["files"][0]["name"], "f4.wav");
        assert_eq!(v["files_total"], 5);
    }
}
