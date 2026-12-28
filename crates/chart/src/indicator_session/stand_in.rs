//! The last good version of a script, drawn while its file is broken.
//!
//! Contract: the host lends a slot the last version that ran clean
//! ([`IndicatorCommand::StandBy`](super::IndicatorCommand::StandBy)). It takes
//! the slot when the file does not load, or fails while replaying the chart's
//! history, and is shown stale with the file's error. History arrives in
//! pieces, oldest last, so a file that ran clean so far may still fail: the
//! older version keeps standing by, and every full replay tries again a file it
//! stood in for. An older version that fails too gives the slot back, so the
//! error shown is the file's own. A failure on a live bar stops the file with
//! its error until the next replay. A reload that works leaves the version it
//! replaced standing by. No version stands in for a script that may be a
//! strategy, and a reload that fails stops one with its error.

use super::session::{FailedFile, SlotMirror, Stopped};
use super::source::may_be_strategy;
use super::{FileCheck, IndicatorEvent, IndicatorSession, IndicatorSource, SessionEffects, SlotId};
use quantick_indicators::{InputSpec, InputValue, ObjectSnapshot, carry_by_name};

fn script_text(source: &IndicatorSource) -> Option<&str> {
    match source {
        IndicatorSource::Script { text, .. } if !may_be_strategy(text) => Some(text),
        _ => None,
    }
}

