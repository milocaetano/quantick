//! The object model: one drawn mark, holding the tool that paints it. Its
//! anchors, identity and axis are value types in
//! `quantick_chart_interaction::drawing_model`.

pub use quantick_chart_interaction::drawing_model::{
    ChartPoint, DeleteOutcome, DrawingAuthor, DrawingBand, DrawingId, DrawingScope, Duplicated,
    PaneKey,
};

use crate::{DrawingPayload, DrawingStyle, ToolCatalog};
use quantick_workspace::layout_document::LayoutId;

#[derive(Debug, Clone)]
pub struct Drawing<T> {
    pub durable_identity: Option<quantick_workspace::drawing_identity::DurableDrawingRef>,
    /// Set on a drawing a migration merged in; absent on anything drawn since.
    pub origin: Option<quantick_workspace::layout_document::SavedOrigin>,
    pub id: DrawingId,
    /// Who placed it when not the trader (`None`). Only authored objects may
    /// be removed by the control plane's annotate tier.
    pub author: Option<DrawingAuthor>,
    /// The trader's own name. `None` falls back to the derived `"<tool> <n>"`
    /// label; empty strings are normalised to `None` on edit.
    pub name: Option<String>,
    pub tool: T,
    pub points: Vec<ChartPoint>,
    /// The value axis the anchors were placed against.
    pub band: DrawingBand,
    pub style: DrawingStyle,
    /// Where its look comes from. `Theme`: the factory look in its pane
    /// ground's ink, repainted when ground or theme changes. `Explicit` (a
    /// saved default or any look edit, see `crate::look`) never is.
    pub look: quantick_appearance::Inheritance,
    /// Locked: rejects geometry edits and unforced deletes; style stays editable.
    pub locked: bool,
    /// A hidden drawing neither paints nor hit-tests, and stays recoverable.
    pub hidden: bool,
    /// Own OHLC magnet: its drags snap when this or the rail's magnet is on.
    pub magnet: bool,
    /// Whether every chart of its market showing [`Self::layout`] shows it at
    /// any bars, or only this chart at its bars.
    pub scope: DrawingScope,
    /// The strip layout it was placed or turned on all timeframes in; on all
    /// timeframes it shows only there unless [`Self::all_windows`]. `None` (a
    /// mark from before layouts were recorded) shows on every chart.
    pub layout: Option<LayoutId>,
    /// The trader's "All windows": every chart of its market shows it,
    /// whatever layout. Only for a mark on all timeframes; never across markets.
    pub all_windows: bool,
    /// Read from a file from before a chart-kept mark recorded its bars: it
    /// shows at every bar rule of its chart and is written back without bars.
    /// Provenance, never an edit, so it stays out of [`PartialEq`].
    pub legacy_unpinned: bool,
    /// Set when the tab changed the instrument under this mark: time survives
    /// a symbol switch, price does not, and `off_series` cannot catch it.
    pub foreign_market: bool,
    /// Set by `Drawings::reanchor` when this pane's series does not reach an
    /// anchor's market instant. Derived state, out of [`PartialEq`] so
    /// re-anchoring never looks like a user edit to the undo history.
    pub off_series: bool,
    /// Set on a mark read from the store until its first dated anchor lands on
    /// its instant: until then an undated anchor keeps its saved distance from
    /// it (`Drawings::reanchor`). Derived, out of [`PartialEq`].
    pub saved_frame: bool,
    /// Tool-owned state; the registry creates it, the envelope never reads it.
    pub payload: Box<dyn DrawingPayload>,
}

impl<T: ToolCatalog> Drawing<T> {
    /// Whether its name was chosen rather than generated for its tool
    /// ([`quantick_workspace::drawing_names::is_generated_for`]).
    #[must_use]
    pub fn has_typed_name(&self) -> bool {
        let name = self.name.as_deref();
        name.is_some_and(|name| {
            !quantick_workspace::drawing_names::is_generated_for(name, self.tool.id())
        })
    }

    /// The label a surface without the trader's text may publish: the
    /// generated name, else the tool name and 1-based position.
    #[must_use]
    pub fn public_label(&self, index: usize) -> String {
        match &self.name {
            Some(name) if !self.has_typed_name() => name.clone(),
            _ => format!("{} {}", self.tool.name(), index + 1),
        }
    }

    /// The label lists show: its name, else the tool name and 1-based position.
    #[must_use]
    pub fn display_label(&self, index: usize) -> String {
        match &self.name {
            Some(name) => name.clone(),
            None => format!("{} {}", self.tool.name(), index + 1),
        }
    }
}

