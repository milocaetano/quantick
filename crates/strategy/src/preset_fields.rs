//! Every field of a [`StoredPreset`] the trader sets, in one table,
//! [`PRESET_FIELDS`]. Contract: [`StoredPreset::to_kernel`] refuses a row
//! with any field outside its row's range, and the arming form
//! (`quantick-ui-model`'s strategy popup and the shell's dialog) reads,
//! writes and labels each field through it by key, so a new field is its
//! struct field, one row here and the logic that uses it.

use std::str::FromStr as _;

use rust_decimal::Decimal;

use super::{
    MAX_ALARM_COOLDOWN_SECS, MAX_ALARM_PLAY_SECS, MAX_ALARM_SHARE_PERCENT, MAX_FORCE_WINDOW,
    MIN_ALARM_COOLDOWN_SECS, MIN_ALARM_PLAY_SECS, MIN_ALARM_SHARE_PERCENT, StoredPreset,
};
use crate::sound::AlertSound;

/// The least a decimal field may be.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Floor {
    AboveZero,
    Zero,
    /// Any number: a multiplier of zero or less means no leg.
    Any,
}

/// What a field holds, and so what it accepts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Decimal text, kept as typed so a draft may not read yet.
    Number(Floor),
    /// A whole number in this inclusive range.
    Count(u32, u32),
    /// A whole number in this inclusive range, or absent.
    Optional(u32, u32),
    /// One of two tokens, off then on; a switch is `false`/`true`.
    Choice(&'static str, &'static str),
    /// A sound's stored token. See [`AlertSound`].
    Sound,
}

/// One field of a preset. See the module docs.
#[derive(Debug, Clone, Copy)]
pub struct PresetField {
    /// Its key in the strategies file.
    pub key: &'static str,
    /// As the arming dialog names it.
    pub label: &'static str,
    /// What the dialog says on hover; empty for none.
    pub hint: &'static str,
    pub kind: Kind,
    /// Whether the field is judged: an alarm setting is read only while the
    /// alarm is on, so a preset written before it existed still arms.
    judged: fn(&StoredPreset) -> bool,
    text: fn(&StoredPreset) -> String,
    read: fn(&mut StoredPreset, &str),
}

/// How a stored value is typed and shown; absent is the empty text.
trait Stored {
    fn show(&self) -> String;
    /// Take `typed`; unchanged when it does not read.
    fn take(&mut self, typed: &str);
}

macro_rules! stored_as_text {
    ($($kind:ty),*) => {$(
        impl Stored for $kind {
            fn show(&self) -> String {
                self.to_string()
            }
            fn take(&mut self, typed: &str) {
                #[allow(irrefutable_let_patterns, reason = "a `String` always reads")]
                if let Ok(value) = typed.parse() {
                    *self = value;
                }
            }
        }
    )*};
}
stored_as_text!(String, u32, bool);

impl Stored for Option<u32> {
    fn show(&self) -> String {
        self.map_or_else(String::new, |value| value.to_string())
    }
    fn take(&mut self, typed: &str) {
        if typed.is_empty() {
            *self = None;
        } else if let Ok(value) = typed.parse() {
            *self = Some(value);
        }
    }
}

/// One row: field, label, hint, kind and when it is judged.
macro_rules! row {
    ($field:ident, $label:literal, $hint:literal, $kind:expr, $judged:expr) => {
        PresetField {
            key: stringify!($field),
            label: $label,
            hint: $hint,
            kind: $kind,
            judged: $judged,
            text: |preset| Stored::show(&preset.$field),
            read: |preset, typed| Stored::take(&mut preset.$field, typed),
        }
    };
}

fn always(_: &StoredPreset) -> bool {
    true
}
fn alarm_on(preset: &StoredPreset) -> bool {
    preset.alarm
}
const SWITCH: Kind = Kind::Choice("false", "true");

