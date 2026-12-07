//! Scanning a folder of recorded sessions, and saying plainly what does not fit.
//!
//! The scan is shallow (the folder and instrument sub-folders up to
//! [`MAX_DEPTH`] deep), looks at no more than [`MAX_SCANNED_ENTRIES`] entries and
//! identifies each file from its first few kilobytes, so it stays instant on
//! the thread that asks. Everything that is *not* a session is reported rather
//! than silently skipped, and so is a scan the cap cut short.

use std::io::Read as _;
use std::path::{Path, PathBuf};

use crate::context;
use crate::format::{self, FormatError, FormatErrorKind, UtcOffset};
use crate::session::{self, SessionDate};

/// How much of a file is read to identify it; a session's trades are never
/// touched while scanning.
const HEAD_BYTES: u64 = 16 * 1024;

/// How deep below the chosen folder the scan looks: the folder itself, plus one
/// level of instrument sub-folders.
pub const MAX_DEPTH: usize = 1;

/// The most folder entries, files and sub-folders alike, one [`scan`] looks
/// at, each folder's names in reverse order (date-named days newest first). A
/// folder holding more is cut short and says so with
/// [`ProblemKind::ScanTruncated`], so a huge folder costs the window thread
/// that scans it a bounded pause.
pub const MAX_SCANNED_ENTRIES: usize = 4096;

/// The most names one folder's listing reads and orders before the scan
/// spends [`MAX_SCANNED_ENTRIES`] on them. Reading a name opens no file, so it
/// sits well above the entry cap; a folder holding more is cut short too, and
/// only then does which part is listed follow the file system's own order.
pub const MAX_FOLDER_NAMES: usize = 65_536;

/// A file in the folder that is not a playable session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProblemKind {
    /// The chosen path does not exist.
    FolderMissing,
    /// The chosen path exists but is a file, not a folder.
    NotAFolder,
    /// The folder could not be listed.
    FolderUnreadable,
    /// The folder holds no session files at all.
    NoSessions,
    /// A file that is not a `.csv`, so it was not considered.
    NotASessionFile,
    /// A raw MT5/order-flow recording that has to be converted first.
    NeedsImport,
    /// A `.csv` that could not be read from disk.
    Unreadable,
    /// A `.csv` whose header does not follow the replay format.
    BadFormat(FormatErrorKind),
    /// The folder holds more entries than one scan looks at: what is listed
    /// is part of it.
    ScanTruncated,
}

impl ProblemKind {
    /// A short, stable token for logs and tests.
    #[must_use]
    pub fn code(self) -> &'static str {
        match self {
            ProblemKind::FolderMissing => "folder_missing",
            ProblemKind::NotAFolder => "not_a_folder",
            ProblemKind::FolderUnreadable => "folder_unreadable",
            ProblemKind::NoSessions => "no_sessions",
            ProblemKind::NotASessionFile => "not_a_session_file",
            ProblemKind::NeedsImport => "needs_import",
            ProblemKind::Unreadable => "unreadable",
            ProblemKind::BadFormat(kind) => kind.code(),
            ProblemKind::ScanTruncated => "scan_truncated",
        }
    }

    /// What to change so the folder loads.
    #[must_use]
    pub fn advice(self) -> &'static str {
        match self {
            ProblemKind::FolderMissing => "Pick a folder that exists.",
            ProblemKind::NotAFolder => "Pick the folder that holds the session files, not a file.",
            ProblemKind::FolderUnreadable => {
                "Check quantick may list this folder, then open it again."
            }
            ProblemKind::NoSessions => {
                "Put one .csv per session day in the folder, or in a sub-folder named after the instrument."
            }
            ProblemKind::NotASessionFile => "Replay sessions are .csv files; this one was skipped.",
            ProblemKind::NeedsImport => {
                "Convert the recording first: cargo run -p quantick-replay --example import_mt5_ndjson -- --in <file> --out <replay folder>"
            }
            ProblemKind::Unreadable => "Check the file still exists and that quantick may read it.",
            ProblemKind::BadFormat(kind) => kind.advice(),
            ProblemKind::ScanTruncated => {
                "Move older sessions to another folder, so every file of this one is scanned."
            }
        }
    }

    /// Whether this stops the folder from being usable at all, as opposed to
    /// one file being left out.
    #[must_use]
    pub fn is_fatal(self) -> bool {
        matches!(
            self,
            ProblemKind::FolderMissing
                | ProblemKind::NotAFolder
                | ProblemKind::FolderUnreadable
                | ProblemKind::NoSessions
        )
    }
}

