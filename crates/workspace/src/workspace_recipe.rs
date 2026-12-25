//! What a workspace keeps: one saved way of reading a market.
//!
//! A recipe holds the canvas, the indicators on each pane by role, the layer
//! toggles, the footprint style, each pane's bar rule (the flow bar and the
//! context charts' intervals) and each pane's registered settings, so a workspace
//! reopens on the timeframes it saved. It never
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
use crate::indicator_document::{SavedIndicator, SavedKind};
use crate::invariant::Invariant;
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

/// What a recipe keeps for one pane; its role is its place in
/// [`WorkspaceRecipe::panes`]. A registered per-pane setting is an entry of
/// [`Self::settings`].
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct PaneRecipe {
    /// This pane's indicators, in display order.
    #[serde(default)]
    pub indicators: Vec<SavedIndicator>,
    /// This pane's layer switches by stable layer id; an absent layer keeps
    /// what the app decided, as in the chart-layers file.
    #[serde(default)]
    pub layers: BTreeMap<String, bool>,
    /// This pane's bar rule, e.g. `tick:2000`; absent keeps the tab's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub bars: Option<String>,
    /// This pane's settings by stable setting id, only those off the default
    /// their descriptor gives this pane's place; an absent setting is that
    /// default. The descriptors live with the pane models they set. A save
    /// before non-boolean settings kept the on/off ones under `switches`.
    #[serde(
        default,
        alias = "switches",
        skip_serializing_if = "BTreeMap::is_empty"
    )]
    pub settings: BTreeMap<String, toml::Value>,
    /// The drag flip as a save kept it before settings, read and never
    /// written: a recipe read folds it into [`Self::settings`].
    #[serde(default, rename = "flip_on_drag", skip_serializing)]
    pub legacy_flip_on_drag: Option<bool>,
}

/// The key a save kept the drag flip under before [`PaneRecipe::settings`];
/// it is also that setting's id, so a read folds it in unchanged.
const LEGACY_FLIP_ON_DRAG: &str = "flip_on_drag";
/// The key a save kept every pane's footprint style under before
/// [`PaneRecipe::settings`]; it is also that setting's id.
const LEGACY_FOOTPRINT_STYLE: &str = "footprint_style";

/// Layer switches no build has any more: "Show trades" replaced the closed
/// trade marks. A read drops them, as no pane reports one: kept, every tab on
/// a workspace that saved one reads as edited.
const REMOVED_LAYERS: [&str; 1] = ["trade_paint"];

/// How [`WorkspaceRecipe::changes_from`] names a canvas that moved.
pub const PANES_CHANGE: &str = "panes";

