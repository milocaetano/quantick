//! Where exit plans are kept: two files.
//!
//! Plans whose every leg is in ticks stay in `paper-state.toml`, as older
//! builds wrote them. A plan with any leg in points lives whole in
//! `exit-plans.toml` beside it, with this build's choice of exit, so an older
//! build never reads half a plan and never rewrites one. Read together they
//! are one list in a stable order.

use std::path::Path;

use quantick_paper::order_strategies::{OrderStrategy, distinct_names};
use quantick_paper::state::{self, PaperState};
use quantick_stores::versioned_store::{self, Format, Opened, Unusable};
use serde::{Deserialize, Serialize};

pub const EXIT_PLANS_FILE: &str = "exit-plans.toml";
const FORMAT_VERSION: u32 = 1;

/// Scalars before the tables, as TOML wants them.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct PlansFile {
    version: u32,
    /// The exit selector says None.
    #[serde(default)]
    none: bool,
    /// The selected plan's name; absent for None and Manual.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    selected: Option<String>,
    /// Every plan's name, from both files, in the list's order.
    #[serde(default)]
    order: Vec<String>,
    #[serde(default)]
    plans: Vec<OrderStrategy>,
    /// Plans as `paper-state.toml` held them before they moved here, kept
    /// only until it no longer does.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    superseded: Vec<OrderStrategy>,
}

fn parse(text: &str) -> Result<PlansFile, Unusable> {
    versioned_store::parse_versioned(text, &Format::only(FORMAT_VERSION))
}

fn holds(plans: &[OrderStrategy], name: &str) -> bool {
    plans.iter().any(|plan| plan.name == name)
}

/// The settings at `sidecar` with the plans of both files. A damaged plans
/// file is set aside and said. Every plan of `paper-state.toml` is kept but
/// the leftover of a move; a points plan sharing a name takes another.
#[must_use]
pub fn load(sidecar: &Path) -> PaperState {
    let mut state = state::load(sidecar);
    let path = sidecar.with_file_name(EXIT_PLANS_FILE);
    let file = match versioned_store::open(&path, "Exit plans", parse) {
        Opened::Loaded(file) => file,
        Opened::Missing => return state,
        Opened::SetAside(_) | Opened::Refused => {
            state.plans_unread = true;
            return state;
        }
    };
    let mut plans = file.plans;
    let paper = state.order_strategies.take().unwrap_or_default();
    plans.extend(
        paper
            .into_iter()
            .filter(|plan| !file.superseded.contains(plan)),
    );
    let place = |plan: &OrderStrategy| file.order.iter().position(|name| *name == plan.name);
    plans.sort_by_key(|plan| place(plan).unwrap_or(usize::MAX));
    // Found before any renaming, a points plan first: the choice follows it.
    let chosen = file.selected.and_then(|name| {
        let named = |points: bool| {
            (plans.iter()).position(|plan| plan.name == name && plan.holds_points() == points)
        };
        named(true).or_else(|| named(false))
    });
    distinct_names(&mut plans);
    state.selected_order_strategy = chosen.map(|index| plans[index].name.clone());
    state.order_strategies = Some(plans);
    state.exit_plan_none = file.none.then_some(true);
    state
}

/// Write `merged` back to the two files. A plan that changes files is written
/// where it goes before it is taken from where it was. A plans file that
/// cannot be read is left alone, and so are the tick plans.
pub fn save(sidecar: &Path, merged: &PaperState) {
    let path = sidecar.with_file_name(EXIT_PLANS_FILE);
    let Ok(old) = versioned_store::read(&path, parse) else {
        return;
    };
    let all = merged.order_strategies.clone().unwrap_or_default();
    let order = all.iter().map(|plan| plan.name.clone()).collect();
    let (points, ticks): (Vec<_>, Vec<_>) = all.into_iter().partition(OrderStrategy::holds_points);
    let new = PlansFile {
        version: FORMAT_VERSION,
        none: merged.exit_plan_none == Some(true),
        selected: merged.selected_order_strategy.clone(),
        order,
        plans: points,
        superseded: Vec::new(),
    };
    let current = state::load(sidecar).order_strategies.unwrap_or_default();
    let mut first = new.clone();
    first.superseded = (current.iter())
        .filter(|plan| holds(&new.plans, &plan.name) && !ticks.contains(plan))
        .cloned()
        .collect();
    // Plans leave the file only once paper-state has what it is gaining; a
    // deleted one, with nothing arriving there, goes at once.
    if ticks.iter().any(|plan| !current.contains(plan)) {
        let leaving = old.into_iter().flat_map(|old| old.plans);
        first
            .plans
            .extend(leaving.filter(|plan| !holds(&new.plans, &plan.name)));
    }
    if !write(&path, &first) {
        return;
    }
    let mut paper = merged.clone();
    paper.selected_order_strategy =
        (merged.selected_order_strategy.clone()).filter(|name| holds(&ticks, name));
    paper.order_strategies = Some(ticks);
    state::save(sidecar, &paper);
    let taken = state::load(sidecar).order_strategies == paper.order_strategies;
    let unsettled = first.plans.len() > new.plans.len() || !first.superseded.is_empty();
    if taken && unsettled {
        write(&path, &new);
    }
}

/// Replace the plans file; whether it was written.
fn write(path: &Path, file: &PlansFile) -> bool {
    if quantick_workspace::write_refusal::guard_write(path).is_err() {
        return false;
    }
    let written = toml::to_string_pretty(file)
        .map_err(std::io::Error::other)
        .and_then(|text| quantick_workspace::durable_file::replace(path, text));
    if let Err(error) = &written {
        tracing::warn!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "EXIT_PLANS_WRITE_FAILED",
            path = %path.display(),
            %error,
            action = "choice_not_saved",
            "could not save the exit plans"
        );
    }
    written.is_ok()
}

#[cfg(test)]
#[path = "exit_plan_store_tests.rs"]
mod tests;