/// Something in the chosen folder that quantick could not play, with the reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    /// `None` when the problem is about the folder itself.
    pub path: Option<PathBuf>,
    pub kind: ProblemKind,
    /// What was found, in the folder's own words.
    pub detail: String,
}

impl Problem {
    /// The name to show: the file name, or the folder when there is no file.
    #[must_use]
    pub fn subject(&self) -> String {
        self.path.as_ref().map_or_else(
            || "folder".to_string(),
            |p| {
                p.file_name()
                    .map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into())
            },
        )
    }

    #[must_use]
    pub fn advice(&self) -> &'static str {
        self.kind.advice()
    }
}

/// A session file found in the folder, identified without parsing its trades.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionEntry {
    pub path: PathBuf,
    /// Instrument, from the `# symbol=` line or the folder layout.
    pub symbol: String,
    /// Session day, when the file name follows the convention.
    pub date: Option<SessionDate>,
    /// File size, for the "this one is big" signal in the picker.
    pub size_bytes: u64,
    pub timezone: UtcOffset,
    /// Whether the file declared that offset, or defaulted to UTC.
    pub timezone_declared: bool,
    /// How the recorder decided the aggressor side, when it said.
    pub side_source: Option<String>,
    /// Whether the file carries bid/ask alongside each print.
    pub has_quotes: bool,
    /// Non-fatal remarks: the file loads, but something is worth knowing.
    pub notes: Vec<String>,
    /// Whether the run-up candles written with the tape sit beside it, as
    /// [`context::context_path`] names them. A tape without them is a
    /// download that did not finish, or one asked for with no run-up.
    pub has_context: bool,
}

impl SessionEntry {
    /// Instrument and day, e.g. `WINJ26 · 2026-03-16`.
    #[must_use]
    pub fn label(&self) -> String {
        match self.date {
            Some(date) => format!("{} · {}", self.symbol, date.label()),
            None => format!("{} · {}", self.symbol, self.file_name()),
        }
    }

    #[must_use]
    pub fn file_name(&self) -> String {
        self.path
            .file_name()
            .map_or_else(String::new, |n| n.to_string_lossy().into())
    }

    /// Size rendered for a person, e.g. `14.6 MB`.
    #[must_use]
    pub fn size_label(&self) -> String {
        let bytes = self.size_bytes as f64;
        if bytes >= 1024.0 * 1024.0 {
            format!("{:.1} MB", bytes / (1024.0 * 1024.0))
        } else if bytes >= 1024.0 {
            format!("{:.0} kB", bytes / 1024.0)
        } else {
            format!("{} B", self.size_bytes)
        }
    }
}

/// Everything the chosen folder holds: what can be played, and what cannot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Library {
    pub root: PathBuf,
    /// Playable sessions, sorted by instrument then day.
    pub sessions: Vec<SessionEntry>,
    /// Everything that did not fit, with the reason.
    pub problems: Vec<Problem>,
}

impl Library {
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.sessions.is_empty()
    }

    /// Whether the scan stopped at its entry cap before the folder ended.
    #[must_use]
    pub fn is_truncated(&self) -> bool {
        self.problems
            .iter()
            .any(|problem| problem.kind == ProblemKind::ScanTruncated)
    }

    /// The instruments found, in display order, without repeats.
    #[must_use]
    pub fn symbols(&self) -> Vec<String> {
        let mut out: Vec<String> = Vec::new();
        for session in &self.sessions {
            if !out.contains(&session.symbol) {
                out.push(session.symbol.clone());
            }
        }
        out
    }
}

/// Scan `root` for playable sessions, looking at no more than
/// [`MAX_SCANNED_ENTRIES`] entries.
///
/// Never fails: a folder that cannot be listed comes back as a [`Library`] with
/// no sessions and a [`Problem`] explaining why, which is what the UI shows.
#[must_use]
pub fn scan(root: &Path) -> Library {
    scan_within(root, MAX_SCANNED_ENTRIES)
}

