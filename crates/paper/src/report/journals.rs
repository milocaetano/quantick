//! One history view over two journals, with origin-qualified session identities.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use quantick_sim::history::SessionSource;
use quantick_trading::TradeMode;

use super::{LoadedHistory, load_folders, load_history, symbol_folders};
use quantick_engine::civil::sanitize_symbol;

pub const BROKER_TRADES_FOLDER: &str = "real-trades";

pub fn broker_dir(paper: &Path) -> PathBuf {
    paper
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
        .map_or_else(
            || paper.join(BROKER_TRADES_FOLDER),
            |parent| parent.join(BROKER_TRADES_FOLDER),
        )
}

pub fn symbols(dir: &Path) -> Vec<String> {
    selection(dir, [], "").0.names
}

/// Only simulator live files are excluded: their in-memory rows already appear.
/// Broker rows always come from their journal, including the current session.
pub fn load(dir: &Path, symbol: Option<&str>, exclude: &[PathBuf]) -> LoadedHistory {
    combine(
        load_history(dir, symbol, exclude),
        load_history(&broker_dir(dir), symbol, &[]),
    )
}

pub(super) fn combine(mut history: LoadedHistory, broker: LoadedHistory) -> LoadedHistory {
    history.files += broker.files;
    history.unreadable_files += broker.unreadable_files;
    history.problem_rows += broker.problem_rows;
    history.rows.extend(broker.rows.into_iter().map(|mut row| {
        row.session = row.session.map(|key| key.for_broker());
        row.source = Some(match row.source {
            Some(source @ SessionSource::Broker(_)) => source,
            _ => SessionSource::Broker(TradeMode::Unknown),
        });
        row
    }));
    history
        .sessions
        .extend(broker.sessions.into_values().map(|mut info| {
            info.key = info.key.for_broker();
            info.source = Some(SessionSource::Broker(TradeMode::Unknown));
            (info.key.clone(), info)
        }));
    history.rows.sort_by(super::HistoryRow::closing_order);
    history
}

/// Picker labels and the requested spellings that the filesystem admitted as aliases.
#[derive(Default)]
pub struct SymbolChoices {
    pub names: Vec<String>,
    aliases: BTreeMap<String, String>,
}

impl From<Vec<String>> for SymbolChoices {
    fn from(names: Vec<String>) -> Self {
        Self {
            names,
            aliases: BTreeMap::new(),
        }
    }
}

impl SymbolChoices {
    pub fn resolve(&self, symbol: &str) -> String {
        let folder = sanitize_symbol(symbol);
        self.aliases.get(&folder).cloned().unwrap_or(folder)
    }
}

fn same_folder(first: &Path, second: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        matches!((first.metadata(), second.metadata()), (Ok(a), Ok(b)) if (a.dev(), a.ino()) == (b.dev(), b.ino()))
    }
    #[cfg(not(unix))]
    {
        matches!((first.canonicalize(), second.canonicalize()), (Ok(a), Ok(b)) if a == b)
    }
}

struct JournalFolders {
    root: PathBuf,
    paths: Vec<PathBuf>,
    by_case: BTreeMap<String, Vec<String>>,
    unreadable: usize,
}

impl JournalFolders {
    fn discover(root: PathBuf) -> Self {
        let mut unreadable = 0;
        let paths = symbol_folders(&root, &mut unreadable);
        let mut by_case = BTreeMap::<_, Vec<_>>::new();
        for name in paths.iter().filter_map(|p| p.file_name()?.to_str()) {
            by_case
                .entry(name.to_ascii_lowercase())
                .or_default()
                .push(name.to_owned());
        }
        Self {
            root,
            paths,
            by_case,
            unreadable,
        }
    }

    fn resolve(&self, name: &str, direct: bool, fallback: &mut Vec<PathBuf>) -> Option<String> {
        let path = self.root.join(name);
        if let Some(candidates) = self.by_case.get(&name.to_ascii_lowercase()) {
            if let Some(exact) = candidates.iter().find(|&candidate| candidate == name) {
                return Some(exact.clone());
            }
            if let Some(alias) = candidates
                .iter()
                .find(|candidate| same_folder(&path, &self.root.join(candidate)))
            {
                return Some(alias.clone());
            }
        }
        // A parent can allow traversal to known children while denying its listing.
        if (!direct && self.unreadable == 0) || !path.is_dir() {
            return None;
        }
        if let Some(found) = self
            .paths
            .iter()
            .chain(fallback.iter())
            .find(|found| same_folder(&path, found))
        {
            return found.file_name()?.to_str().map(str::to_owned);
        }
        fallback.push(path);
        Some(name.to_owned())
    }

    fn read(self, missing_ok: bool) -> LoadedHistory {
        load_folders(&self.root, self.paths, missing_ok, self.unreadable, &[])
    }
}

