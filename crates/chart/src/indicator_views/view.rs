//! One indicator as the UI sees it: the columns, the paint and the pane
//! geometry of a single instance.

use std::sync::Arc;

use quantick_indicators::{
    EvalError, IndicatorDescriptor, InputValue, ObjectSnapshot, PlotSpec, PreviewFrame, Rgba8,
};

use crate::indicator_session::{LaneSample, SlotId};

use crate::indicator_style::{ResolvedPlot, theme_ink};
use crate::price_view::PriceView;
use quantick_appearance::ResolvedTheme;

use super::PaneSizing;

/// At most this many panes; further pane indicators wait until one is removed.
pub const MAX_PANES: usize = 3;

/// One indicator as the UI sees it.
pub struct IndicatorView {
    /// The UI-allocated slot this instance answers to.
    pub slot: SlotId,
    /// The constructor it was added through (`native.cvd`, `script.zigzag`), durable
    /// across remove + re-add unlike the slot id; drawings anchored to this pane are
    /// keyed on it. Shared rather than cloned: it is copied on every band carve.
    pub kind: Arc<str>,
    /// Which instance of that kind this is, assigned once, at birth, as the lowest
    /// ordinal no live view of the kind uses. Not a position in `views`: removing an
    /// earlier pane would renumber the survivor and paint its marks on another's axis.
    pub ordinal: u8,
    /// Descriptor as of the last rebuild (title, plots, overlay flag).
    pub descriptor: IndicatorDescriptor,
    /// The descriptor's display name, shareable and kept in step with it.
    pub label: Arc<str>,
    /// Committed plot columns, one per descriptor plot, in lockstep with the worker.
    pub columns: Vec<Vec<f64>>,
    /// Committed rows, tracked apart from `columns` because a paint-only indicator
    /// declares no plots at all.
    pub rows: usize,
    /// The candle paint of each committed bar (`barcolor`), mirrored from the worker;
    /// reads past the end are "no paint". [`bar_paint`](IndicatorView::bar_paint)
    /// answers about a row and applies the eye toggle; reading this field does not.
    pub bar_paints: Vec<Option<Rgba8>>,
    /// Latest forming-bar frame, if a bar is forming.
    pub preview: Option<PreviewFrame>,
    /// The forming bar sampled across the live lane's window, oldest rung first.
    /// Transient like `preview`; empty whenever the chart has no lane.
    pub lane: Vec<LaneSample>,
    /// Error state (indicator disabled worker-side until rebuilt).
    pub error: Option<EvalError>,
    /// Eye toggle: hidden is render-side only — no recompute, state keeps
    /// flowing so unhiding is instant.
    pub hidden: bool,
    /// Mirror the price chart's hovered x coordinate into this non-overlay
    /// pane as a subtle vertical guide. Render-only and persisted by layout.
    pub mouse_vertical_line: bool,
    /// Committed script drawings; a preview's transient set replaces them at render time.
    pub objects: ObjectSnapshot,
    /// The values bound to the declared inputs (what the settings dialog opens with).
    pub input_values: Vec<InputValue>,
    /// A failed hot reload's errors: the running version is stale against its file.
    pub stale: Option<String>,
    /// This pane's vertical scale: auto-fits its visible values until the user drags
    /// the pane's own y-axis, then holds that range. Render-side and on the view, so a
    /// removed indicator takes its scale with it and no later pane inherits it.
    pub scale: PriceView,
    /// How tall this pane asks to be: the layout's call until the user drags its
    /// divider or collapses it by hand. On the view for the same reason as `scale`.
    pub sizing: PaneSizing,
    /// Per-plot style the trader set in the settings dialog, layered over the
    /// declaration. On the view like `scale`, and it survives the rebuild an input
    /// edit triggers, which replaces `descriptor` wholesale.
    pub style: crate::indicator_style::StyleOverride,
    /// The surface's ink for each plot nobody restyled ([`IndicatorView::paint_on`]);
    /// refreshed every frame, empty (the declaration) until the first.
    pub inks: Vec<Option<Rgba8>>,
    /// The auto-fitted `(lo, hi)` the last frame drew this pane with; the zoom gesture
    /// runs before the frame that draws it, so it needs the range the renderer used.
    pub last_auto: Option<(f64, f64)>,
}

