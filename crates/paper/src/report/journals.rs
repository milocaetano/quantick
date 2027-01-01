//! One history view over two journals, with origin-qualified session identities.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use quantick_engine::civil::sanitize_symbol;
use quantick_sim::history::SessionSource;
use quantick_trading::TradeMode;

use super::{LoadedHistory, list_symbol_folders, load_folders, load_history, symbol_folders};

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

/// The symbol folders of both journals. A broker folder whose name opens the
/// simulator's own folder in another case is that same symbol, listed once.
pub fn symbols(dir: &Path) -> Vec<String> {
    let mut symbols = list_symbol_folders(dir);
    let mut broker = list_symbol_folders(&broker_dir(dir));
    broker.retain(|name| {
        !symbols.iter().any(|held| {
            held == name
                || held.eq_ignore_ascii_case(name) && same_folder(&dir.join(held), &dir.join(name))
        })
    });
    symbols.extend(broker);
    symbols.sort();
    symbols
}

/// Whether two spellings open one folder on this file system.
fn same_folder(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// Only simulator live files are excluded: their in-memory rows already appear.
/// Broker rows always come from their journal, including the current session.
pub fn load(dir: &Path, symbol: Option<&str>, exclude: &[PathBuf]) -> LoadedHistory {
    with_broker(
        load_history(dir, symbol, exclude),
        load_history(&broker_dir(dir), symbol, &[]),
    )
}

/// The simulator's `history` and the `broker` journal's, as one closing-order
/// timeline.
fn with_broker(mut history: LoadedHistory, broker: LoadedHistory) -> LoadedHistory {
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
    history
        .rows
        .sort_by_key(|row| (row.trade.closed_ms, row.trade.opened_ms));
    history
}

/// The report's symbol filter read from disk: every folder of each chosen
/// symbol, in both journals; an empty choice reads them all. The folders are
/// read in one pass, in the order the whole history is, so trades closed at
/// the same instant keep one order whatever the choice.
pub fn load_symbols(dir: &Path, symbols: &BTreeSet<String>) -> LoadedHistory {
    if symbols.is_empty() {
        return load(dir, None, &[]);
    }
    let read = |root: &Path| {
        let mut unreadable = 0;
        let folders = chosen_folders(root, symbols, &mut unreadable);
        load_folders(root, folders, unreadable, &[], &|_| true)
    };
    with_broker(read(dir), read(&broker_dir(dir)))
}

/// The folders of `root` the chosen symbols name, each once and spelt as
/// `root` lists it, in path order. Two spellings may name one folder:
/// `EUR/USD` and `EUR_USD` do, and so do two cases where the file system
/// ignores case.
fn chosen_folders(root: &Path, symbols: &BTreeSet<String>, unreadable: &mut usize) -> Vec<PathBuf> {
    let listed = symbol_folders(root, unreadable);
    let mut folders = BTreeSet::<PathBuf>::new();
    for symbol in symbols {
        // A folder made by hand is chosen by the name the list shows.
        let shown = root.join(symbol);
        let path = if listed.contains(&shown) {
            shown
        } else {
            root.join(sanitize_symbol(symbol))
        };
        let held = if listed.contains(&path) {
            None
        } else {
            let mut known = listed.iter().chain(&folders);
            known.find(|held| same_folder(held, &path)).cloned()
        };
        folders.insert(held.unwrap_or(path));
    }
    folders.into_iter().collect()
}