/// [`scan`], looking at no more than `max_entries` entries; past them it
/// stops and reports [`ProblemKind::ScanTruncated`].
#[must_use]
pub fn scan_within(root: &Path, max_entries: usize) -> Library {
    scan_bounded(
        root,
        Budget {
            left: max_entries,
            folder_names: MAX_FOLDER_NAMES,
            cut: false,
        },
    )
}

fn scan_bounded(root: &Path, mut budget: Budget) -> Library {
    let mut library = Library {
        root: root.to_path_buf(),
        sessions: Vec::new(),
        problems: Vec::new(),
    };

    match std::fs::metadata(root) {
        Err(e) => {
            let kind = if e.kind() == std::io::ErrorKind::NotFound {
                ProblemKind::FolderMissing
            } else {
                ProblemKind::FolderUnreadable
            };
            library.problems.push(Problem {
                path: None,
                kind,
                detail: format!("{}: {e}", root.display()),
            });
            return library;
        }
        Ok(meta) if !meta.is_dir() => {
            library.problems.push(Problem {
                path: None,
                kind: ProblemKind::NotAFolder,
                detail: format!("{} is a file", root.display()),
            });
            return library;
        }
        Ok(_) => {}
    }

    visit(root, 0, &mut budget, &mut library);
    if budget.cut {
        library.problems.push(Problem {
            path: None,
            kind: ProblemKind::ScanTruncated,
            detail: "stopped before the folder ended".to_string(),
        });
    }

    // Deterministic order: instrument, then day, then file name. The picker
    // must list the same sessions in the same order on every open.
    library.sessions.sort_by(|a, b| {
        a.symbol
            .cmp(&b.symbol)
            .then(a.date.cmp(&b.date))
            .then(a.path.cmp(&b.path))
    });
    library.problems.sort_by(|a, b| a.path.cmp(&b.path));

    // "Nothing here" only when nothing else was said: a folder whose files were
    // all rejected already carries the reasons.
    if library.sessions.is_empty() && library.problems.is_empty() {
        library.problems.insert(
            0,
            Problem {
                path: None,
                kind: ProblemKind::NoSessions,
                detail: format!("no replay sessions in {}", root.display()),
            },
        );
    }
    library
}

/// The entries a scan may still look at, the names one folder may list, and
/// whether the folder held more than either.
struct Budget {
    left: usize,
    folder_names: usize,
    cut: bool,
}

fn visit(dir: &Path, depth: usize, budget: &mut Budget, library: &mut Library) {
    if budget.left == 0 {
        budget.cut = true;
        return;
    }
    let entries = match std::fs::read_dir(dir) {
        Ok(entries) => entries,
        Err(e) => {
            library.problems.push(Problem {
                path: (depth > 0).then(|| dir.to_path_buf()),
                kind: ProblemKind::FolderUnreadable,
                detail: format!("{}: {e}", dir.display()),
            });
            return;
        }
    };

    // Names in reverse order, whatever order the file system lists them in, so
    // a cut keeps the latest date-named days and the same folder always lists
    // the same part, as long as it holds no more than `folder_names`.
    let mut entries: Vec<_> = entries.flatten().take(budget.folder_names + 1).collect();
    if entries.len() > budget.folder_names {
        entries.truncate(budget.folder_names);
        budget.cut = true;
    }
    entries.sort_by_key(|entry| std::cmp::Reverse(entry.file_name()));
    for entry in entries {
        if budget.left == 0 {
            budget.cut = true;
            return;
        }
        budget.left -= 1;
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            if depth < MAX_DEPTH {
                visit(&path, depth + 1, budget, library);
            }
            continue;
        }
        if !file_type.is_file() {
            continue;
        }
        let size = entry.metadata().map(|m| m.len()).unwrap_or_default();
        classify(&path, size, library);
    }
}

