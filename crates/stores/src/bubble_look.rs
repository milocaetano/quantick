//! The bubble look on one view's screen: its presets, the name it started
//! from, the asset it is kept for and what launch hooks hold over it.
//!
//! The owner never holds the view's [`HeatmapConfig`]: each call is handed the
//! screen, and a look worn from an asset comes back for the caller to put on
//! screen. The caller supplies the presets writer and reader; only spending an
//! old fold rewrites the file it was read from.

use crate::StoreError;
use std::path::PathBuf;

use quantick_orderflow::{HeatmapConfig, LaneFold, LaneView, LaneWindow};

use crate::bubble_asset_store::{Adoption, AssetBinding, RunHold, SaveSwitch};
use crate::bubble_assets::{AssetBubbles, L2Settings};
use crate::bubble_presets::{BubblePreset, BubblePresetFile, PresetSource, opening_look, save_to};
use crate::removed_looks::is_removed_look;
mod preset;
mod tick;
pub use preset::PRESET_PAGE_MAX;

/// The document, where it came from and why it could not be read, if not.
pub type LoadedPresets = (BubblePresetFile, PresetSource, Option<String>);

/// An asset's settings for the caller to put on screen.
#[derive(Debug, Clone, PartialEq)]
pub struct Worn {
    pub settings: AssetBubbles,
    /// The lane's width and window stay where the view's gestures put them.
    pub keep_navigation: bool,
}

/// An old file's closed tape on its way out. It closes the tape after the layer
/// restore, which owns the tape's switch, and stays in the asset's file until the
/// Tape layer has saved it, or it would be lost unapplied on an inactive tab.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum OldTape {
    #[default]
    Gone,
    /// Worn, and not yet closed.
    Waiting,
    /// Closed on this view, and not yet in the layer file.
    Closed,
}

#[derive(Debug)]
pub struct BubbleLook {
    presets: BubblePresetFile,
    source: PresetSource,
    name_draft: String,
    /// Last preset action (or failure), shown verbatim in the panel.
    status: Option<String>,
    /// The preset the look on screen started from. `presets.active` stays the
    /// file's own.
    look_name: String,
    asset: Option<AssetBinding>,
    old_tape: OldTape,
    held: RunHold,
    /// The tape window last set on purpose here: what a reset returns to
    /// while no asset is bound, or the bound asset has not filed it.
    lane_setting: LaneWindow,
}

impl BubbleLook {
    /// Open on `loaded`, dressing `config` in its active preset rather than
    /// the compiled defaults.
    #[must_use]
    pub fn open((presets, source, load_error): LoadedPresets, config: &mut HeatmapConfig) -> Self {
        let status = load_error.map(|message| {
            log_unreadable(&message);
            format!("presets not loaded — {message}")
        });
        let look = unbound_look(&presets);
        look.apply_to(config);
        let look_name = look.name;
        tracing::info!(
            target: "quantick::app",
            schema_version = 1_u8,
            event_code = "BUBBLE_PRESETS_LOADED",
            source = %source,
            stored = presets.presets.len(),
            active = presets.active.as_str(),
            "bubble presets resolved"
        );
        let name_draft = look_name.clone();
        Self {
            presets,
            source,
            name_draft,
            status,
            look_name,
            asset: None,
            old_tape: OldTape::Gone,
            held: RunHold::default(),
            lane_setting: config.live_lane.window,
        }
    }

    #[must_use]
    pub fn presets(&self) -> &BubblePresetFile {
        &self.presets
    }

    #[must_use]
    pub fn source(&self) -> &PresetSource {
        &self.source
    }

    #[must_use]
    pub fn status(&self) -> Option<&str> {
        self.status.as_deref()
    }

    #[must_use]
    pub fn look_name(&self) -> &str {
        &self.look_name
    }

    /// The stored looks a hand may pick here: the asset's venue's
    /// ([`AssetBinding::offers`]) with those its own feed declares first, and
    /// always the one worn.
    #[must_use]
    pub fn offered_looks(&self) -> Vec<&BubblePreset> {
        let asset = self.asset.as_ref();
        let declared = |preset: &&BubblePreset| asset.is_some_and(|a| a.declares(&preset.name));
        let mut looks: Vec<_> = (self.presets.looks())
            .filter(|preset| {
                preset.name == self.look_name || asset.is_none_or(|a| a.offers(&preset.name))
            })
            .collect();
        looks.sort_by_key(|preset| !declared(preset));
        looks
    }

