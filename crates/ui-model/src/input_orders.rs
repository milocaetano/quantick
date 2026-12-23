//! Which order each script's saved input values are in.
//!
//! A layout saves an indicator's input values without their names, so they
//! mean something only beside the inputs a version of the script declares.
//! Charts can run different versions at once: a new one that throws leaves
//! the old one drawing. Contract: the host keeps one [`InputOrders`] beside
//! its indicator registry and lends it with the layout; an order is
//! remembered when a saved script puts the values in it, and forgotten when
//! something else decides what the values mean.

use quantick_chart::indicator_registry::IndicatorRegistry;
use quantick_indicators::InputSpec;
use std::collections::BTreeMap;

/// The inputs each script's saved values are ordered by. A script it lacks
/// is ordered as its running view declares.
#[derive(Debug, Default)]
pub struct InputOrders(BTreeMap<String, Vec<InputSpec>>);

impl InputOrders {
    pub fn get(&self, script: &str) -> Option<&[InputSpec]> {
        self.0.get(script).map(Vec::as_slice)
    }

    pub fn remember(&mut self, script: &str, declared: Vec<InputSpec>) {
        self.0.insert(script.to_owned(), declared);
    }

    pub fn forget(&mut self, script: &str) {
        self.0.remove(script);
    }

    /// Forget `script`'s order unless a slot runs it. Its file was not
    /// watched meanwhile, so the file as it is now says what the values mean.
    pub fn forget_unless_running(&mut self, registry: &IndicatorRegistry, script: &str) {
        if registry.script_slots(script).next().is_none() {
            self.forget(script);
        }
    }
}
