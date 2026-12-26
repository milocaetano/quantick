//! The complete, validated starting point of a new workspace.
use super::{WorkspaceBook, WorkspaceRefusal};
use crate::canvas::{CanvasState, presets::timeframes_with};
use crate::workspace_colour::WorkspaceColour;
use crate::workspace_recipe::{DeclaredLayout, PaneRecipe, WorkspaceRecipe};
use quantick_engine::invariant::Invariant;

pub const DEFAULT_TIMEFRAME_MS: u64 = 300_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkspaceCreation {
    pub timeframe_ms: u64,
    pub charts: usize,
}

impl Default for WorkspaceCreation {
    fn default() -> Self {
        Self {
            timeframe_ms: DEFAULT_TIMEFRAME_MS,
            charts: 1,
        }
    }
}

impl WorkspaceCreation {
    /// Validate before any book, layout, or tab is changed.
    pub fn recipe(self) -> Result<WorkspaceRecipe, WorkspaceRefusal> {
        let preset = timeframes_with(self.charts).ok_or(WorkspaceRefusal::CreationInvalid)?;
        if self.timeframe_ms == 0 || self.timeframe_ms > i64::MAX as u64 {
            return Err(WorkspaceRefusal::CreationInvalid);
        }
        let bars = Some(format!("time:{}", self.timeframe_ms));
        Ok(WorkspaceRecipe {
            layout: DeclaredLayout::Time,
            canvas: Some(CanvasState::from_preset(preset)),
            panes: vec![
                PaneRecipe {
                    bars,
                    ..PaneRecipe::default()
                };
                self.charts + 1
            ],
            reset_presentation: true,
            candle_styles: Some(Vec::new()),
            ..WorkspaceRecipe::default()
        })
    }
}

impl WorkspaceBook {
    /// Create with the initial one-chart, five-minute choices.
    pub fn create(
        &mut self,
        tab: u64,
        name: &str,
    ) -> Result<super::CreateOutcome, WorkspaceRefusal> {
        self.create_with(tab, name, None, WorkspaceCreation::default())
    }

    /// Replace this tab's view while parking held edits for its next visit.
    pub fn create_with(
        &mut self,
        tab: u64,
        name: &str,
        colour: Option<WorkspaceColour>,
        creation: WorkspaceCreation,
    ) -> Result<super::CreateOutcome, WorkspaceRefusal> {
        let old = self.state(tab)?.clone();
        let name = self.create_recipe(name, colour, creation)?;
        if self.is_modified(tab, &old) {
            self.parked
                .entry(tab)
                .or_default()
                .insert(old.workspace, old.copy);
        }
        let copy = self.recipe(&name).invariant("created above").clone();
        self.tabs.insert(tab, super::TabWorkspace::on(&name, copy));
        self.unsynced.remove(&tab);
        Ok(super::CreateOutcome {
            workspace: name,
            dropped_edits: false,
        })
    }

    /// Resolve and validate the name and colour before the host observes live edits.
    pub fn creation_name(
        &self,
        name: &str,
        colour: Option<WorkspaceColour>,
    ) -> Result<String, WorkspaceRefusal> {
        let name = if name.trim().is_empty() {
            self.suggested_name("Workspace", self.recipes.len() + 1)
        } else {
            name.to_owned()
        };
        let name = self.validate_new_name(&name)?;
        if let Some(colour) = colour {
            self.colour_for_new(&name, colour)?;
        }
        Ok(name)
    }

    /// Add a clean recipe independently of any existing tab's held edits.
    pub fn create_recipe(
        &mut self,
        name: &str,
        colour: Option<WorkspaceColour>,
        creation: WorkspaceCreation,
    ) -> Result<String, WorkspaceRefusal> {
        let recipe = creation.recipe()?;
        let name = self.creation_name(name, colour)?;
        self.recipes.insert(name.clone(), recipe);
        if let Some(colour) = colour {
            self.colours.insert(name.clone(), colour);
            if let WorkspaceColour::Custom(rgb) = colour {
                self.last_custom = Some(rgb);
            }
        }
        self.settle_colours();
        Ok(name)
    }
}

#[cfg(test)]
#[path = "workspace_creation_tests.rs"]
mod workspace_creation_tests;