    #[must_use]
    pub fn name_draft(&self) -> &str {
        &self.name_draft
    }

    pub fn name_draft_mut(&mut self) -> &mut String {
        &mut self.name_draft
    }

    #[must_use]
    pub fn asset(&self) -> Option<&AssetBinding> {
        self.asset.as_ref()
    }

    /// Whether the name field names a preset of the file, which the panel may
    /// delete; a shipped look the file lacks is not one.
    #[must_use]
    pub fn draft_is_stored(&self) -> bool {
        let name = self.name_draft.trim();
        !name.is_empty() && self.presets.own(name).is_some()
    }

    /// Hold what a launch hook asks for this run and put it on `config`.
    pub fn hold_for_run(&mut self, hold: impl FnOnce(&mut RunHold), config: &mut HeatmapConfig) {
        self.held.add(hold, config);
    }

    /// A held switch the trader set is theirs from now on; any change is
    /// filed for the asset at the next sync.
    pub fn note_config_change(&mut self, before: &HeatmapConfig, after: &HeatmapConfig) {
        self.held.release(before, after);
        if after != before {
            self.note_edit();
        }
    }

    /// A setting outside the config changed (look name, candles' opening scale).
    pub fn note_edit(&mut self) {
        if let Some(binding) = &mut self.asset {
            binding.note_edit();
        }
    }

    /// The tape window a reset returns to: the launch hook's, else the bound
    /// asset's filed one, else the one last set on purpose here. Never the
    /// window navigation shows.
    #[must_use]
    pub fn lane_window_setting(&self) -> LaneWindow {
        let filed = self
            .asset
            .as_ref()
            .filter(|binding| !binding.lane_set_pending())
            .map(|binding| binding.on_screen().look.live_lane.window);
        self.held.window.or(filed).unwrap_or(self.lane_setting)
    }

    /// The lane's width or window was set on purpose on `config`
    /// ([`AssetBinding::note_lane_set`]).
    pub fn note_lane_set(&mut self, config: &HeatmapConfig) {
        self.lane_setting = config.live_lane.window;
        if let Some(binding) = &mut self.asset {
            binding.note_lane_set();
        }
    }

    #[must_use]
    pub fn settings(
        &self,
        config: &HeatmapConfig,
        candle_aggression: bool,
        flow_ignore_opening: bool,
    ) -> AssetBubbles {
        AssetBubbles {
            bubbles: self.held.filed(config.show_aggressions, self.asset()),
            candle_aggression,
            flow_ignore_opening,
            fold: self.old_tape_kept(config),
            fold_market_closed: config.live_lane.fold_market_closed,
            heat_colours: config.heat_colours,
            look: BubblePreset::capture(&self.look_name, config),
            l2: L2Settings::of(config),
        }
    }

    /// Keep this view's settings for `binding`'s asset; the caller then wears
    /// the settings the binding opened with.
    pub fn bind(&mut self, binding: AssetBinding) {
        self.asset = Some(binding);
    }

    /// Put `settings` on `config` without counting it as an edit; launch-hook
    /// holds stay. An old file's closed candles apply now; a closed tape waits
    /// for [`Self::take_old_tape_fold`] after the layer restore. The flow
    /// pane's opening rule is the caller's to apply.
    pub fn wear(
        &mut self,
        settings: &AssetBubbles,
        keep_navigation: bool,
        config: &mut HeatmapConfig,
    ) {
        let (window, width_share) = (config.live_lane.window, config.live_lane.width_share);
        settings.look.apply_to(config);
        let marked = settings.look.live_lane.old_tape_fold.0;
        let spent = self.spend_old_tape_fold(&settings.look.name);
        if marked {
            self.note_edit();
        }
        if keep_navigation {
            config.live_lane.window = window;
            config.live_lane.width_share = width_share;
        }
        if marked || spent || settings.fold == LaneFold::Tape {
            self.old_tape = OldTape::Waiting;
        } else {
            self.old_tape = OldTape::Gone;
            config.live_lane.read_old_fold(settings.fold);
            if !settings.fold.is_open() {
                self.note_edit();
            }
        }
        config.live_lane.fold_market_closed = settings.fold_market_closed;
        config.heat_colours = settings.heat_colours;
        settings.l2.wear(config);
        config.show_aggressions = settings.bubbles;
        self.held.wear(config);
        self.look_name.clone_from(&settings.look.name);
        self.name_draft.clone_from(&settings.look.name);
    }

