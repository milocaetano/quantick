//! What a number field keeps of what its widget wrote: entering it and leaving
//! without typing is no edit, and a slider's value sits on its decimal step.
//! The painter owns the widget; this owns the text it may read back.

use std::cell::RefCell;

/// The text a number field shows, remembered by its formatter for its parser.
#[derive(Debug, Default)]
pub struct ShownNumber(RefCell<String>);

impl ShownNumber {
    /// Remember `text` as what the field shows, and give it back.
    pub fn show(&self, text: String) -> String {
        self.0.borrow_mut().clone_from(&text);
        text
    }

    /// The number `typed` asks for. `None` for text that reads as no number,
    /// and for the text the field already shows: it may be rounded from the
    /// value, so reading it back would change a value nobody edited.
    pub fn typed(&self, typed: &str) -> Option<f64> {
        if *self.0.borrow() == typed {
            return None;
        }
        // Read as egui reads it: spaces dropped, the minus sign accepted.
        typed
            .chars()
            .filter(|c| !c.is_whitespace())
            .map(|c| if c == '\u{2212}' { '-' } else { c })
            .collect::<String>()
            .parse()
            .ok()
    }
}

/// `value` rounded to the decimals of the grid `lo + k * step`, whose binary
/// sum carries a tail (six steps of 0.1 give 0.6000000000000001).
pub fn on_decimal_step(value: f64, lo: f64, step: f64) -> f64 {
    let decimals = |x: f64| x.to_string().split_once('.').map_or(0, |(_, d)| d.len());
    let places = decimals(lo).max(decimals(step));
    format!("{value:.places$}").parse().unwrap_or(value)
}

/// The hover of a number drawn as a field, naming the bounds it is held to: a
/// trader who types 500 into a field capped at 100 should know before the value
/// silently clamps.
pub fn field_hover(bounds: Option<String>) -> String {
    match bounds {
        Some(bounds) => format!("click to type, or drag  ({bounds})"),
        None => "click to type, or drag".to_owned(),
    }
}

#[cfg(test)]
#[path = "number_field_tests.rs"]
mod tests;