/// A picker label identifies the same folders in both journals. An unlisted
/// requested path still reaches the reader so that it can report read failures.
fn choose_folders(
    journals: &mut [JournalFolders; 2],
    requested: &BTreeSet<String>,
    chart: &str,
) -> SymbolChoices {
    let available: BTreeSet<_> = journals
        .iter()
        .flat_map(|j| j.by_case.values().flatten().cloned())
        .collect();
    let mut picker = SymbolChoices::default();
    let mut labels = BTreeMap::new();
    let mut selected: [BTreeSet<PathBuf>; 2] = Default::default();
    let mut fallback: [Vec<PathBuf>; 2] = Default::default();
    let chart = sanitize_symbol(chart);
    for name in available
        .iter()
        .chain(requested)
        .chain(std::iter::once(&chart))
    {
        if name.starts_with('.') {
            continue;
        }
        let chosen = requested.contains(name);
        let direct = chosen || name == &chart;
        let folders =
            std::array::from_fn::<_, 2, _>(|i| journals[i].resolve(name, direct, &mut fallback[i]));
        if chosen {
            for (i, folder) in folders.iter().enumerate() {
                selected[i].insert(journals[i].root.join(folder.as_ref().unwrap_or(name)));
            }
        }
        if folders.iter().any(Option::is_some) {
            let label = labels.entry(folders).or_insert_with(|| {
                picker.names.push(name.clone());
                name.clone()
            });
            if label != name {
                picker.aliases.insert(name.clone(), label.clone());
            }
        }
    }
    if !requested.is_empty() {
        for (journal, selected) in journals.iter_mut().zip(selected) {
            journal.paths = selected.into_iter().collect();
        }
    }
    picker
}

fn selection<'a>(
    dir: &Path,
    symbols: impl IntoIterator<Item = &'a String>,
    chart: &str,
) -> (SymbolChoices, [JournalFolders; 2]) {
    let requested = symbols
        .into_iter()
        .map(|name| sanitize_symbol(name))
        .collect();
    let mut journals = [dir.to_owned(), broker_dir(dir)].map(JournalFolders::discover);
    let picker = choose_folders(&mut journals, &requested, chart);
    (picker, journals)
}

pub enum SymbolSelectionError<'a> {
    Unknown(&'a str, Vec<String>),
    IncompleteScan(String),
}

/// Validate a complete control selection against the same identities the picker uses.
pub fn select_symbols<'a>(
    dir: &Path,
    symbols: &'a [String],
) -> Result<BTreeSet<String>, SymbolSelectionError<'a>> {
    let (picker, journals) = selection(dir, symbols, "");
    let mut selected = BTreeSet::new();
    for symbol in symbols {
        let label = picker.resolve(symbol);
        if !picker.names.contains(&label) {
            let unreadable: usize = journals
                .iter()
                .map(|journal| {
                    let direct_error = !label.starts_with('.')
                        && journal
                            .root
                            .join(&label)
                            .metadata()
                            .is_err_and(|error| error.kind() != std::io::ErrorKind::NotFound);
                    journal.unreadable + usize::from(direct_error)
                })
                .sum();
            if unreadable > 0 {
                return Err(SymbolSelectionError::IncompleteScan(format!(
                    "{unreadable} journal path(s) unreadable while checking {symbol}"
                )));
            }
            return Err(SymbolSelectionError::Unknown(symbol, picker.names));
        }
        selected.insert(label);
    }
    Ok(selected)
}

pub fn load_symbols(
    dir: &Path,
    symbols: &BTreeSet<String>,
    chart: &str,
) -> (LoadedHistory, SymbolChoices) {
    let (picker, [sim, broker]) = read_symbols(dir, symbols, chart);
    (combine(sim, broker), picker)
}

/// Keep each origin's scan evidence available until the caller combines the histories.
pub(super) fn read_symbols(
    dir: &Path,
    symbols: &BTreeSet<String>,
    chart: &str,
) -> (SymbolChoices, [LoadedHistory; 2]) {
    let (picker, journals) = selection(dir, symbols, chart);
    (
        picker,
        journals.map(|journal| journal.read(!symbols.is_empty())),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scratch::ScratchDir;

    #[test]
    fn a_failed_listing_still_reads_reachable_aliases_once_and_reports_the_failure() {
        let scratch = ScratchDir::new("report-folder-fallback");
        let dir = scratch.write("paper", "unlistable root");
        let discover = || [dir.clone(), broker_dir(&dir)].map(JournalFolders::discover);
        let mut journals = discover();
        let all = ["BTCUSDT", "ETHUSDT", ""].map(|chart| (chart, discover()));
        // Make the child reachable without relying on the test runner's ACL privileges.
        std::fs::remove_file(&dir).unwrap();
        for (symbol, pnl) in [("BTCUSDT", 7), ("ETHUSDT", 3)] {
            let journal = quantick_sim::history::write_header(symbol, SessionSource::Live)
                + &quantick_sim::history::write_trade(&crate::report::tests::trade_at(1000, pnl));
            scratch.write(format!("paper/{symbol}/session.csv"), &journal);
        }
        for (chart, mut journals) in all {
            choose_folders(&mut journals, &BTreeSet::new(), chart);
            let [sim, broker] = journals.map(|journal| journal.read(false));
            let all = combine(sim, broker);
            assert_eq!(
                (all.rows.len(), all.files, all.unreadable_files),
                (0, 0, 1),
                "All with chart {chart:?}"
            );
        }
        #[cfg(unix)]
        if !dir.join("btcusdt").is_dir() {
            std::os::unix::fs::symlink("BTCUSDT", dir.join("btcusdt")).unwrap();
        }
        let requested = ["BTCUSDT", "btcusdt"].map(str::to_owned).into();
        let picker = choose_folders(&mut journals, &requested, "");
        let [sim, _] = journals;
        let history = sim.read(true);
        assert_eq!(
            (history.rows.len(), history.files, history.unreadable_files),
            (1, 1, 1)
        );
        assert_eq!(picker.names, ["BTCUSDT"]);
        if dir.join("btcusdt").is_dir() {
            assert_eq!(picker.resolve("btcusdt"), "BTCUSDT");
        }
    }
}
