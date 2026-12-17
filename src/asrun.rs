//! The as-run log: which cue of which player started and ended, when and by what.
//!
//! Off by default (opt-in). When it is on, the session sends one [`Entry`] per event to a writer
//! thread, which appends a JSON line to `STATE_DIR/log/<YYYY-MM-DD>.jsonl` (one file per local
//! day). The audio thread and the session lock never wait for the disk: `record` only puts the
//! entry on a channel. The log cannot fill the disk: files older than the retention are removed
//! (at start, at the first entry of a new day and once an hour), the oldest files go when the
//! total passes the size cap, and the writer stops (and says so once) when the free space on the
//! disk falls below a limit or the cap cannot be kept.

use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

/// Name of the settings file in `STATE_DIR`.
pub const SETTINGS_FILE: &str = "log-settings.json";
/// Name of the directory of the day files in `STATE_DIR`.
pub const LOG_DIR: &str = "log";

pub const DEFAULT_RETENTION_DAYS: u32 = 30;
pub const DEFAULT_MAX_MB: u64 = 50;
pub const DEFAULT_MIN_FREE_MB: u64 = 100;
const MAX_RETENTION_DAYS: u32 = 3650;
const MAX_MAX_MB: u64 = 10_240;
const MAX_MIN_FREE_MB: u64 = 102_400;
/// How often the writer looks at the free space of the disk.
const FREE_CHECK_EVERY: Duration = Duration::from_secs(5);
/// How often old files are looked for while the log runs.
const PRUNE_EVERY: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Settings {
    /// Record the log (default off).
    #[serde(default)]
    pub enabled: bool,
    /// Days to keep; 0 = until the size cap removes them.
    #[serde(default = "d_retention")]
    pub retention_days: u32,
    /// Most MiB all day files together may take; the oldest go first.
    #[serde(default = "d_max_mb")]
    pub max_mb: u64,
    /// Stop writing below this much free space on the disk (MiB); 0 = no check.
    #[serde(default = "d_min_free")]
    pub min_free_mb: u64,
    /// Write only while the program is in Show mode (default on).
    #[serde(default = "d_show_only")]
    pub show_only: bool,
}

fn d_show_only() -> bool {
    true
}
fn d_retention() -> u32 {
    DEFAULT_RETENTION_DAYS
}
fn d_max_mb() -> u64 {
    DEFAULT_MAX_MB
}
fn d_min_free() -> u64 {
    DEFAULT_MIN_FREE_MB
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            enabled: false,
            retention_days: DEFAULT_RETENTION_DAYS,
            max_mb: DEFAULT_MAX_MB,
            min_free_mb: DEFAULT_MIN_FREE_MB,
            show_only: true,
        }
    }
}

impl Settings {
    pub fn check(&self) -> Result<(), String> {
        if self.retention_days > MAX_RETENTION_DAYS {
            return Err(format!("retention_days: 0 to {MAX_RETENTION_DAYS}"));
        }
        if !(1..=MAX_MAX_MB).contains(&self.max_mb) {
            return Err(format!("max_mb: 1 to {MAX_MAX_MB}"));
        }
        if self.min_free_mb > MAX_MIN_FREE_MB {
            return Err(format!("min_free_mb: 0 to {MAX_MIN_FREE_MB}"));
        }
        Ok(())
    }
}

// ---- time (UTC and the local time zone, without a date library) --------------------------------

/// Days since 1970-01-01 of a civil date.
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = y.div_euclid(400);
    let yoe = y - era * 400;
    let mp = (i64::from(m) + 9) % 12;
    let doy = (153 * mp + 2) / 5 + i64::from(d) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// The civil date of a day number (days since 1970-01-01).
pub fn civil_from_days(z: i64) -> (i64, u32, u32) {
    let z = z + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

/// `2026-12-17T12:03:04.123Z`
pub fn iso_utc(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    let (y, m, d) = civil_from_days(secs.div_euclid(86_400));
    let t = secs.rem_euclid(86_400);
    format!(
        "{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.{:03}Z",
        t / 3600,
        t % 3600 / 60,
        t % 60,
        ms.rem_euclid(1000)
    )
}

/// The local time zone at `secs`: `(offset from UTC in seconds, fields)`.
fn local_tm(secs: i64) -> Option<libc::tm> {
    let t: libc::time_t = secs as libc::time_t;
    // SAFETY: `tm` is plain data; `localtime_r` writes it and keeps no pointer.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::localtime_r(&t, &mut tm) };
    (!r.is_null()).then_some(tm)
}

/// `2026-12-17 13:03:04.123` in the local time zone (UTC when it cannot be read).
pub fn local_string(ms: i64) -> String {
    let secs = ms.div_euclid(1000);
    match local_tm(secs) {
        Some(tm) => format!(
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}",
            tm.tm_year + 1900,
            tm.tm_mon + 1,
            tm.tm_mday,
            tm.tm_hour,
            tm.tm_min,
            tm.tm_sec,
            ms.rem_euclid(1000)
        ),
        None => iso_utc(ms)
            .replace('T', " ")
            .trim_end_matches('Z')
            .to_string(),
    }
}

