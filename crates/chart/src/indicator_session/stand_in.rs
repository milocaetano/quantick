//! The last good version of a script, drawn while its file is broken.
//!
//! Contract: the host lends a slot the last version that ran clean
//! ([`IndicatorCommand::StandBy`](super::IndicatorCommand::StandBy)). It takes
//! the slot only when the file does not load, or fails while replaying the
//! chart's history, and is then shown stale with the file's error. It never
//! takes over from a file that ran clean and failed later on a live bar, and
//! never stands in for a script that may be a strategy.

use super::session::SlotMirror;
use super::{IndicatorSession, IndicatorSource, SessionEffects, SlotId};
use quantick_indicators::{InputSpec, InputValue, carry_by_name};

/// What replaying the chart's history said about a slot's file, for the host,
/// which owns the files and the saved settings.
#[derive(Debug, Clone, PartialEq)]
pub enum FileCheck {
    /// This source ran over every bar without a fault.
    RanClean(String),
    /// The file is broken and an older version draws. `declared` is what the
    /// file's own inputs are, which its saved values are ordered by; `None`
    /// when it does not load.
    StoodIn { declared: Option<Vec<InputSpec>> },
}

/// The file's version that failed over the history, while an older one draws.
pub(crate) struct FailedFile {
    source: IndicatorSource,
    inputs: Vec<InputSpec>,
    values: Vec<InputValue>,
}

/// Whether `text` calls `strategy(`, read as text because it may not load. A
/// comment saying so counts too: the error is then shown, never an old order rule.
fn may_be_strategy(text: &str) -> bool {
    let mut calls = text.match_indices("strategy");
    calls.any(|(at, word)| text[at + word.len()..].trim_start().starts_with('('))
}

fn script_text(source: &IndicatorSource) -> Option<&str> {
    match source {
        IndicatorSource::Script { text, .. } if !may_be_strategy(text) => Some(text),
        _ => None,
    }
}

impl SlotMirror {
    /// What the host has not been told about the slot's file. `clean`: the
    /// instance just replayed at least one bar without a fault, which is said
    /// once per load, and the version standing by is then dropped.
    pub(crate) fn due_check(&mut self, clean: bool) -> Option<FileCheck> {
        if let Some(stood_in) = self.stood_in.take() {
            return Some(stood_in);
        }
        if !clean || self.stale.is_some() || self.proved {
            return None;
        }
        self.proved = true;
        self.standby = None;
        script_text(&self.source).map(|text| FileCheck::RanClean(text.to_owned()))
    }
}

impl IndicatorSession {
    pub(crate) fn stand_by(
        &mut self,
        slot: SlotId,
        good: IndicatorSource,
        effects: &mut impl SessionEffects,
    ) {
        let Some(mirror) = self.slots.get_mut(&slot) else {
            return;
        };
        let file = match &mirror.source {
            IndicatorSource::Unread { .. } => Some(""),
            source => script_text(source),
        };
        let (Some(file), Some(text)) = (file, script_text(&good)) else {
            return;
        };
        if file != text {
            mirror.standby = Some(good);
            self.stand_in(slot, effects);
        }
    }

    /// After a replay: every file that failed gives way to its last good version.
    pub(crate) fn stand_in_for_failed(&mut self, effects: &mut impl SessionEffects) {
        let waiting = self.slots.iter().filter(|(_, m)| m.standby.is_some());
        let slots: Vec<SlotId> = waiting.map(|(slot, _)| *slot).collect();
        for slot in slots {
            self.stand_in(slot, effects);
        }
    }

    /// Draw the version standing by when the slot's file has failed, unless it
    /// fails over these bars too: the file's own error is then the one to show.
    pub(crate) fn stand_in(&mut self, slot: SlotId, effects: &mut impl SessionEffects) {
        let host = &mut self.host;
        let Some(mirror) = self.slots.get_mut(&slot) else {
            return;
        };
        let Some(good) = &mirror.standby else {
            return;
        };
        let (failure, declared) = match mirror.host_id {
            None => match mirror.source.build(effects) {
                Ok(_) => return,
                Err(error) => (error.to_string(), None),
            },
            Some(id) => {
                let (Some(error), Some(running)) = (host.error(id), host.descriptor(id)) else {
                    return;
                };
                let name = mirror.source.fallback_title();
                let failure = format!("{name}: {}", error.message);
                (failure, Some(running.inputs.clone()))
            }
        };
        let values = match &declared {
            // The saved values are the file's: each goes to its input's name.
            Some(declared) => {
                let Ok(older) = good.build(effects) else {
                    return;
                };
                let defaults: Vec<_> = older.input_values().into_iter().map(Some).collect();
                let inputs = &older.descriptor().inputs;
                carry_by_name(declared, &mirror.values, inputs, &defaults)
            }
            None => mirror.values.clone(),
        };
        let Ok(older) = good.build_with(Some(&values), effects) else {
            return;
        };
        let values = older.input_values();
        match mirror.host_id {
            Some(id) => {
                if host.replace_if_sound(id, older).is_err() {
                    return;
                }
            }
            None => {
                let id = host.add(older);
                if host.error(id).is_some() {
                    host.remove(id);
                    return;
                }
                mirror.host_id = Some(id);
            }
        }
        let Some(good) = mirror.standby.take() else {
            return;
        };
        let source = std::mem::replace(&mut mirror.source, good);
        let file_values = std::mem::replace(&mut mirror.values, values);
        mirror.failed = declared.clone().map(|inputs| FailedFile {
            source,
            inputs,
            values: file_values,
        });
        mirror.stale = Some(failure);
        mirror.resync();
        mirror.stood_in = Some(FileCheck::StoodIn { declared });
    }

    /// `values`, just edited under the inputs `declared` (none: in the file's
    /// own order), may be ones the failed file runs with: try it first. The
    /// answer is whether it has the slot back, else the inputs that `values`
    /// are ordered by.
    pub(crate) fn retry_file(
        &mut self,
        slot: SlotId,
        (values, declared): (&[InputValue], &[InputSpec]),
        effects: &mut impl SessionEffects,
    ) -> Result<(), Option<Vec<InputSpec>>> {
        let mirror = self.slots.get_mut(&slot).ok_or(None)?;
        let id = mirror.host_id.ok_or(None)?;
        let file = mirror.failed.as_mut().ok_or(None)?;
        let from = match declared {
            [] => file.inputs.clone(),
            _ => declared.to_vec(),
        };
        let current: Vec<_> = file.values.iter().cloned().map(Some).collect();
        file.values = carry_by_name(&from, values, &file.inputs, &current);
        let retried = file.source.build_with(Some(&file.values), effects);
        let Ok(indicator) = retried else {
            return Err(Some(from));
        };
        let values = indicator.input_values();
        if self.host.replace_if_sound(id, indicator).is_err() {
            return Err(Some(from));
        }
        if let Some(file) = mirror.failed.take() {
            mirror.source = file.source;
        }
        mirror.values = values;
        mirror.stale = None;
        mirror.resync();
        Ok(())
    }
}

#[cfg(test)]
#[path = "stand_in_tests.rs"]
mod stand_in_tests;
