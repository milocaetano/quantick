//! What a workspace keeps: one saved way of reading a market.
//!
//! A recipe holds the canvas, the indicators on each pane by role, the layer
//! toggles, the footprint style, each pane's bar rule (the flow bar and the
//! context charts' intervals) and whether each pane's price-axis drag flips
//! the chart, so a workspace reopens on the timeframes it saved. It never
//! holds drawings, anchored studies or the paper position: those belong to
//! the market the tab shows. `Default` names no bar rule: its
//! tabs, and every new tab, follow what their market remembers, so one
//! market's flow bar never reaches another through it. A recipe that names
//! no rule leaves the tab's own, which is no edit. A recipe written before
//! 13f24fa3 kept its context intervals apart, under `context_bars`; the book
//! moves them onto the panes when it reads one.
//!
//! Indicators are copies, not layout ids. A layout id points into the shared
//! [`crate::layout_document::LayoutBook`], so an edit on a shared id would
//! reach every tab holding it, and a workspace's whole promise is that nothing
//! reaches another tab until Save to.
use crate::canvas::{CanvasState, PaneKind, PaneTree, Seats, preset, shown_seats};
use crate::indicator_document::SavedIndicator;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Opaque style document interpreted and validated by the stores crate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SavedPaneStyle {
    pub pane_index: usize,
    pub version: u32,
    pub style: toml::Value,
}

/// What the factory `Default`'s summary says: it opens as the feed declares.
pub const FACTORY_SUMMARY: &str = "as the feed opens";
const SUMMARY_SEPARATOR: &str = " \u{b7} ";

/// What the menu calls a context pane.
const CONTEXT_PANE_LABEL: &str = "Time";

/// The canvas layout a feed declares its tabs open on (`default_layout` in
/// the TOML), named for what each layout shows.
///
/// A config-side twin of `crate::tab::CanvasLayout` rather than that enum
/// itself, so the TOML vocabulary — part of the user-facing config contract —
/// cannot drift when the canvas grows a layout a config should not name.
/// Serialized as well as deserialized: the saved workspace
/// (`crate::ui_state`) writes a canvas layout back out, and it must speak
/// the vocabulary the config reads — one name for one layout, in one place.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize, Serialize)]
pub enum DeclaredLayout {
    /// The flow pane alone — the factory default.
    #[default]
    #[serde(rename = "flow")]
    Flow,
    /// A full-window timeframe chart.
    #[serde(rename = "time")]
    Time,
    /// Timeframe left, flow right, on the draggable divider.
    #[serde(rename = "time+flow")]
    TimeAndFlow,
    /// Two timeframe charts stacked left, flow right.
    #[serde(rename = "time+time+flow")]
    TimeTimeAndFlow,
}

impl DeclaredLayout {
    /// Parse the same names the serde renames above accept, for callers
    /// outside serde (the `QUANTICK_LAYOUT` env hook). One vocabulary, one
    /// place: a name added here must be added to the renames, and the
    /// `layout_names_agree_between_serde_and_parse` test holds the two
    /// together.
    #[must_use]
    pub fn parse(text: &str) -> Option<Self> {
        match text.trim() {
            "flow" => Some(DeclaredLayout::Flow),
            "time" => Some(DeclaredLayout::Time),
            "time+flow" => Some(DeclaredLayout::TimeAndFlow),
            "time+time+flow" => Some(DeclaredLayout::TimeTimeAndFlow),
            _ => None,
        }
    }
}

impl DeclaredLayout {
    /// The layout registry's id for this layout: the same word serde writes.
    #[must_use]
    pub const fn preset_id(self) -> &'static str {
        match self {
            Self::Flow => "flow",
            Self::Time => "time",
            Self::TimeAndFlow => "time+flow",
            Self::TimeTimeAndFlow => "time+time+flow",
        }
    }

    /// The nearest of the four words for `preset`: the canvas a recipe
    /// carries beside it names the rest.
    #[must_use]
    pub fn nearest(preset: &crate::canvas::LayoutPreset) -> Self {
        let flow = preset.kinds.contains(&crate::canvas::PaneKind::Flow);
        match (preset.time_panes(), flow) {
            (0, _) => Self::Flow,
            (_, false) => Self::Time,
            (1, true) => Self::TimeAndFlow,
            (_, true) => Self::TimeTimeAndFlow,
        }
    }

    /// How many context charts this layout shows.
    #[must_use]
    pub const fn context_panes(self) -> usize {
        match self {
            Self::Flow => 0,
            Self::Time | Self::TimeAndFlow => 1,
            Self::TimeTimeAndFlow => 2,
        }
    }
}