/// `2026-12-17`, the local day of `ms`: the name of the day file.
pub fn local_date(ms: i64) -> String {
    local_string(ms)[..10].to_string()
}

/// Unix milliseconds of the start of a local day (`YYYY-MM-DD`).
fn local_midnight_ms(date: &str) -> Option<i64> {
    let (y, m, d) = parse_date(date)?;
    // SAFETY: `tm` is plain data; `mktime` only reads and normalises it.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    tm.tm_year = (y - 1900) as i32;
    tm.tm_mon = m as i32 - 1;
    tm.tm_mday = d as i32;
    tm.tm_isdst = -1;
    let t = unsafe { libc::mktime(&mut tm) };
    (t != -1).then_some(t * 1000)
}

fn parse_date(s: &str) -> Option<(i64, u32, u32)> {
    let b = s.as_bytes();
    if b.len() != 10 || b[4] != b'-' || b[7] != b'-' {
        return None;
    }
    let y: i64 = s[..4].parse().ok()?;
    let m: u32 = s[5..7].parse().ok()?;
    let d: u32 = s[8..10].parse().ok()?;
    ((1..=12).contains(&m) && (1..=31).contains(&d)).then_some((y, m, d))
}

/// A point in time from a query value: `YYYY-MM-DD` (that local day: its start, or with `end` the
/// last millisecond of it), `YYYY-MM-DDTHH:MM:SS[.fff]Z` (UTC) or Unix seconds/milliseconds.
pub fn parse_when(s: &str, end: bool) -> Option<i64> {
    let s = s.trim();
    if s.bytes().all(|b| b.is_ascii_digit()) && s.len() >= 9 {
        let n: i64 = s.parse().ok()?;
        return Some(if s.len() <= 11 { n * 1000 } else { n });
    }
    if let Some(start) = local_midnight_ms(s) {
        if !end {
            return Some(start);
        }
        let (y, m, d) = parse_date(s)?;
        let next = civil_from_days(days_from_civil(y, m, d) + 1);
        let next = format!("{:04}-{:02}-{:02}", next.0, next.1, next.2);
        return local_midnight_ms(&next).map(|n| n - 1);
    }
    let body = s.strip_suffix('Z')?;
    let (date, time) = body.split_once('T')?;
    let (y, m, d) = parse_date(date)?;
    let (hms, frac) = time.split_once('.').unwrap_or((time, "0"));
    let mut it = hms.split(':');
    let (h, mi, se): (i64, i64, i64) = (
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
        it.next()?.parse().ok()?,
    );
    let ms: i64 = format!("{frac:0<3}")[..3].parse().ok()?;
    Some((days_from_civil(y, m, d) * 86_400 + h * 3600 + mi * 60 + se) * 1000 + ms)
}

// ---- the entries ---------------------------------------------------------------------------

/// One line of the log.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Unix milliseconds.
    pub ms: i64,
    /// Timecode of the player at that moment (`HH:MM:SS:FF`), when it has one.
    pub tc: Option<String>,
    pub player_id: String,
    pub player: String,
    /// Cue number in the list (from 1); `bank.pad` (from 1) for a pad of a cartwall.
    pub number: String,
    pub cue: String,
    pub files: Vec<String>,
    /// `start`, `stop` (by hand), `end` (the cue ended on its own) or `panic`.
    pub event: &'static str,
    /// What triggered it: `ui`, `api`, `midi`, `osc`, `key`, `fader`, `console`, `auto` …
    pub source: String,
}

impl Entry {
    pub fn to_json(&self) -> Value {
        json!({
            "t": iso_utc(self.ms),
            "local": local_string(self.ms),
            "ms": self.ms,
            "tc": self.tc,
            "player": self.player_id,
            "player_name": self.player,
            "cue": self.number,
            "cue_name": self.cue,
            "files": self.files,
            "event": self.event,
            "source": self.source,
        })
    }
}

