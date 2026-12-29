//! The values of one lock script's inputs: the common one of each, and those an
//! asset has of its own.
//!
//! Contract: a value is known by its input's name, never by its place. One from
//! another text of the lock is taken as far as this text has an input of that
//! name which takes it; the rest are said ([`Dropped`]).
//!
//! Of two values the stricter one lets no order through that the other holds
//! back, by the way the input calls `looser`; without one, or for a text, the
//! value in force counts as the stricter.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use quantick_indicators::javascript::LockDeclaration;
use quantick_indicators::{InputValue, Looser};
use quantick_stores::indicator_state::{SavedInput, SavedInputExt as _};
use quantick_stores::watched_locks::SavedLock;

/// The most assets with values of their own at one lock.
pub const MAX_ASSETS: usize = 32;

/// See the module docs.
#[derive(Debug, Clone, Default)]
pub struct LockInputs {
    /// One per declared input, in order.
    pub common: Vec<InputValue>,
    /// By asset, then by input name.
    pub assets: BTreeMap<String, BTreeMap<String, InputValue>>,
    /// The inputs whose common value was set, also to what is the default. The
    /// others go by the default of whichever text the lock has.
    set: BTreeSet<String>,
}

/// The same values, however they came about.
impl PartialEq for LockInputs {
    fn eq(&self, other: &Self) -> bool {
        (&self.common, &self.assets) == (&other.common, &other.assets)
    }
}

/// One value to set.
#[derive(Debug, Clone, PartialEq)]
pub struct InputChange {
    pub name: String,
    /// For this asset alone.
    pub asset: Option<String>,
    /// `None`: the default again, or the common value for an asset.
    pub value: Option<InputValue>,
}

/// An input, for one asset or in common.
pub type InputPlace = (Option<String>, String);

/// Why an input was not changed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InputRefusal {
    #[error("it has no input {name}; it has {has}")]
    Unknown { name: String, has: String },
    #[error("{0} does not take that value")]
    Unfit(String),
    #[error("{0} has one value for every asset; only an input with perAsset has more")]
    OneForAll(String),
    #[error("{MAX_ASSETS} assets have values of their own already; take one off with null first")]
    TooManyAssets,
}

/// A value another text of the lock had and this one does not take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dropped {
    /// As it was named; `None` when that is not known.
    name: Option<String>,
    asset: Option<String>,
    value: Option<String>,
    why: &'static str,
}