/// What a recipe keeps for one context pane; its role is its place, top to
/// bottom.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct ContextPaneRecipe {
    #[serde(default)]
    pub indicators: Vec<SavedIndicator>,
    /// This pane's layer switches, as [`WorkspaceRecipe::layers`] for the flow pane.
    #[serde(default)]
    pub layers: BTreeMap<String, bool>,
    /// This pane's bar rule, e.g. `time:300000`; absent keeps the tab's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bars: Option<String>,
    /// Whether this pane's price-axis drag flips the chart; absent is the
    /// default, on ([`WorkspaceRecipe::flip_on_drag`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flip_on_drag: Option<bool>,
}

/// One saved way of reading a market.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(from = "StoredRecipe")]
pub struct WorkspaceRecipe {
    /// Which charts the canvas shows.
    pub layout: DeclaredLayout,
    /// The context column's share of the canvas width.
    #[serde(default)]
    pub split_fraction: Option<f32>,
    /// Whether the context column is folded to its rail.
    #[serde(default)]
    pub context_collapsed: bool,
    /// Whether the flow chart is folded to its rail.
    #[serde(default)]
    pub flow_collapsed: bool,
    /// Context pane shares; zero means automatic sizing.
    #[serde(default)]
    pub context_heights: Vec<f32>,
    /// Folded context panes, top to bottom.
    #[serde(default)]
    pub context_panes_collapsed: Vec<bool>,
    /// The flow pane's indicators, in display order.
    #[serde(default)]
    pub flow_indicators: Vec<SavedIndicator>,
    /// Each context pane's indicators and layers, top to bottom.
    #[serde(default)]
    pub context_panes: Vec<ContextPaneRecipe>,
    /// The flow pane's layer switches by stable layer id; an absent layer keeps
    /// what the app decided, as in the chart-layers file.
    #[serde(default)]
    pub layers: BTreeMap<String, bool>,
    /// The footprint style's id; absent keeps the window's footprint style.
    #[serde(default)]
    pub footprint_style: Option<String>,
    /// Reset pane layer and footprint overrides before applying this recipe.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reset_presentation: bool,
    /// Authored pane appearances. Legacy recipes leave the desk's appearance in place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candle_styles: Option<Vec<SavedPaneStyle>>,
    /// The flow pane's bar rule, e.g. `tick:2000`; absent keeps the tab's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_bars: Option<String>,
    /// Whether the flow pane's price-axis drag flips the chart; absent is the
    /// default, off ([`WorkspaceRecipe::flip_on_drag`]).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub flow_flip_on_drag: Option<bool>,
    /// The context intervals a recipe written before 13f24fa3 kept apart from
    /// its panes, read and never written: [`Self::adopt_legacy_bars`] moves
    /// them onto the panes.
    #[serde(default, rename = "context_bars", skip_serializing)]
    pub legacy_context_bars: Vec<String>,
    /// The canvas: its pane tree, folds and floating panes. Absent in a
    /// recipe written before the canvas model, which means the canvas
    /// `layout` names, as [`Self::canvas_state`] reads it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub canvas: Option<CanvasState>,
}

/// A recipe as a save holds it, healed as it is read: a canvas saved before
/// rails, beside a column fold flag that outlived a maximize, a float or an
/// add, carries that fold as its rail where it can ([`CanvasState::with_folds`]),
/// and the flags then say what the canvas folds, so the tab it opens and the
/// save read alike.
#[derive(Deserialize)]
struct StoredRecipe {
    layout: DeclaredLayout,
    #[serde(default)]
    split_fraction: Option<f32>,
    #[serde(default)]
    context_collapsed: bool,
    #[serde(default)]
    flow_collapsed: bool,
    #[serde(default)]
    context_heights: Vec<f32>,
    #[serde(default)]
    context_panes_collapsed: Vec<bool>,
    #[serde(default)]
    flow_indicators: Vec<SavedIndicator>,
    #[serde(default)]
    context_panes: Vec<ContextPaneRecipe>,
    #[serde(default)]
    layers: BTreeMap<String, bool>,
    #[serde(default)]
    footprint_style: Option<String>,
    #[serde(default)]
    reset_presentation: bool,
    #[serde(default)]
    candle_styles: Option<Vec<SavedPaneStyle>>,
    #[serde(default)]
    flow_bars: Option<String>,
    #[serde(default)]
    flow_flip_on_drag: Option<bool>,
    #[serde(default, rename = "context_bars")]
    legacy_context_bars: Vec<String>,
    #[serde(default)]
    canvas: Option<CanvasState>,
}