/// The CSV header and a row of an entry (as it was read from a file).
pub const CSV_HEADER: &str =
    "time_utc,time_local,timecode,player,player_name,cue,cue_name,files,event,source";

fn csv_field(s: &str) -> String {
    // a spreadsheet would run a cell that starts like a formula
    let guard = s.starts_with(['=', '+', '-', '@', '\t', '\r']);
    let s = if guard {
        format!("'{s}")
    } else {
        s.to_string()
    };
    if s.contains([',', '"', '\n', '\r']) {
        format!("\"{}\"", s.replace('"', "\"\""))
    } else {
        s
    }
}

pub fn csv_row(v: &Value) -> String {
    let get = |k: &str| v.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let files = v
        .get("files")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .collect::<Vec<_>>()
                .join("; ")
        })
        .unwrap_or_default();
    [
        get("t"),
        get("local"),
        get("tc"),
        get("player"),
        get("player_name"),
        get("cue"),
        get("cue_name"),
        files,
        get("event"),
        get("source"),
    ]
    .iter()
    .map(|f| csv_field(f))
    .collect::<Vec<_>>()
    .join(",")
}

// ---- files -------------------------------------------------------------------------------------

/// `(date, path, bytes)` of the day files, oldest first.
pub fn day_files(dir: &Path) -> Vec<(String, PathBuf, u64)> {
    let mut v: Vec<(String, PathBuf, u64)> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().to_string();
            let date = name.strip_suffix(".jsonl")?;
            parse_date(date)?;
            let meta = e.metadata().ok()?;
            meta.is_file()
                .then(|| (date.to_string(), e.path(), meta.len()))
        })
        .collect();
    v.sort();
    v
}

/// Remove what is too old or too much. `today` (a day file name without the suffix) is never
/// removed. Returns the number of files removed.
pub fn prune(dir: &Path, today: &str, retention_days: u32, max_bytes: u64) -> usize {
    let mut removed = 0;
    let files = day_files(dir);
    let cutoff = (retention_days > 0)
        .then(|| parse_date(today))
        .flatten()
        .map(|(y, m, d)| {
            let c = civil_from_days(days_from_civil(y, m, d) - i64::from(retention_days));
            format!("{:04}-{:02}-{:02}", c.0, c.1, c.2)
        });
    let mut keep: Vec<(String, PathBuf, u64)> = Vec::new();
    for f in files {
        if f.0 != today && cutoff.as_ref().is_some_and(|c| f.0 < *c) {
            if std::fs::remove_file(&f.1).is_ok() {
                removed += 1;
            }
        } else {
            keep.push(f);
        }
    }
    let mut total: u64 = keep.iter().map(|f| f.2).sum();
    for f in keep {
        if total <= max_bytes {
            break;
        }
        if f.0 == today {
            continue;
        }
        if std::fs::remove_file(&f.1).is_ok() {
            total -= f.2;
            removed += 1;
        }
    }
    removed
}

/// Free bytes on the disk of `path` (for non-root users).
pub fn free_bytes(path: &Path) -> Option<u64> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes()).ok()?;
    // SAFETY: `statvfs` is plain data that the call fills in; `c` is a valid C string.
    let mut st: libc::statvfs = unsafe { std::mem::zeroed() };
    let r = unsafe { libc::statvfs(c.as_ptr(), &mut st) };
    (r == 0).then(|| (st.f_bavail as u64).saturating_mul(st.f_frsize))
}

// ---- the writer ---------------------------------------------------------------------------------

enum Msg {
    Entry(Entry),
    /// Let go of the open day file (it is about to be removed).
    Close(SyncSender<()>),
    /// Answer on the channel when everything before it is written (tests, API).
    Flush(SyncSender<()>),
}

#[derive(Default)]
struct Shared {
    settings: Mutex<Settings>,
    enabled: AtomicBool,
    show_only: AtomicBool,
    /// Why the writer does not write at the moment.
    paused: Mutex<Option<String>>,
    dropped: std::sync::atomic::AtomicU64,
}

type Probe = Box<dyn Fn(&Path) -> Option<u64> + Send + Sync>;

pub struct AsRun {
    dir: PathBuf,
    settings_path: PathBuf,
    shared: Arc<Shared>,
    tx: Sender<Msg>,
}

/// Where the writer is.
struct Writer {
    dir: PathBuf,
    shared: Arc<Shared>,
    probe: Probe,
    open: Option<(String, std::fs::File)>,
    total: u64,
    last_prune: Option<Instant>,
    last_free: Option<(Instant, Option<u64>)>,
    warned: Option<String>,
}

