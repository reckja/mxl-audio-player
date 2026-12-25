//! System load of the container for the web UI and `/metrics`: CPU, memory, audio load.
//!
//! A housekeeping task reads the numbers once a second (never the audio thread): the cgroup v2
//! files of the container (`cpu.stat`, `cpu.max`, `memory.current`, `memory.max`, `memory.stat`) and,
//! when there is no cgroup v2 (a plain host, macOS dev machine), `/proc/stat` and `/proc/meminfo`.
//! Without any of them the value is simply missing. The audio load comes from the time the audio
//! thread needs per block (`Shared::render_ns_*`).

use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;

use crate::server::AppState;

/// One reading. `None` = not available on this system.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize)]
pub struct SysLoad {
    /// CPU used by the container (all processes in it), percent of its limit (or of all CPUs).
    pub cpu_pct: Option<f64>,
    /// Memory in use without the page cache that can be dropped, bytes.
    pub mem_used: Option<u64>,
    /// Memory limit of the container, or the memory of the machine, bytes.
    pub mem_limit: Option<u64>,
    /// Longest time the audio thread needed for one block in the last second, percent of the block.
    pub audio_load_pct: f64,
    /// Blocks where the audio thread woke up late since the start (xruns).
    pub late_blocks: u64,
    /// Decoded audio kept in RAM for the cues, bytes.
    pub preload_bytes: u64,
    /// Limit for `preload_bytes` (memory limit minus the reserve), bytes; `None` = unlimited.
    pub preload_limit: Option<u64>,
}

static CURRENT: Mutex<Option<SysLoad>> = Mutex::new(None);

/// The latest reading (all fields empty before the first second).
pub fn current() -> SysLoad {
    CURRENT
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .unwrap_or_default()
}

fn publish(v: SysLoad) {
    *CURRENT.lock().unwrap_or_else(|e| e.into_inner()) = Some(v);
}

// ---- parsers (pure, tested with fixtures) -------------------------------------------------

/// `cpu.stat`: `usage_usec` (microseconds of CPU time of all processes of the cgroup).
pub fn parse_usage_usec(cpu_stat: &str) -> Option<u64> {
    parse_key(cpu_stat, "usage_usec")
}

/// A `key value` line of `cpu.stat`, `memory.stat`.
pub fn parse_key(text: &str, key: &str) -> Option<u64> {
    text.lines().find_map(|l| {
        let mut it = l.split_whitespace();
        (it.next() == Some(key)).then(|| it.next()?.parse().ok())?
    })
}

/// `cpu.max`: `max 100000` (no limit) or `200000 100000` (quota period) -> number of CPUs.
pub fn parse_cpu_max(s: &str) -> Option<f64> {
    let mut it = s.split_whitespace();
    let quota = it.next()?;
    let period: f64 = it.next()?.parse().ok()?;
    if quota == "max" || period <= 0.0 {
        return None;
    }
    let q: f64 = quota.parse().ok()?;
    (q > 0.0).then_some(q / period)
}

/// `memory.max`: a number or `max`.
pub fn parse_mem_max(s: &str) -> Option<u64> {
    let t = s.trim();
    if t == "max" {
        None
    } else {
        t.parse().ok()
    }
}

/// `/proc/stat` first line: (busy, total) jiffies.
pub fn parse_proc_stat(s: &str) -> Option<(u64, u64)> {
    let line = s.lines().next()?;
    let mut it = line.split_whitespace();
    if it.next()? != "cpu" {
        return None;
    }
    let v: Vec<u64> = it.filter_map(|x| x.parse().ok()).collect();
    if v.len() < 4 {
        return None;
    }
    let total: u64 = v.iter().take(8).sum();
    // idle + iowait are not busy
    let idle = v[3] + v.get(4).copied().unwrap_or(0);
    Some((total.saturating_sub(idle), total))
}

/// `/proc/meminfo`: (MemTotal, MemAvailable) in bytes.
pub fn parse_meminfo(s: &str) -> Option<(u64, u64)> {
    let kb = |key: &str| -> Option<u64> {
        s.lines().find_map(|l| {
            let rest = l.strip_prefix(key)?.strip_prefix(':')?;
            rest.split_whitespace().next()?.parse::<u64>().ok()
        })
    };
    Some((kb("MemTotal")? * 1024, kb("MemAvailable")? * 1024))
}

// ---- sampler ---------------------------------------------------------------------------

/// Where the files are (changeable for tests).
#[derive(Clone, Debug)]
pub struct Paths {
    pub cgroup: PathBuf,
    pub proc: PathBuf,
}

impl Default for Paths {
    fn default() -> Self {
        Self {
            cgroup: "/sys/fs/cgroup".into(),
            proc: "/proc".into(),
        }
    }
}