impl From<StoredRecipe> for WorkspaceRecipe {
    fn from(stored: StoredRecipe) -> Self {
        let StoredRecipe {
            layout,
            split_fraction,
            context_collapsed,
            flow_collapsed,
            context_heights,
            context_panes_collapsed,
            flow_indicators,
            context_panes,
            layers,
            footprint_style,
            reset_presentation,
            candle_styles,
            flow_bars,
            flow_flip_on_drag,
            legacy_context_bars,
            canvas,
        } = stored;
        let canvas = canvas.map(|canvas| canvas.with_folds(context_collapsed, flow_collapsed));
        // With a canvas the flags are its readback, as a live tab writes them:
        // a fold it could not place (its flow pane floated or minimized) is no
        // fold, and the flags and the canvas never disagree after a read.
        let (context_collapsed, flow_collapsed) = (canvas.as_ref()).map_or(
            (context_collapsed, flow_collapsed),
            CanvasState::flow_side_folds,
        );
        Self {
            layout,
            split_fraction,
            context_collapsed,
            flow_collapsed,
            context_heights,
            context_panes_collapsed,
            flow_indicators,
            context_panes,
            layers,
            footprint_style,
            reset_presentation,
            candle_styles,
            flow_bars,
            flow_flip_on_drag,
            legacy_context_bars,
            canvas,
        }
    }
}

impl Default for WorkspaceRecipe {
    /// What `Default` holds in a book that never saved anything. It is never
    /// painted as it stands: see [`WorkspaceRecipe::is_factory`].
    fn default() -> Self {
        Self {
            layout: DeclaredLayout::Flow,
            split_fraction: None,
            context_collapsed: false,
            flow_collapsed: false,
            context_heights: Vec::new(),
            context_panes_collapsed: Vec::new(),
            flow_indicators: Vec::new(),
            context_panes: Vec::new(),
            layers: BTreeMap::new(),
            footprint_style: None,
            reset_presentation: false,
            candle_styles: None,
            flow_bars: None,
            flow_flip_on_drag: None,
            legacy_context_bars: Vec::new(),
            canvas: None,
        }
    }
}

impl WorkspaceRecipe {
    /// Whether this is `Default` as the factory left it, nothing saved into it.
    /// It means "what a new tab on this feed opens with", which differs by feed,
    /// so a tab on it keeps what it opened with and is never laid bare. A recipe
    /// read off a tab always carries layers, so no saved recipe reads as this.
    #[must_use]
    pub fn is_factory(&self) -> bool {
        *self == Self::default()
    }

    /// The canvas this recipe shows: the one it saved, or for a recipe from
    /// before the canvas model the preset its `layout` names.
    #[must_use]
    pub fn canvas_state(&self) -> CanvasState {
        self.canvas.clone().unwrap_or_else(|| {
            CanvasState::from_preset(
                preset(self.layout.preset_id())
                    .expect("every declared layout is a registered preset"),
            )
        })
    }

    /// A tab's reading cut to what its canvas shows: the context panes of
    /// the built charts `state` seats by `seats`, in [`shown_seats`] order. A
    /// tab keeps the charts an earlier layout built, or a removal took off
    /// screen; their panes are no part of it, so a tab switched onto a
    /// workspace showing fewer charts reads as that workspace.
    #[must_use]
    pub fn cut_to_canvas(mut self, state: &CanvasState, seats: &Seats) -> Self {
        let panes = std::mem::take(&mut self.context_panes);
        let shown = shown_seats(state, seats).into_iter();
        self.context_panes = shown.filter_map(|seat| panes.get(seat).cloned()).collect();
        self
    }

    /// How many time charts this recipe's canvas shows.
    fn shown_charts(&self) -> usize {
        let panes = self.canvas_state().panes();
        panes
            .iter()
            .filter(|(_, kind, _)| *kind == PaneKind::Time)
            .count()
    }

