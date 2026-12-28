//! The form of a lock script's inputs, and the rows of the Strategies tab that
//! open it: what they say, what may be edited and the call an edit sends.
//!
//! Contract:
//! - The values are the session's ([`WatchedLocks`]); the form keeps only what
//!   the trader touched and sends that alone, so a value he left is not frozen
//!   as an asset's own. Nothing changes before Apply.
//! - Another writer may change the lock while the form is open: [`refresh`]
//!   shows the new values and keeps the draft as far as the inputs still take it.
//! - A form holding edits gives way to no other lock's: [`open_over`].
//!
//! [`refresh`]: LockInputsForm::refresh
//! [`open_over`]: LockInputsForm::open_over

use std::collections::BTreeMap;

use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::lock_script::{INPUTS, InputsInput};
use quantick_control_wire::native_indicator::Value;
use quantick_indicators::javascript::LockDeclaration;
use quantick_indicators::{InputDetails, InputSpec, InputValue};
use quantick_session::lock_watch::WatchedLock;
use quantick_session::lock_watch::inputs::LockInputs;
use quantick_session::lock_watch::saved::WatchedLocks;

/// Over the rows; only locks with something to set are there.
pub const HEADING: &str = "LOCK SCRIPTS WITH INPUTS";
pub const GEAR_HOVER: &str = "set this lock's inputs";
/// The common values, in the choice of assets.
pub const EVERY_ASSET: &str = "Every asset";
pub const ASSET_LOCKED: &str = "apply or reset the edits first";
/// Said by a form with edits when another lock's is asked for.
const EDITS_HELD: &str = "Edits not applied. Apply them or close this form to open another lock's.";
pub const RESET: &str = "Reset";
pub const RESET_HOVER: &str = "each value back to the script's own";
pub const RESET_ASSET_HOVER: &str = "this asset goes by the common values again";
/// Under the values of a lock that counts.
const COUNTS_NOTE: &str = "A tighter value counts at once. Once today has a trade, a lock or an \
     open position, a looser one waits for tomorrow, and so does any change of an input that does \
     not say which way is looser.";
const WAITS_NOTE: &str = "A change starts tomorrow; until then the lock is as strict as it was.";

/// One lock in the Strategies tab.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LockRow {
    pub script: String,
    pub title: String,
    pub state: &'static str,
}

/// The locks with inputs, as the tab lists them.
#[must_use]
pub fn rows(locks: &WatchedLocks) -> Vec<LockRow> {
    let listed = locks.watch.locks().iter();
    listed
        .filter(|lock| !lock.declaration.inputs.is_empty())
        .map(|lock| LockRow {
            script: lock.script.clone(),
            title: lock.declaration.title.clone(),
            state: match (lock.counts, locks.counting().waits(&lock.script)) {
                (_, true) => "changes tomorrow",
                (true, false) => "counts on SIM",
                (false, false) => "watched only",
            },
        })
        .collect()
}

/// See the module docs.
#[derive(Debug, Clone, PartialEq)]
pub struct LockInputsForm {
    script: String,
    declaration: LockDeclaration,
    stored: LockInputs,
    counts: bool,
    waits: bool,
    /// The assets that may be chosen.
    assets: Vec<String>,
    /// The one whose own values are shown; `None`, the common ones.
    asset: Option<String>,
    /// What was touched, by input name; `None` takes the value back.
    draft: BTreeMap<String, Option<InputValue>>,
    /// Why the last Apply was refused, until the next edit.
    pub error: Option<String>,
}

impl LockInputsForm {
    /// The form of `script`; `None` when no lock that loads is watched so, or it
    /// has no inputs.
    #[must_use]
    pub fn open(locks: &WatchedLocks, script: &str) -> Option<Self> {
        let lock = listed(locks, script)?;
        let mut form = Self {
            script: script.to_owned(),
            declaration: lock.declaration.clone(),
            stored: LockInputs::default(),
            counts: false,
            waits: false,
            assets: Vec::new(),
            asset: None,
            draft: BTreeMap::new(),
            error: None,
        };
        form.read(locks, lock);
        Some(form)
    }

    /// Open `script`'s form where `open` stands; whether it did. One already on
    /// that lock stays as it is, and one holding edits stays and says so, as the
    /// script editor opens nothing over unsaved text.
    pub fn open_over(open: &mut Option<Self>, locks: &WatchedLocks, script: &str) -> bool {
        if (open.as_ref()).is_some_and(|open| open.script == script) {
            return false;
        }
        let Some(form) = Self::open(locks, script) else {
            return false;
        };
        if let Some(held) = open.as_mut().filter(|held| held.dirty()) {
            held.error = Some(EDITS_HELD.to_owned());
            return false;
        }
        *open = Some(form);
        true
    }

    /// Show the lock as it is now; `false` when there is none to show.
    #[must_use]
    pub fn refresh(&mut self, locks: &WatchedLocks) -> bool {
        let Some(lock) = listed(locks, &self.script) else {
            return false;
        };
        if self.declaration != lock.declaration {
            self.declaration = lock.declaration.clone();
            let mut draft = std::mem::take(&mut self.draft);
            draft.retain(|name, value| {
                let mut specs = self.declaration.inputs.iter().enumerate();
                specs
                    .find(|(_, spec)| spec.name() == name)
                    .is_some_and(|(at, spec)| {
                        let fits = value.as_ref().is_none_or(|value| spec.allows(value));
                        fits && self.editable(at)
                    })
            });
            self.draft = draft;
        }
        self.read(locks, lock);
        true
    }