/// The flow pane's place in [`WorkspaceRecipe::panes`].
pub const FLOW_PANE: usize = 0;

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
    /// Each pane's keeping: [`FLOW_PANE`] first, then the context panes top
    /// to bottom. Never empty: a read puts a bare flow pane in.
    pub panes: Vec<PaneRecipe>,
    /// Reset pane layer and footprint overrides before applying this recipe.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reset_presentation: bool,
    /// Authored pane appearances. Legacy recipes leave the desk's appearance in place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub candle_styles: Option<Vec<SavedPaneStyle>>,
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
/// save read alike. A save written before `panes` kept the flow pane's
/// settings at the top (`flow_indicators`, `layers`, `flow_bars`,
/// `flow_flip_on_drag`) and the rest under `context_panes`; they read as
/// `panes`, and no save writes them again. A save before pane settings kept
/// one `footprint_style` every pane took; each pane reads it as its own.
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
    panes: Vec<PaneRecipe>,
    #[serde(default)]
    flow_indicators: Vec<SavedIndicator>,
    #[serde(default)]
    context_panes: Vec<PaneRecipe>,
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
            mut panes,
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
        if panes.is_empty() {
            let flow = PaneRecipe {
                indicators: flow_indicators,
                layers,
                bars: flow_bars,
                legacy_flip_on_drag: flow_flip_on_drag,
                ..PaneRecipe::default()
            };
            panes = std::iter::once(flow).chain(context_panes).collect();
        }
        for pane in &mut panes {
            (pane.layers).retain(|id, _| !REMOVED_LAYERS.contains(&id.as_str()));
            if let Some(on) = pane.legacy_flip_on_drag.take() {
                let settings = &mut pane.settings;
                settings
                    .entry(LEGACY_FLIP_ON_DRAG.to_owned())
                    .or_insert(on.into());
            }
        }
        let canvas = canvas.map(|canvas| canvas.with_folds(context_collapsed, flow_collapsed));
        // With a canvas the flags are its readback, as a live tab writes them:
        // a fold it could not place (its flow pane floated or minimized) is no
        // fold, and the flags and the canvas never disagree after a read.
        let (context_collapsed, flow_collapsed) = (canvas.as_ref()).map_or(
            (context_collapsed, flow_collapsed),
            CanvasState::flow_side_folds,
        );
        let mut recipe = Self {
            layout,
            split_fraction,
            context_collapsed,
            flow_collapsed,
            context_heights,
            context_panes_collapsed,
            panes,
            reset_presentation,
            candle_styles,
            legacy_context_bars,
            canvas,
        };
        if let Some(style) = footprint_style {
            // The style reached every pane the canvas shows, listed or not.
            let shown = recipe.shown_panes().max(recipe.panes.len());
            recipe.panes.resize_with(shown, PaneRecipe::default);
            for pane in &mut recipe.panes {
                let settings = &mut pane.settings;
                settings
                    .entry(LEGACY_FOOTPRINT_STYLE.to_owned())
                    .or_insert(style.clone().into());
            }
        }
        recipe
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
            panes: vec![PaneRecipe::default()],
            reset_presentation: false,
            candle_styles: None,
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
                    .invariant("every declared layout is a registered preset"),
            )
        })
    }

    /// A tab's reading cut to what its canvas shows: the flow pane, then the
    /// context panes of the built charts `state` seats by `seats`, in
    /// [`shown_seats`] order. A tab keeps the charts an earlier layout built,
    /// or a removal took off screen; their panes are no part of it, so a tab
    /// switched onto a workspace showing fewer charts reads as that workspace.
    #[must_use]
    pub fn cut_to_canvas(mut self, state: &CanvasState, seats: &Seats) -> Self {
        let context = self.panes.split_off(self.panes.len().min(FLOW_PANE + 1));
        let shown = shown_seats(state, seats).into_iter();
        (self.panes).extend(shown.filter_map(|seat| context.get(seat).cloned()));
        self
    }

    /// The context panes, top to bottom: every pane past the flow pane.
    #[must_use]
    pub fn context_panes(&self) -> &[PaneRecipe] {
        self.panes.get(FLOW_PANE + 1..).unwrap_or_default()
    }

    /// How many panes this recipe's canvas shows: the flow pane and its time
    /// charts.
    fn shown_panes(&self) -> usize {
        let panes = self.canvas_state().panes();
        let charts = panes.iter().filter(|(_, kind, _)| *kind == PaneKind::Time);
        FLOW_PANE + 1 + charts.count()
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
        let held = self.panes.len();
        if held == self.shown_panes() {
            (self.panes).extend(stored.panes.iter().skip(held).cloned());
        }
        self
    }

    /// What the pane at `index` keeps, by its place in [`Self::panes`]. A
    /// pane past the recipe keeps nothing.
    #[must_use]
    pub fn for_pane(&self, index: usize) -> (&[SavedIndicator], &BTreeMap<String, bool>) {
        static NOTHING: BTreeMap<String, bool> = BTreeMap::new();
        self.panes
            .get(index)
            .map_or((&[], &NOTHING), |pane| (&pane.indicators, &pane.layers))
    }

    /// The pane at `index`'s setting `id`, `None` where the recipe leaves it
    /// at its default.
    #[must_use]
    pub fn setting(&self, index: usize, id: &str) -> Option<&toml::Value> {
        self.settings_of(index).get(id)
    }

    /// The settings the pane at `index` keeps off their defaults.
    fn settings_of(&self, index: usize) -> &BTreeMap<String, toml::Value> {
        static NONE: BTreeMap<String, toml::Value> = BTreeMap::new();
        self.panes.get(index).map_or(&NONE, |pane| &pane.settings)
    }

    /// Keep the pane at `index`'s setting `id`, as [`Self::setting`] reads
    /// it. The default is kept as absent, so a recipe that never moved it
    /// reads, compares and writes as one from before the setting existed.
    pub fn set_setting(
        &mut self,
        index: usize,
        id: &str,
        default: Option<&toml::Value>,
        value: toml::Value,
    ) {
        let at_default = default == Some(&value);
        if index >= self.panes.len() {
            if at_default {
                return;
            }
            self.panes.resize_with(index + 1, Default::default);
        }
        let settings = &mut self.panes[index].settings;
        if at_default {
            settings.remove(id);
        } else {
            settings.insert(id.to_owned(), value);
        }
    }

    /// Drop each setting `is_default` says holds its pane's default, so the
    /// sparse map keeps non-defaults only, as a hand-written file may not.
    pub fn drop_default_settings(
        &mut self,
        is_default: impl Fn(&str, usize, &toml::Value) -> bool,
    ) {
        for (index, pane) in self.panes.iter_mut().enumerate() {
            pane.settings
                .retain(|id, value| !is_default(id, index, value));
        }
    }

    /// Store each script under the name `current` gives its saved one.
    pub fn rename_scripts(&mut self, current: impl Fn(&str) -> &str) {
        for indicator in self.panes.iter_mut().flat_map(|pane| &mut pane.indicators) {
            indicator.kind.rename_script(&current);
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
        let held = self.panes.iter().map(|pane| pane.indicators.len());
        let indicators = format!("{} ind", held.sum::<usize>());
        parts.push(&indicators);
        parts.join(SUMMARY_SEPARATOR)
    }

    /// What the factory `Default` amounts to on a tab whose feed declares
    /// `layout` and whose strip layout holds `indicators`.
    #[must_use]
    pub fn new_tab_arrangement(layout: DeclaredLayout, indicators: &[SavedIndicator]) -> Self {
        let pane = PaneRecipe {
            indicators: indicators.to_vec(),
            ..PaneRecipe::default()
        };
        Self {
            layout,
            panes: vec![pane; FLOW_PANE + 1 + layout.context_panes()],
            ..Self::default()
        }
    }

    /// The context charts' bar rules over the tab's `tab` ones: the recipe's
    /// rule on each pane that has one, the tab's on the rest. A pane the tab
    /// lacks and the recipe names no rule for is left empty, which opens on
    /// the default interval.
    #[must_use]
    pub fn context_bars_over(&self, tab: &[String]) -> Vec<String> {
        let panes = self.context_panes();
        let named = (panes.iter())
            .rposition(|pane| pane.bars.is_some())
            .map_or(0, |last| last + 1);
        (0..tab.len().max(named))
            .map(|slot| {
                let saved = panes.get(slot).and_then(|pane| pane.bars.as_ref());
                saved.or(tab.get(slot)).cloned().unwrap_or_default()
            })
            .collect()
    }

    /// Move the intervals an old recipe kept apart onto its context panes,
    /// each pane that names no rule of its own taking its place's.
    pub fn adopt_legacy_bars(&mut self) {
        let legacy = std::mem::take(&mut self.legacy_context_bars);
        for (pane, rule) in self.panes.iter_mut().skip(FLOW_PANE + 1).zip(legacy) {
            pane.bars.get_or_insert(rule);
        }
    }

    /// This recipe naming no bar rule, as `Default` keeps it.
    #[must_use]
    pub fn without_bars(&self) -> Self {
        let mut bare = self.clone();
        for pane in &mut bare.panes {
            pane.bars = None;
        }
        bare
    }

    /// Whether the pane at `index` names no bar rule here.
    fn names_no_bars(&self, index: usize) -> bool {
        self.panes.get(index).is_none_or(|pane| pane.bars.is_none())
    }

    pub(crate) fn inherits_bars_from(&self, shown: &Self) -> bool {
        (shown.panes.iter().enumerate())
            .any(|(index, pane)| pane.bars.is_some() && self.names_no_bars(index))
    }

    pub(crate) fn take_inherited_bars(&mut self, live: &Self) {
        for (index, pane) in live.panes.iter().enumerate() {
            if let Some(rule) = &pane.bars {
                if self.panes.len() <= index {
                    self.panes.resize_with(index + 1, Default::default);
                }
                self.panes[index].bars.get_or_insert_with(|| rule.clone());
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
        for (index, pane) in read.panes.iter_mut().enumerate() {
            if self.names_no_bars(index) {
                pane.bars = None;
            }
        }
        // A legacy recipe may omit a slot whose only value is an inherited interval.
        let past = copy.panes.iter().skip(self.panes.len());
        if past.clone().any(|pane| pane.bars.is_some()) {
            fit_open(&mut read.panes, &self.panes, |pane| {
                *pane == PaneRecipe::default()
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
    /// address in [`Self::panes`].
    #[must_use]
    pub fn rules_over<'a>(&'a self, flow: &str, context: &[String]) -> Vec<(usize, &'a str)> {
        let tab = std::iter::once(Some(flow))
            .chain((0..).map(|slot| context.get(slot).map(String::as_str)));
        (self.panes.iter().map(|pane| pane.bars.as_deref()))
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
    /// `candle style` and `timeframe` once each, then each moved setting by
    /// its id read as words (`flip_on_drag` is `flip on drag`). Empty when
    /// nothing differs.
    #[must_use]
    pub fn changes_from(&self, base: &Self) -> Vec<String> {
        let mut words: Vec<String> = Vec::new();
        let mut note = |word: &str| {
            if !words.iter().any(|held| held == word) {
                words.push(word.to_owned());
            }
        };
        for index in 0..self.panes.len().max(base.panes.len()) {
            let (held, was) = (self.for_pane(index).0, base.for_pane(index).0);
            for indicator in held.iter().filter(|one| !was.contains(one)) {
                note(&indicator.kind.display_name());
            }
            for indicator in was.iter().filter(|one| !held.contains(one)) {
                note(&indicator.kind.display_name());
            }
        }
        words.extend(self.arrangement_changes_from(base));
        words
    }

    /// [`Self::changes_from`] with the indicators left out.
    #[must_use]
    pub fn arrangement_changes_from(&self, base: &Self) -> Vec<String> {
        let mut words: Vec<String> = Vec::new();
        let mut note = |word: &str| {
            if !words.iter().any(|held| held == word) {
                words.push(word.to_owned());
            }
        };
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
                recipe.panes.len(),
                recipe.canvas.clone(),
            )
        };
        if canvas(self) != canvas(base) {
            note(PANES_CHANGE);
        }
        let (mine, theirs) = (self.panes.iter(), base.panes.iter());
        if (mine.clone().map(|pane| &pane.layers)).ne(theirs.clone().map(|pane| &pane.layers)) {
            note("layers");
        }
        if self.candle_styles != base.candle_styles {
            note("candle style");
        }
        if (mine.map(|pane| &pane.bars)).ne(theirs.map(|pane| &pane.bars)) {
            note("timeframe");
        }
        for index in 0..self.panes.len().max(base.panes.len()) {
            let (mine, theirs) = (self.settings_of(index), base.settings_of(index));
            for id in mine.keys().chain(theirs.keys()) {
                if mine.get(id) != theirs.get(id) {
                    note(&id.replace('_', " "));
                }
            }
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
