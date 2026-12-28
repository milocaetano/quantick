//! The rules of the trading lock as the Discipline window lays them out. The
//! values and what they do to an order are quantick's.

use quantick_plugin_api::settings::Part::{Choice, Flag, Number, Words};
use quantick_plugin_api::settings::Row;

/// In the window's order.
pub(crate) const RULES: [Row; 6] = [
    Row {
        switch: "daily_loss",
        parts: &[
            Words("Lock the day at a loss of"),
            Number("daily_loss.limit_points"),
            Words("pts, counted as"),
            Choice("daily_loss.basis"),
            Words("- size each entry at"),
            Number("daily_loss.contract_margin_points"),
            Words("pts a contract, a last one while"),
            Number("daily_loss.final_contract_points"),
            Words("pts are left"),
        ],
        hint: "Points times contracts, open positions included. An entry over the size \
                       left is trimmed to it; a stop that would lose more than is left, \
                       overshoot included, is refused. Entries stop until tomorrow.",
    },
    Row {
        switch: "auto_flatten",
        parts: &[
            Words("Flatten everything once the day, open positions included, passes the limit by"),
            Number("auto_flatten.overshoot_points"),
            Words("pts"),
        ],
        hint: "Needs the day loss limit on. Fires once per session date on SIM, DEMO \
                       and REAL; the day stays locked. Warn mode only says so.",
    },
    Row {
        switch: "max_size",
        parts: &[
            Words("Hold at most"),
            Number("max_size.contracts"),
            Words("contracts"),
        ],
        hint: "Open, working and in-flight orders count. A larger order is trimmed \
                       to fit; a close is never cut.",
    },
    Row {
        switch: "stop",
        parts: &[
            Words("Every entry carries a stop, at most"),
            Number("stop.max_points_per_contract"),
            Words("pts per contract away"),
        ],
        hint: "An entry without a stop is refused.",
    },
    Row {
        switch: "pause",
        parts: &[
            Words("After"),
            Number("pause.after_losses"),
            Words("losing positions in a row, pause entries for"),
            Number("pause.minutes"),
            Words("min"),
        ],
        hint: "Reversals wait too. Closing, reducing and cancelling never wait.",
    },
    Row {
        switch: "cutoff",
        parts: &[
            Words("From"),
            Number("cutoff.at"),
            Words("no entries while"),
            Flag("cutoff.when_day_negative", "the day is negative"),
            Flag("cutoff.when_last_trade_lost", "or the last position lost"),
        ],
        hint: "Local time. Once it trips, entries stop until tomorrow, \
                       whatever closes later; closing and reducing never wait.",
    },
];
