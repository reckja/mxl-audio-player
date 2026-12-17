//! «Import from ZIP» for a cue-list player: a ZIP with audio files and (optionally) an
//! `audio-files.csv` that gives the order and the names of the cues.
//!
//! Three steps, so that only the files that are used are unpacked: [`scan`] reads the entry
//! names and the CSV, [`plan`] decides the cues, [`extract`] unpacks the files the plan needs
//! into a library sub-folder. The unpacking is as careful as `config_io::extract_package`
//! (entry count and size limits, real sizes counted, no path leaves the library, files that
//! are already there with the same checksum are reused).

use std::cmp::Ordering;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};

use crate::config_io::{
    free_name, sha256_file, uploads_dir, MAX_ZIP_ENTRIES, MAX_ZIP_ENTRY_BYTES, MAX_ZIP_TOTAL_BYTES,
};

/// The CSV is at most this large (it only holds names).
const MAX_CSV_BYTES: u64 = 8 << 20;
/// The name of the list inside the ZIP (any folder, any case).
pub const CSV_NAME: &str = "audio-files.csv";

/// One row of the CSV that matters: a file to play and the name of its cue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub number: String,
    pub kind: String,
    pub name: String,
    pub target: String,
}

/// What is in the ZIP.
#[derive(Debug, Default)]
pub struct Scan {
    /// Audio entries: the path inside the ZIP (`/`-separated) and the index of the entry.
    pub audio: Vec<(String, usize)>,
    pub rows: Option<Vec<Row>>,
}

/// The cues the import creates, in order.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Plan {
    /// Cue name and the ZIP path of its file.
    pub cues: Vec<(String, String)>,
    /// `File Target` values that no file in the ZIP matches.
    pub missing: Vec<String>,
    /// Rows without a file target.
    pub ignored_rows: usize,
    /// Types of rows that are not `audio` (once per row, in order).
    pub skipped_types: Vec<String>,
    /// Audio files in the ZIP that no row names.
    pub unlisted: Vec<String>,
}

/// Parse CSV text (RFC 4180: quotes, doubled quotes, line breaks inside quotes). Returns the
/// records; blank lines are dropped.
pub fn parse_csv(text: &str) -> Vec<Vec<String>> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    // a semicolon-separated export (a spreadsheet in a German locale) is as common as a comma
    let first = text.lines().next().unwrap_or("");
    let sep = if first.matches(';').count() > first.matches(',').count() {
        ';'
    } else {
        ','
    };
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut quoted = false;
    let mut was_quoted = false;
    let mut chars = text.chars().peekable();
    let mut end_row = |row: &mut Vec<String>, field: &mut String, was_quoted: &mut bool| {
        row.push(std::mem::take(field));
        *was_quoted = false;
        let blank = row.len() == 1 && row[0].trim().is_empty();
        let done = std::mem::take(row);
        if !blank {
            rows.push(done);
        }
    };
    while let Some(c) = chars.next() {
        if quoted {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    quoted = false;
                }
            } else {
                field.push(c);
            }
        } else if c == '"' && field.is_empty() && !was_quoted {
            quoted = true;
            was_quoted = true;
        } else if c == sep {
            row.push(std::mem::take(&mut field));
            was_quoted = false;
        } else if c == '\r' {
            if chars.peek() == Some(&'\n') {
                chars.next();
            }
            end_row(&mut row, &mut field, &mut was_quoted);
        } else if c == '\n' {
            end_row(&mut row, &mut field, &mut was_quoted);
        } else {
            field.push(c);
        }
    }
    if !field.is_empty() || !row.is_empty() {
        end_row(&mut row, &mut field, &mut was_quoted);
    }
    rows
}

/// The rows of `audio-files.csv`: columns `Number, Type, Name, File Target`, found by their
/// header (any case); without a recognisable header the four columns are taken in that order.
pub fn rows_from_csv(text: &str) -> Vec<Row> {
    let records = parse_csv(text);
    let mut it = records.into_iter().peekable();
    let col = |header: &[String], names: &[&str], fallback: usize| {
        header
            .iter()
            .position(|h| names.iter().any(|n| h.trim().eq_ignore_ascii_case(n)))
            .unwrap_or(fallback)
    };
    let mut idx = (0, 1, 2, 3);
    if let Some(h) = it.peek() {
        let has_header = h.iter().any(|f| {
            let f = f.trim();
            f.eq_ignore_ascii_case("file target") || f.eq_ignore_ascii_case("filetarget")
        });
        if has_header {
            idx = (
                col(h, &["number", "no", "nr"], 0),
                col(h, &["type"], 1),
                col(h, &["name"], 2),
                col(h, &["file target", "filetarget", "file", "target"], 3),
            );
            it.next();
        }
    }
    let get =
        |r: &Vec<String>, i: usize| r.get(i).map(|s| s.trim().to_string()).unwrap_or_default();
    it.map(|r| Row {
        number: get(&r, idx.0),
        kind: get(&r, idx.1),
        name: get(&r, idx.2),
        target: get(&r, idx.3),
    })
    .collect()
}

