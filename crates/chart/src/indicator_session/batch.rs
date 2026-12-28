use crate::indicator_session::{IndicatorCommand, IndicatorSession, SessionEffects, SlotId};
use quantick_indicators::FootprintBar;
use std::collections::BTreeMap;
/// Survivors retain original envelope indexes, including intervening markers.
#[derive(Default)]
struct InputSelection {
    latest: BTreeMap<SlotId, usize>,
    superseded: usize,
}
impl InputSelection {
    fn new<'c>(commands: impl Iterator<Item = (usize, &'c IndicatorCommand)>) -> Self {
        let mut selection = Self::default();
        for (index, command) in commands {
            if let IndicatorCommand::SetInputs { slot, .. } = command {
                selection.superseded +=
                    usize::from(selection.latest.insert(*slot, index).is_some());
            }
        }
        selection
    }
    fn keeps(&self, index: usize, command: &IndicatorCommand) -> bool {
        match command {
            IndicatorCommand::SetInputs { slot, .. } => self.latest.get(slot) == Some(&index),
            _ => true,
        }
    }
}
/// Batch-local reduction; the caller consumes its original envelope in order.
pub struct Applying<'s> {
    session: &'s mut IndicatorSession,
    selection: InputSelection,
    partial: Option<Option<FootprintBar>>,
    rebuilt: bool,
}
/// Publication after final partial evaluation.
pub struct Publishing<'s> {
    session: &'s mut IndicatorSession,
    rebuilt: bool,
}
impl IndicatorSession {
    /// Scan borrowed commands without retaining references or cloning payloads.
    /// Supply exactly the domain commands that will be consumed by `apply`,
    /// each at its unique original envelope index. Keep intervening transport
    /// markers in that envelope; they do not split input supersession groups.
    pub fn begin_batch<'s, 'c>(
        &'s mut self,
        commands: impl Iterator<Item = (usize, &'c IndicatorCommand)>,
    ) -> Applying<'s> {
        Applying {
            session: self,
            selection: InputSelection::new(commands),
            partial: None,
            rebuilt: false,
        }
    }
}
impl<'s> Applying<'s> {
    pub fn inputs_superseded(&self) -> usize {
        self.selection.superseded
    }
    /// Update the caller's earned scalar before a later effect may unwind.
    /// Consume the prepared domain commands once, in original envelope order,
    /// using the same indexes passed to `begin_batch`. An unprepared late input
    /// edit is not a new batch and has no selected survivor position.
    pub fn apply(
        &mut self,
        index: usize,
        command: IndicatorCommand,
        partials_superseded: &mut usize,
        effects: &mut impl SessionEffects,
    ) {
        if !self.selection.keeps(index, &command) {
            return;
        }
        match command {
            IndicatorCommand::Backfilled(bars) => {
                self.session.host.rebuild(&bars, None);
                self.session.settle_after_replay(effects);
                self.rebuilt = true;
                self.partial = None;
            }
            IndicatorCommand::BarClosed(bar) => {
                self.session.host.push_closed_bar(&bar);
                self.partial = None;
            }
            IndicatorCommand::PartialUpdated { partial } => {
                *partials_superseded += usize::from(self.partial.is_some());
                self.partial = Some(partial);
            }
            IndicatorCommand::Rebuild(bars, partial) => {
                self.session.host.rebuild(&bars, partial.as_ref());
                self.session.settle_after_replay(effects);
                self.rebuilt = true;
                self.partial = None;
            }
            IndicatorCommand::Add { slot, source } => self.session.add(slot, source, effects),
            IndicatorCommand::SetInputs {
                slot,
                values,
                declared,
            } => (self.session).set_inputs(slot, (values, &declared), effects),
            IndicatorCommand::Reload { slot, source } => {
                self.session.reload(slot, source, None, effects)
            }
            IndicatorCommand::ReloadWithInputs {
                slot,
                source,
                values,
            } => self.session.reload(slot, source, Some(values), effects),
            IndicatorCommand::StandBy { slot, good } => self.session.stand_by(slot, good, effects),
            IndicatorCommand::Remove(slot) => self.session.remove(slot),
        }
    }
    /// Complete evaluation before the caller announces its Publishing phase.
    pub fn finish_applying(self) -> Publishing<'s> {
        if let Some(partial) = self.partial {
            self.session.host.set_partial(partial.as_ref());
        }
        Publishing {
            session: self.session,
            rebuilt: self.rebuilt,
        }
    }
}
impl Publishing<'_> {
    /// Emit one delta at a time; no output collection or cancellation on failure.
    pub fn publish(self, effects: &mut impl SessionEffects) {
        crate::indicator_session::publication::publish_deltas(
            &self.session.host,
            &mut self.session.slots,
            effects,
            self.rebuilt,
        );
    }
}

#[cfg(test)]
#[path = "batch_tests.rs"]
mod batch_tests;
