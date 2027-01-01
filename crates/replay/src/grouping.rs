//! Counts written with a separator every three digits.

/// `2301455` as `2 301 455`.
#[must_use]
pub fn thousands(value: usize) -> String {
    grouped(value as u64, ' ')
}

/// `value` in groups of three digits joined by `separator`.
#[must_use]
pub fn grouped(value: u64, separator: char) -> String {
    let digits = value.to_string();
    let mut out = String::with_capacity(digits.len() + digits.len() / 3);
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push(separator);
        }
        out.push(ch);
    }
    out
}

#[cfg(test)]
#[path = "grouping_tests.rs"]
mod grouping_tests;