impl<T> Drawing<T> {
    /// Whether this object *can* be shared: every anchor names a market
    /// instant, the only coordinate two panes agree on.
    #[must_use]
    pub fn shareable(&self) -> bool {
        !self.points.is_empty() && self.points.iter().all(|point| point.time_ms.is_some())
    }

    /// Whether any anchor's market time is projected ([`ChartPoint::time_projected`]).
    #[must_use]
    pub fn time_projected(&self) -> bool {
        self.points.iter().any(|point| point.time_projected)
    }

    /// Whether it shows at any bars: asked for, and dated at every anchor.
    #[must_use]
    pub fn all_timeframes(&self) -> bool {
        self.scope == DrawingScope::AllCharts && self.shareable()
    }

    /// The strip layout it shows with, given the book's layouts `live`: its own
    /// while held, else `None` (it then shows on every chart of its market). An
    /// empty `live` names no book: every layout counts as held.
    #[must_use]
    pub fn home(&self, live: &[LayoutId]) -> Option<LayoutId> {
        self.layout
            .filter(|own| live.is_empty() || live.contains(own))
    }

    /// Whether every chart of its market shows it, whatever layout: on all
    /// timeframes, and asked for, or with no [`Self::home`] among `live`.
    #[must_use]
    pub fn in_all_windows(&self, live: &[LayoutId]) -> bool {
        self.all_timeframes() && (self.all_windows || self.home(live).is_none())
    }

    /// Whether a chart showing `layout` shows it, the book holding `live`. A
    /// chart-kept mark always does; a store with no layout shows everything.
    #[must_use]
    pub fn shows_in(&self, layout: Option<LayoutId>, live: &[LayoutId]) -> bool {
        !self.all_timeframes()
            || self.in_all_windows(live)
            || layout.is_none()
            || self.layout == layout
    }

    /// The trader's pick of where it shows; a legacy unpinned mark is pinned now.
    pub fn set_scope(&mut self, scope: DrawingScope) {
        self.scope = scope;
        self.legacy_unpinned = false;
    }

    /// The "Show on all timeframes" switch, as a pick of [`Self::set_scope`].
    pub fn set_all_timeframes(&mut self, on: bool) {
        self.set_scope(if on {
            DrawingScope::AllCharts
        } else {
            DrawingScope::ThisChart
        });
    }

    /// Whether the other panes of this tab paint it this frame.
    #[must_use]
    pub fn shared(&self) -> bool {
        self.scope == DrawingScope::AllCharts && !self.hidden && self.shareable()
    }
}

impl Drawing<crate::DrawingTool> {
    /// Geometry families that the alert target contract can address.
    #[must_use]
    pub fn supports_alert_target(&self) -> bool {
        self.alert_target_kind().is_some()
    }

    /// The alert target family this drawing projects to, if any.
    #[must_use]
    pub fn alert_target_kind(&self) -> Option<quantick_alerts::TargetKind> {
        crate::alerts::target_kind(self.tool.id())
    }

    /// Whether the OHLC magnet moves this object's anchors at all.
    #[must_use]
    pub fn takes_magnet(&self) -> bool {
        self.tool.anchor_snap().takes_magnet()
    }

    /// This object's own magnet as its drags honour it, on any pane.
    #[must_use]
    pub fn own_magnet(&self) -> bool {
        self.magnet && self.takes_magnet()
    }
}

impl<T: PartialEq> PartialEq for Drawing<T> {
    fn eq(&self, other: &Self) -> bool {
        // `id` stays out: undo snapshots compare by edits alone. `name` is
        // content: a rename is an undo step.
        self.name == other.name
            && self.author == other.author
            && self.tool == other.tool
            && self.points == other.points
            && self.band == other.band
            && self.style == other.style
            && self.look == other.look
            && self.locked == other.locked
            && self.hidden == other.hidden
            && self.magnet == other.magnet
            && self.scope == other.scope
            && self.layout == other.layout
            && self.all_windows == other.all_windows
            && self.payload.eq_dyn(other.payload.as_ref())
    }
}

/// The look a freshly placed object opens with: saved default, else built-in.
#[derive(Debug)]
pub struct NewDrawing {
    pub style: DrawingStyle,
    pub payload: Box<dyn DrawingPayload>,
    /// `Theme` for the factory look; see [`Drawing::look`].
    pub look: quantick_appearance::Inheritance,
}

impl NewDrawing {
    /// A look the caller chose itself, which no ground change repaints.
    #[must_use]
    pub fn explicit(style: DrawingStyle, payload: Box<dyn DrawingPayload>) -> Self {
        Self {
            style,
            payload,
            look: quantick_appearance::Inheritance::Explicit,
        }
    }
}
