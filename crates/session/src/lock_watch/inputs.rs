//! The values of one lock script's inputs: the common one of each, and those an
//! asset has of its own.
//!
//! Contract: a value is known by its input's name, never by its place. One from
//! another text of the lock is taken as far as this text has an input of that
//! name which takes it; the rest are said ([`Dropped`]).

use std::collections::{BTreeMap, BTreeSet};

use quantick_indicators::InputValue;
use quantick_indicators::javascript::LockDeclaration;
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
            let names: Vec<&str> = own.keys().map(String::as_str).collect();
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

fn text(value: &InputValue) -> String {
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
