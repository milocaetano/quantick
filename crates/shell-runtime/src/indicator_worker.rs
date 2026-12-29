//! The indicator worker, on the feed host's threads and clock; the runtime is
//! `quantick_chart::indicator_session`'s.
use quantick_chart::indicator_session::IndicatorWorker;
use quantick_feed::worker_threads::OsThreads;

/// Spawn the indicator thread, lending it the JavaScript engine.
#[must_use]
pub fn spawn() -> IndicatorWorker {
    IndicatorWorker::start_live::<OsThreads>(
        quantick_stores::script_library::script_title,
        crate::scripts::script_runtime(),
    )
}

#[cfg(test)]
mod script_load_tests;

#[cfg(test)]
mod armed_parity_tests;

#[cfg(test)]
mod javascript_tests;

#[cfg(test)]
mod library_parity_tests;

#[cfg(test)]
mod poc_tests;

#[cfg(test)]
mod footprint_data_tests;

#[cfg(test)]
mod prints_data_tests;

#[cfg(test)]
mod book_data_tests;

#[cfg(test)]
mod stand_in_data_tests;

#[cfg(test)]
mod script_drawings_tests;

#[cfg(test)]
mod exhaustion_reversal_rule_tests;

#[cfg(test)]
mod force_bar_rule_tests;

#[cfg(test)]
mod absorption_rule_tests;

/// The bar paint channel end to end: the embedded script, the real worker,
/// the real delta events, the views the renderer reads.
///
/// Every other test in this change proves one link — the buffer, the
/// interpreter, the script's rules, the resolution across views. This is the
/// chain: a trader loading `force_bar.js` from the menu gets colours on
/// candles, with the script's own defaults, and nothing here stubs a step.
#[cfg(test)]
mod paint_tests;

/// The marker channel end to end, for `exhaustion_reversal.js`.
///
/// `exhaustion_reversal_rule_tests.rs` proves the rules with shrunken
/// windows. This proves the other half: that the script
/// the menu actually offers, run with **its own declared defaults** through
/// the real worker and the real delta events, puts a triangle in the column
/// the renderer reads. A script can be semantically perfect and still reach
/// the chart with nothing on it.
#[cfg(test)]
mod exhaustion_reversal_chain_tests;

/// A print on a deterministic ±2 wiggle, one every 100 ms from 1 s.
#[cfg(test)]
fn trade(i: u64) -> quantick_engine::Trade {
    quantick_engine::Trade {
        agg_id: i,
        timestamp_ms: 1_000 + i as i64 * 100,
        price: rust_decimal::Decimal::from(100 + (i % 5) as i64 - 2),
        quantity: rust_decimal::Decimal::ONE,
        side: if i.is_multiple_of(2) {
            quantick_engine::Side::Buy
        } else {
            quantick_engine::Side::Sell
        },
    }
}