fn read(p: &Path, name: &str) -> Option<String> {
    std::fs::read_to_string(p.join(name)).ok()
}

/// Remembers the previous counters: CPU is the difference between two readings.
pub struct Sampler {
    paths: Paths,
    cg_prev: Option<(u64, Instant)>,
    proc_prev: Option<(u64, u64)>,
}

impl Sampler {
    pub fn new(paths: Paths) -> Self {
        Self {
            paths,
            cg_prev: None,
            proc_prev: None,
        }
    }

    /// (cpu_pct, mem_used, mem_limit). `now` is passed in so that tests can control time.
    pub fn sample(&mut self, now: Instant) -> (Option<f64>, Option<u64>, Option<u64>) {
        let cg = &self.paths.cgroup;
        let meminfo = read(&self.paths.proc, "meminfo").and_then(|s| parse_meminfo(&s));
        // ---- CPU
        let mut cpu = None;
        if let Some(usage) = read(cg, "cpu.stat").and_then(|s| parse_usage_usec(&s)) {
            let cpus = read(cg, "cpu.max")
                .and_then(|s| parse_cpu_max(&s))
                .unwrap_or_else(|| {
                    std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64)
                });
            if let Some((u0, t0)) = self.cg_prev {
                let dt = now.saturating_duration_since(t0).as_secs_f64();
                if dt > 0.05 && usage >= u0 {
                    cpu =
                        Some((((usage - u0) as f64 / 1e6) / (dt * cpus) * 100.0).clamp(0.0, 100.0));
                }
            }
            self.cg_prev = Some((usage, now));
        } else if let Some((busy, total)) =
            read(&self.paths.proc, "stat").and_then(|s| parse_proc_stat(&s))
        {
            if let Some((b0, t0)) = self.proc_prev {
                if total > t0 && busy >= b0 {
                    cpu =
                        Some(((busy - b0) as f64 / (total - t0) as f64 * 100.0).clamp(0.0, 100.0));
                }
            }
            self.proc_prev = Some((busy, total));
        }
        // ---- memory: without the page cache that the kernel gives back under pressure
        let mut used = None;
        let mut limit = None;
        if let Some(cur) = read(cg, "memory.current").and_then(|s| s.trim().parse::<u64>().ok()) {
            let inactive = read(cg, "memory.stat")
                .and_then(|s| parse_key(&s, "inactive_file"))
                .unwrap_or(0);
            used = Some(cur.saturating_sub(inactive));
            limit = read(cg, "memory.max").and_then(|s| parse_mem_max(&s));
        }
        if let Some((total, avail)) = meminfo {
            if used.is_none() {
                used = Some(total.saturating_sub(avail));
            }
            // the host memory is the limit when the container has none (or a bigger one)
            limit = Some(limit.map_or(total, |l| l.min(total)));
        }
        (cpu, used, limit)
    }
}

/// The housekeeping task: once a second.
pub async fn run(app: Arc<AppState>) {
    let mut sampler = Sampler::new(Paths::default());
    let mut interval = tokio::time::interval(Duration::from_secs(1));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
    loop {
        interval.tick().await;
        let now = Instant::now();
        let (cpu_pct, mem_used, mem_limit) = sampler.sample(now);
        let s = &app.shared;
        let peak = s.render_ns_peak.swap(0, Ordering::Relaxed);
        let block_ns = app.commit_samples as f64 / 48_000.0 * 1e9;
        let audio_load_pct = audio_load(peak, block_ns);
        let (preload_bytes, preload_limit) = {
            let session = app.session.lock().unwrap_or_else(|e| e.into_inner());
            (
                session.clips().loaded_bytes(),
                session.clips().limits().limit,
            )
        };
        publish(SysLoad {
            cpu_pct,
            mem_used,
            mem_limit,
            audio_load_pct,
            late_blocks: s.late_blocks.load(Ordering::Relaxed),
            preload_bytes,
            preload_limit,
        });
    }
}

