//! Capability text written at compile time from the constants it states.
//!
//! A description that says "at most 256" beside a `const` holding 256 drifts
//! the day one changes without the other. [`spec_text!`] builds the
//! `&'static str` a [`Spec`](quantick_control_host::authority::Spec) needs out
//! of words and the bounds themselves, so the text follows the constant.

/// One piece of a text: words, a count, or a decimal.
#[derive(Clone, Copy)]
pub(crate) enum Piece {
    Text(&'static str),
    Count(usize),
    /// A non-negative bound, written to [`DECIMAL_PLACES`] places with
    /// trailing zeros dropped: `0.1`, `1000`.
    Decimal(f32),
}

/// Places a [`Piece::Decimal`] keeps: those `session.replay` reads speeds to.
const DECIMAL_PLACES: u32 = 6;

/// How long `pieces` are once written.
pub(crate) const fn length(pieces: &[Piece]) -> usize {
    write(pieces, &mut [])
}

/// `pieces`, written into exactly [`length`] bytes.
pub(crate) const fn bytes<const N: usize>(pieces: &[Piece]) -> [u8; N] {
    let mut out = [0; N];
    write(pieces, &mut out);
    out
}

/// Write `pieces` into `out` as far as it reaches; the length they need.
const fn write(pieces: &[Piece], out: &mut [u8]) -> usize {
    let mut at = 0;
    let mut index = 0;
    while index < pieces.len() {
        at = match pieces[index] {
            Piece::Text(text) => put(text.as_bytes(), out, at),
            Piece::Count(count) => put_digits(count as u64, 1, out, at),
            Piece::Decimal(value) => {
                assert!(
                    value.is_finite() && value >= 0.0,
                    "a stated bound is a finite, non-negative decimal"
                );
                let scale = 10_u64.pow(DECIMAL_PLACES);
                let scaled = (value as f64 * scale as f64 + 0.5) as u64;
                at = put_digits(scaled / scale, 1, out, at);
                let mut fraction = scaled % scale;
                let mut places = DECIMAL_PLACES;
                while fraction > 0 && fraction.is_multiple_of(10) {
                    fraction /= 10;
                    places -= 1;
                }
                if fraction > 0 {
                    at = put(b".", out, at);
                    at = put_digits(fraction, places, out, at);
                }
                at
            }
        };
        index += 1;
    }
    at
}

/// `value` in decimal, zero-padded to at least `width` digits.
const fn put_digits(mut value: u64, width: u32, out: &mut [u8], at: usize) -> usize {
    let mut digits = [0; 20];
    let mut count = 0;
    while value > 0 || count < width as usize {
        digits[digits.len() - 1 - count] = b'0' + (value % 10) as u8;
        value /= 10;
        count += 1;
    }
    let (_, written) = digits.split_at(digits.len() - count);
    put(written, out, at)
}

const fn put(text: &[u8], out: &mut [u8], at: usize) -> usize {
    let mut index = 0;
    while index < text.len() {
        if at + index < out.len() {
            out[at + index] = text[index];
        }
        index += 1;
    }
    at + text.len()
}

/// A `&'static str` of words and constants, fixed at compile time:
/// `spec_text!(Text("at most "), Count(MAX), Text(" rows"))`.
macro_rules! spec_text {
    ($($piece:expr),+ $(,)?) => {{
        #[allow(unused_imports)]
        use $crate::spec_text::Piece::{Count, Decimal, Text};
        const PIECES: &[$crate::spec_text::Piece] = &[$($piece),+];
        const BYTES: [u8; $crate::spec_text::length(PIECES)] = $crate::spec_text::bytes(PIECES);
        match ::core::str::from_utf8(&BYTES) {
            Ok(text) => text,
            Err(_) => panic!("spec text is written from UTF-8 pieces"),
        }
    }};
}
pub(crate) use spec_text;

#[cfg(test)]
mod tests {
    #[test]
    fn pieces_are_written_as_their_constants_read() {
        const ROWS: [(&str, &str); 5] = [
            (spec_text!(Text("plain")), "plain"),
            (spec_text!(Count(0), Text(" · "), Count(4096)), "0 · 4096"),
            (
                spec_text!(Decimal(0.1), Text(".."), Decimal(1000.0)),
                "0.1..1000",
            ),
            (spec_text!(Decimal(0.0), Text(" "), Decimal(2.25)), "0 2.25"),
            (
                spec_text!(Decimal(0.005), Text(" "), Decimal(7.0625)),
                "0.005 7.0625",
            ),
        ];
        for (written, expected) in ROWS {
            assert_eq!(written, expected);
        }
    }
}
