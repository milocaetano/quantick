use crate::indicator_session::{
    FileCheck, IndicatorEvent, IndicatorSource, SessionEffects, SlotId,
};
use quantick_indicators::{
    EvalError, IndicatorHost, InputSpec, InputValue, InstanceId, carry_by_name,
};
use std::collections::BTreeMap;
/// Live host, source bindings and publication history for one consumer.
/// Runtime, filesystem, UI and persistence state belong to the caller.
#[derive(Default)]
pub struct IndicatorSession {
    pub(crate) host: IndicatorHost,
    pub(crate) slots: BTreeMap<SlotId, SlotMirror>,
}

/// Worker-side bookkeeping for one slot: the host id plus what the UI is
/// known to have, so every event is an exact delta.
pub(crate) struct SlotMirror {
    /// `None`: the source never loaded (script compile error) — the slot
    /// exists only as a UI entry carrying its error.
    pub(crate) host_id: Option<InstanceId>,
    /// What to rebuild from when inputs change or a script reloads.
    pub(crate) source: IndicatorSource,
    /// Values currently bound to the declared inputs.
    pub(crate) values: Vec<InputValue>,
    /// Committed rows the UI has (via Rebuilt/Appended events).
    pub(crate) known_rows: usize,
    /// Whether the UI has been sent a `Rebuilt` for this slot's current
    /// shape. `known_rows == 0` cannot stand in for it: before the first bar
    /// closes — the whole first bar on a slow tape, and again after every
    /// reset or replay seek — that would re-send a full descriptor + column
    /// clone on every drained batch.
    pub(crate) synced: bool,
    /// Whether the UI has been told about the current error state.
    pub(crate) error_reported: bool,
    /// Set when a reload failed: the instance still running is older than
    /// the file on disk. Cleared by the next good load.
    pub(crate) stale: Option<String>,
    /// Store revision last published to the UI (0 = nothing yet).
    pub(crate) objects_revision: u64,
    /// The order-flow data kinds last told to the UI (none at first).
    pub(crate) reads: Vec<&'static str>,
    /// The last good version, for when the file fails over the history.
    pub(crate) standby: Option<IndicatorSource>,
    /// The file's version an older one stands in for.
    pub(crate) failed: Option<FailedFile>,
    /// Whether `source` ran clean over a chart's history: this one, or for an
    /// older version that stands in, the one it was kept from.
    pub(crate) proved: bool,
    /// That an older version took the slot, until the host is told.
    pub(crate) stood_in: Option<FileCheck>,
    /// The strategy that stopped because its file broke, until it is mended.
    pub(crate) stopped: Option<Stopped>,
}

/// What a stopped strategy still tells the host.
#[derive(Clone)]
pub(crate) struct Stopped {
    /// The inputs of the version that ran, by which the saved values are
    /// named, and one value each.
    pub(crate) inputs: Vec<InputSpec>,
    pub(crate) values: Vec<InputValue>,
    pub(crate) failure: String,
}

/// The file's version that failed, while an older one draws.
pub(crate) struct FailedFile {
    pub(crate) source: IndicatorSource,
    /// `None` when it does not load.
    pub(crate) inputs: Option<Vec<InputSpec>>,
    pub(crate) values: Vec<InputValue>,
}

impl SlotMirror {
    /// `source` behind `slot`, not published yet; `host_id` is its instance.
    fn new(host_id: Option<InstanceId>, source: IndicatorSource, values: Vec<InputValue>) -> Self {
        Self {
            host_id,
            source,
            values,
            known_rows: 0,
            synced: false,
            error_reported: false,
            stale: None,
            objects_revision: 0,
            reads: Vec::new(),
            standby: None,
            failed: None,
            proved: false,
            stood_in: None,
            stopped: None,
        }
    }

    /// The slot's instance was replaced and replayed the whole history, and its
    /// title, plots and inputs may differ: the UI needs the whole slot again.
    pub(crate) fn resync(&mut self) {
        self.known_rows = 0;
        self.synced = false;
        self.error_reported = false;
        self.objects_revision = 0;
    }
}

