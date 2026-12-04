//! The implementation port a drawing tool plugs into, and the copyable
//! handle the rest of the app holds it by. The registry is [`crate::tools`].

use std::fmt;

use quantick_chart::style::PremultipliedRgba;

use crate::{
    AnchorSnap, AxisLevels, BodySnap, Constrain, DEFAULT_DRAWING_COLOR, DRAWING_TOOLS, DrawContext,
    DrawingBand, DrawingPayload, DrawingStyle, GlyphSize, Handles, IconDots, IconLetter,
    IconStrokes, MarkScene, NoPayload, Px, PxRect, SELECTED_ANCHOR_RADIUS_PX,
    SELECTED_ANCHOR_RING_WIDTH_PX, SELECTION_HALO_EXTRA_WIDTH_PX, Stroke, ToolFamily, ToolShortcut,
};
use quantick_appearance::Token;

type Drawing = crate::Drawing<DrawingTool>;

/// The implementation port every drawing plugs into. A tool paints only its
/// own geometry; the wrapper paints selection halo and handles. Capability
/// methods decide which inspector sections exist (absent, never disabled).
pub trait MarkTool: Sync {
    fn id(&self) -> &'static str;
    /// Human name shown in the inspector header and the object manager.
    fn name(&self) -> &'static str;
    fn settings_title(&self) -> &'static str;
    fn icon(&self) -> &'static str;
    /// Vector strokes painted in place of [`Self::icon`] when non-empty.
    fn icon_strokes(&self) -> IconStrokes {
        &[]
    }
    /// Anchor dots painted over [`Self::icon_strokes`]; ignored for a font glyph.
    fn icon_dots(&self) -> IconDots {
        &[]
    }
    /// A letter set into the vector icon; ignored for a font glyph.
    fn icon_letter(&self) -> Option<IconLetter> {
        None
    }
    fn hover_text(&self) -> &'static str;
    fn required_points(&self) -> usize;
    /// Whether an object of this tool may hold `count` anchors. A new
    /// object always completes at [`Self::required_points`]; a tool whose
    /// gesture changed answers `true` for the older count too, so what was
    /// saved or sent in that shape still loads and places unchanged.
    fn accepts_points(&self, count: usize) -> bool {
        count == self.required_points()
    }
    /// What the *next* click will do, with `placed` anchors already down; the
    /// draft prints it by the cursor.
    fn placement_hint(&self, _placed: usize) -> Option<&'static str> {
        None
    }
    /// Where the anchor still being shaped really lands, given the anchors
    /// down and the pointer (screen space, `constrain` held); default the
    /// pointer. Preview and commit both run through this, so a tool can refuse
    /// a degenerate shape. Called per frame while a draft is in flight.
    fn pending_anchor(&self, _placed: &[Px], cursor: Px, _constrain: Constrain) -> Px {
        cursor
    }
    fn shortcut(&self) -> Option<ToolShortcut> {
        None
    }
    fn anchor_snap(&self) -> AnchorSnap {
        AnchorSnap::Pointer
    }
    /// Whether every anchor's price is a level spanning the pointer's bar,
    /// so a body drag can land one on a print. Straight lines answer
    /// through [`DrawingTool::body_snap`] instead.
    fn levels_span_the_body(&self) -> bool {
        false
    }
    /// The words this object holds, when its content is words rather than
    /// geometry. Declaring it earns the on-chart editor: the tool is placed
    /// empty with the caret in it. Borrowed: read per frame while editing.
    fn inline_text<'a>(&self, _payload: &'a dyn DrawingPayload) -> Option<&'a str> {
        None
    }
    /// Write the words back. A tool that answers [`Self::inline_text`]
    /// answers both; the editor is the only caller.
    fn set_inline_text(&self, _payload: &mut dyn DrawingPayload, _text: String) {}
    /// Whether this tool's content is words, asked with no object in hand on
    /// the placement path. A test holds it consistent with [`Self::inline_text`].
    fn holds_text(&self) -> bool {
        false
    }
    /// Whether this tool is placed by a held drag instead of by N clicks. A
    /// freehand tool answers `0` from [`Self::required_points`]: the draft
    /// starts on the press, takes the path, and finishes on the release.
    fn freehand(&self) -> bool {
        false
    }
    /// See [`crate::ToolCatalog::remembers_last_style`].
    fn remembers_last_style(&self) -> bool {
        false
    }
    /// The rectangle this tool actually *paints*, given the box its anchors
    /// span and the pane it is drawn in. Default: the anchor box; a vertical
    /// line or a fixed-range profile paints far past its anchors. Anything
    /// that must keep clear of an object (inspector, context bar) asks this.
    fn painted_bounds(&self, anchors: PxRect, _chart: PxRect) -> PxRect {
        anchors
    }
    /// Painted bounds including tool-owned content, such as a note's words.
    fn content_bounds(
        &self,
        _payload: &dyn DrawingPayload,
        anchors: PxRect,
        chart: PxRect,
        _spacing: crate::TextSpacing,
    ) -> PxRect {
        self.painted_bounds(anchors, chart)
    }
    /// The colour a fresh object of this tool is born in, for tools whose
    /// colour is their meaning. `None` takes [`DEFAULT_DRAWING_COLOR`]; the
    /// trader's saved default still wins over this.
    fn default_color_token(&self) -> quantick_appearance::Token {
        quantick_appearance::Token::DrawingDefault
    }
    fn default_color(&self) -> Option<PremultipliedRgba> {
        None
    }
    /// The stroke width a fresh object is born with, for a tool that paints a
    /// derived series rather than a hairline annotation (§D2).
    fn default_width_px(&self) -> Option<f32> {
        None
    }
    fn default_fill_alpha(&self) -> Option<u8> {
        None
    }
    /// The chart's right-click menu entry that places this tool at the
    /// clicked bar, if the tool wants one.
    fn context_menu_label(&self) -> Option<&'static str> {
        None
    }
    /// Consecutive registry entries with the same family id share one rail slot.
    fn family(&self) -> Option<ToolFamily> {
        None
    }
    fn supports_fill(&self) -> bool {
        false
    }
    /// Whether this tool's anchors carry a meaningful *value*. A time-only
    /// tool is placed as [`DrawingBand::AllBands`], through every band (§D10).
    fn value_axis(&self) -> bool {
        true
    }
    /// Whether this tool's values are always candle prices: it lands on the
    /// price band whatever band it was started over.
    fn price_band_only(&self) -> bool {
        false
    }
    fn supports_stroke_width(&self) -> bool {
        true
    }
    /// The object's own glyph size, in screen px (it never scales with zoom),
    /// for a tool drawn as a glyph. `None` means the context bar offers
    /// stroke width in that slot instead.
    fn glyph_size(&self, _payload: &dyn DrawingPayload) -> Option<GlyphSize> {
        None
    }
    /// Write a glyph size back; required of a tool that answers
    /// [`Self::glyph_size`].
    fn set_glyph_size(&self, _payload: &mut dyn DrawingPayload, _px: f32) {}
    fn default_payload(&self) -> Box<dyn DrawingPayload> {
        Box::new(NoPayload)
    }
    /// Title of the tool-owned inspector tab, if the tool brings one.
    fn extra_tab(&self) -> Option<&'static str> {
        None
    }
    fn paint(
        &self,
        painter: &mut MarkScene,
        chart_rect: PxRect,
        style: DrawingStyle,
        points: &[Px],
        ctxt: &DrawContext<'_>,
    );
    /// The part of this object that belongs *under* the candles (a volume
    /// profile's histogram). Called before the candles on the same geometry
    /// as `paint`, with no selection halo and no handles.
    fn paint_under(
        &self,
        _painter: &mut MarkScene,
        _chart_rect: PxRect,
        _style: DrawingStyle,
        _points: &[Px],
        _ctxt: &DrawContext<'_>,
    ) {
    }
    /// The levels this object names, as screen `y` (the axis reads the price
    /// back off its own scale), for the price axis to tag. Default empty.
    /// `chart_rect` is the rect [`MarkTool::paint`] gets: a tool must not
    /// declare a level it is not drawing.
    fn axis_levels(&self, _chart_rect: PxRect, _points: &[Px]) -> AxisLevels {
        AxisLevels::new()
    }
    fn hit_test(
        &self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        radius_px: f32,
        ctxt: &DrawContext<'_>,
    ) -> bool;
    /// Where the trader grabs this object, in screen space. `None` means the
    /// raw anchors. A tool overrides this when its anchors are not where the
    /// gesture belongs (a channel's handle sits at the centre of each rail).
    fn handles(
        &self,
        _chart_rect: PxRect,
        _points: &[Px],
        _ctxt: &DrawContext<'_>,
    ) -> Option<Handles> {
        None
    }
    /// Where a selected object paints its rings when they are not its grab
    /// points. `None` rings the handles.
    fn selection_marks(&self, _points: &[Px]) -> Option<Handles> {
        None
    }
    /// Whether grab point `handle` paints as a square: a handle that resizes
    /// a box's side rather than moving a point. Circles otherwise.
    fn square_handle(&self, _handle: usize) -> bool {
        false
    }
    /// Handle target radius, or no target when the affordance is unavailable.
    fn handle_hit_radius(&self, radius_px: f32, _ctxt: &DrawContext<'_>) -> Option<f32> {
        Some(radius_px)
    }
    /// Apply a drag of handle `handle` to screen position `to`, answering the
    /// object's new screen anchors (a handle may move several). `None` means
    /// the host's plain anchor move. A tool that overrides
    /// [`MarkTool::handles`] must override this too.
    fn drag_handle(
        &self,
        _chart_rect: PxRect,
        _points: &[Px],
        _handle: usize,
        _to: Px,
        _ctxt: &DrawContext<'_>,
        _constrain: Constrain,
    ) -> Option<Handles> {
        None
    }
    /// Apply a drag of handle `handle` to `to` as a new payload rather than
    /// new anchors: a handle that sets an extent no anchor holds, like a Fib
    /// projection's reach. `None` (the default) leaves the drag to
    /// [`MarkTool::drag_handle`].
    fn drag_payload_handle(
        &self,
        _chart_rect: PxRect,
        _points: &[Px],
        _handle: usize,
        _to: Px,
        _ctxt: &DrawContext<'_>,
    ) -> Option<Box<dyn DrawingPayload>> {
        None
    }
    /// The payload after anchors move from `before` to `after`, whatever
    /// moved them. `None` (the default) keeps the payload as it is.
    fn reanchored_payload(
        &self,
        _payload: &dyn DrawingPayload,
        _before: &[crate::ChartPoint],
        _after: &[crate::ChartPoint],
    ) -> Option<Box<dyn DrawingPayload>> {
        None
    }
    /// Why these anchors make no object of this tool, for a placement that
    /// arrives whole (a named call, a quick-range action) to refuse before
    /// anything is placed. `None` (the default) places them.
    fn placement_refusal(&self, _anchors: &[crate::ChartPoint]) -> Option<&'static str> {
        None
    }
    /// The hint a grab on handle `handle` announces when it is narrower than
    /// a free reshape. `None` (the default) is the plain resize cursor.
    fn handle_hint(&self, _handle: usize) -> Option<PointerHint> {
        None
    }
    /// What the pointer resting at `position` on this object would do there.
    /// `None` (the default) leaves the object's own cursor. The host asks only
    /// the selected object and the topmost one under the pointer.
    fn pointer_hint(
        &self,
        _chart_rect: PxRect,
        _points: &[Px],
        _position: Px,
        _ctxt: &DrawContext<'_>,
    ) -> Option<PointerHint> {
        None
    }
    /// Apply one click (a press and release without a drag) at `position`
    /// to the object's payload. Answers whether anything changed; the host
    /// folds the change into the open gesture, so it is one undo step.
    fn click(
        &self,
        _chart_rect: PxRect,
        _points: &[Px],
        _position: Px,
        _payload: &mut dyn DrawingPayload,
    ) -> bool {
        false
    }
    /// As `click`, for a double click.
    fn double_click(
        &self,
        _chart_rect: PxRect,
        _points: &[Px],
        _position: Px,
        _payload: &mut dyn DrawingPayload,
    ) -> bool {
        false
    }
    #[cfg(test)]
    fn test_geometry(&self) -> (Vec<Px>, Px);
}