impl SlotMirror {
    /// What the host has not been told about the slot's file, once per load.
    /// `clean`: the instance just replayed at least one bar without a fault. A
    /// strategy is told apart as soon as it loads.
    pub(crate) fn due_check(&mut self, clean: bool, strategy: bool) -> Option<FileCheck> {
        if let Some(stood_in) = self.stood_in.take() {
            return Some(stood_in);
        }
        if !(clean || strategy) || self.stale.is_some() || self.proved {
            return None;
        }
        self.proved = true;
        if strategy {
            return Some(FileCheck::Strategy);
        }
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
            IndicatorSource::Unread { legible, .. } => {
                (!may_be_strategy(legible)).then_some(legible.as_str())
            }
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

    /// After a full replay: a file that failed before takes its slot back if it
    /// runs now, and one that failed now gives way.
    pub(crate) fn settle_after_replay(&mut self, effects: &mut impl SessionEffects) {
        let two = |mirror: &SlotMirror| mirror.failed.is_some() || mirror.standby.is_some();
        let slots = self.slots.iter().filter(|(_, mirror)| two(mirror));
        let slots: Vec<SlotId> = slots.map(|(slot, _)| *slot).collect();
        for slot in slots {
            if !self.take_back(slot, effects) {
                self.give_up(slot, effects);
                self.stand_in(slot, effects);
            }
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
            Some(id) if host.is_strategy(id) => return,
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
        if older.is_strategy() {
            return;
        }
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
        mirror.failed = Some(FailedFile {
            source,
            inputs: declared.clone(),
            values: file_values,
        });
        mirror.stale = Some(failure);
        mirror.resync();
        mirror.proved = true;
        mirror.stood_in = script_text(&mirror.source).map(|text| FileCheck::StoodIn {
            older: text.to_owned(),
            declared,
        });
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
        let file = mirror.failed.as_mut().ok_or(None)?;
        let inputs = file.inputs.as_ref().ok_or(None)?;
        let from = match declared {
            [] => inputs.clone(),
            _ => declared.to_vec(),
        };
        let current: Vec<_> = file.values.iter().cloned().map(Some).collect();
        file.values = carry_by_name(&from, values, inputs, &current);
        if self.take_back(slot, effects) {
            return Ok(());
        }
        Err(Some(from))
    }

    /// The older version fails over these bars too: the slot shows its file's
    /// own error, and the older version waits for the next replay.
    fn give_up(&mut self, slot: SlotId, effects: &mut impl SessionEffects) {
        let Some(mirror) = self.slots.get_mut(&slot) else {
            return;
        };
        let Some(id) = mirror.host_id.filter(|id| self.host.error(*id).is_some()) else {
            return;
        };
        let Some(file) = mirror.failed.take() else {
            return;
        };
        (mirror.stood_in, mirror.proved) = (None, false);
        let failure = mirror.stale.take().unwrap_or_default();
        mirror.standby = Some(std::mem::replace(&mut mirror.source, file.source));
        mirror.resync();
        if file.inputs.is_some() {
            mirror.values = file.values;
            if let Ok(indicator) = mirror.source.build_with(Some(&mirror.values), effects) {
                self.host.replace(id, indicator);
            }
            return;
        }
        self.host.remove(id);
        mirror.host_id = None;
        // Published here, as at the first load: there is no instance to publish.
        (mirror.synced, mirror.error_reported) = (true, true);
        let title = mirror.source.fallback_title();
        for event in super::unloaded_script_events(slot, title, failure) {
            effects.event(event);
        }
    }

    /// A strategy's file no longer loads: nothing of the version before it
    /// stays, and the slot shows `failure`. The host still reads the inputs
    /// that version declared, by which it names the saved values.
    pub(crate) fn stop(
        &mut self,
        slot: SlotId,
        (source, saved): (IndicatorSource, Option<Vec<InputValue>>),
        failure: String,
        effects: &mut impl SessionEffects,
    ) {
        let Some(mirror) = self.slots.get_mut(&slot) else {
            return;
        };
        let (inputs, values) = match (mirror.host_id.take(), mirror.stopped.take()) {
            (Some(id), _) => {
                let ran = self.host.descriptor(id).map(|ran| ran.inputs.clone());
                self.host.remove(id);
                (ran.unwrap_or_default(), mirror.values.clone())
            }
            (None, Some(before)) => (before.inputs, before.values),
            (None, None) => Default::default(),
        };
        mirror.stopped = Some(Stopped {
            inputs,
            values,
            failure,
        });
        mirror.source = source;
        if let Some(saved) = saved {
            mirror.values = saved;
        }
        (mirror.standby, mirror.stale, mirror.proved) = (None, None, false);
        mirror.resync();
        // Published here: there is no instance to publish.
        (mirror.synced, mirror.error_reported) = (true, true);
        self.show_stopped(slot, effects);
        let objects = ObjectSnapshot::default();
        effects.event(IndicatorEvent::Objects { slot, objects });
    }

    /// Tell the host what a stopped strategy still shows, if the slot holds one.
    pub(crate) fn show_stopped(&self, slot: SlotId, effects: &mut impl SessionEffects) {
        let Some(mirror) = self.slots.get(&slot) else {
            return;
        };
        let Some(stopped) = mirror.stopped.clone() else {
            return;
        };
        let title = mirror.source.fallback_title();
        for mut event in super::unloaded_script_events(slot, title, stopped.failure) {
            if let IndicatorEvent::Rebuilt {
                descriptor, inputs, ..
            } = &mut event
            {
                descriptor.inputs.clone_from(&stopped.inputs);
                inputs.clone_from(&stopped.values);
            }
            effects.event(event);
        }
    }

    /// Give the slot back to its file when that now runs over the history; the
    /// version that stood in stands by again.
    fn take_back(&mut self, slot: SlotId, effects: &mut impl SessionEffects) -> bool {
        let Some(mirror) = self.slots.get_mut(&slot) else {
            return false;
        };
        let loads = |file: &&FailedFile| file.inputs.is_some();
        let (Some(id), Some(file)) = (mirror.host_id, mirror.failed.as_ref().filter(loads)) else {
            return false;
        };
        let Ok(indicator) = file.source.build_with(Some(&file.values), effects) else {
            return false;
        };
        let values = indicator.input_values();
        if self.host.replace_if_sound(id, indicator).is_err() {
            return false;
        }
        if let Some(file) = mirror.failed.take() {
            mirror.standby = Some(std::mem::replace(&mut mirror.source, file.source));
        }
        mirror.values = values;
        mirror.stale = None;
        (mirror.stood_in, mirror.proved) = (None, false);
        mirror.resync();
        true
    }
}

#[cfg(test)]
#[path = "stand_in_tests.rs"]
mod stand_in_tests;
