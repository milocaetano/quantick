//! The settings' door: a plugin says which settings it has and in what words;
//! quantick draws the form, holds the draft and keeps the values. The one form
//! it draws from them today is the Discipline window, for the trading lock.

/// One setting with a switch, laid out as a sentence.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row {
    /// What the switch turns on, by the name programs read.
    pub switch: &'static str,
    pub parts: &'static [Part],
    /// Under the sentence.
    pub hint: &'static str,
}

/// A piece of a row's sentence. A key names the value quantick keeps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    Words(&'static str),
    /// A number, or a time of day, to type.
    Number(&'static str),
    /// One of the values quantick lists for the key.
    Choice(&'static str),
    /// A switch and its words.
    Flag(&'static str, &'static str),
}
