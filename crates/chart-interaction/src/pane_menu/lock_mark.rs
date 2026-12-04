//! The price axis's day-lock section: how the trading lock's marks draw.
//!
//! The headings come from the trading lock, worded by its owner; this
//! section only lays them out with the choices beside them.

use super::{Entry, Kind, button, heading, separator};
use crate::pane::{LockMarkPick, MenuIntent};

/// What the section shows, as the trading lock reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockMarkFact {
    /// `DAY LOCK · <price> · <n> pts away with <qty>`, or why no price
    /// stands.
    pub lock_heading: String,
    pub lock_dashed: bool,
    pub break_even: bool,
    /// The break-even mark's own heading, while it is shown.
    pub break_even_heading: Option<String>,
    pub break_even_dashed: bool,
}

/// The section, opened by a separator: each mark's dashed-or-tick pair under
/// its heading, the break-even switch between them, and the way to the
/// rules last.
pub fn lock_mark_entries(fact: &LockMarkFact) -> Vec<Entry> {
    let mut out = vec![separator(), heading(&fact.lock_heading)];
    out.extend(style_pair(fact.lock_dashed, LockMarkPick::LockDashed));
    out.push(separator());
    out.push(
        Entry::new(
            BREAK_EVEN_LABEL,
            Kind::Check {
                checked: fact.break_even,
                choice: MenuIntent::LockMark(LockMarkPick::BreakEven(!fact.break_even)),
                shortcut: None,
            },
        )
        .hint("a second mark where closing the position brings the day's result back to zero"),
    );
    if let Some(break_even) = &fact.break_even_heading {
        out.push(heading(break_even));
        out.extend(style_pair(
            fact.break_even_dashed,
            LockMarkPick::BreakEvenDashed,
        ));
    }
    out.push(separator());
    out.push(button(
        "Discipline rules\u{2026}",
        MenuIntent::OpenDiscipline,
        "the trading lock's rules, from the next session",
        "discipline rules",
    ));
    out
}

/// The break-even switch's label.
const BREAK_EVEN_LABEL: &str = "Break-even point";
/// The pair's labels: the mark as a dashed line, or as a tick.
const DASHED_LABEL: &str = "Show as a dashed line";
const TICK_LABEL: &str = "Show as a tick";

/// "Show as a dashed line" / "Show as a tick", one of them in force; a click
/// on the one in force changes nothing.
fn style_pair(dashed: bool, pick: fn(bool) -> LockMarkPick) -> [Entry; 2] {
    let row = |label: &'static str, wants_dashed: bool, hint: &'static str| {
        let selected = dashed == wants_dashed;
        Entry::new(
            label,
            Kind::Select {
                selected,
                choice: (!selected).then(|| MenuIntent::LockMark(pick(wants_dashed))),
                weak: false,
            },
        )
        .hint(hint)
    };
    [
        row(DASHED_LABEL, true, "a dashed line across the chart, tagged"),
        row(
            TICK_LABEL,
            false,
            "a small tick at the axis edge; hover it for the price",
        ),
    ]
}
