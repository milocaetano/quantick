//! The values of one row's inputs.
//!
//! Contract: a value is known by its input's name, never by its place. One from
//! another text of the lock is taken as far as this text has an input of that
//! name which takes it; the rest are said ([`Dropped`]).
//!
//! Of two values the stricter one lets no order through that the other holds
//! back, by the way the input calls `looser`; without one, or for a text, the
//! value in force counts as the stricter.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use quantick_indicators::javascript::LockDeclaration;
use quantick_indicators::{InputValue, Looser};
use quantick_stores::indicator_state::{SavedInput, SavedInputExt as _};
use quantick_stores::watched_locks::SavedLock;

/// See the module docs.
#[derive(Debug, Clone, Default)]
pub struct LockInputs {
    /// One per declared input, in order.
    pub values: Vec<InputValue>,
    /// The inputs whose value was set, also to what is the default. The others
    /// go by the default of whichever text the row has.
    set: BTreeSet<String>,
}

/// The same values, however they came about.
impl PartialEq for LockInputs {
    fn eq(&self, other: &Self) -> bool {
        self.values == other.values
    }
}

/// One value to set.
#[derive(Debug, Clone, PartialEq)]
pub struct InputChange {
    pub name: String,
    /// `None`: the default again.
    pub value: Option<InputValue>,
}

/// Why an input was not changed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InputRefusal {
    #[error("it has no input {name}; it has {has}")]
    Unknown { name: String, has: String },
    #[error("{0} does not take that value")]
    Unfit(String),
}

/// A value another text of the lock had and this one does not take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropped {
    /// As it was named; `None` when that is not known.
    name: Option<String>,
    value: Option<String>,
    why: &'static str,
}

impl std::fmt::Display for Dropped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name.as_deref().unwrap_or("an input without a name"))?;
        if let Some(value) = &self.value {
            write!(f, " = {value}")?;
        }
        write!(f, ": {}", self.why)
    }
}

/// Where the input named `name` stands.
///
/// # Errors
///
/// There is none, which names the ones there are.
pub fn place(lock: &LockDeclaration, name: &str) -> Result<usize, InputRefusal> {
    let mut specs = lock.inputs.iter();
    specs.position(|spec| spec.name() == name).ok_or_else(|| {
        let names: Vec<_> = lock.inputs.iter().map(|spec| spec.name()).collect();
        InputRefusal::Unknown {
            name: name.to_owned(),
            has: if names.is_empty() {
                "none".to_owned()
            } else {
                names.join("; ")
            },
        }
    })
}

/// The input of `lock` that another text of it calls `name`: the one so named,
/// or the one so titled, as an input given its first key keeps its title.
fn known_as(lock: &LockDeclaration, name: &str) -> Option<usize> {
    let named = lock.inputs.iter().position(|spec| spec.name() == name);
    named.or_else(|| lock.inputs.iter().position(|spec| spec.title() == name))
}

/// `name`, of an earlier text of `lock`, as `lock` names that input.
#[must_use]
pub fn renamed(lock: &LockDeclaration, name: &str) -> String {
    known_as(lock, name)
        .map_or(name, |at| lock.inputs[at].name())
        .to_owned()
}

impl LockInputs {
    /// Every input of `lock` at its default.
    #[must_use]
    pub fn defaults(lock: &LockDeclaration) -> Self {
        Self {
            values: (lock.inputs.iter())
                .map(quantick_indicators::InputSpec::default_value)
                .collect(),
            set: BTreeSet::new(),
        }
    }

    /// The values `saved` holds, for `lock`; `was` is what the text saved with
    /// them declares, `None` when that does not load. An input nobody set goes
    /// by the default of `lock`, and one given its first key under the same title
    /// keeps the value saved under the title.
    #[must_use]
    pub fn bind(
        saved: &SavedLock,
        was: Option<&LockDeclaration>,
        lock: &LockDeclaration,
    ) -> (Self, Vec<Dropped>) {
        let was = was.map_or(&[][..], |was| &was.inputs);
        let names: Vec<&str> = if saved.names.is_empty() {
            was.iter().map(|spec| spec.name()).collect()
        } else {
            saved.names.iter().map(String::as_str).collect()
        };
        let mut inputs = Self::defaults(lock);
        let mut dropped = Vec::new();
        for (at, cell) in saved.inputs.iter().enumerate() {
            let (name, value) = (names.get(at).copied(), cell.to_value());
            let unset = if saved.names.is_empty() {
                // From before it was kept: one at its default counts as not set.
                let old = was.iter().find(|spec| Some(spec.name()) == name);
                value.is_some() && old.map(|spec| spec.default_value()) == value
            } else {
                saved.unset.iter().any(|unset| Some(unset.as_str()) == name)
            };
            if unset {
                continue;
            }
            match taken(lock, &names, name, value.as_ref()) {
                Ok((at, value)) => {
                    inputs.values[at] = value;
                    inputs.set.insert(lock.inputs[at].name().to_owned());
                }
                Err(why) => dropped.push(Dropped {
                    name: name.map(str::to_owned),
                    value: value.as_ref().map(text),
                    why,
                }),
            }
        }
        (inputs, dropped)
    }

    /// Have `saved` keep these values, of `lock`.
    pub fn save(&self, lock: &LockDeclaration, saved: &mut SavedLock) {
        saved.names = (lock.inputs.iter())
            .map(|spec| spec.name().to_owned())
            .collect();
        saved.inputs = self.values.iter().map(SavedInput::from_value).collect();
        saved.unset = (lock.inputs.iter().zip(&self.values))
            .filter(|(spec, value)| {
                !self.set.contains(spec.name()) && **value == spec.default_value()
            })
            .map(|(spec, _)| spec.name().to_owned())
            .collect();
    }

