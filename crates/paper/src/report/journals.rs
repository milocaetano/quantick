//! One history view over two journals, with origin-qualified session identities.
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use quantick_sim::history::SessionSource;
use quantick_trading::TradeMode;

use super::{LoadedHistory, list_symbol_folders, load_folders, load_history};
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
    let mut symbols = list_symbol_folders(dir);
    symbols.extend(list_symbol_folders(&broker_dir(dir)));
    symbols.sort();
    symbols.dedup();
    symbols
}

/// Only simulator live files are excluded: their in-memory rows already appear.
/// Broker rows always come from their journal, including the current session.
pub fn load(dir: &Path, symbol: Option<&str>, exclude: &[PathBuf]) -> LoadedHistory {
    combine(
        load_history(dir, symbol, exclude),
        load_history(&broker_dir(dir), symbol, &[]),
    )
}

fn combine(mut history: LoadedHistory, broker: LoadedHistory) -> LoadedHistory {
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

/// A spelling on the picker identifies the same folders in *both* journals.
/// The filesystem decides whether a different case opens an existing directory.
pub fn load_symbols(
    dir: &Path,
    symbols: &BTreeSet<String>,
    chart: &str,
) -> (LoadedHistory, SymbolChoices) {
    let broker = broker_dir(dir);
    let roots = [dir, broker.as_path()];
    let names = roots.map(list_symbol_folders);
    let available: BTreeSet<_> = names.iter().flatten().cloned().collect();
    let by_case = names.each_ref().map(|names| {
        let mut index = BTreeMap::<_, Vec<_>>::new();
        for name in names {
            index
                .entry(name.to_ascii_lowercase())
                .or_default()
                .push(name);
        }
        index
    });
    let requested: BTreeSet<_> = symbols.iter().map(|name| sanitize_symbol(name)).collect();
    let mut picker = SymbolChoices::default();
    let mut labels = BTreeMap::new();
    let mut selected: [BTreeSet<PathBuf>; 2] = Default::default();
    // Register real labels first, then resolve aliases supplied by the chart or caller.
    for name in available
        .iter()
        .chain(&requested)
        .chain(std::iter::once(&sanitize_symbol(chart)))
    {
        let folders = std::array::from_fn::<_, 2, _>(|i| {
            let candidates = by_case[i].get(&name.to_ascii_lowercase())?;
            if candidates.contains(&name) {
                return Some(name.clone());
            }
            let requested = roots[i].join(name);
            candidates
                .iter()
                .copied()
                .find(|other| same_folder(&requested, &roots[i].join(other)))
                .cloned()
        });
        if requested.contains(name) && !name.starts_with('.') {
            for (i, folder) in folders.iter().enumerate() {
                // An unlisted entry may be unreadable. Let the journal reader report it.
                selected[i].insert(roots[i].join(folder.as_ref().unwrap_or(name)));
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
    let history = if symbols.is_empty() {
        load(dir, None, &[])
    } else {
        let [sim, real] = selected;
        combine(
            load_folders(dir, sim.into_iter().collect(), true, 0, &[]),
            load_folders(&broker, real.into_iter().collect(), true, 0, &[]),
        )
    };
    (history, picker)
}