impl Writer {
    fn pause(&mut self, reason: &str) {
        *self.shared.paused.lock().unwrap_or_else(|e| e.into_inner()) = Some(reason.to_string());
        if self.warned.as_deref() != Some(reason) {
            tracing::warn!("as-run log stopped: {reason}");
            self.warned = Some(reason.to_string());
        }
    }

    fn resume(&mut self) {
        let was = self
            .shared
            .paused
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        if was.is_some() {
            tracing::info!("as-run log continues");
        }
        self.warned = None;
    }

    fn free(&mut self) -> Option<u64> {
        let now = Instant::now();
        if let Some((at, v)) = self.last_free {
            if now.duration_since(at) < FREE_CHECK_EVERY {
                return v;
            }
        }
        let v = (self.probe)(&self.dir);
        self.last_free = Some((now, v));
        v
    }

    fn prune_now(&mut self, today: &str, s: Settings) {
        prune(&self.dir, today, s.retention_days, s.max_mb * 1024 * 1024);
        self.total = day_files(&self.dir).iter().map(|f| f.2).sum();
        self.last_prune = Some(Instant::now());
    }

    fn write(&mut self, e: &Entry) {
        let s = *self
            .shared
            .settings
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !s.enabled {
            return;
        }
        let date = local_date(e.ms);
        let new_day = self.open.as_ref().is_none_or(|(d, _)| *d != date);
        if new_day || self.last_prune.is_none_or(|t| t.elapsed() >= PRUNE_EVERY) {
            if let Err(err) = std::fs::create_dir_all(&self.dir) {
                self.pause(&format!("cannot create the log directory: {err}"));
                self.shared.dropped.fetch_add(1, Ordering::Relaxed);
                return;
            }
            self.prune_now(&date, s);
        }
        let cap = s.max_mb * 1024 * 1024;
        if self.total > cap {
            // the oldest files are gone already: today's file alone is over the cap
            self.prune_now(&date, s);
            if self.total > cap {
                self.pause("the size cap is reached");
                self.shared.dropped.fetch_add(1, Ordering::Relaxed);
                return;
            }
        }
        if s.min_free_mb > 0 {
            if let Some(free) = self.free() {
                if free < s.min_free_mb * 1024 * 1024 {
                    self.pause(&format!(
                        "only {} MiB free on the disk (limit {} MiB)",
                        free / 1024 / 1024,
                        s.min_free_mb
                    ));
                    self.shared.dropped.fetch_add(1, Ordering::Relaxed);
                    return;
                }
            }
        }
        if new_day || self.open.is_none() {
            let path = self.dir.join(format!("{date}.jsonl"));
            match std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&path)
            {
                Ok(f) => self.open = Some((date, f)),
                Err(err) => {
                    self.pause(&format!("{}: {err}", path.display()));
                    self.shared.dropped.fetch_add(1, Ordering::Relaxed);
                    return;
                }
            }
        }
        let mut line = e.to_json().to_string();
        line.push('\n');
        let Some((_, file)) = self.open.as_mut() else {
            return;
        };
        match file.write_all(line.as_bytes()) {
            Ok(()) => {
                self.total += line.len() as u64;
                self.resume();
            }
            Err(err) => {
                self.open = None;
                self.pause(&format!("write error: {err}"));
                self.shared.dropped.fetch_add(1, Ordering::Relaxed);
            }
        }
    }
}

fn run_writer(mut w: Writer, rx: Receiver<Msg>) {
    loop {
        match rx.recv_timeout(PRUNE_EVERY) {
            Ok(Msg::Entry(e)) => w.write(&e),
            Ok(Msg::Flush(done)) => {
                let _ = done.send(());
            }
            Ok(Msg::Close(done)) => {
                w.open = None;
                w.total = 0;
                w.last_prune = None;
                let _ = done.send(());
            }
            Err(RecvTimeoutError::Timeout) => {
                let s = *w.shared.settings.lock().unwrap_or_else(|e| e.into_inner());
                if s.enabled {
                    let today = local_date(now_ms());
                    w.prune_now(&today, s);
                }
            }
            Err(RecvTimeoutError::Disconnected) => break,
        }
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as i64)
}

impl AsRun {
    /// The log below `state_dir`: settings from `log-settings.json` (default off), files in `log/`.
    pub fn new(state_dir: &Path) -> Arc<Self> {
        Self::with_probe(state_dir, Box::new(free_bytes))
    }