    /// A reading, cut to its canvas, with the panes `stored` keeps for
    /// charts past that canvas put back as stored. A save before readings
    /// were cut kept panes of charts it built off screen: no tab shows them,
    /// so they are no edit, and they are never lost by a later save. A
    /// reading short of its canvas (a chart still to be built) takes none.
    #[must_use]
    pub fn with_unshown_of(mut self, stored: &Self) -> Self {
        self.reset_presentation = stored.reset_presentation;
        if self.candle_styles.is_none() && stored.candle_styles.is_some() {
            self.candle_styles = Some(Vec::new());
        }
        let held = self.context_panes.len();
        if held == self.shown_charts() {
            (self.context_panes).extend(stored.context_panes.iter().skip(held).cloned());
        }
        self
    }

    /// What the pane at `index` keeps, by its place: 0 is the flow pane, then
    /// the context panes top to bottom. A pane past the recipe keeps nothing.
    #[must_use]
    pub fn for_pane(&self, index: usize) -> (&[SavedIndicator], &BTreeMap<String, bool>) {
        static NOTHING: BTreeMap<String, bool> = BTreeMap::new();
        match index.checked_sub(1) {
            None => (&self.flow_indicators, &self.layers),
            Some(slot) => self
                .context_panes
                .get(slot)
                .map_or((&[], &NOTHING), |pane| (&pane.indicators, &pane.layers)),
        }
    }

    /// Whether the pane at `index`, addressed as in [`Self::for_pane`], has
    /// its price-axis drag flip the chart: what the recipe keeps, else the
    /// default, off for the flow pane (so it zooms far out to read resting
    /// liquidity) and on for every context pane.
    #[must_use]
    pub fn flip_on_drag(&self, index: usize) -> bool {
        let kept = match index.checked_sub(1) {
            None => self.flow_flip_on_drag,
            Some(slot) => self
                .context_panes
                .get(slot)
                .and_then(|pane| pane.flip_on_drag),
        };
        kept.unwrap_or(index != 0)
    }

    /// Keep the pane at `index`'s drag choice, as [`Self::flip_on_drag`]
    /// reads it. The default is kept as absent, so a recipe that never moved
    /// it reads, compares and writes as one from before the choice existed.
    pub fn set_flip_on_drag(&mut self, index: usize, on: bool) {
        let kept = (on != (index != 0)).then_some(on);
        match index.checked_sub(1) {
            None => self.flow_flip_on_drag = kept,
            Some(slot) if slot < self.context_panes.len() => {
                self.context_panes[slot].flip_on_drag = kept;
            }
            Some(slot) if kept.is_some() => {
                self.context_panes.resize_with(slot + 1, Default::default);
                self.context_panes[slot].flip_on_drag = kept;
            }
            Some(_) => {}
        }
    }

    /// What a new workspace starts from: this recipe with every pane bare of
    /// indicators. The canvas, its sizes and folds, the
    /// layer switches and the footprint style stay as the tab reads them back,
    /// so the tab on it reads clean once its panes stand again.
    #[must_use]
    pub fn emptied(&self) -> Self {
        let bare = |pane: &ContextPaneRecipe| ContextPaneRecipe {
            indicators: Vec::new(),
            ..pane.clone()
        };
        Self {
            flow_indicators: Vec::new(),
            context_panes: self.context_panes.iter().map(bare).collect(),
            ..self.clone()
        }
    }

    /// One line the workspace menu and `workspace.list` show beside the name:
    /// [`Self::summary_of`] the canvas it shows.
    #[must_use]
    pub fn summary(&self) -> String {
        self.summary_of(self.canvas_state().tree())
    }

    /// What this recipe holds on a canvas laid out as `tree`: its panes'
    /// kinds, timeframe charts first, then its indicators, even none, e.g.
    /// `Time · Flow · 3 ind`. The factory `Default` names no arrangement, so
    /// it says what it means instead.
    #[must_use]
    pub fn summary_of(&self, tree: &PaneTree) -> String {
        if self.is_factory() {
            return FACTORY_SUMMARY.to_owned();
        }
        let kinds: Vec<PaneKind> = tree.panes().into_iter().map(|(_, kind)| kind).collect();
        let count = |kind| kinds.iter().filter(|held| **held == kind).count();
        let mut parts = vec![CONTEXT_PANE_LABEL; count(PaneKind::Time)];
        parts.extend((count(PaneKind::Flow) > 0).then_some("Flow"));
        let panes = self.context_panes.iter().map(|pane| pane.indicators.len());
        let indicators = format!("{} ind", self.flow_indicators.len() + panes.sum::<usize>());
        parts.push(&indicators);
        parts.join(SUMMARY_SEPARATOR)
    }