/// «Natural» order: `2` before `10`, letters without regard to case.
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    fn chunks(s: &str) -> Vec<(bool, String)> {
        let mut out: Vec<(bool, String)> = Vec::new();
        for c in s.chars() {
            let d = c.is_ascii_digit();
            match out.last_mut() {
                Some((kind, t)) if *kind == d => t.push(c),
                _ => out.push((d, c.to_string())),
            }
        }
        out
    }
    let (ca, cb) = (chunks(a), chunks(b));
    for (x, y) in ca.iter().zip(cb.iter()) {
        let o = if x.0 && y.0 {
            let (nx, ny) = (x.1.trim_start_matches('0'), y.1.trim_start_matches('0'));
            nx.len().cmp(&ny.len()).then_with(|| nx.cmp(ny))
        } else {
            x.1.to_lowercase().cmp(&y.1.to_lowercase())
        };
        if o != Ordering::Equal {
            return o;
        }
    }
    ca.len().cmp(&cb.len()).then_with(|| a.cmp(b))
}

fn normalise_target(t: &str) -> String {
    let t = t.trim().replace('\\', "/");
    let mut t = t.as_str();
    while let Some(r) = t.strip_prefix("./").or_else(|| t.strip_prefix('/')) {
        t = r;
    }
    t.to_string()
}

fn base(p: &str) -> &str {
    p.rsplit('/').next().unwrap_or(p)
}

/// The ZIP path a `File Target` means: the exact path, the same without regard to case, a path
/// that ends the same way (the ZIP has one folder more or less), or only the file name.
fn resolve<'a>(target: &str, paths: &'a [String]) -> Option<&'a String> {
    let t = normalise_target(target);
    if t.is_empty() {
        return None;
    }
    let tl = t.to_lowercase();
    let lower: Vec<String> = paths.iter().map(|p| p.to_lowercase()).collect();
    if let Some(i) = paths.iter().position(|p| *p == t) {
        return Some(&paths[i]);
    }
    if let Some(i) = lower.iter().position(|p| *p == tl) {
        return Some(&paths[i]);
    }
    if let Some(i) = lower
        .iter()
        .position(|p| p.ends_with(&format!("/{tl}")) || tl.ends_with(&format!("/{p}")))
    {
        return Some(&paths[i]);
    }
    let bl = base(&tl);
    lower.iter().position(|p| base(p) == bl).map(|i| &paths[i])
}

/// Decide the cues. With a list (`rows`) the cues follow its order, one per `audio` row;
/// unlisted files are appended (in natural order) only with `append_unlisted`. Without a list
/// every audio file is a cue, in natural order.
pub fn plan(audio: &[String], rows: Option<&[Row]>, append_unlisted: bool) -> Plan {
    let mut sorted: Vec<String> = audio.to_vec();
    sorted.sort_by(|a, b| natural_cmp(a, b));
    let stem = |p: &str| {
        let b = base(p);
        b.rsplit_once('.').map_or(b, |(s, _)| s).to_string()
    };
    let mut plan = Plan::default();
    let Some(rows) = rows else {
        plan.cues = sorted.iter().map(|p| (stem(p), p.clone())).collect();
        return plan;
    };
    let mut used = std::collections::HashSet::new();
    for r in rows {
        if r.target.is_empty() {
            plan.ignored_rows += 1;
            continue;
        }
        if !r.kind.is_empty() && !r.kind.eq_ignore_ascii_case("audio") {
            plan.skipped_types.push(r.kind.clone());
            continue;
        }
        match resolve(&r.target, &sorted) {
            Some(p) => {
                used.insert(p.clone());
                let name = if r.name.is_empty() {
                    stem(p)
                } else {
                    r.name.clone()
                };
                plan.cues.push((name, p.clone()));
            }
            None => plan.missing.push(r.target.clone()),
        }
    }
    plan.unlisted = sorted
        .iter()
        .filter(|p| !used.contains(*p))
        .cloned()
        .collect();
    if append_unlisted {
        let extra: Vec<(String, String)> =
            plan.unlisted.iter().map(|p| (stem(p), p.clone())).collect();
        plan.cues.extend(extra);
    }
    plan
}