fn classify(path: &Path, size_bytes: u64, library: &mut Library) {
    // A context file belongs to a session (`Session::load` picks it up), so it
    // is neither listed nor reported as a problem.
    if context::is_context_file(path) {
        return;
    }

    let extension = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();

    if extension != format::FILE_EXTENSION {
        // Only speak up about files a person might have expected to work.
        let kind = match extension.as_str() {
            "ndjson" | "jsonl" => Some(ProblemKind::NeedsImport),
            "txt" | "json" | "scid" | "nrd" | "gz" | "zip" | "tsv" => {
                Some(ProblemKind::NotASessionFile)
            }
            _ => None,
        };
        if let Some(kind) = kind {
            library.problems.push(Problem {
                path: Some(path.to_path_buf()),
                kind,
                detail: match kind {
                    ProblemKind::NeedsImport => "raw recording, not a replay session".to_string(),
                    _ => format!("`.{extension}` is not a replay session file"),
                },
            });
        }
        return;
    }

    let head = match read_head(path) {
        Ok(head) => head,
        Err(e) => {
            library.problems.push(Problem {
                path: Some(path.to_path_buf()),
                kind: ProblemKind::Unreadable,
                detail: e.to_string(),
            });
            return;
        }
    };

    match format::parse_header(&head) {
        Ok(header) => {
            let mut notes = Vec::new();
            if !header.timezone_declared {
                notes.push("no `# timezone=` line — times are read as UTC".to_string());
            }
            if !header.columns.ignored().is_empty() {
                notes.push(format!(
                    "ignored column(s): {}",
                    header.columns.ignored().join(", ")
                ));
            }
            let date = session::date_from_path(path);
            if date.is_none() {
                notes.push("file name is not YYYYMMDD, so the session day is unknown".to_string());
            }
            let symbol = header
                .symbol
                .clone()
                .or_else(|| session::symbol_from_path(path))
                .unwrap_or_else(|| "unknown".to_string());
            library.sessions.push(SessionEntry {
                path: path.to_path_buf(),
                symbol,
                date,
                size_bytes,
                timezone: header.timezone,
                timezone_declared: header.timezone_declared,
                side_source: header.side_source,
                has_quotes: header.columns.has_quotes(),
                notes,
                has_context: context::context_path(path).is_file(),
            });
        }
        Err(FormatError { kind, detail, line }) => {
            library.problems.push(Problem {
                path: Some(path.to_path_buf()),
                kind: ProblemKind::BadFormat(kind),
                detail: if line == 0 {
                    detail
                } else {
                    format!("line {line}: {detail}")
                },
            });
        }
    }
}