    /// Whether an old file's closed tape should close on `config` (view is
    /// beside); asked once, after the layer restore. Tape-only on screen wins.
    pub fn take_old_tape_fold(&mut self, config: &HeatmapConfig) -> bool {
        if self.old_tape != OldTape::Waiting {
            return false;
        }
        let view = config.live_lane.view();
        if view == LaneView::TapeOnly {
            self.old_tape = OldTape::Gone;
            self.note_edit();
        } else {
            self.old_tape = OldTape::Closed;
        }
        view == LaneView::Beside
    }

    /// This view now owns the layer mask: whether the caller must save the
    /// closed tape to the (global) Tape layer now. A reopened tape saves nothing.
    pub fn settle_old_tape_fold(&mut self, config: &HeatmapConfig) -> bool {
        if self.old_tape != OldTape::Closed {
            return false;
        }
        self.old_tape = OldTape::Gone;
        self.note_edit();
        config.live_lane.view() == LaneView::CandlesOnly
    }

    fn old_tape_kept(&self, config: &HeatmapConfig) -> LaneFold {
        let closed = config.live_lane.view() == LaneView::CandlesOnly;
        match self.old_tape {
            OldTape::Waiting => LaneFold::Tape,
            OldTape::Closed if closed => LaneFold::Tape,
            OldTape::Closed | OldTape::Gone => LaneFold::Open,
        }
    }

    /// Take presets another view reloaded; when true the caller follows the
    /// declared look ([`Self::follow_declared`]). False while unbound.
    pub fn take_reloaded_presets(&mut self) -> bool {
        let reloaded = self
            .asset
            .as_mut()
            .and_then(AssetBinding::take_reloaded_presets);
        let Some(presets) = reloaded else {
            return false;
        };
        self.presets = presets;
        true
    }

    /// Re-read the declared look: an untuned asset's new look is returned to
    /// wear; a tuned one keeps its own. Reloaded here, presets go to every view.
    pub fn follow_declared(&mut self, reloaded_here: bool) -> Option<Worn> {
        let binding = self.asset.as_mut()?;
        if reloaded_here {
            binding.publish_presets(&self.presets);
        }
        match binding.refresh_declared(&self.presets) {
            Some((settings, lane_moved)) => {
                self.status = Some(format!(
                    "presets reloaded · '{}' applied",
                    settings.look.name
                ));
                Some(Worn {
                    settings,
                    keep_navigation: !lane_moved,
                })
            }
            None => {
                self.status = Some(format!(
                    "presets reloaded · {} keeps its own settings",
                    binding.key()
                ));
                None
            }
        }
    }

    /// File what this view changed, then return what another view filed since,
    /// to wear. Filing first, so an edit here is never dropped for one filed
    /// elsewhere in the same pass.
    pub fn sync(
        &mut self,
        config: &HeatmapConfig,
        candle_aggression: bool,
        flow_ignore_opening: bool,
    ) -> Option<Adoption> {
        let binding = self.asset.as_ref()?;
        if binding.edited() || binding.on_screen().candle_aggression != candle_aggression {
            let current = self.settings(config, candle_aggression, flow_ignore_opening);
            self.asset.as_mut()?.file(current);
        }
        let adopted = self.asset.as_mut()?.adoption()?;
        self.status = adopted.notice().or_else(|| self.status.take());
        Some(adopted)
    }

    /// Switch "Save changes for this asset" ([`AssetBinding::set_save_changes`]).
    /// `None` when no asset is bound.
    pub fn set_save_changes(&mut self, on: bool) -> Option<SaveSwitch> {
        let switch = self.asset.as_mut()?.set_save_changes(on);
        if let Some(status) = switch.status() {
            self.status = Some(status.to_owned());
        }
        Some(switch)
    }