/// A folder name in the library made from the name of the ZIP.
pub fn folder_name(zip_name: &str) -> String {
    let stem = zip_name.rsplit(['/', '\\']).next().unwrap_or(zip_name);
    let stem = stem
        .strip_suffix(".zip")
        .or_else(|| stem.strip_suffix(".ZIP"))
        .unwrap_or(stem);
    let cleaned: String = stem
        .chars()
        .map(|c| {
            if c.is_alphanumeric() || matches!(c, ' ' | '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .collect();
    let cleaned = cleaned.trim().trim_start_matches('.').trim().to_string();
    let cut: String = cleaned.chars().take(60).collect();
    if cut.is_empty() {
        "import".into()
    } else {
        cut
    }
}

fn open(zip_path: &Path) -> Result<zip::ZipArchive<std::io::BufReader<std::fs::File>>, String> {
    let file = std::fs::File::open(zip_path).map_err(|e| e.to_string())?;
    let zip = zip::ZipArchive::new(std::io::BufReader::new(file))
        .map_err(|e| format!("not a ZIP file: {e}"))?;
    if zip.len() > MAX_ZIP_ENTRIES {
        return Err(format!("more than {MAX_ZIP_ENTRIES} entries"));
    }
    Ok(zip)
}

fn is_junk(path: &str) -> bool {
    path.split('/')
        .any(|s| s == "__MACOSX" || s.starts_with("._") || s == ".DS_Store")
}

/// Read the entry names and the CSV. A name that would leave the target folder (`..`, an absolute
/// path) refuses the whole ZIP; symbolic links are ignored.
pub fn scan(zip_path: &Path) -> Result<Scan, String> {
    let mut zip = open(zip_path)?;
    let mut out = Scan::default();
    let mut csv: Option<(usize, usize)> = None; // (index, depth): the shallowest list wins
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|e| e.to_string())?;
        if entry.is_dir() {
            continue;
        }
        let raw = entry.name().replace('\\', "/");
        if entry.enclosed_name().is_none() || raw.split('/').any(|s| s == "..") {
            return Err(format!("the entry {raw:?} leaves the target folder"));
        }
        if entry.unix_mode().is_some_and(|m| m & 0o170000 == 0o120000) || is_junk(&raw) {
            continue;
        }
        if base(&raw).eq_ignore_ascii_case(CSV_NAME) {
            let depth = raw.matches('/').count();
            if csv.is_none_or(|(_, d)| depth < d) {
                csv = Some((i, depth));
            }
            continue;
        }
        if crate::decode::is_audio(Path::new(&raw)) {
            out.audio.push((raw, i));
        }
    }
    // one folder around everything (the usual «zip the folder»): leave it out
    if let Some(first) = out
        .audio
        .first()
        .and_then(|a| a.0.split_once('/'))
        .map(|(f, _)| f.to_string())
    {
        let prefix = format!("{first}/");
        if out.audio.iter().all(|a| a.0.starts_with(&prefix)) {
            for a in &mut out.audio {
                a.0 = a.0[prefix.len()..].to_string();
            }
        }
    }
    if let Some((i, _)) = csv {
        let entry = zip.by_index(i).map_err(|e| e.to_string())?;
        let mut buf = Vec::new();
        entry
            .take(MAX_CSV_BYTES + 1)
            .read_to_end(&mut buf)
            .map_err(|e| e.to_string())?;
        if buf.len() as u64 > MAX_CSV_BYTES {
            return Err(format!("{CSV_NAME} is too large"));
        }
        out.rows = Some(rows_from_csv(&String::from_utf8_lossy(&buf)));
    }
    Ok(out)
}

/// What unpacking did.
#[derive(Debug, Default)]
pub struct Extracted {
    /// ZIP path → name in the library, for every file the plan needs.
    pub names: Vec<(String, String)>,
    /// Files newly written (to remove again when the import fails later).
    pub created: Vec<PathBuf>,
    /// Files that were in the library already with the same content.
    pub reused: usize,
}

/// Unpack the entries `wanted` (index in the ZIP, path in the ZIP) into `library/<folder>/…`.
pub fn extract(
    zip_path: &Path,
    library: &Path,
    folder: &str,
    wanted: &[(usize, String)],
) -> Result<Extracted, String> {
    let mut zip = open(zip_path)?;
    let tmp_dir = uploads_dir(library).map_err(|e| e.to_string())?;
    let mut out = Extracted::default();
    let mut unpacked = 0u64;
    let result: Result<(), String> = (|| {
        for (index, path) in wanted {
            let name = format!("{folder}/{path}");
            crate::session::ClipCache::check_name(&name).map_err(|e| e.to_string())?;
            let mut entry = zip.by_index(*index).map_err(|e| e.to_string())?;
            if entry.size() > MAX_ZIP_ENTRY_BYTES || unpacked + entry.size() > MAX_ZIP_TOTAL_BYTES {
                return Err(format!("{path}: unpacks to more than the limit"));
            }
            let tmp = tmp_dir.join(format!("extract-{}.part", uuid::Uuid::new_v4()));
            let mut bytes = 0u64;
            let hash = (|| -> std::io::Result<String> {
                let mut f = std::fs::File::create(&tmp)?;
                let mut hasher = Sha256::new();
                let mut buf = vec![0u8; 1 << 20];
                loop {
                    let n = entry.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    bytes += n as u64;
                    if bytes > MAX_ZIP_ENTRY_BYTES || unpacked + bytes > MAX_ZIP_TOTAL_BYTES {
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
                    return Err(format!("{path}: {e}"));
                }
            };
            unpacked += bytes;
            let mut final_name = name.clone();
            let target = library.join(&name);
            if target.exists() {
                if sha256_file(&target).is_ok_and(|h| h == hash) {
                    let _ = std::fs::remove_file(&tmp);
                    out.reused += 1;
                    out.names.push((path.clone(), name));
                    continue;
                }
                final_name = free_name(library, &name);
            }
            let target = library.join(&final_name);
            if let Some(parent) = target.parent() {
                std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            if let Err(e) = std::fs::rename(&tmp, &target) {
                let _ = std::fs::remove_file(&tmp);
                return Err(format!("{final_name}: {e}"));
            }
            out.created.push(target);
            out.names.push((path.clone(), final_name));
        }
        Ok(())
    })();
    if let Err(e) = result {
        for p in &out.created {
            let _ = std::fs::remove_file(p);
        }
        return Err(e);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use zip::write::SimpleFileOptions;

    fn row(n: &str, t: &str, name: &str, target: &str) -> Row {
        Row {
            number: n.into(),
            kind: t.into(),
            name: name.into(),
            target: target.into(),
        }
    }

    #[test]
    fn csv_quotes_breaks_and_bom() {
        let text = "\u{feff}Number,Type,Name,File Target\r\n1,audio,\"Intro, long\",audio/a.wav\r\n\"2\",audio,\"He said \"\"hi\"\"\",audio/b.wav\r\n\r\n3,audio,\"two\nlines\",audio/c.wav";
        let rows = rows_from_csv(text);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].name, "Intro, long");
        assert_eq!(rows[1].name, "He said \"hi\"");
        assert_eq!(rows[2].name, "two\nlines");
        assert_eq!(rows[2].target, "audio/c.wav");
    }

    #[test]
    fn csv_semicolon_and_columns_by_header() {
        let rows = rows_from_csv("File Target;Name;Number;Type\naudio/x.wav;X;12.1;audio\n");
        assert_eq!(rows, vec![row("12.1", "audio", "X", "audio/x.wav")]);
    }

    #[test]
    fn csv_without_header_takes_four_columns() {
        let rows = rows_from_csv("1,audio,A,a.wav\n");
        assert_eq!(rows, vec![row("1", "audio", "A", "a.wav")]);
    }

    #[test]
    fn natural_order() {
        let mut v = vec!["a10.wav", "a2.wav", "A1.wav", "a02b.wav", "b.wav"];
        v.sort_by(|a, b| natural_cmp(a, b));
        assert_eq!(v, ["A1.wav", "a2.wav", "a02b.wav", "a10.wav", "b.wav"]);
    }

    fn paths(v: &[&str]) -> Vec<String> {
        v.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn plan_follows_the_list() {
        let audio = paths(&["audio/b.wav", "audio/a.wav", "audio/z.wav"]);
        let rows = vec![
            row("", "", "Section", ""),
            row("1", "audio", "Second", "audio/b.wav"),
            row("2", "audio", "First", "AUDIO/A.WAV"),
            row("3", "video", "Clip", "v.mp4"),
            row("4", "audio", "Again", "b.wav"), // by file name; the same file twice
            row("5", "audio", "Gone", "audio/nope.wav"),
            row("6", "audio", "", "audio/a.wav"),
        ];
        let p = plan(&audio, Some(&rows), false);
        let names: Vec<&str> = p.cues.iter().map(|c| c.0.as_str()).collect();
        assert_eq!(names, ["Second", "First", "Again", "a"]);
        assert_eq!(p.cues[2].1, "audio/b.wav");
        assert_eq!(p.missing, ["audio/nope.wav"]);
        assert_eq!(p.ignored_rows, 1);
        assert_eq!(p.skipped_types, ["video"]);
        assert_eq!(p.unlisted, ["audio/z.wav"]);
        let q = plan(&audio, Some(&rows), true);
        assert_eq!(
            q.cues.last().unwrap(),
            &("z".to_string(), "audio/z.wav".to_string())
        );
    }

    #[test]
    fn plan_without_list_is_natural_order() {
        let audio = paths(&["s/10 b.wav", "s/2 a.wav"]);
        let p = plan(&audio, None, false);
        assert_eq!(p.cues[0].1, "s/2 a.wav");
        assert_eq!(p.cues[1].0, "10 b");
    }

    #[test]
    fn folder_names_are_safe() {
        assert_eq!(folder_name("C:\\x\\Der kleine Tag.zip"), "Der kleine Tag");
        assert_eq!(folder_name("../../evil.zip"), "evil");
        assert_eq!(folder_name("..zip"), "import");
        assert_eq!(folder_name("a:b*c.zip"), "a_b_c");
    }

    fn make_zip(path: &Path, entries: &[(&str, &[u8])]) {
        let mut z = zip::ZipWriter::new(std::fs::File::create(path).unwrap());
        for (n, d) in entries {
            z.start_file(*n, SimpleFileOptions::default()).unwrap();
            z.write_all(d).unwrap();
        }
        z.finish().unwrap();
    }

    #[test]
    fn scan_refuses_a_path_that_leaves_the_folder() {
        let d = tempfile::tempdir().unwrap();
        let z = d.path().join("evil.zip");
        make_zip(&z, &[("../x.wav", b"x")]);
        let e = scan(&z).unwrap_err();
        assert!(e.contains("leaves the target folder"), "{e}");
        make_zip(&z, &[("/abs.wav", b"x")]);
        assert!(scan(&z).is_err());
    }

    #[test]
    fn scan_and_extract() {
        let d = tempfile::tempdir().unwrap();
        let lib = d.path().join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        let z = d.path().join("t.zip");
        make_zip(
            &z,
            &[
                (
                    "pack/audio-files.csv",
                    b"Number,Type,Name,File Target\n1,audio,A,audio/a.wav\n",
                ),
                ("pack/audio/a.wav", b"AAAA"),
                ("__MACOSX/pack/audio/._a.wav", b"junk"),
                ("pack/readme.txt", b"hi"),
            ],
        );
        let s = scan(&z).unwrap();
        assert_eq!(s.audio.len(), 1);
        let rows = s.rows.unwrap();
        assert_eq!(rows.len(), 1);
        let paths: Vec<String> = s.audio.iter().map(|a| a.0.clone()).collect();
        let p = plan(&paths, Some(&rows), false);
        assert_eq!(p.cues[0].1, "audio/a.wav");
        let wanted: Vec<(usize, String)> = s.audio.iter().map(|(p, i)| (*i, p.clone())).collect();
        let e = extract(&z, &lib, "pack", &wanted).unwrap();
        assert_eq!(e.names[0].1, "pack/audio/a.wav");
        assert_eq!(
            std::fs::read(lib.join("pack/audio/a.wav")).unwrap(),
            b"AAAA"
        );
        // the same ZIP again: the file is reused, nothing new
        let e2 = extract(&z, &lib, "pack", &wanted).unwrap();
        assert_eq!((e2.created.len(), e2.reused), (0, 1));
        // other content under the same name: a free name
        std::fs::write(lib.join("pack/audio/a.wav"), b"other").unwrap();
        let e3 = extract(&z, &lib, "pack", &wanted).unwrap();
        assert_eq!(e3.names[0].1, "pack/audio/a-2.wav");
    }

    #[test]
    fn extract_stops_at_the_size_limit() {
        let d = tempfile::tempdir().unwrap();
        let lib = d.path().join("lib");
        std::fs::create_dir_all(&lib).unwrap();
        let z = d.path().join("big.zip");
        let big = vec![0u8; (MAX_ZIP_ENTRY_BYTES + 1) as usize];
        make_zip(&z, &[("a.wav", &big)]);
        let s = scan(&z).unwrap();
        let wanted: Vec<(usize, String)> = s.audio.iter().map(|(p, i)| (*i, p.clone())).collect();
        assert!(extract(&z, &lib, "f", &wanted).is_err());
        assert!(!lib.join("f/a.wav").exists());
    }
}
