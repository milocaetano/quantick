//! Which journal a saved row's close belongs to, so [`Positions`] groups
//! rows the one way every surface counts them.

use quantick_trading::Positions;

use super::HistoryRow;
use super::sessions::SessionKey;

/// A close's journal: its symbol folder and its session file.
pub type Journal<'a> = (&'a str, Option<&'a SessionKey>);

/// The journal `row` was read from.
#[must_use]
pub fn journal_of(row: &HistoryRow) -> Journal<'_> {
    (&row.symbol, row.session.as_ref())
}

/// The positions `rows`, in closing order, came out of.
#[must_use]
pub fn of_rows<'a>(rows: impl IntoIterator<Item = &'a HistoryRow>) -> Positions {
    Positions::group(rows.into_iter().map(|row| (journal_of(row), &row.trade)))
}

/// Every exit, among the rows `source` keeps, of the positions `admits`
/// takes any exit of: a filter never splits a position.
#[must_use]
pub fn admitted<'a>(
    rows: &'a [HistoryRow],
    source: impl Fn(&HistoryRow) -> bool,
    admits: impl Fn(&HistoryRow) -> bool,
) -> Vec<&'a HistoryRow> {
    let among: Vec<&HistoryRow> = rows.iter().filter(|row| source(row)).collect();
    let positions = Positions::group(among.iter().map(|row| (journal_of(row), &row.trade)));
    positions
        .all()
        .iter()
        .filter(|position| position.exits.iter().any(|&exit| admits(among[exit])))
        .flat_map(|position| position.exits.iter().map(|&exit| among[exit]))
        .collect()
}

/// How many positions one journal's closes are.
#[must_use]
pub fn count(trades: &[quantick_trading::ClosedTrade]) -> usize {
    Positions::group(trades.iter().map(|trade| ((), trade))).len()
}