impl IndicatorSession {
    pub fn new() -> Self {
        Self::default()
    }
    /// Instances the host is evaluating: at most one per loaded slot. A
    /// diagnostic, so a consumer can check that replacing or removing slots leaks no instance.
    pub fn live_instances(&self) -> usize {
        self.host.indicator_count()
    }
    pub(crate) fn add(
        &mut self,
        slot: SlotId,
        source: IndicatorSource,
        effects: &mut impl SessionEffects,
    ) {
        // An Add on a live slot replaces it: the instance it held is removed
        // from the host, never left evaluating where Remove cannot reach it.
        if let Some(previous) = self.slots.remove(&slot).and_then(|mirror| mirror.host_id) {
            self.host.remove(previous);
        }
        let host = &mut self.host;
        let slots = &mut self.slots;
        match source.build(effects) {
            Ok(indicator) => {
                // Straight from the instance, not from the declared
                // defaults: `Ema::new(3, ..)` still *declares* 9, so
                // a mirror seeded from the schema would report a
                // value the indicator is not running, and Apply
                // without touching a widget would write it back.
                let values = indicator.input_values();
                let host_id = host.add(indicator);
                slots.insert(slot, SlotMirror::new(Some(host_id), source, values));
            }
            Err(message) => {
                let message = message.to_string();
                // The slot still exists UI-side, carrying its load
                // error: a script that does not compile is shown,
                // with lines and codes, never silently dropped.
                let title = source.fallback_title();
                for event in crate::indicator_session::unloaded_script_events(slot, title, message)
                {
                    effects.event(event);
                }
                // Its events are out, so nothing is left to publish.
                let mut mirror = SlotMirror::new(None, source, Vec::new());
                (mirror.synced, mirror.error_reported) = (true, true);
                slots.insert(slot, mirror);
            }
        }
    }
    pub(crate) fn set_inputs(
        &mut self,
        slot: SlotId,
        (mut values, declared): (Vec<InputValue>, &[InputSpec]),
        effects: &mut impl SessionEffects,
    ) {
        let ordered = match self.retry_file(slot, (&values, declared), effects) {
            Ok(()) => return,
            Err(ordered) => ordered,
        };
        let declared = ordered.as_deref().unwrap_or(declared);
        let host = &mut self.host;
        let slots = &mut self.slots;
        if let Some(mirror) = slots.get_mut(&slot) {
            let Some(host_id) = mirror.host_id else {
                // No instance to rebuild: this slot's first
                // compile failed. The values are still the
                // trader's, though, and `Reload` builds from this
                // mirror — so keep them. Dropping them here is
                // what made repairing a broken script cost every
                // setting it had: the fixed script loaded at its
                // declared defaults, the slot's error cleared,
                // and the next state save wrote those defaults
                // over the tuned ones on disk.
                if let Some(stopped) = &mut mirror.stopped {
                    let from = if declared.is_empty() {
                        &stopped.inputs
                    } else {
                        declared
                    };
                    let current: Vec<_> = stopped.values.iter().cloned().map(Some).collect();
                    values = carry_by_name(from, &values, &stopped.inputs, &current);
                    stopped.values.clone_from(&values);
                }
                mirror.values = values;
                self.show_stopped(slot, effects);
                return;
            };
            // The edit may come from a chart running another version.
            let running = host.descriptor(host_id).filter(|_| !declared.is_empty());
            if let Some(running) = running.filter(|_| mirror.source.is_javascript()) {
                let current: Vec<_> = mirror.values.iter().cloned().map(Some).collect();
                values = carry_by_name(declared, &values, &running.inputs, &current);
            }
            match mirror.source.build_with(Some(&values), effects) {
                Ok(indicator) => {
                    // Mirror what the instance bound, not what
                    // was asked for: every fallback inside the
                    // build is silent, and a discarded input
                    // recorded as applied is exactly the
                    // "inferred data, silently patched" the
                    // honesty rule forbids.
                    mirror.values = indicator.input_values();
                    host.replace(host_id, indicator);
                    mirror.resync();
                }
                Err(message) => {
                    let message = message.to_string();
                    effects.event(IndicatorEvent::Error {
                        slot,
                        error: EvalError {
                            bar_index: 0,
                            message,
                        },
                    });
                }
            }
        }
        // The file may run with other values and fail with these.
        self.stand_in(slot, effects);
    }
    pub(crate) fn reload(
        &mut self,
        slot: SlotId,
        source: IndicatorSource,
        saved: Option<Vec<InputValue>>,
        effects: &mut impl SessionEffects,
    ) {
        let host = &mut self.host;
        let slots = &mut self.slots;
        if let Some(mirror) = slots.get_mut(&slot) {
            // Whatever failed before is no longer what the file holds.
            mirror.failed = None;
            // An older strategy would pass for the file's own rule.
            let keeps_older = !mirror.source.may_be_strategy() && !source.may_be_strategy();
            // A caller with durable provenance supplies only saved overrides:
            // an empty set adopts the edited defaults. Legacy callers retain
            // the effective values. Both bind defensively when inputs change.
            match source.build_with(Some(saved.as_deref().unwrap_or(&mirror.values)), effects) {
                Ok(indicator) => {
                    let values = indicator.input_values();
                    match mirror.host_id {
                        // The new version replays the history first and takes
                        // the slot only if it runs: one that throws leaves the
                        // version on the chart drawing.
                        Some(host_id)
                            if keeps_older
                                && source.is_javascript()
                                && host.error(host_id).is_none() =>
                        {
                            if let Err(error) = host.replace_if_sound(host_id, indicator) {
                                let name = source.fallback_title();
                                let message = format!("{name}: {}", error.message);
                                mirror.stale = Some(message.clone());
                                effects.event(IndicatorEvent::ReloadFailed { slot, message });
                                return;
                            }
                        }
                        Some(host_id) => {
                            host.replace(host_id, indicator);
                        }
                        // The slot never loaded (its first
                        // compile failed): the reload is its
                        // first working version.
                        None => mirror.host_id = Some(host.add(indicator)),
                    }
                    let replaced = std::mem::replace(&mut mirror.source, source);
                    if !keeps_older {
                        mirror.standby = None;
                    } else if mirror.proved && replaced != mirror.source {
                        // The one just replaced is now the last that worked.
                        mirror.standby = Some(replaced);
                    }
                    mirror.values = values;
                    mirror.resync();
                    (mirror.proved, mirror.stopped) = (false, None);
                    // A good load is no longer stale.
                    mirror.stale = None;
                }
                Err(message) if !keeps_older => {
                    self.stop(slot, (source, saved), message.to_string(), effects);
                }
                Err(message) => {
                    let message = message.to_string();
                    mirror.stale = Some(message.clone());
                    effects.event(IndicatorEvent::ReloadFailed { slot, message });
                }
            }
        }
    }
    pub(crate) fn remove(&mut self, slot: SlotId) {
        if let Some(mirror) = self.slots.remove(&slot)
            && let Some(host_id) = mirror.host_id
        {
            self.host.remove(host_id);
        }
    }
}

#[cfg(test)]
#[path = "session_tests.rs"]
mod reload_tests;
