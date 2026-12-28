//! The storage door: a plugin says what one of its texts is and which it takes;
//! quantick owns the file, one per plugin, and answers the calls that read and
//! change it. A plugin never sees the file.

/// The most characters of a key.
pub const KEY_CHARS: usize = 80;
/// The most characters of a text, whatever a plugin asks for.
pub const TEXT_CHARS: usize = 1_000;
/// The most texts one plugin keeps.
pub const RECORDS: usize = 2_000;

/// What a plugin keeps: texts, each under a key of its own.
#[derive(Clone, Copy)]
pub struct Storage {
    /// What one of them is, as the trader reads it: `trade note`.
    pub one: &'static str,
    /// The most characters of a text, up to [`TEXT_CHARS`].
    pub chars: usize,
    /// Why this key and text are not to be kept, in the trader's words.
    pub refuses: fn(key: &str, text: &str) -> Option<String>,
}