    /// Apply the stored preset `name` to `config` and file it for the asset;
    /// an unknown name changes nothing and returns `false`. Both sizes stay,
    /// and the Trail keeps the style it wears, shown or hidden as it was.
    pub fn apply_preset(&mut self, name: &str, config: &mut HeatmapConfig) -> bool {
        self.apply_preset_with(
            name,
            config,
            &quantick_appearance::ResolvedTheme::bundled_dark().orderflow,
        )
    }
    pub fn apply_preset_with(
        &mut self,
        name: &str,
        config: &mut HeatmapConfig,
        appearance: &quantick_appearance::orderflow::OrderflowAppearance,
    ) -> bool {
        let Some(preset) = self.presets.get(name).cloned() else {
            return false;
        };
        dress(&preset, config, appearance);
        if self.spend_old_tape_fold(&preset.name) {
            config.live_lane.set_view(LaneView::CandlesOnly);
        }
        self.look_name = preset.name.clone();
        self.name_draft = preset.name.clone();
        self.status = Some(format!("'{}' applied", preset.name));
        // The lane on screen may be navigation: a pick files the look alone.
        self.note_edit();
        true
    }

    /// Save the look under the name field's name through `writer`, never over
    /// a look other assets open on.
    pub fn save_preset(
        &mut self,
        config: &HeatmapConfig,
        writer: impl FnOnce(&BubblePresetFile) -> Result<PathBuf, StoreError>,
    ) {
        self.save_preset_with(
            config,
            &quantick_appearance::ResolvedTheme::bundled_dark().orderflow,
            writer,
        );
    }
    pub fn save_preset_with(
        &mut self,
        config: &HeatmapConfig,
        appearance: &quantick_appearance::orderflow::OrderflowAppearance,
        writer: impl FnOnce(&BubblePresetFile) -> Result<PathBuf, StoreError>,
    ) {
        let name = self.name_draft.trim().to_owned();
        if name.is_empty() {
            self.status = Some("name the preset before saving".to_owned());
            return;
        }
        if self.refused_preset_name(&name) {
            return;
        }
        let mut look = BubblePreset::capture_look(&name, config, appearance);
        // A drag's mark is the pane's, never a named look's.
        look.live_lane.shut_by_drag = false;
        self.presets.upsert(look);
        self.look_name = name.clone();
        self.note_edit();
        self.persist(format!("'{name}' saved"), writer);
    }

    /// Remove the name field's preset through `writer`, unless an asset opens on it.
    pub fn delete_preset(
        &mut self,
        writer: impl FnOnce(&BubblePresetFile) -> Result<PathBuf, StoreError>,
    ) {
        let name = self.name_draft.trim().to_owned();
        if self.refused_preset_name(&name) {
            return;
        }
        self.presets.remove(&name);
        self.persist(format!("preset '{name}' removed"), writer);
    }

    /// Take the presets file again: a bound asset follows its declared look
    /// (returned to wear); an unbound view re-applies its preset to `config`.
    pub fn reload(
        &mut self,
        (presets, source, error): LoadedPresets,
        config: &mut HeatmapConfig,
    ) -> Option<Worn> {
        self.presets = presets;
        self.source = source;
        let worn = self.follow_declared(true);
        match error {
            Some(message) => {
                log_unreadable(&message);
                self.status = Some(format!("presets not loaded — {message}"));
            }
            None if self.asset.is_some() => {}
            None => {
                let active = self.look_name.clone();
                if active.is_empty() || self.presets.get(&active).is_none() {
                    self.status = Some("presets reloaded".to_owned());
                } else {
                    // A view with no asset has no mode to wear spheres by.
                    if let Some(preset) = self.presets.get(&active) {
                        let owned = config.palette;
                        let spheres = config.volume_dots.tick_bubbles;
                        preset.apply_to(config);
                        if config.palette
                            == quantick_orderflow::config::theme::PaletteChoice::Inherited
                        {
                            config.palette = owned;
                        }
                        config.volume_dots.tick_bubbles = spheres;
                    }
                    self.status = Some(format!("reloaded · '{active}' applied"));
                }
            }
        }
        worn
    }