/// Read the first [`HEAD_BYTES`] of a file as text, cut back to the last
/// complete line so a truncated row is never parsed as a real one.
fn read_head(path: &Path) -> std::io::Result<String> {
    let file = std::fs::File::open(path)?;
    let mut buffer = Vec::with_capacity(HEAD_BYTES as usize);
    file.take(HEAD_BYTES).read_to_end(&mut buffer)?;
    let text = String::from_utf8_lossy(&buffer).into_owned();
    match text.rfind('\n') {
        Some(at) if buffer.len() as u64 == HEAD_BYTES => Ok(text[..=at].to_string()),
        _ => Ok(text),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::scratch::ScratchDir;

    const GOOD: &str = "\
# quantick-replay 1
# symbol=WINJ26
# timezone=-03:00
Date,Time,Price,Bid,Ask,Volume,Side
2026-03-16,10:00:00.000,182035,182030,182035,12,B
";

    #[test]
    fn finds_sessions_in_instrument_sub_folders() {
        let scratch = ScratchDir::new("subfolders");
        scratch.write("WINJ26/20260316.csv", GOOD);
        scratch.write("WINJ26/20260317.csv", GOOD);

        let library = scan(scratch.path());
        assert_eq!(library.sessions.len(), 2);
        assert_eq!(library.symbols(), ["WINJ26"]);
        assert_eq!(library.sessions[0].label(), "WINJ26 · 2026-03-16");
        assert_eq!(library.sessions[1].label(), "WINJ26 · 2026-03-17");
        assert!(library.sessions[0].has_quotes);
        assert!(library.problems.is_empty(), "{:?}", library.problems);
    }

    #[test]
    fn finds_flat_files_named_symbol_date() {
        let scratch = ScratchDir::new("flat");
        scratch.write("WINJ26-20260316.csv", GOOD);

        let library = scan(scratch.path());
        assert_eq!(library.sessions.len(), 1);
        assert_eq!(library.sessions[0].symbol, "WINJ26");
    }

    #[test]
    fn sessions_are_listed_in_a_stable_order() {
        let scratch = ScratchDir::new("order");
        scratch.write("WDO/20260317.csv", GOOD);
        scratch.write("WDO/20260316.csv", GOOD);
        scratch.write("WINJ26/20260316.csv", GOOD);

        let first = scan(scratch.path());
        let second = scan(scratch.path());
        assert_eq!(first, second);
        let dates: Vec<String> = first
            .sessions
            .iter()
            .map(|s| format!("{}/{}", s.symbol, s.date.unwrap().label()))
            .collect();
        // `# symbol=WINJ26` in the file wins over the folder name, so both WDO
        // files report WINJ26 here; the point is the order is deterministic.
        assert_eq!(dates.len(), 3);
        assert!(dates.windows(2).all(|w| w[0] <= w[1]), "{dates:?}");
    }

    #[test]
    fn a_missing_folder_is_reported_not_silently_empty() {
        let library = scan(Path::new("does/not/exist/anywhere"));
        assert!(library.is_empty());
        assert_eq!(library.problems[0].kind, ProblemKind::FolderMissing);
        assert!(library.problems[0].kind.is_fatal());
    }

    #[test]
    fn an_empty_folder_says_what_it_expected() {
        let scratch = ScratchDir::new("empty");
        let library = scan(scratch.path());
        assert_eq!(library.problems[0].kind, ProblemKind::NoSessions);
        assert!(library.problems[0].advice().contains(".csv"));
    }

    #[test]
    fn raw_recordings_point_at_the_importer() {
        let scratch = ScratchDir::new("ndjson");
        scratch.write(
            "mt5_orderflow_20260316.ndjson",
            "{\"event_type\":\"tick\"}\n",
        );

        let library = scan(scratch.path());
        assert!(library.is_empty());
        let problem = library
            .problems
            .iter()
            .find(|p| p.kind == ProblemKind::NeedsImport)
            .expect("needs-import problem");
        assert!(problem.advice().contains("import_mt5_ndjson"));
        assert_eq!(problem.subject(), "mt5_orderflow_20260316.ndjson");
    }

    #[test]
    fn a_context_file_is_neither_a_session_nor_a_complaint() {
        let scratch = ScratchDir::new("context-passed-over");
        scratch.write("WINQ26/20260316.csv", GOOD);
        scratch.write(
            "WINQ26/20260316.context.csv",
            "# interval_ms=60000\nDate,Time,Open,High,Low,Close,Volume\n",
        );

        let library = scan(scratch.path());
        assert_eq!(
            library.sessions.len(),
            1,
            "the day is listed once, not twice"
        );
        assert!(
            library.problems.is_empty(),
            "a context file is not the user's mistake: {:?}",
            library.problems
        );
    }

    /// Read from the folder on every scan, never remembered: a tape whose
    /// run-up was never written says so until the run-up is there.
    #[test]
    fn a_session_knows_whether_its_run_up_sits_beside_it() {
        let scratch = ScratchDir::new("run-up-beside");
        scratch.write("WINQ26/20260316.csv", GOOD);
        let has_context = |scratch: &ScratchDir| scan(scratch.path()).sessions[0].has_context;
        assert!(!has_context(&scratch), "a tape alone");
        scratch.write(
            "WINQ26/20260316.context.csv",
            "# interval_ms=60000\nDate,Time,Open,High,Low,Close,Volume\n",
        );
        assert!(has_context(&scratch), "a fresh scan sees the run-up");
    }

    #[test]
    fn a_malformed_csv_is_reported_with_its_reason() {
        let scratch = ScratchDir::new("malformed");
        scratch.write("WINJ26/20260316.csv", "Date,Time,Price,Volume\n1,2,3,4\n");

        let library = scan(scratch.path());
        assert!(library.is_empty());
        // The file's own reason is the whole message — no generic "nothing here"
        // line on top of it.
        assert_eq!(library.problems.len(), 1);
        let problem = &library.problems[0];
        assert_eq!(
            problem.kind,
            ProblemKind::BadFormat(FormatErrorKind::MissingColumn)
        );
        assert!(problem.detail.contains("Side"), "{}", problem.detail);
        assert!(problem.advice().contains("Side"));
    }

    #[test]
    fn undeclared_timezone_and_unknown_day_come_back_as_notes() {
        let scratch = ScratchDir::new("notes");
        scratch.write(
            "WINJ26/session-one.csv",
            "Date,Time,Price,Volume,Side,Note\n2026-03-16,10:00:00,1,1,B,x\n",
        );

        let library = scan(scratch.path());
        let session = &library.sessions[0];
        assert!(session.date.is_none());
        assert_eq!(session.notes.len(), 3, "{:?}", session.notes);
        assert!(session.notes.iter().any(|n| n.contains("UTC")));
        assert!(session.notes.iter().any(|n| n.contains("Note")));
        assert!(session.notes.iter().any(|n| n.contains("YYYYMMDD")));
    }

    #[test]
    fn the_scan_does_not_descend_past_instrument_folders() {
        let scratch = ScratchDir::new("depth");
        scratch.write("WINJ26/nested/deeper/20260316.csv", GOOD);

        let library = scan(scratch.path());
        assert!(library.is_empty(), "{:?}", library.sessions);
    }

    #[test]
    fn a_folder_listing_more_names_than_its_cap_is_cut_and_says_so() {
        let scratch = ScratchDir::new("name-cap");
        for day in ["20260316.csv", "20260317.csv", "20260318.csv"] {
            scratch.write(day, GOOD);
        }
        let budget = Budget {
            left: MAX_SCANNED_ENTRIES,
            folder_names: 2,
            cut: false,
        };
        let library = scan_bounded(scratch.path(), budget);
        assert_eq!(library.sessions.len(), 2, "only the names read are scanned");
        assert!(library.is_truncated());
    }

    #[test]
    fn the_scan_stops_at_its_entry_cap_and_says_so() {
        // Each instrument folder counts as an entry, like each file in it.
        let rows: [(&str, &[&str], usize, usize, bool); 4] = [
            (
                "flat, under the cap",
                &["20260316.csv", "20260317.csv"],
                2,
                2,
                false,
            ),
            (
                "flat, over the cap",
                &["20260316.csv", "20260317.csv", "20260318.csv"],
                2,
                2,
                true,
            ),
            (
                "nested, under the cap",
                &["WINJ26/20260316.csv", "WINJ26/20260317.csv"],
                3,
                2,
                false,
            ),
            (
                "nested, over the cap",
                &["WINJ26/20260316.csv", "WINJ26/20260317.csv"],
                2,
                1,
                true,
            ),
        ];
        for (row, files, cap, sessions, truncated) in rows {
            let scratch = ScratchDir::new("entry-cap");
            for file in files {
                scratch.write(file, GOOD);
            }
            let library = scan_within(scratch.path(), cap);
            assert_eq!(library.sessions.len(), sessions, "{row}");
            let kept = library.sessions.iter().map(SessionEntry::file_name);
            let newest = files.iter().rev().take(sessions).rev();
            assert!(
                kept.eq(newest.map(|file| file.rsplit('/').next().unwrap().to_owned())),
                "{row}: the cut keeps the newest days"
            );
            assert_eq!(library.is_truncated(), truncated, "{row}");
            let flagged = library
                .problems
                .iter()
                .filter(|problem| problem.kind == ProblemKind::ScanTruncated);
            assert_eq!(
                flagged.count(),
                usize::from(truncated),
                "{row}: one coded problem"
            );
            if truncated {
                assert_eq!(library.problems[0].kind.code(), "scan_truncated", "{row}");
                assert!(
                    !library.problems[0].kind.is_fatal(),
                    "{row}: the rest still plays"
                );
                assert!(
                    library.problems[0].path.is_none(),
                    "{row}: about the folder"
                );
            }
        }
    }

    #[test]
    fn size_labels_scale_with_the_file() {
        let entry = |bytes: u64| SessionEntry {
            path: PathBuf::from("x.csv"),
            symbol: "X".into(),
            date: None,
            size_bytes: bytes,
            timezone: UtcOffset::UTC,
            timezone_declared: false,
            side_source: None,
            has_quotes: false,
            notes: Vec::new(),
            has_context: false,
        };
        assert_eq!(entry(512).size_label(), "512 B");
        assert_eq!(entry(2048).size_label(), "2 kB");
        assert_eq!(entry(15 * 1024 * 1024).size_label(), "15.0 MB");
    }
}