/// Every field the trader sets. See the module docs. The trigger is the
/// row's kind, not a setting, and `min_body` a vintage key read once at load.
#[rustfmt::skip]
pub const PRESET_FIELDS: [PresetField; 18] = [
    row!(side, "Side", "", Kind::Choice("sell", "buy"), always),
    row!(quantity, "Quantity", "", Kind::Number(Floor::AboveZero), always),
    // A non-positive band edge would classify every directional bar as
    // force: one operation per bar under auto re-arm.
    row!(min_factor, "Minimum body / average", "", Kind::Number(Floor::AboveZero), always),
    row!(max_factor, "Maximum body / average", "", Kind::Number(Floor::AboveZero), always),
    row!(min_range, "Minimum candle (pts)", "", Kind::Number(Floor::Zero), always),
    row!(tp_mult, "TP / range ahead", "", Kind::Number(Floor::Any), always),
    row!(sl_mult, "SL / range behind", "", Kind::Number(Floor::Any), always),
    row!(window, "Average body window", "", Kind::Count(1, MAX_FORCE_WINDOW), always),
    row!(rearm, "re-arm automatically after the operation closes",
        "off = one shot per arming, the over-fire guard", Kind::Choice("one_shot", "auto"), always),
    row!(on_break, "on a cut: rest a limit at the region edge",
        "a trigger bar whose body cuts the region in the trade's direction \
         — it opened on the region's side of that edge and closed beyond it, \
         wicks ignored — rests a limit at the edge it cut, the retest entry, \
         bracketed off the bar. The order removes itself if the bar's \
         projected target trades first; with the TP multiplier at 0 there is \
         no such level, so it rests until it fills or you disarm it — the \
         badge says which. A bar that closed past an edge its body never \
         crossed, one that closed away on the far side, and a cut whose legs \
         would not clear the edge all rest nothing. Off = a cut holds fire, \
         as before.",
        Kind::Choice("ignore", "retest_limit"), always),
    row!(alarm, "alarm on signal bar",
        "play a sound the moment this strategy's signal happens — the trigger \
         fires on your side, inside the region. It is the *signal* that alarms, \
         not the order: with the share option below, you hear it before the bar \
         closes and before any order could be placed, which is the time you need \
         to act on another platform.",
        SWITCH, always),
    row!(alarm_when, "when", "", Kind::Choice("on_close", "share"), alarm_on),
    row!(alarm_share_percent, "% of the bar onward", "",
        Kind::Count(MIN_ALARM_SHARE_PERCENT, MAX_ALARM_SHARE_PERCENT),
        |preset| preset.alarm && preset.alarm_when == "share"),
    row!(alarm_repeat, "repeat", "", Kind::Choice("once_per_bar", "cooldown"), alarm_on),
    // A zero-second cooldown is no repeat rule at all: mid-bar, it would
    // sound on every print.
    row!(alarm_cooldown_secs, "cooldown (s)", "",
        Kind::Count(MIN_ALARM_COOLDOWN_SECS, MAX_ALARM_COOLDOWN_SECS),
        |preset| preset.alarm && preset.alarm_repeat == "cooldown"),
    row!(alarm_sound, "sound", "", Kind::Sound, alarm_on),
    row!(alarm_play_secs, "stop after (s)", "",
        Kind::Optional(MIN_ALARM_PLAY_SECS, MAX_ALARM_PLAY_SECS), alarm_on),
    row!(alarm_only, "alarm only \u{2014} never place an order",
        "the instance watches, judges and alarms, and places nothing. For a \
         trader who executes elsewhere: a simulated position they never meant \
         to take would occupy the account and silence the next signal.",
        SWITCH, always),
];

impl PresetField {
    /// The row keyed `key`, if the table has one.
    #[must_use]
    pub fn by_key(key: &str) -> Option<&'static Self> {
        PRESET_FIELDS.iter().find(|field| field.key == key)
    }

    /// The field in `preset` as the trader types it; an absent number is
    /// empty.
    #[must_use]
    pub fn text(&self, preset: &StoredPreset) -> String {
        (self.text)(preset)
    }

    /// Write `typed` into `preset`. Text is kept as typed, whether or not it
    /// reads; a number that does not read leaves the field as it was.
    pub fn write(&self, preset: &mut StoredPreset, typed: &str) {
        (self.read)(preset, typed);
    }

    /// Whether a two-way field holds its second token.
    #[must_use]
    pub fn is_on(&self, preset: &StoredPreset) -> bool {
        matches!(self.kind, Kind::Choice(_, on) if self.text(preset) == on)
    }

    /// Set a two-way field to its second token, or its first.
    pub fn switch(&self, preset: &mut StoredPreset, on: bool) {
        if let Kind::Choice(off, on_token) = self.kind {
            self.write(preset, if on { on_token } else { off });
        }
    }

    /// A counted field's range, for a drag control.
    #[must_use]
    pub fn range(&self) -> Option<std::ops::RangeInclusive<u32>> {
        match self.kind {
            Kind::Count(least, most) | Kind::Optional(least, most) => Some(least..=most),
            _ => None,
        }
    }

    /// Whether `preset` holds a value this field accepts, or one it does not
    /// judge right now.
    #[must_use]
    pub fn holds(&self, preset: &StoredPreset) -> bool {
        if !(self.judged)(preset) {
            return true;
        }
        let text = self.text(preset);
        let count = || text.parse::<u32>().ok();
        match self.kind {
            Kind::Number(floor) => Decimal::from_str(&text).is_ok_and(|value| match floor {
                Floor::AboveZero => value > Decimal::ZERO,
                Floor::Zero => value >= Decimal::ZERO,
                Floor::Any => true,
            }),
            Kind::Count(least, most) => count().is_some_and(|n| (least..=most).contains(&n)),
            Kind::Optional(least, most) => {
                text.is_empty() || count().is_some_and(|n| (least..=most).contains(&n))
            }
            Kind::Choice(off, on) => text == off || text == on,
            Kind::Sound => AlertSound::from_token(&text).is_some(),
        }
    }
}

impl StoredPreset {
    /// Whether the two-way field keyed `key` holds its second token.
    pub(super) fn is_on(&self, key: &str) -> bool {
        PresetField::by_key(key).is_some_and(|field| field.is_on(self))
    }
}

#[cfg(test)]
#[path = "preset_fields_tests.rs"]
mod tests;