    /// What the factory `Default` amounts to on a tab whose feed declares
    /// `layout` and whose strip layout holds `indicators`.
    #[must_use]
    pub fn new_tab_arrangement(layout: DeclaredLayout, indicators: &[SavedIndicator]) -> Self {
        let pane = ContextPaneRecipe {
            indicators: indicators.to_vec(),
            ..ContextPaneRecipe::default()
        };
        Self {
            layout,
            flow_indicators: indicators.to_vec(),
            context_panes: vec![pane; layout.context_panes()],
            ..Self::default()
        }
    }

    /// The context charts' bar rules over the tab's `tab` ones: the recipe's
    /// rule on each pane that has one, the tab's on the rest. A pane the tab
    /// lacks and the recipe names no rule for is left empty, which opens on
    /// the default interval.
    #[must_use]
    pub fn context_bars_over(&self, tab: &[String]) -> Vec<String> {
        let named = self
            .context_panes
            .iter()
            .rposition(|pane| pane.bars.is_some())
            .map_or(0, |last| last + 1);
        (0..tab.len().max(named))
            .map(|slot| {
                let saved = self
                    .context_panes
                    .get(slot)
                    .and_then(|pane| pane.bars.as_ref());
                saved.or(tab.get(slot)).cloned().unwrap_or_default()
            })
            .collect()
    }

    /// Move the intervals an old recipe kept apart onto its panes, each
    /// pane that names no rule of its own taking its place's.
    pub fn adopt_legacy_bars(&mut self) {
        let legacy = std::mem::take(&mut self.legacy_context_bars);
        for (pane, rule) in self.context_panes.iter_mut().zip(legacy) {
            pane.bars.get_or_insert(rule);
        }
    }

    /// This recipe naming no bar rule, as `Default` keeps it.
    #[must_use]
    pub fn without_bars(&self) -> Self {
        let mut bare = self.clone();
        bare.flow_bars = None;
        for pane in &mut bare.context_panes {
            pane.bars = None;
        }
        bare
    }

    pub(crate) fn inherits_bars_from(&self, shown: &Self) -> bool {
        (self.flow_bars.is_none() && shown.flow_bars.is_some())
            || shown.context_panes.iter().enumerate().any(|(slot, pane)| {
                pane.bars.is_some()
                    && self
                        .context_panes
                        .get(slot)
                        .is_none_or(|saved| saved.bars.is_none())
            })
    }

    pub(crate) fn take_inherited_bars(&mut self, live: &Self) {
        if self.flow_bars.is_none() {
            self.flow_bars.clone_from(&live.flow_bars);
        }
        for (slot, pane) in live.context_panes.iter().enumerate() {
            if let Some(rule) = &pane.bars {
                if self.context_panes.len() <= slot {
                    self.context_panes.resize_with(slot + 1, Default::default);
                }
                self.context_panes[slot]
                    .bars
                    .get_or_insert_with(|| rule.clone());
            }
        }
    }

    /// `copy` read against this recipe: a bar rule this recipe does not name
    /// is the tab's own, never an edit, so it is left out; a pane this recipe
    /// keeps for a chart past the copy's canvas is no edit either (see
    /// [`Self::with_unshown_of`]); and a context size
    /// or fold past the end of either list reads as automatic and open, which
    /// is what a missing entry means, so padding is no edit.
    #[must_use]
    pub fn masked(&self, copy: &Self) -> Self {
        let mut read = copy.clone().with_unshown_of(self);
        fit_open(&mut read.context_heights, &self.context_heights, |share| {
            *share == 0.0
        });
        fit_open(
            &mut read.context_panes_collapsed,
            &self.context_panes_collapsed,
            |folded| !*folded,
        );
        if self.flow_bars.is_none() {
            read.flow_bars = None;
        }
        for (slot, pane) in read.context_panes.iter_mut().enumerate() {
            if self
                .context_panes
                .get(slot)
                .is_none_or(|mine| mine.bars.is_none())
            {
                pane.bars = None;
            }
        }
        // A legacy recipe may omit a slot whose only value is an inherited interval.
        if copy
            .context_panes
            .iter()
            .skip(self.context_panes.len())
            .any(|pane| pane.bars.is_some())
        {
            fit_open(&mut read.context_panes, &self.context_panes, |pane| {
                *pane == ContextPaneRecipe::default()
            });
        }
        read
    }

    /// Whether the tab holding `copy` shows this recipe, its own bar rules
    /// aside where this recipe names none.
    #[must_use]
    pub fn holds(&self, copy: &Self) -> bool {
        *self == self.masked(copy)
    }