    /// The values that hold once `wanted`, of `lock`, is what `was`, of the text
    /// `old`, becomes: those that `wait` are the stricter of the two, the others
    /// the wanted ones.
    #[must_use]
    pub fn waiting(
        (was, old): (&Self, &LockDeclaration),
        (wanted, lock): (&Self, &LockDeclaration),
        wait: impl Fn(&str) -> bool,
    ) -> Self {
        let mut held = Self::default();
        for ((at, spec), wants) in lock.inputs.iter().enumerate().zip(&wanted.values) {
            let looser = lock.details.get(at).and_then(|input| input.looser);
            // What the text in force had, as far as this one takes it.
            let there = place(old, spec.name()).ok();
            let there = there.or_else(|| place(old, spec.title()).ok());
            let before = there
                .and_then(|at| was.values.get(at))
                .filter(|value| spec.allows(value));
            held.values.push(match before {
                Some(before) if wait(spec.name()) => stricter(before, wants, looser),
                _ => wants.clone(),
            });
        }
        held
    }

    /// These values, of `lock`, once those of `wanted`, of an edited text `edited`
    /// that waits, reach them, where this text takes it: of those that `wait`, by
    /// the edited text's names, the stricter one counts.
    #[must_use]
    pub fn tightened(
        &self,
        lock: &LockDeclaration,
        (wanted, edited): (&Self, &LockDeclaration),
        wait: impl Fn(&str) -> bool,
    ) -> Self {
        let mut wants = self.clone();
        for (at, spec) in lock.inputs.iter().enumerate() {
            let there = known_as(edited, spec.name());
            let value = there.and_then(|there| wanted.values.get(there));
            if let Some(value) = value.filter(|value| spec.allows(value)) {
                wants.values[at] = value.clone();
            }
        }
        Self::waiting((self, lock), (&wants, lock), |name| {
            wait(&renamed(edited, name))
        })
    }

    /// Whether the value of `name` was set, also to what is the default.
    #[must_use]
    pub fn is_set(&self, name: &str) -> bool {
        self.set.contains(name)
    }

    /// Set what `change` says, at an input of `lock`.
    ///
    /// # Errors
    ///
    /// Why it cannot be; nothing changed then.
    pub fn change(
        &mut self,
        lock: &LockDeclaration,
        change: &InputChange,
    ) -> Result<(), InputRefusal> {
        let InputChange { name, value } = change;
        let at = place(lock, name)?;
        let spec = &lock.inputs[at];
        if (value.as_ref()).is_some_and(|value| !spec.allows(value)) {
            return Err(InputRefusal::Unfit(name.clone()));
        }
        self.values[at] = value.clone().unwrap_or_else(|| spec.default_value());
        if value.is_some() {
            self.set.insert(name.clone());
        } else {
            self.set.remove(name);
        }
        Ok(())
    }
}

/// The stricter of the value `before` and the one asked for, `now`.
fn stricter(before: &InputValue, now: &InputValue, looser: Option<Looser>) -> InputValue {
    use InputValue::{Bool, Float, Int, Str};
    let way = match (now, before) {
        (Int(now), Int(before)) => now.partial_cmp(before),
        (Float(now), Float(before)) => now.partial_cmp(before),
        (Bool(now), Bool(before)) => now.partial_cmp(before),
        // Only a time of day names a way, and it compares as text.
        (Str(now), Str(before)) => now.partial_cmp(before),
        _ => None,
    };
    let tighter = matches!(
        (looser, way),
        (Some(Looser::Up), Some(Ordering::Less)) | (Some(Looser::Down), Some(Ordering::Greater))
    );
    if tighter { now } else { before }.clone()
}

/// `value`, saved as `name` beside the other `saved` ones, and the place of the
/// input of `lock` that takes it: the one so named, else the one so titled when
/// nothing is saved under its own name.
fn taken(
    lock: &LockDeclaration,
    saved: &[&str],
    name: Option<&str>,
    value: Option<&InputValue>,
) -> Result<(usize, InputValue), &'static str> {
    let specs = &lock.inputs;
    let named = |name: &str| {
        let by_name = specs.iter().position(|spec| spec.name() == name);
        by_name.or_else(|| {
            let mut titled = specs.iter().enumerate();
            let titled = titled.find(|(_, spec)| spec.title() == name)?;
            (!saved.contains(&titled.1.name())).then_some(titled.0)
        })
    };
    let name = name.ok_or("which input it was is not known")?;
    let at = named(name).ok_or("the text has no such input now")?;
    let fits = value.filter(|value| specs[at].allows(value));
    let value = fits.ok_or("the input does not take it now")?;
    Ok((at, value.clone()))
}

/// `value` as it is written for a reader.
#[must_use]
pub fn text(value: &InputValue) -> String {
    match value {
        InputValue::Int(value) => value.to_string(),
        InputValue::Float(value) => value.to_string(),
        InputValue::Bool(value) => value.to_string(),
        InputValue::Str(value) => value.clone(),
        InputValue::Color(color) => format!("#{:08X}", color.to_u32()),
        InputValue::Source(source) => source.as_str().to_owned(),
    }
}

#[cfg(test)]
#[path = "inputs_tests.rs"]
mod tests;