    /// Like [`AsRun::new`] with another way to read the free space (tests).
    pub fn with_probe(state_dir: &Path, probe: Probe) -> Arc<Self> {
        let settings_path = state_dir.join(SETTINGS_FILE);
        let settings = std::fs::read(&settings_path)
            .ok()
            .and_then(|b| serde_json::from_slice::<Settings>(&b).ok())
            .filter(|s| s.check().is_ok())
            .unwrap_or_default();
        let shared = Arc::new(Shared {
            settings: Mutex::new(settings),
            enabled: AtomicBool::new(settings.enabled),
            show_only: AtomicBool::new(settings.show_only),
            ..Default::default()
        });
        let dir = state_dir.join(LOG_DIR);
        let (tx, rx) = channel();
        let writer = Writer {
            dir: dir.clone(),
            shared: shared.clone(),
            probe,
            open: None,
            total: 0,
            last_prune: None,
            last_free: None,
            warned: None,
        };
        if let Err(e) = std::thread::Builder::new()
            .name("asrun-log".into())
            .spawn(move || {
                let mut w = writer;
                // at the start: clean up what the settings say (only when the log is on)
                let s = *w.shared.settings.lock().unwrap_or_else(|e| e.into_inner());
                if s.enabled && w.dir.is_dir() {
                    w.prune_now(&local_date(now_ms()), s);
                }
                run_writer(w, rx);
            })
        {
            tracing::error!("cannot start the as-run log writer: {e}");
        }
        Arc::new(Self {
            dir,
            settings_path,
            shared,
            tx,
        })
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    /// Cheap check for the callers: nothing is built when the log is off.
    pub fn enabled(&self) -> bool {
        self.shared.enabled.load(Ordering::Relaxed)
    }

    /// Only entries made in Show mode are wanted (setting «show_only», default on).
    pub fn show_only(&self) -> bool {
        self.shared.show_only.load(Ordering::Relaxed)
    }

    /// Hand an entry to the writer (never waits for the disk).
    pub fn record(&self, e: Entry) {
        if self.enabled() {
            let _ = self.tx.send(Msg::Entry(e));
        }
    }

    pub fn settings(&self) -> Settings {
        *self
            .shared
            .settings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
    }

    /// Change and store the settings (checked first).
    pub fn set_settings(&self, s: Settings) -> Result<(), String> {
        s.check()?;
        let json = serde_json::to_vec_pretty(&s).map_err(|e| e.to_string())?;
        if let Some(parent) = self.settings_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("{}: {e}", parent.display()))?;
        }
        crate::state::write_atomic(&self.settings_path, &json)?;
        *self
            .shared
            .settings
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = s;
        self.shared.enabled.store(s.enabled, Ordering::Relaxed);
        self.shared.show_only.store(s.show_only, Ordering::Relaxed);
        if s.enabled {
            // the next entry looks at the files again, and tries again after a stop
            *self.shared.paused.lock().unwrap_or_else(|e| e.into_inner()) = None;
        }
        Ok(())
    }

    /// Wait until the writer has written everything handed over so far.
    pub fn flush(&self) {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        if self.tx.send(Msg::Flush(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(5));
        }
    }

    /// Size and content of the log, for the settings page.
    pub fn status(&self) -> Value {
        let files = day_files(&self.dir);
        let bytes: u64 = files.iter().map(|f| f.2).sum();
        let entries: u64 = files
            .iter()
            .map(|f| {
                std::fs::read(&f.1)
                    .map(|b| b.iter().filter(|&&c| c == b'\n').count() as u64)
                    .unwrap_or(0)
            })
            .sum();
        let s = self.settings();
        json!({
            "enabled": s.enabled,
            "settings": s,
            "files": files.len(),
            "bytes": bytes,
            "entries": entries,
            "oldest": files.first().map(|f| f.0.clone()),
            "newest": files.last().map(|f| f.0.clone()),
            "free_bytes": free_bytes(self.dir.parent().unwrap_or(&self.dir)),
            "paused": self.shared.paused.lock().unwrap_or_else(|e| e.into_inner()).clone(),
            "dropped": self.shared.dropped.load(Ordering::Relaxed),
        })
    }

    /// Remove day files: all, or those before the day `before` (`YYYY-MM-DD`). Returns how many.
    pub fn delete(&self, before: Option<&str>) -> usize {
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        if self.tx.send(Msg::Close(tx)).is_ok() {
            let _ = rx.recv_timeout(Duration::from_secs(5));
        }
        let mut n = 0;
        for (date, path, _) in day_files(&self.dir) {
            if before.is_none_or(|b| date.as_str() < b) && std::fs::remove_file(path).is_ok() {
                n += 1;
            }
        }
        n
    }

    /// The entries between `from` and `to` (Unix ms; `None` = open) of one player (`None` = all),
    /// oldest first. A file name is only the local day, so the day files around the range are read.
    pub fn read(
        &self,
        from: Option<i64>,
        to: Option<i64>,
        player: Option<&str>,
        limit: usize,
    ) -> (Vec<Value>, bool) {
        let mut out = Vec::new();
        let day = 86_400_000;
        let (lo, hi) = (
            from.map(|f| local_date(f - day)),
            to.map(|t| local_date(t + day)),
        );
        for (date, path, _) in day_files(&self.dir) {
            if lo.as_ref().is_some_and(|l| date < *l) || hi.as_ref().is_some_and(|h| date > *h) {
                continue;
            }
            let Ok(text) = std::fs::read_to_string(&path) else {
                continue;
            };
            for line in text.lines() {
                let Ok(v) = serde_json::from_str::<Value>(line) else {
                    continue; // a half-written last line
                };
                let ms = v.get("ms").and_then(Value::as_i64).unwrap_or(0);
                if from.is_some_and(|f| ms < f) || to.is_some_and(|t| ms > t) {
                    continue;
                }
                if player.is_some_and(|p| v.get("player").and_then(Value::as_str) != Some(p)) {
                    continue;
                }
                if out.len() >= limit {
                    return (out, true);
                }
                out.push(v);
            }
        }
        (out, false)
    }
}