/// Longest block time as a percentage of the block length.
pub fn audio_load(peak_ns: u64, block_ns: f64) -> f64 {
    if block_ns <= 0.0 {
        return 0.0;
    }
    (peak_ns as f64 / block_ns * 100.0).clamp(0.0, 999.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    const CPU_STAT: &str =
        "usage_usec 5000000\nuser_usec 4000000\nsystem_usec 1000000\nnr_periods 0\n";
    const MEM_STAT: &str = "anon 1000\nfile 5000\ninactive_file 3000\nactive_file 2000\n";
    const MEMINFO: &str =
        "MemTotal:       16000000 kB\nMemFree:         1000000 kB\nMemAvailable:    8000000 kB\n";

    #[test]
    fn parses_cgroup_files() {
        assert_eq!(parse_usage_usec(CPU_STAT), Some(5_000_000));
        assert_eq!(parse_key(MEM_STAT, "inactive_file"), Some(3000));
        assert_eq!(parse_key(MEM_STAT, "nope"), None);
        assert_eq!(parse_cpu_max("max 100000\n"), None);
        assert_eq!(parse_cpu_max("200000 100000\n"), Some(2.0));
        assert_eq!(parse_cpu_max("50000 100000"), Some(0.5));
        assert_eq!(parse_cpu_max("garbage"), None);
        assert_eq!(parse_mem_max("max\n"), None);
        assert_eq!(parse_mem_max("1073741824\n"), Some(1_073_741_824));
    }

    #[test]
    fn parses_proc_files() {
        let stat = "cpu  100 0 50 800 50 0 0 0 0 0\ncpu0 1 2 3\n";
        // total 1000, idle+iowait 850
        assert_eq!(parse_proc_stat(stat), Some((150, 1000)));
        assert_eq!(parse_proc_stat("intr 1 2 3"), None);
        assert_eq!(
            parse_meminfo(MEMINFO),
            Some((16_000_000 * 1024, 8_000_000 * 1024))
        );
        assert_eq!(parse_meminfo("MemTotal: 1 kB\n"), None);
    }

    fn fixture(name: &str, cg: &[(&str, &str)], pr: &[(&str, &str)]) -> Paths {
        let dir = std::env::temp_dir().join(format!("sysload-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        for (sub, files) in [("cg", cg), ("proc", pr)] {
            std::fs::create_dir_all(dir.join(sub)).unwrap();
            for (f, c) in files {
                std::fs::write(dir.join(sub).join(f), c).unwrap();
            }
        }
        Paths {
            cgroup: dir.join("cg"),
            proc: dir.join("proc"),
        }
    }

    #[test]
    fn cgroup_cpu_is_a_difference_and_memory_has_no_cache() {
        let p = fixture(
            "cg",
            &[
                ("cpu.stat", CPU_STAT),
                ("cpu.max", "200000 100000\n"),
                ("memory.current", "10000\n"),
                ("memory.stat", MEM_STAT),
                ("memory.max", "20000\n"),
            ],
            &[("meminfo", MEMINFO)],
        );
        let mut s = Sampler::new(p.clone());
        let t0 = Instant::now();
        let (cpu, used, limit) = s.sample(t0);
        assert_eq!(cpu, None, "the first reading has no difference");
        assert_eq!(used, Some(7000));
        assert_eq!(limit, Some(20000));
        // one second later 1 s of CPU time were used on 2 CPUs = 50 %
        std::fs::write(p.cgroup.join("cpu.stat"), "usage_usec 6000000\n").unwrap();
        let (cpu, _, _) = s.sample(t0 + Duration::from_secs(1));
        assert!((cpu.unwrap() - 50.0).abs() < 0.01, "{cpu:?}");
    }

    #[test]
    fn falls_back_to_proc_and_host_memory() {
        let p = fixture(
            "proc",
            &[],
            &[
                ("stat", "cpu  100 0 50 800 50 0 0 0\n"),
                ("meminfo", MEMINFO),
            ],
        );
        let mut s = Sampler::new(p.clone());
        let t0 = Instant::now();
        let (cpu, used, limit) = s.sample(t0);
        assert_eq!(cpu, None);
        assert_eq!(used, Some(8_000_000 * 1024));
        assert_eq!(limit, Some(16_000_000 * 1024));
        std::fs::write(p.proc.join("stat"), "cpu  200 0 100 850 50 0 0 0\n").unwrap();
        let (cpu, _, _) = s.sample(t0 + Duration::from_secs(1));
        // busy +150 of total +200
        assert!((cpu.unwrap() - 75.0).abs() < 0.01, "{cpu:?}");
    }

    #[test]
    fn nothing_available_gives_empty_values() {
        let p = fixture("none", &[], &[]);
        let mut s = Sampler::new(p);
        assert_eq!(s.sample(Instant::now()), (None, None, None));
    }

    #[test]
    fn memory_limit_is_capped_by_the_machine() {
        let p = fixture(
            "cap",
            &[
                ("memory.current", "100\n"),
                ("memory.max", "999999999999999\n"),
            ],
            &[("meminfo", MEMINFO)],
        );
        let (_, used, limit) = Sampler::new(p).sample(Instant::now());
        assert_eq!(used, Some(100));
        assert_eq!(limit, Some(16_000_000 * 1024));
    }

    #[test]
    fn audio_load_is_peak_over_block() {
        assert!((audio_load(2_500_000, 5_000_000.0) - 50.0).abs() < 1e-9);
        assert_eq!(audio_load(1, 0.0), 0.0);
    }
}