    fn refused_preset_name(&mut self, name: &str) -> bool {
        if is_removed_look(name) {
            self.status = Some(format!("'{name}' was removed; pick another name"));
            return true;
        }
        let asset = self.asset.as_ref();
        let refusal = asset.and_then(|asset| asset.refuses_preset_name(name, &self.presets));
        refusal.map(|refusal| self.status = Some(refusal)).is_some()
    }

    /// Spend `name`'s old closed tape: whether it had one. The source file is
    /// rewritten at once (else every read would close the tape again), starting
    /// from the file as it stands now so other views' saves survive.
    fn spend_old_tape_fold(&mut self, name: &str) -> bool {
        if !self.presets.spend_old_tape_fold(name) {
            return false;
        }
        let (PresetSource::EnvPath(path) | PresetSource::WorkingDir(path)) = &self.source else {
            return true;
        };
        let path = path.clone();
        let (mut on_disk, read_from, _) = crate::bubble_presets::load_from(Some(path.clone()));
        if matches!(read_from, PresetSource::Embedded) {
            // Never write embedded presets over a file the trader can repair.
            return true;
        }
        if !on_disk.spend_old_tape_fold(name) {
            return false;
        }
        self.persist(format!("'{name}' old fold spent"), |_| {
            save_to(path, &on_disk)
        });
        true
    }

    fn persist(
        &mut self,
        success: String,
        writer: impl FnOnce(&BubblePresetFile) -> Result<PathBuf, StoreError>,
    ) {
        // `active` stays the file's, never the asset on screen's choice.
        match writer(&self.presets) {
            Ok(path) => {
                self.source = PresetSource::WorkingDir(path.clone());
                self.status = Some(format!("{success} → {}", path.display()));
            }
            Err(message) => {
                tracing::error!(
                    target: "quantick::app",
                    schema_version = 1_u8,
                    event_code = "BUBBLE_PRESETS_NOT_SAVED",
                    error = %message,
                    action = "keep_settings_in_memory_only",
                    "bubble presets could not be written; the current look is in memory only"
                );
                self.status = Some(format!("not saved — {message}"));
            }
        }
    }
}

/// The look of a view with no asset: the active one, which has no mode to
/// wear tick spheres by.
fn unbound_look(presets: &BubblePresetFile) -> BubblePreset {
    let active = presets.get(&presets.active).cloned();
    let mut look = active.unwrap_or_else(opening_look);
    look.tick_bubbles = None;
    look
}

/// Dress `config` in a whole-preset pick. What is the trader's and not the
/// style's stays as worn: the Trail's own style
/// (`orderflow.bubbles.tick.set`), whether it shows
/// (`orderflow.tape.view.set`), the bubble sizes on both, the Tape's window
/// and width, and the heat's model, which is the L2 settings' choice.
fn dress(
    preset: &BubblePreset,
    config: &mut HeatmapConfig,
    appearance: &quantick_appearance::orderflow::OrderflowAppearance,
) {
    let (worn, model) = (config.volume_dots.tick_bubbles, config.heat_model());
    let (lane, sizes) = (config.live_lane.clone(), config.bubbles.display_scale);
    preset.apply_to(config);
    config.bubbles.display_scale = sizes;
    config.set_heat_model(model);
    config.live_lane.tape_only = lane.tape_only;
    config.live_lane.shut_by_drag = lane.shut_by_drag;
    config.live_lane.window = lane.window;
    config.live_lane.width_share = lane.width_share;
    // A palette bound to the lit flow pane is that pane's, never a look's.
    if config.palette == quantick_orderflow::config::theme::PaletteChoice::Inherited
        && !appearance.surface_bound
    {
        config.palette = quantick_orderflow::config::theme::PaletteChoice::Snapshot(*appearance);
    }
    config.volume_dots.tick_bubbles = worn;
}

fn log_unreadable(message: &str) {
    tracing::error!(
        target: "quantick::app",
        schema_version = 1_u8,
        event_code = "BUBBLE_PRESETS_UNREADABLE",
        error = message,
        action = "using_built_in_presets",
        "bubble presets file could not be read; built-in presets are in use"
    );
}

#[cfg(test)]
#[path = "bubble_look_tests.rs"]
mod bubble_look_tests;