// ---- recent warnings and errors (for «what went wrong») -------------------------------------

const RING_MAX: usize = 200;

static RING: Mutex<VecDeque<Value>> = Mutex::new(VecDeque::new());

/// The last warnings and errors the program logged (oldest first).
pub fn recent_problems() -> Vec<Value> {
    RING.lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .cloned()
        .collect()
}

/// A `tracing` layer that keeps the last warnings and errors in memory.
pub struct RingLayer;

struct Message(String);

impl tracing::field::Visit for Message {
    fn record_debug(&mut self, field: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        if field.name() == "message" {
            self.0 = format!("{value:?}");
        } else {
            if !self.0.is_empty() {
                self.0.push(' ');
            }
            self.0.push_str(&format!("{}={value:?}", field.name()));
        }
    }
}

impl<S: tracing::Subscriber> tracing_subscriber::Layer<S> for RingLayer {
    fn on_event(
        &self,
        event: &tracing::Event<'_>,
        _ctx: tracing_subscriber::layer::Context<'_, S>,
    ) {
        let level = *event.metadata().level();
        if level > tracing::Level::WARN {
            return;
        }
        let mut m = Message(String::new());
        event.record(&mut m);
        let ms = now_ms();
        let mut ring = RING.lock().unwrap_or_else(|e| e.into_inner());
        if ring.len() >= RING_MAX {
            ring.pop_front();
        }
        ring.push_back(json!({
            "t": iso_utc(ms),
            "local": local_string(ms),
            "level": level.as_str().to_lowercase(),
            "target": event.metadata().target(),
            "message": m.0.chars().take(500).collect::<String>(),
        }));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(ms: i64, n: &str) -> Entry {
        Entry {
            ms,
            tc: Some("01:00:00:00".into()),
            player_id: "p1".into(),
            player: "Main, \"One\"".into(),
            number: n.into(),
            cue: "=SUM(A1)".into(),
            files: vec!["a.wav".into(), "b.wav".into()],
            event: "start",
            source: "api".into(),
        }
    }

    fn on(dir: &Path, probe: Probe) -> Arc<AsRun> {
        let a = AsRun::with_probe(dir, probe);
        a.set_settings(Settings {
            enabled: true,
            ..Settings::default()
        })
        .unwrap();
        a
    }

    const T0: i64 = 1_765_972_984_123; // 2025-12-17 12:03:04.123 UTC

    #[test]
    fn civil_dates_and_iso_round_trip() {
        assert_eq!(iso_utc(T0), "2025-12-17T12:03:04.123Z");
        assert_eq!(parse_when("2025-12-17T12:03:04.123Z", false), Some(T0));
        assert_eq!(parse_when(&T0.to_string(), false), Some(T0));
        assert_eq!(parse_when(&(T0 / 1000).to_string(), false), Some(T0 - 123));
        assert_eq!(
            parse_when("2024-02-29T00:00:00Z", false),
            Some(1_709_164_800_000)
        );
        let (a, b) = (
            parse_when("2025-12-17", false).unwrap(),
            parse_when("2025-12-17", true).unwrap(),
        );
        assert!(b > a && b - a >= 23 * 3_600_000 && b - a < 25 * 3_600_000);
        assert!(parse_when("nonsense", false).is_none());
        assert_eq!(local_date(T0).len(), 10);
        for d in [-1, 0, 1, 59, 60, 365, 11_000, 20_000] {
            let (y, m, dd) = civil_from_days(d);
            assert_eq!(days_from_civil(y, m, dd), d);
        }
    }

    #[test]
    fn nothing_is_written_while_the_log_is_off() {
        let d = tempfile::tempdir().unwrap();
        let a = AsRun::with_probe(d.path(), Box::new(|_| Some(u64::MAX)));
        assert!(!a.enabled());
        a.record(entry(T0, "1"));
        a.flush();
        assert!(!d.path().join(LOG_DIR).exists());
        assert!(!d.path().join(SETTINGS_FILE).exists());
    }

    #[test]
    fn entries_are_written_read_and_filtered() {
        let d = tempfile::tempdir().unwrap();
        let a = on(d.path(), Box::new(|_| Some(u64::MAX)));
        let now = now_ms();
        a.record(entry(now - 5000, "1"));
        let mut other = entry(now - 1000, "2");
        other.player_id = "p2".into();
        a.record(other);
        a.flush();
        let (all, cut) = a.read(None, None, None, 100);
        assert_eq!((all.len(), cut), (2, false));
        assert_eq!(all[0]["cue"], "1");
        assert_eq!(all[0]["tc"], "01:00:00:00");
        assert_eq!(all[0]["files"], json!(["a.wav", "b.wav"]));
        assert_eq!(a.read(None, None, Some("p2"), 100).0.len(), 1);
        assert_eq!(a.read(Some(now - 2000), None, None, 100).0.len(), 1);
        assert_eq!(a.read(None, Some(now - 3000), None, 100).0.len(), 1);
        assert_eq!(a.read(None, None, None, 1), (vec![all[0].clone()], true));
        let st = a.status();
        assert_eq!(st["entries"], 2);
        assert_eq!(st["files"], 1);
        // the settings survive a restart
        let b = AsRun::with_probe(d.path(), Box::new(|_| Some(u64::MAX)));
        assert!(b.enabled());
        // delete
        assert_eq!(a.delete(None), 1);
        assert_eq!(a.read(None, None, None, 10).0.len(), 0);
    }

    #[test]
    fn csv_quotes_and_guards_formulas() {
        let v = entry(T0, "3").to_json();
        let row = csv_row(&v);
        assert!(row.starts_with("2025-12-17T12:03:04.123Z,"), "{row}");
        assert!(row.contains("\"Main, \"\"One\"\"\""), "{row}");
        assert!(row.contains(",'=SUM(A1),"), "{row}");
        assert!(row.contains(",a.wav; b.wav,start,api"), "{row}");
        assert_eq!(CSV_HEADER.split(',').count(), 10);
    }

    fn touch(dir: &Path, date: &str, bytes: usize) {
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(format!("{date}.jsonl")), vec![b'x'; bytes]).unwrap();
    }