    /// The bar rules the recipe names that differ from the tab's, by pane
    /// address: 0 is the flow pane, then the context panes top to bottom.
    #[must_use]
    pub fn rules_over<'a>(&'a self, flow: &str, context: &[String]) -> Vec<(usize, &'a str)> {
        let panes = self.context_panes.iter().map(|pane| pane.bars.as_deref());
        let tab = std::iter::once(Some(flow))
            .chain((0..).map(|slot| context.get(slot).map(String::as_str)));
        std::iter::once(self.flow_bars.as_deref())
            .chain(panes)
            .zip(tab)
            .enumerate()
            .filter_map(|(address, (rule, shown))| {
                rule.filter(|rule| Some(*rule) != shown)
                    .map(|rule| (address, rule))
            })
            .collect()
    }

    /// What differs from `base`, in the words the close prompt lists: each
    /// indicator added, removed or changed by name, then `panes`, `layers`,
    /// `footprint style`, `timeframe` and `flip on drag` once each. Empty when
    /// nothing differs.
    #[must_use]
    pub fn changes_from(&self, base: &Self) -> Vec<String> {
        let mut words: Vec<String> = Vec::new();
        let mut note = |word: String| {
            if !words.contains(&word) {
                words.push(word);
            }
        };
        let sets = |recipe: &Self| -> Vec<Vec<SavedIndicator>> {
            std::iter::once(recipe.flow_indicators.clone())
                .chain(
                    recipe
                        .context_panes
                        .iter()
                        .map(|pane| pane.indicators.clone()),
                )
                .collect()
        };
        let (mine, theirs) = (sets(self), sets(base));
        for slot in 0..mine.len().max(theirs.len()) {
            let (held, was) = (mine.get(slot), theirs.get(slot));
            let (held, was) = (
                held.map_or(&[][..], Vec::as_slice),
                was.map_or(&[][..], Vec::as_slice),
            );
            for indicator in held.iter().filter(|one| !was.contains(one)) {
                note(indicator.kind.display_name());
            }
            for indicator in was.iter().filter(|one| !held.contains(one)) {
                note(indicator.kind.display_name());
            }
        }
        let canvas = |recipe: &Self| {
            (
                recipe.layout,
                recipe.split_fraction.map(f32::to_bits),
                recipe.context_collapsed,
                recipe.flow_collapsed,
                recipe
                    .context_heights
                    .iter()
                    .map(|h| h.to_bits())
                    .collect::<Vec<_>>(),
                recipe.context_panes_collapsed.clone(),
                recipe.context_panes.len(),
                recipe.canvas.clone(),
            )
        };
        if canvas(self) != canvas(base) {
            note("panes".to_owned());
        }
        let layers = |recipe: &Self| {
            std::iter::once(recipe.layers.clone())
                .chain(recipe.context_panes.iter().map(|pane| pane.layers.clone()))
                .collect::<Vec<_>>()
        };
        if layers(self) != layers(base) {
            note("layers".to_owned());
        }
        if self.candle_styles != base.candle_styles {
            note("candle style".to_owned());
        }
        if self.footprint_style != base.footprint_style {
            note("footprint style".to_owned());
        }
        let bars = |recipe: &Self| {
            std::iter::once(recipe.flow_bars.clone())
                .chain(recipe.context_panes.iter().map(|pane| pane.bars.clone()))
                .collect::<Vec<_>>()
        };
        if bars(self) != bars(base) {
            note("timeframe".to_owned());
        }
        let flips = |recipe: &Self| {
            (0..=recipe.context_panes.len())
                .map(|index| recipe.flip_on_drag(index))
                .collect::<Vec<_>>()
        };
        if flips(self) != flips(base) {
            note("flip on drag".to_owned());
        }
        words
    }
}

/// `read` as long as `mine` where the entries one has past the other read as
/// `open`: a list padded with automatic, open entries, or cut short of them,
/// says the same.
fn fit_open<T: Clone>(read: &mut Vec<T>, mine: &[T], open: impl Fn(&T) -> bool) {
    let held = read.len();
    if held > mine.len() && read[mine.len()..].iter().all(&open) {
        read.truncate(mine.len());
    } else if held < mine.len() && mine[held..].iter().all(&open) {
        read.extend_from_slice(&mine[held..]);
    }
}

#[cfg(test)]
#[path = "workspace_recipe_tests.rs"]
mod tests;