impl IndicatorView {
    /// The candle paint this indicator asks for on one committed bar. A hidden
    /// indicator asks for nothing, so its colours never outlive its visible pane.
    pub fn bar_paint(&self, row: usize) -> Option<Rgba8> {
        if self.hidden {
            return None;
        }
        self.bar_paints.get(row).copied().flatten()
    }

    /// The paint this indicator asks for on the bar that is forming.
    pub fn forming_paint(&self) -> Option<Rgba8> {
        if self.hidden {
            return None;
        }
        self.preview.as_ref().and_then(|frame| frame.paint)
    }

    /// The script drawings to render now: the preview's transient set while one is live,
    /// else the committed set.
    pub fn render_objects(&self) -> &ObjectSnapshot {
        self.preview
            .as_ref()
            .and_then(|frame| frame.objects.as_ref())
            .unwrap_or(&self.objects)
    }

    /// The style plot `index` draws with now: the declaration under its surface's ink
    /// with the trader's layer applied; `None` without such a plot. The one door between
    /// the style layer and the renderer, so a dialog colour reaches every drawing path.
    pub fn plot_style(&self, index: usize) -> Option<ResolvedPlot> {
        let spec = self.descriptor.plots.get(index)?;
        let ink = self.inks.get(index).copied().flatten();
        Some(self.style.resolve(index, spec, ink))
    }

    /// Take the plot inks of the surface this view paints on next, `theme`.
    pub fn paint_on(&mut self, theme: &ResolvedTheme) {
        let title = &self.descriptor.title;
        let ink = |plot: &PlotSpec| theme_ink(theme, title, &plot.title);
        self.inks.clear();
        self.inks.extend(self.descriptor.plots.iter().map(ink));
    }

    /// The plots as a dialog lists them: each declared colour replaced by its
    /// ink from [`IndicatorView::inks`] where it has one, so a swatch shows the
    /// default the chart paints and a reset returns to.
    pub fn themed_plots(&self) -> Vec<PlotSpec> {
        let ink = |index: usize| self.inks.get(index).copied().flatten();
        let plots = self.descriptor.plots.iter().enumerate();
        plots
            .map(|(index, plot)| PlotSpec {
                base_color: ink(index).unwrap_or(plot.base_color),
                ..plot.clone()
            })
            .collect()
    }

    /// The label the UI shows for this indicator.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The same label, shareable, so the twice-per-frame band carve does not clone it.
    pub fn label_shared(&self) -> Arc<str> {
        Arc::clone(&self.label)
    }

    /// What a descriptor calls itself: the short title when it has one.
    pub(super) fn label_of(descriptor: &IndicatorDescriptor) -> Arc<str> {
        Arc::from(
            descriptor
                .short_title
                .as_deref()
                .unwrap_or(&descriptor.title),
        )
    }
}

#[cfg(test)]
impl IndicatorView {
    /// One line plot per column, white, nothing else set: the view every
    /// scene and range test starts from.
    pub(crate) fn fixture(columns: Vec<Vec<f64>>, preview: Option<Vec<f64>>) -> Self {
        use quantick_indicators::{PlotId, PlotStyle};
        Self {
            slot: SlotId(0),
            kind: std::sync::Arc::from("test.indicator"),
            ordinal: 0,
            style: crate::indicator_style::StyleOverride::default(),
            label: std::sync::Arc::from("test"),
            descriptor: IndicatorDescriptor {
                title: "test".to_owned(),
                short_title: None,
                overlay: false,
                plots: (0..columns.len())
                    .map(|i| PlotSpec {
                        id: PlotId::new(i),
                        title: format!("p{i}"),
                        style: PlotStyle::Line,
                        base_color: Rgba8::opaque(255, 255, 255),
                        width: 1.0,
                        offset: 0,
                        marker: None,
                    })
                    .collect(),
                fills: Vec::new(),
                inputs: Vec::new(),
            },
            rows: columns.first().map_or(0, Vec::len),
            columns,
            bar_paints: Vec::new(),
            preview: preview.map(PreviewFrame::new),
            lane: Vec::new(),
            objects: quantick_indicators::ObjectSnapshot::default(),
            input_values: Vec::new(),
            stale: None,
            error: None,
            hidden: false,
            mouse_vertical_line: false,
            scale: crate::price_view::PriceView::new(),
            sizing: crate::indicator_views::PaneSizing::Auto,
            inks: Vec::new(),
            last_auto: None,
        }
    }
}
