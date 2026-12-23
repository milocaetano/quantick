//! Whole numbers in as few bytes as they need, for the packed histories.
//!
//! Contract: a [`Reader`] returns what was put, in the same order; `None`
//! past the end.

/// Seven bits a byte, the lowest first; the high bit says more follow.
pub fn put(bytes: &mut Vec<u8>, mut value: u128) {
    while value > 0x7f {
        bytes.push(value as u8 | 0x80);
        value >>= 7;
    }
    bytes.push(value as u8);
}

/// A signed `value`, small either side of zero.
pub fn put_signed(bytes: &mut Vec<u8>, value: i128) {
    put(bytes, ((value << 1) ^ (value >> 127)) as u128);
}

/// Reads back what was put.
#[derive(Debug, Clone)]
pub struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    #[must_use]
    pub const fn new(bytes: &'a [u8]) -> Self {
        Self(bytes)
    }

    pub fn number(&mut self) -> Option<u128> {
        let (mut value, mut shift) = (0, 0);
        loop {
            let [byte] = self.array()?;
            value |= u128::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Some(value);
            }
            shift += 7;
        }
    }

    pub fn signed(&mut self) -> Option<i128> {
        let value = self.number()?;
        Some((value >> 1) as i128 ^ -((value & 1) as i128))
    }

    /// The next `N` bytes, put as they are.
    pub fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        let (taken, rest) = self.0.split_first_chunk()?;
        self.0 = rest;
        Some(*taken)
    }
}