    fn read(&mut self, locks: &WatchedLocks, lock: &WatchedLock) {
        // Always: two equal ones may differ in which input was set.
        self.stored.clone_from(&lock.inputs);
        self.counts = lock.counts;
        self.waits = locks.counting().waits(&lock.script);
        let by_asset = lock.declaration.details.iter().any(|input| input.per_asset);
        self.assets.clear();
        if by_asset {
            self.assets.extend(locks.assets().cloned());
            let own = lock.inputs.assets.keys();
            let more = own.filter(|asset| !self.assets.contains(asset));
            let more: Vec<_> = more.cloned().collect();
            self.assets.extend(more);
        }
        if (self.asset.as_ref()).is_some_and(|asset| !self.assets.contains(asset)) {
            self.asset = None;
            self.draft.clear();
        }
    }

    #[must_use]
    pub fn script(&self) -> &str {
        &self.script
    }

    #[must_use]
    pub fn title(&self) -> String {
        format!("Settings — {}", self.declaration.title)
    }

    #[must_use]
    pub fn specs(&self) -> &[InputSpec] {
        &self.declaration.inputs
    }

    /// The unit and the hint of the input at `at`.
    #[must_use]
    pub fn details(&self, at: usize) -> (Option<&str>, Option<&str>) {
        let input = self.declaration.details.get(at);
        input.map_or((None, None), |InputDetails { unit, hint, .. }| {
            (unit.as_deref(), hint.as_deref())
        })
    }

    /// Whether the input at `at` may be set for what is chosen.
    #[must_use]
    pub fn editable(&self, at: usize) -> bool {
        let details = self.declaration.details.get(at);
        self.asset.is_none() || details.is_some_and(|input| input.per_asset)
    }

    /// The value of the input at `at` as it is edited, and as it is kept.
    #[must_use]
    pub fn values(&self, at: usize) -> Option<(InputValue, InputValue)> {
        let name = self.declaration.inputs.get(at)?.name();
        let kept = match self.own(name) {
            Some(own) => own.clone(),
            None => self.stored.common.get(at)?.clone(),
        };
        let shown = match self.draft.get(name) {
            Some(Some(value)) => value.clone(),
            Some(None) => self.reset_value(at)?,
            None => kept.clone(),
        };
        Some((shown, kept))
    }

    /// What the chosen asset has of its own at `name`.
    fn own(&self, name: &str) -> Option<&InputValue> {
        self.stored.assets.get(self.asset.as_ref()?)?.get(name)
    }

    /// What the input at `at` has once its value is taken back.
    fn reset_value(&self, at: usize) -> Option<InputValue> {
        match self.asset {
            Some(_) => self.stored.common.get(at).cloned(),
            None => Some(self.declaration.inputs.get(at)?.default_value()),
        }
    }

    /// The input at `at` reads `value` now; the one already shown is no edit, as
    /// the window sends each at every frame.
    pub fn edit(&mut self, at: usize, value: InputValue) {
        let shown = self.values(at).filter(|_| self.editable(at));
        let Some((_, kept)) = shown.filter(|(shown, _)| *shown != value) else {
            return;
        };
        let name = self.declaration.inputs[at].name().to_owned();
        if value == kept {
            self.draft.remove(&name);
        } else {
            self.draft.insert(name, Some(value));
        }
        self.error = None;
    }

    /// Take every value shown back: to its default, or for one asset to the
    /// common one. Nothing is sent before Apply.
    pub fn reset(&mut self) {
        for at in 0..self.specs().len() {
            if !self.editable(at) {
                continue;
            }
            let name = self.declaration.inputs[at].name();
            let back = match self.asset {
                Some(_) => self.own(name).is_some(),
                None => {
                    self.stored.is_set(name)
                        || self.stored.common.get(at) != self.reset_value(at).as_ref()
                }
            };
            let name = name.to_owned();
            self.draft.remove(&name);
            if back {
                self.draft.insert(name, None);
            }
        }
        self.error = None;
    }

    /// Whether an edit was not applied yet: the asset stays until then, so one
    /// Apply is one call.
    #[must_use]
    pub fn dirty(&self) -> bool {
        !self.draft.is_empty()
    }

    /// The assets with values of their own or a chart; empty when the lock has
    /// one value for all.
    #[must_use]
    pub fn assets(&self) -> &[String] {
        &self.assets
    }

    #[must_use]
    pub fn asset(&self) -> Option<&str> {
        self.asset.as_deref()
    }

    pub fn choose(&mut self, asset: Option<String>) {
        if !self.dirty()
            && asset
                .as_ref()
                .is_none_or(|asset| self.assets.contains(asset))
        {
            self.asset = asset;
        }
    }

    /// What stands under the values.
    #[must_use]
    pub fn note(&self) -> Option<&'static str> {
        match (self.waits, self.counts) {
            (true, _) => Some(WAITS_NOTE),
            (false, true) => Some(COUNTS_NOTE),
            (false, false) => None,
        }
    }

    /// The call Apply sends: what was touched, and nothing else.
    #[must_use]
    pub fn call(&self) -> Invoke {
        let values = self.draft.iter();
        let input = InputsInput {
            script: self.script.clone(),
            values: values
                .map(|(name, value)| (name.clone(), value.as_ref().map(Value::from_input)))
                .collect(),
            asset: self.asset.clone(),
        };
        Invoke::new(CommandId::new(INPUTS.id), &input)
    }

    /// What the call was answered: the draft is applied, or stays with the
    /// reason beside it.
    pub fn answered(&mut self, refused: Option<String>) {
        if refused.is_none() {
            self.draft.clear();
        }
        self.error = refused;
    }
}

fn listed<'a>(locks: &'a WatchedLocks, script: &str) -> Option<&'a WatchedLock> {
    let mut listed = locks.watch.locks().iter();
    listed.find(|lock| lock.script == script && !lock.declaration.inputs.is_empty())
}

#[cfg(test)]
#[path = "lock_inputs_form_tests.rs"]
mod tests;