    #[test]
    fn retention_removes_old_days_but_never_today() {
        let d = tempfile::tempdir().unwrap();
        for day in ["2025-11-01", "2025-11-16", "2025-11-17", "2025-12-17"] {
            touch(d.path(), day, 10);
        }
        // 30 days before 2025-12-17 is 2025-11-17: that day stays
        assert_eq!(prune(d.path(), "2025-12-17", 30, 1 << 30), 2);
        let left: Vec<String> = day_files(d.path()).into_iter().map(|f| f.0).collect();
        assert_eq!(left, ["2025-11-17", "2025-12-17"]);
        // 0 days = no age limit
        assert_eq!(prune(d.path(), "2025-12-17", 0, 1 << 30), 0);
        // today alone is kept, whatever the cap says
        assert_eq!(prune(d.path(), "2025-12-17", 0, 1), 1);
        assert_eq!(day_files(d.path()).len(), 1);
    }

    #[test]
    fn the_size_cap_removes_the_oldest_first() {
        let d = tempfile::tempdir().unwrap();
        for day in ["2025-12-14", "2025-12-15", "2025-12-16", "2025-12-17"] {
            touch(d.path(), day, 400_000);
        }
        // cap 1 MiB: 4 x 400 kB = 1.6 MB, two oldest go
        assert_eq!(prune(d.path(), "2025-12-17", 0, 1 << 20), 2);
        let left: Vec<String> = day_files(d.path()).into_iter().map(|f| f.0).collect();
        assert_eq!(left, ["2025-12-16", "2025-12-17"]);
    }