impl std::fmt::Display for Dropped {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name.as_deref().unwrap_or("an input without a name"))?;
        if let Some(asset) = &self.asset {
            write!(f, " for {asset}")?;
        }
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
            common: (lock.inputs.iter())
                .map(quantick_indicators::InputSpec::default_value)
                .collect(),
            assets: BTreeMap::new(),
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
                    inputs.common[at] = value;
                    inputs.set.insert(lock.inputs[at].name().to_owned());
                }
                Err(why) => dropped.push(Dropped {
                    name: name.map(str::to_owned),
                    asset: None,
                    value: value.as_ref().map(text),
                    why,
                }),
            }
        }
        for (asset, own) in &saved.assets {
            for (name, cell) in own {
                let value = cell.to_value();
                let found =
                    taken(lock, &names, Some(name), value.as_ref()).and_then(|(at, value)| {
                        let own = lock.details.get(at).is_some_and(|input| input.per_asset);
                        (own.then_some((at, value))).ok_or("it has one value for every asset now")
                    });
                match found {
                    Ok((at, value)) => {
                        let own = inputs.assets.entry(asset.clone()).or_default();
                        own.insert(lock.inputs[at].name().to_owned(), value);
                    }
                    Err(why) => dropped.push(Dropped {
                        name: Some(name.clone()),
                        asset: Some(asset.clone()),
                        value: value.as_ref().map(text),
                        why,
                    }),
                }
            }
        }
        (inputs, dropped)
    }

    /// Have `saved` keep these values, of `lock`.
    pub fn save(&self, lock: &LockDeclaration, saved: &mut SavedLock) {
        saved.names = (lock.inputs.iter())
            .map(|spec| spec.name().to_owned())
            .collect();
        saved.inputs = self.common.iter().map(SavedInput::from_value).collect();
        saved.unset = (lock.inputs.iter().zip(&self.common))
            .filter(|(spec, value)| {
                !self.set.contains(spec.name()) && **value == spec.default_value()
            })
            .map(|(spec, _)| spec.name().to_owned())
            .collect();
        let own = |own: &BTreeMap<String, InputValue>| {
            (own.iter())
                .map(|(name, value)| (name.clone(), SavedInput::from_value(value)))
                .collect()
        };
        saved.assets = (self.assets.iter())
            .map(|(asset, values)| (asset.clone(), own(values)))
            .collect();
    }

    /// One value per input of `lock`, in order, for an order on `asset`: its own,
    /// or the common one. `None` when `asset` is not known and one has values of
    /// its own, as it could be that one.
    #[must_use]
    pub fn on(&self, lock: &LockDeclaration, asset: Option<&str>) -> Option<Vec<InputValue>> {
        if asset.is_none() && !self.assets.is_empty() {
            return None;
        }
        let own = asset.and_then(|asset| self.assets.get(asset));
        let values = lock.inputs.iter().zip(&self.common);
        Some(
            values
                .map(|(spec, common)| own.and_then(|own| own.get(spec.name())).unwrap_or(common))
                .cloned()
                .collect(),
        )
    }

    /// The values that hold once `wanted`, of `lock`, is what `was`, of the text
    /// `old`, becomes: those that `wait` are the stricter of the two, the others
    /// the wanted ones. An asset without a value of its own goes by the common
    /// one.
    #[must_use]
    pub fn waiting(
        (was, old): (&Self, &LockDeclaration),
        (wanted, lock): (&Self, &LockDeclaration),
        wait: impl Fn(Option<&str>, &str) -> bool,
    ) -> Self {
        let mut held = Self::default();
        for ((at, spec), common) in lock.inputs.iter().enumerate().zip(&wanted.common) {
            let name = spec.name();
            let details = lock.details.get(at);
            let looser = details.and_then(|input| input.looser);
            // What the text in force had, as far as this one takes it.
            let there = place(old, name).ok();
            let there = there.or_else(|| place(old, spec.title()).ok());
            let before = there
                .and_then(|at| was.common.get(at))
                .filter(|value| spec.allows(value));
            let old_name = there.map_or(name, |at| old.inputs[at].name());
            let of =
                |asset: Option<&str>, before: Option<&InputValue>, now: &InputValue| match before {
                    Some(before) if wait(asset, name) => stricter(before, now, looser),
                    _ => now.clone(),
                };
            let common = of(None, before, common);
            let assets = was.assets.keys().chain(wanted.assets.keys());
            let assets = assets.filter(|_| details.is_some_and(|input| input.per_asset));
            for asset in assets.collect::<BTreeSet<_>>() {
                let own = |inputs: &Self, name| inputs.assets.get(asset)?.get(name).cloned();
                let (had, wants) = (own(was, old_name), own(wanted, name));
                if had.is_none() && wants.is_none() {
                    continue;
                }
                let had = had.filter(|value| spec.allows(value));
                let now = wants.as_ref().unwrap_or(&common);
                let value = of(Some(asset), had.as_ref().or(before), now);
                if wants.is_some() || value != common {
                    let own = held.assets.entry(asset.clone()).or_default();
                    own.insert(name.to_owned(), value);
                }
            }
            held.common.push(common);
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
        wait: impl Fn(Option<&str>, &str) -> bool,
    ) -> Self {
        let mut wants = self.clone();
        for (at, spec) in lock.inputs.iter().enumerate() {
            let Some(there) = known_as(edited, spec.name()) else {
                continue;
            };
            let common = wanted.common.get(there);
            if let Some(value) = common.filter(|value| spec.allows(value)) {
                wants.common[at] = value.clone();
            }
            let by_asset = |lock: &LockDeclaration, at: usize| {
                lock.details.get(at).is_some_and(|input| input.per_asset)
            };
            if !by_asset(lock, at) || !by_asset(edited, there) {
                continue;
            }
            // One without a value of its own there goes by the common one.
            for own in wants.assets.values_mut() {
                own.remove(spec.name());
            }
            for (asset, own) in &wanted.assets {
                let own = own.get(edited.inputs[there].name());
                if let Some(value) = own.filter(|value| spec.allows(value)) {
                    let of = wants.assets.entry(asset.clone()).or_default();
                    of.insert(spec.name().to_owned(), value.clone());
                }
            }
        }
        Self::waiting((self, lock), (&wants, lock), |asset, name| {
            wait(asset, &renamed(edited, name))
        })
    }

    /// Whether the common value of `name` was set, also to what is the default.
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
        let InputChange { name, asset, value } = change;
        let at = place(lock, name)?;
        let spec = &lock.inputs[at];
        if (value.as_ref()).is_some_and(|value| !spec.allows(value)) {
            return Err(InputRefusal::Unfit(name.clone()));
        }
        let Some(asset) = asset else {
            self.common[at] = value.clone().unwrap_or_else(|| spec.default_value());
            if value.is_some() {
                self.set.insert(name.clone());
            } else {
                self.set.remove(name);
            }
            return Ok(());
        };
        if !(lock.details.get(at)).is_some_and(|input| input.per_asset) {
            return Err(InputRefusal::OneForAll(name.clone()));
        }
        let Some(value) = value else {
            if let Some(own) = self.assets.get_mut(asset) {
                own.remove(name);
            }
            self.assets.retain(|_, own| !own.is_empty());
            return Ok(());
        };
        if !self.assets.contains_key(asset) && self.assets.len() >= MAX_ASSETS {
            return Err(InputRefusal::TooManyAssets);
        }
        let own = self.assets.entry(asset.clone()).or_default();
        own.insert(name.clone(), value.clone());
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