/// A tool's answer to "what would the pointer do here", shown as the hover
/// cursor in place of the object's move cursor; each hint its own cursor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PointerHint {
    /// One click runs this side out to the chart edge.
    ExtendSide,
    /// A press grabs `handle`, this side line, and its drag moves the side
    /// sideways and nothing else. The index follows the point handles;
    /// [`MarkTool::drag_handle`] owns the drag.
    ResizeSide { handle: usize },
    /// A press grabs `handle`, this level line, and its drag moves the level
    /// up or down and nothing else; otherwise as [`Self::ResizeSide`].
    ResizeLevel { handle: usize },
}

/// A cheap, copyable reference to one registered implementation.
#[derive(Clone, Copy)]
pub struct DrawingTool(pub(crate) &'static dyn MarkTool);

impl DrawingTool {
    #[must_use]
    pub fn id(self) -> &'static str {
        self.0.id()
    }

    /// How a body drag of this object meets the magnet — see [`BodySnap`].
    #[must_use]
    pub fn body_snap(self) -> BodySnap {
        let lines = crate::tools::LINES_FAMILY.id;
        if self.required_points() == 2 && self.family().is_some_and(|family| family.id == lines) {
            BodySnap::Line
        } else if self.0.levels_span_the_body() {
            BodySnap::Levels
        } else {
            BodySnap::Free
        }
    }

    /// Look up a registered tool by its stable id. `None` for an id no
    /// registered tool carries (a stale file survives a removed tool).
    #[must_use]
    pub fn by_id(id: &str) -> Option<Self> {
        DRAWING_TOOLS.into_iter().find(|tool| tool.id() == id)
    }

    #[must_use]
    pub fn icon_strokes(self) -> IconStrokes {
        self.0.icon_strokes()
    }

    #[must_use]
    pub fn icon_dots(self) -> IconDots {
        self.0.icon_dots()
    }

    #[must_use]
    pub fn icon_letter(self) -> Option<IconLetter> {
        self.0.icon_letter()
    }

    #[must_use]
    pub fn name(self) -> &'static str {
        self.0.name()
    }

    #[must_use]
    pub fn settings_title(self) -> &'static str {
        self.0.settings_title()
    }

    #[must_use]
    pub fn supports_fill(self) -> bool {
        self.0.supports_fill()
    }

    #[must_use]
    pub fn supports_stroke_width(self) -> bool {
        self.0.supports_stroke_width()
    }

    #[must_use]
    pub fn anchor_snap(self) -> AnchorSnap {
        match self.0.anchor_snap() {
            AnchorSnap::Pointer if self.body_snap() == BodySnap::Levels => {
                AnchorSnap::VisibleLevels
            }
            snap => snap,
        }
    }

    #[must_use]
    pub fn freehand(self) -> bool {
        self.0.freehand()
    }

    #[must_use]
    pub fn painted_bounds(self, anchors: PxRect, chart: PxRect) -> PxRect {
        self.0.painted_bounds(anchors, chart)
    }
    pub fn content_bounds(
        self,
        payload: &dyn DrawingPayload,
        anchors: PxRect,
        chart: PxRect,
        spacing: crate::TextSpacing,
    ) -> PxRect {
        self.0.content_bounds(payload, anchors, chart, spacing)
    }

    #[must_use]
    pub fn axis_levels(self, chart_rect: PxRect, points: &[Px]) -> AxisLevels {
        self.0.axis_levels(chart_rect, points)
    }

    #[must_use]
    pub fn inline_text(self, payload: &dyn DrawingPayload) -> Option<&str> {
        self.0.inline_text(payload)
    }

    pub fn set_inline_text(self, payload: &mut dyn DrawingPayload, text: String) {
        self.0.set_inline_text(payload, text);
    }

    #[must_use]
    pub fn holds_text(self) -> bool {
        self.0.holds_text()
    }

    /// The stock look of a fresh object of this tool, before the trader's
    /// own saved default is consulted.
    #[must_use]
    pub fn default_style(self) -> DrawingStyle {
        let stock = DrawingStyle::default();
        DrawingStyle {
            color: self.0.default_color().unwrap_or(DEFAULT_DRAWING_COLOR),
            width_px: self.0.default_width_px().unwrap_or(stock.width_px),
            fill_alpha: self.0.default_fill_alpha().unwrap_or(stock.fill_alpha),
        }
    }

    #[must_use]
    pub fn context_menu_label(self) -> Option<&'static str> {
        self.0.context_menu_label()
    }

    #[must_use]
    pub fn glyph_size(self, drawing: &Drawing) -> Option<GlyphSize> {
        self.0.glyph_size(drawing.payload.as_ref())
    }

    pub fn set_glyph_size(self, drawing: &mut Drawing, px: f32) {
        self.0.set_glyph_size(drawing.payload.as_mut(), px);
    }

    #[must_use]
    pub fn value_axis(self) -> bool {
        self.0.value_axis()
    }

    /// The band a fresh object of this tool is placed on when the pointer is
    /// over `band`: the price band for a price-only tool, every band for a
    /// time-only tool, `band` otherwise.
    #[must_use]
    pub fn band_for(self, band: &DrawingBand) -> DrawingBand {
        if self.0.price_band_only() {
            DrawingBand::Price
        } else if self.value_axis() {
            band.clone()
        } else {
            DrawingBand::AllBands
        }
    }

    /// Whether a mark of this tool can keep its values on `band`: the one
    /// rule every placement path shares. A time-only tool holds every band.
    #[must_use]
    pub fn holds_band(self, band: &DrawingBand) -> bool {
        !self.value_axis() || self.band_for(band) == *band
    }

    #[must_use]
    pub fn default_payload(self) -> Box<dyn DrawingPayload> {
        self.0.default_payload()
    }

    #[must_use]
    pub fn shortcut(self) -> Option<ToolShortcut> {
        self.0.shortcut()
    }

    #[must_use]
    pub fn family(self) -> Option<ToolFamily> {
        self.0.family()
    }

    #[must_use]
    pub fn extra_tab(self) -> Option<&'static str> {
        self.0.extra_tab()
    }

    #[must_use]
    pub fn icon(self) -> &'static str {
        self.0.icon()
    }

    #[must_use]
    pub fn hover_text(self) -> &'static str {
        self.0.hover_text()
    }

    #[must_use]
    pub fn required_points(self) -> usize {
        self.0.required_points()
    }

    #[must_use]
    pub fn accepts_points(self, count: usize) -> bool {
        self.0.accepts_points(count)
    }

    #[must_use]
    pub fn placement_hint(self, placed: usize) -> Option<&'static str> {
        self.0.placement_hint(placed)
    }

    #[must_use]
    pub fn pending_anchor(self, placed: &[Px], cursor: Px, constrain: Constrain) -> Px {
        self.0.pending_anchor(placed, cursor, constrain)
    }

    /// The style an object is painted in on `surface`: its own, made legible
    /// there by [`quantick_appearance::ResolvedTheme::legible_drawing_as`].
    /// The saved style is untouched.
    #[must_use]
    pub fn painted_style(
        self,
        style: DrawingStyle,
        surface: &quantick_appearance::ResolvedTheme,
    ) -> DrawingStyle {
        let role = self.0.default_color_token();
        DrawingStyle {
            color: surface.legible_drawing_as(style.color, role),
            ..style
        }
    }

    pub fn paint_under(
        self,
        painter: &mut MarkScene,
        chart_rect: PxRect,
        style: DrawingStyle,
        points: &[Px],
        ctxt: &DrawContext<'_>,
    ) {
        let style = self.painted_style(style, ctxt.appearance);
        self.0.paint_under(painter, chart_rect, style, points, ctxt);
    }

    /// Paint the object. Selection adds a halo *under* the geometry and, when
    /// `show_handles` (not locked), anchor handles on top.
    pub fn paint(
        self,
        painter: &mut MarkScene,
        chart_rect: PxRect,
        style: DrawingStyle,
        points: &[Px],
        ctxt: &DrawContext<'_>,
        show_handles: bool,
    ) {
        let style = self.painted_style(style, ctxt.appearance);
        if ctxt.selected {
            let halo_style = DrawingStyle {
                color: ctxt.appearance.color(Token::DrawingSelectionHalo),
                width_px: style.width_px + SELECTION_HALO_EXTRA_WIDTH_PX,
                fill_alpha: 0,
            };
            let halo_ctxt = DrawContext {
                halo: true,
                content_editing: false,
                ..*ctxt
            };
            self.0
                .paint(painter, chart_rect, halo_style, points, &halo_ctxt);
        }
        self.0.paint(painter, chart_rect, style, points, ctxt);
        if ctxt.selected && show_handles {
            let ring = Stroke::new(
                SELECTED_ANCHOR_RING_WIDTH_PX,
                ctxt.appearance.color(Token::Accent),
            );
            let fill = ctxt.appearance.color(Token::Canvas);
            let side = Px::splat(2.0 * SELECTED_ANCHOR_RADIUS_PX);
            let rings = (self.0.selection_marks(points))
                .unwrap_or_else(|| self.handles(chart_rect, points, ctxt));
            for (handle, point) in rings.into_iter().enumerate() {
                if self.0.square_handle(handle) {
                    let square = PxRect::from_center_size(point, side);
                    painter.rect_filled(square, 0.0, fill);
                    painter.rect_stroke(square, 0.0, ring);
                } else {
                    painter.circle_filled(point, SELECTED_ANCHOR_RADIUS_PX, fill);
                    painter.circle_stroke(point, SELECTED_ANCHOR_RADIUS_PX, ring);
                }
            }
        }
    }

    /// The grab points of this object: the tool's own, else the raw anchors.
    /// Paint, hit-test and drag all ask here.
    #[must_use]
    pub fn handles(self, chart_rect: PxRect, points: &[Px], ctxt: &DrawContext<'_>) -> Handles {
        self.0
            .handles(chart_rect, points, ctxt)
            .unwrap_or_else(|| points.iter().copied().collect())
    }

    /// Resolve the nearest eligible handle using the tool's target policy.
    #[must_use]
    pub fn hit_handle(
        self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        radius_px: f32,
        ctxt: &DrawContext<'_>,
    ) -> Option<usize> {
        let radius = self.0.handle_hit_radius(radius_px, ctxt)?;
        let handles = self.0.handles(chart_rect, points, ctxt);
        handles
            .as_deref()
            .unwrap_or(points)
            .iter()
            .enumerate()
            .map(|(index, point)| (index, point.distance_sq(position)))
            .filter(|(_, distance)| *distance <= radius * radius)
            .min_by(|left, right| left.1.total_cmp(&right.1))
            .map(|(index, _)| index)
    }

    #[must_use]
    pub fn handle_hint(self, handle: usize) -> Option<PointerHint> {
        self.0.handle_hint(handle)
    }

    /// A mirror can resize only raw anchors, using the same policy as its owner.
    #[must_use]
    pub fn hit_shared_handle(
        self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        radius_px: f32,
        ctxt: &DrawContext<'_>,
    ) -> Option<usize> {
        if !self.handles_are_anchors(chart_rect, points, ctxt) {
            return None;
        }
        self.hit_handle(chart_rect, points, position, radius_px, ctxt)
    }

    /// Whether this tool's handles *are* its anchors. A host that can only
    /// express "move anchor N" (the cross-pane shared edit) asks this first.
    #[must_use]
    pub fn handles_are_anchors(
        self,
        chart_rect: PxRect,
        points: &[Px],
        ctxt: &DrawContext<'_>,
    ) -> bool {
        self.0.handles(chart_rect, points, ctxt).is_none()
    }

    #[must_use]
    pub fn drag_handle(
        self,
        chart_rect: PxRect,
        points: &[Px],
        handle: usize,
        to: Px,
        ctxt: &DrawContext<'_>,
        constrain: Constrain,
    ) -> Option<Handles> {
        self.0
            .drag_handle(chart_rect, points, handle, to, ctxt, constrain)
    }

    #[must_use]
    pub fn drag_payload_handle(
        self,
        chart_rect: PxRect,
        points: &[Px],
        handle: usize,
        to: Px,
        ctxt: &DrawContext<'_>,
    ) -> Option<Box<dyn DrawingPayload>> {
        self.0
            .drag_payload_handle(chart_rect, points, handle, to, ctxt)
    }

    #[must_use]
    pub fn placement_refusal(self, anchors: &[crate::ChartPoint]) -> Option<&'static str> {
        self.0.placement_refusal(anchors)
    }

    #[must_use]
    pub fn hit_test(
        self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        radius_px: f32,
        ctxt: &DrawContext<'_>,
    ) -> bool {
        self.hit_handle(chart_rect, points, position, radius_px, ctxt)
            .is_some()
            || self
                .0
                .hit_test(chart_rect, points, position, radius_px, ctxt)
    }

    #[must_use]
    pub fn pointer_hint(
        self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        ctxt: &DrawContext<'_>,
    ) -> Option<PointerHint> {
        self.0.pointer_hint(chart_rect, points, position, ctxt)
    }

    pub fn click(
        self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        payload: &mut dyn DrawingPayload,
    ) -> bool {
        self.0.click(chart_rect, points, position, payload)
    }

    pub fn double_click(
        self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        payload: &mut dyn DrawingPayload,
    ) -> bool {
        self.0.double_click(chart_rect, points, position, payload)
    }

    #[cfg(test)]
    pub(crate) fn test_geometry(self) -> (Vec<Px>, Px) {
        self.0.test_geometry()
    }
}