    #[test]
    fn the_writer_stops_when_the_disk_is_nearly_full_and_continues_later() {
        let d = tempfile::tempdir().unwrap();
        let free = Arc::new(std::sync::atomic::AtomicU64::new(1024 * 1024 * 1024));
        let f = free.clone();
        let a = on(d.path(), Box::new(move |_| Some(f.load(Ordering::Relaxed))));
        a.record(entry(now_ms(), "1"));
        a.flush();
        assert_eq!(a.status()["entries"], 1);
        assert!(a.status()["paused"].is_null());
        // below the limit (100 MiB by default)
        free.store(50 * 1024 * 1024, Ordering::Relaxed);
        // the writer looks at the disk every few seconds: a new writer state is quicker to test
        let b = AsRun::with_probe(d.path(), Box::new(|_| Some(50 * 1024 * 1024)));
        b.record(entry(now_ms(), "2"));
        b.flush();
        assert_eq!(b.status()["entries"], 1, "the second entry was not written");
        assert!(b.status()["paused"].as_str().unwrap().contains("MiB free"));
        assert_eq!(b.status()["dropped"], 1);
        // limit 0 turns the check off
        b.set_settings(Settings {
            enabled: true,
            min_free_mb: 0,
            ..Settings::default()
        })
        .unwrap();
        b.record(entry(now_ms(), "3"));
        b.flush();
        assert_eq!(b.status()["entries"], 2);
        assert!(b.status()["paused"].is_null());
    }

    #[test]
    fn a_cap_that_cannot_be_kept_stops_the_writer() {
        let d = tempfile::tempdir().unwrap();
        let a = on(d.path(), Box::new(|_| Some(u64::MAX)));
        a.set_settings(Settings {
            enabled: true,
            max_mb: 1,
            ..Settings::default()
        })
        .unwrap();
        // today's file is already over the cap
        let today = local_date(now_ms());
        touch(&d.path().join(LOG_DIR), &today, 2 << 20);
        a.record(entry(now_ms(), "1"));
        a.flush();
        assert!(a.status()["paused"].as_str().unwrap().contains("size cap"));
        assert_eq!(a.status()["entries"].as_u64().unwrap(), 0);
    }

    #[test]
    fn show_only_defaults_to_on_and_an_old_settings_file_counts_as_on() {
        assert!(Settings::default().show_only);
        let old: Settings = serde_json::from_str(r#"{"enabled":true}"#).unwrap();
        assert!(old.show_only);
        let d = tempfile::tempdir().unwrap();
        let a = AsRun::with_probe(d.path(), Box::new(|_| None));
        assert!(a.show_only());
        a.set_settings(Settings {
            show_only: false,
            ..Settings::default()
        })
        .unwrap();
        assert!(!a.show_only());
        let b = AsRun::with_probe(d.path(), Box::new(|_| None));
        assert!(!b.show_only(), "stored");
    }

    #[test]
    fn settings_are_checked() {
        let d = tempfile::tempdir().unwrap();
        let a = AsRun::with_probe(d.path(), Box::new(|_| None));
        for bad in [
            Settings {
                max_mb: 0,
                ..Settings::default()
            },
            Settings {
                retention_days: 100_000,
                ..Settings::default()
            },
            Settings {
                min_free_mb: u64::MAX,
                ..Settings::default()
            },
        ] {
            assert!(a.set_settings(bad).is_err());
        }
        assert!(!d.path().join(SETTINGS_FILE).exists());
        assert_eq!(a.settings(), Settings::default());
    }

    #[test]
    fn the_ring_keeps_warnings_and_errors_only() {
        use tracing_subscriber::prelude::*;
        let sub = tracing_subscriber::registry().with(RingLayer);
        tracing::subscriber::with_default(sub, || {
            tracing::info!("not kept");
            tracing::warn!(player = "p1", "kept {}", 1);
            tracing::error!("also kept");
        });
        let all = recent_problems();
        let mine: Vec<&Value> = all
            .iter()
            .filter(|v| v["message"].as_str().is_some_and(|m| m.contains("kept")))
            .collect();
        assert!(mine
            .iter()
            .any(|v| v["level"] == "warn" && v["message"].as_str().unwrap().contains("player=")));
        assert!(mine.iter().any(|v| v["level"] == "error"));
        assert!(!all.iter().any(|v| v["message"] == "not kept"));
    }
}