#[cfg(test)]
#[path = "tool_surface_tests.rs"]
mod surface_tests;

impl PartialEq for DrawingTool {
    fn eq(&self, other: &Self) -> bool {
        self.id() == other.id()
    }
}

impl Eq for DrawingTool {}

impl fmt::Debug for DrawingTool {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_tuple("DrawingTool")
            .field(&self.id())
            .finish()
    }
}

impl crate::ToolCatalog for DrawingTool {
    fn id(self) -> &'static str {
        Self::id(self)
    }
    fn name(self) -> &'static str {
        Self::name(self)
    }
    fn required_points(self) -> usize {
        Self::required_points(self)
    }
    fn default_payload(self) -> Box<dyn DrawingPayload> {
        Self::default_payload(self)
    }
    fn default_style(self) -> DrawingStyle {
        Self::default_style(self)
    }
    fn themed_style(self, theme: Option<&quantick_appearance::ResolvedTheme>) -> DrawingStyle {
        let mut style = self.default_style();
        if let Some(theme) = theme {
            style.color = theme.color(self.0.default_color_token());
        }
        style
    }
    fn remembers_last_style(self) -> bool {
        self.0.remembers_last_style()
    }
    fn band_for(self, band: &DrawingBand) -> DrawingBand {
        Self::band_for(self, band)
    }
    fn reanchored_payload(
        self,
        payload: &dyn DrawingPayload,
        before: &[crate::ChartPoint],
        after: &[crate::ChartPoint],
    ) -> Option<Box<dyn DrawingPayload>> {
        self.0.reanchored_payload(payload, before, after)
    }
}
