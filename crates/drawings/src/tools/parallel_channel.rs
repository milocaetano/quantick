//! The rising / falling channel: three anchors, the trend line then the width, with an
//! optional middle line (`docs/ux/drawing-tools-2026-08.md` §D4) and rails that can be
//! projected past the swing that defined them.

use crate::{MarkScene, MarkShape, Px, PxRect, Stroke};
#[cfg(test)]
use crate::pos2;
use std::any::Any;

use crate::icons;

use super::line_core::{Extend, line_ends};
use super::{DrawContext, DrawingPayload, DrawingStyle, MarkTool, Handles, Constrain, ToolShortcut, dashed_segment_within, distance_to_segment, drawing_fill, drawing_stroke, level_with, off_line_by, unit_normal};

pub(super) static TOOL: ParallelChannel = ParallelChannel;

pub(super) struct ParallelChannel;

/// Dash geometry of the middle line: dashed enough that it never reads as a rail.
const MIDLINE_DASH_PX: f32 = 5.0;
const MIDLINE_GAP_PX: f32 = 4.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChannelPayload {
    /// The middle line. Default **on**: it is what a channel is drawn for.
    pub midline: bool,
    pub extend_left: bool,
    pub extend_right: bool,
}

impl Default for ChannelPayload {
    fn default() -> Self {
        Self {
            midline: true,
            extend_left: false,
            extend_right: false,
        }
    }
}

impl ChannelPayload {
    fn extend(self) -> Option<Extend> {
        match (self.extend_left, self.extend_right) {
            (false, false) => None,
            (false, true) => Some(Extend::Forward),
            (true, false) => Some(Extend::Backward),
            (true, true) => Some(Extend::Both),
        }
    }
}

impl DrawingPayload for ChannelPayload {
    fn clone_box(&self) -> Box<dyn DrawingPayload> {
        Box::new(*self)
    }
    fn eq_dyn(&self, other: &dyn DrawingPayload) -> bool {
        other
            .as_any()
            .downcast_ref::<Self>()
            .is_some_and(|other| other == self)
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn as_any_mut(&mut self) -> &mut dyn Any {
        self
    }
    fn export_preset(&self) -> Option<toml::Value> {
        let mut table = toml::value::Table::new();
        table.insert("midline".to_owned(), toml::Value::Boolean(self.midline));
        table.insert(
            "extend_left".to_owned(),
            toml::Value::Boolean(self.extend_left),
        );
        table.insert(
            "extend_right".to_owned(),
            toml::Value::Boolean(self.extend_right),
        );
        Some(toml::Value::Table(table))
    }
    /// A preset applies the flags it names and leaves the rest alone, so an older preset
    /// does not silently reset a newer flag.
    fn import_preset(&mut self, value: &toml::Value) -> bool {
        let Some(table) = value.as_table() else {
            return false;
        };
        let flag = |key: &str| table.get(key).and_then(toml::Value::as_bool);
        let mut applied = false;
        for (found, target) in [
            (flag("midline"), &mut self.midline),
            (flag("extend_left"), &mut self.extend_left),
            (flag("extend_right"), &mut self.extend_right),
        ] {
            if let Some(found) = found {
                *target = found;
                applied = true;
            }
        }
        applied
    }
}

fn payload_of(ctxt: &DrawContext<'_>) -> ChannelPayload {
    ctxt.payload
        .as_any()
        .downcast_ref::<ChannelPayload>()
        .copied()
        .unwrap_or_default()
}

/// The part of `span` that crosses the baseline. Width is measured across the channel only,
/// so sliding a handle *along* the rails leaves the width unchanged.
fn across_baseline(baseline: Px, span: Px) -> Px {
    let baseline_length_sq = baseline.length_sq();
    if baseline_length_sq <= f32::EPSILON {
        return span;
    }
    span - baseline * (span.dot(baseline) / baseline_length_sq)
}

fn channel_offset(points: &[Px]) -> Px {
    across_baseline(points[1] - points[0], points[2] - points[0])
}

/// The trader's grab points, in the order [`ParallelChannel::drag_handle`] reads them: a
/// corner at each end of each rail, then the centre of each rail. Corners on both rails so
/// the rail the trader is reading is the one they can grab. Every handle sits on the
/// *anchored* span, never on the extended rails.
const HANDLE_NEAR_START: usize = 0;
const HANDLE_NEAR_END: usize = 1;
const HANDLE_NEAR_CENTRE: usize = 2;
const HANDLE_FAR_CENTRE: usize = 3;
const HANDLE_FAR_START: usize = 4;
const HANDLE_FAR_END: usize = 5;

fn channel_handles(points: &[Px]) -> Option<Handles> {
    if points.len() < 3 {
        return None;
    }
    let offset = channel_offset(points);
    let centre = points[0] + (points[1] - points[0]) / 2.0;
    Some(Handles::from_slice(&[
        points[0],
        points[1],
        centre,
        centre + offset,
        points[0] + offset,
        points[1] + offset,
    ]))
}

/// How far the far rail sits from the trend line, signed so the side the corridor opens
/// on survives every gesture.
fn signed_width(points: &[Px]) -> f32 {
    channel_offset(points).dot(unit_normal(points[1] - points[0]))
}

/// The thinnest corridor a channel may be **born** with, in pixels: when the trend line is
/// fixed the pointer still stands on it, implying a zero width that reads as one line.
/// This floors the shaping phase only; an existing channel can be dragged thinner.
const MIN_BORN_WIDTH_PX: f32 = 12.0;

/// Rebuild the channel from a rail running `start` to `end`, keeping the width: the held
/// corner moves, the opposite corner of that rail stays, and the other rail follows at
/// the same perpendicular distance. A corner never widens; a rail handle never tilts.
fn rebuild_from_rail(
    start: Px,
    end: Px,
    width: f32,
    previous_width_anchor: Px,
    rail_is_far: bool,
) -> Handles {
    let direction = end - start;
    let offset = unit_normal(direction) * width;
    let (near_start, far_point) = if rail_is_far {
        (start - offset, start)
    } else {
        (start, start + offset)
    };
    let near_end = near_start + direction;
    Handles::from_slice(&[
        near_start,
        near_end,
        width_anchor_on(far_point, direction, previous_width_anchor),
    ])
}

/// Where the anchors land after dragging one handle to `to`.
///
/// A **corner** re-angles the channel around the opposite corner of its own rail and keeps
/// the width. A **rail centre** changes the width from that edge alone and keeps the
/// angle: the far rail's centre moves the far rail; the near rail's moves the trend line
/// and holds the far rail. Only the component across the trend line counts for width.
fn channel_drag(
    points: &[Px],
    handle: usize,
    to: Px,
    constrain: Constrain,
) -> Option<Handles> {
    if points.len() < 3 {
        return None;
    }
    // Shift on a corner levels it with the other end of its own rail, which levels the
    // whole channel. Rail-centre handles are exempt: width is measured across the trend
    // line, so there is no angle to hold.
    let to = match (constrain, handle) {
        (Constrain::Level, HANDLE_NEAR_START) => level_with(points[1], to),
        (Constrain::Level, HANDLE_NEAR_END) => level_with(points[0], to),
        (Constrain::Level, HANDLE_FAR_START) => {
            level_with(points[1] + channel_offset(points), to)
        }
        (Constrain::Level, HANDLE_FAR_END) => level_with(points[0] + channel_offset(points), to),
        _ => to,
    };
    let baseline = points[1] - points[0];
    let centre = points[0] + baseline / 2.0;
    let width = signed_width(points);
    let previous = points[2];
    Some(match handle {
        HANDLE_NEAR_START => rebuild_from_rail(to, points[1], width, previous, false),
        HANDLE_NEAR_END => rebuild_from_rail(points[0], to, width, previous, false),
        HANDLE_FAR_START => {
            rebuild_from_rail(to, points[1] + channel_offset(points), width, previous, true)
        }
        HANDLE_FAR_END => {
            rebuild_from_rail(points[0] + channel_offset(points), to, width, previous, true)
        }
        HANDLE_NEAR_CENTRE => {
            // The far rail is pinned; the trend line slides across to it.
            let far = points[0] + channel_offset(points);
            let shift = across_baseline(baseline, to - centre);
            Handles::from_slice(&[
                points[0] + shift,
                points[1] + shift,
                width_anchor_on(far, baseline, previous),
            ])
        }
        HANDLE_FAR_CENTRE => {
            let far = points[0] + across_baseline(baseline, to - centre);
            Handles::from_slice(&[
                points[0],
                points[1],
                width_anchor_on(far, baseline, previous),
            ])
        }
        _ => return None,
    })
}

/// Where to park the width anchor on a rail through `on_rail`. Any point of the rail is the
/// same channel, so keep the anchor's original bar: the Coordinates tab shows it, and a
/// width drag must not look like a sideways move.
fn width_anchor_on(on_rail: Px, baseline: Px, previous: Px) -> Px {
    if baseline.x.abs() <= f32::EPSILON {
        return on_rail;
    }
    on_rail + baseline * ((previous.x - on_rail.x) / baseline.x)
}

/// Everything a channel is made of; paint and hit-test share it so they cannot disagree.
///
/// **Open at both ends:** a closed parallelogram reads as a rectangle. The selection
/// handles show where it was anchored.
struct Channel {
    near: (Px, Px),
    far: (Px, Px),
    midline: Option<(Px, Px)>,
}

impl Channel {
    fn new(chart_rect: PxRect, points: &[Px], payload: ChannelPayload) -> Option<Self> {
        if points.len() < 3 {
            return None;
        }
        let offset = channel_offset(points);
        let (start, end) = baseline(chart_rect, points, payload.extend());
        let half = offset / 2.0;
        Some(Self {
            near: (start, end),
            far: (start + offset, end + offset),
            midline: payload.midline.then_some((start + half, end + half)),
        })
    }

    /// Every stroke, for hit-testing. The interior is not one: a channel is grabbed by its
    /// lines, like a trend line.
    fn segments(&self) -> impl Iterator<Item = (Px, Px)> + '_ {
        [self.near, self.far].into_iter().chain(self.midline)
    }
}

/// The baseline after extension. Rails are parallel, so extending this one and adding the
/// offset extends all three.
fn baseline(
    chart_rect: PxRect,
    points: &[Px],
    extend: Option<Extend>,
) -> (Px, Px) {
    match extend {
        None => (points[0], points[1]),
        Some(extend) => {
            line_ends(chart_rect, points, extend).unwrap_or((points[0], points[1]))
        }
    }
}

impl MarkTool for ParallelChannel {
    fn id(&self) -> &'static str {
        "parallel-channel"
    }
    fn name(&self) -> &'static str {
        "Parallel channel"
    }
    fn settings_title(&self) -> &'static str {
        "Parallel channel settings"
    }
    fn icon(&self) -> &'static str {
        icons::PARALLELOGRAM
    }
    /// Two slanted parallels: the `PARALLELOGRAM` glyph read as a filled shape tool.
    fn icon_strokes(&self) -> super::IconStrokes {
        &[
            &[(0.08, 0.70), (0.76, 0.12)],
            &[(0.24, 0.88), (0.92, 0.30)],
        ]
    }
    fn hover_text(&self) -> &'static str {
        "Rising / falling channel - drag the trend line, then set the width (C)"
    }
    fn required_points(&self) -> usize {
        3
    }
    fn placement_hint(&self, placed: usize) -> Option<&'static str> {
        match placed {
            // The modifier is advertised on the step it applies to.
            1 => Some("Drag out the trend line - hold Shift to keep it level"),
            2 => Some("Move to set the width, click to place"),
            _ => None,
        }
    }
    /// The **second** anchor closes the trend line; Shift lays it level with the first, which
    /// levels the whole corridor. The **third** sets the width, where the constraint has
    /// nothing to hold and the floor applies (see [`MIN_BORN_WIDTH_PX`]). With no anchor down
    /// the pointer stands.
    fn pending_anchor(
        &self,
        placed: &[Px],
        cursor: Px,
        constrain: Constrain,
    ) -> Px {
        match (placed, constrain) {
            ([start], Constrain::Level) => level_with(*start, cursor),
            ([start, end], _) => off_line_by(*start, *end, cursor, MIN_BORN_WIDTH_PX),
            _ => cursor,
        }
    }
    fn shortcut(&self) -> Option<ToolShortcut> {
        Some(ToolShortcut {
            key: 'C',
            shift: false,
        })
    }
    fn supports_fill(&self) -> bool {
        true
    }
    fn default_payload(&self) -> Box<dyn DrawingPayload> {
        Box::new(ChannelPayload::default())
    }
    fn extra_tab(&self) -> Option<&'static str> {
        Some("Channel")
    }
    fn paint(
        &self,
        painter: &mut MarkScene,
        chart_rect: PxRect,
        style: DrawingStyle,
        points: &[Px],
        ctxt: &DrawContext<'_>,
    ) {
        let stroke = drawing_stroke(style);
        if points.len() == 2 {
            painter.line_segment([points[0], points[1]], stroke);
            return;
        }
        if points.len() != 3 {
            return;
        }
        let Some(channel) = Channel::new(chart_rect, points, payload_of(ctxt)) else {
            return;
        };

        if style.fill_alpha > 0 {
            painter.add(MarkShape::convex_polygon(
                vec![
                    channel.near.0,
                    channel.near.1,
                    channel.far.1,
                    channel.far.0,
                ],
                drawing_fill(style),
                Stroke::NONE,
            ));
        }
        painter.line_segment([channel.near.0, channel.near.1], stroke);
        painter.line_segment([channel.far.0, channel.far.1], stroke);

        // The halo is a widened copy of the stroke and a widened dash smears, so the
        // midline is geometry-only.
        if let Some((from, to)) = channel.midline.filter(|_| !ctxt.halo) {
            dashed_segment_within(
                painter,
                chart_rect,
                from,
                to,
                stroke,
                MIDLINE_DASH_PX,
                MIDLINE_GAP_PX,
            );
        }
    }
    fn hit_test(
        &self,
        chart_rect: PxRect,
        points: &[Px],
        position: Px,
        radius_px: f32,
        ctxt: &DrawContext<'_>,
    ) -> bool {
        Channel::new(chart_rect, points, payload_of(ctxt)).is_some_and(|channel| {
            channel
                .segments()
                .any(|(start, end)| distance_to_segment(position, start, end) <= radius_px)
        })
    }

    fn handles(
        &self,
        _chart_rect: PxRect,
        points: &[Px],
        _ctxt: &DrawContext<'_>,
    ) -> Option<Handles> {
        channel_handles(points)
    }

    fn drag_handle(
        &self,
        _chart_rect: PxRect,
        points: &[Px],
        handle: usize,
        to: Px,
        _ctxt: &DrawContext<'_>,
        constrain: Constrain,
    ) -> Option<Handles> {
        channel_drag(points, handle, to, constrain)
    }

    #[cfg(test)]
    fn test_geometry(&self) -> (Vec<Px>, Px) {
        (
            vec![
                pos2(100.0, 100.0),
                pos2(200.0, 120.0),
                pos2(100.0, 160.0),
            ],
            pos2(150.0, 170.0),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_prelude::*;

    /// An unconstrained handle drag — what every gesture test that is not
    /// about Shift is asking for.
    fn drag(points: &[Px], handle: usize, to: Px) -> Option<Handles> {
        channel_drag(points, handle, to, Constrain::Free)
    }

    /// Six grab points: a corner at each end of each rail, plus the centre of
    /// each rail. Corners angle, centres widen.
    #[test]
    fn a_channel_is_grabbed_by_four_corners_and_the_centre_of_each_rail() {
        let points = [
            pos2(100.0, 100.0),
            pos2(300.0, 100.0),
            pos2(180.0, 160.0),
        ];
        let handles = channel_handles(&points).expect("three anchors");
        assert_eq!(handles.len(), 6);
        assert_eq!(handles[HANDLE_NEAR_START], points[0]);
        assert_eq!(handles[HANDLE_NEAR_END], points[1]);
        assert_eq!(handles[HANDLE_NEAR_CENTRE], pos2(200.0, 100.0));
        assert_eq!(handles[HANDLE_FAR_CENTRE], pos2(200.0, 160.0));
        assert_eq!(handles[HANDLE_FAR_START], pos2(100.0, 160.0));
        assert_eq!(handles[HANDLE_FAR_END], pos2(300.0, 160.0));
        assert!(
            !handles.contains(&points[2]),
            "the raw width anchor is not a grab point — that corner dot is what this replaces"
        );
    }

    /// The session's request, and the reason it is on by default: the middle
    /// line is what the channel is drawn for.
    #[test]
    fn a_fresh_channel_has_its_middle_line() {
        let fresh = ChannelPayload::default();
        assert!(fresh.midline);
        assert!(!fresh.extend_left);
        assert!(!fresh.extend_right);
    }

    #[test]
    fn the_extension_flags_map_to_one_line_rule() {
        assert_eq!(ChannelPayload::default().extend(), None);
        assert_eq!(
            ChannelPayload {
                extend_right: true,
                ..ChannelPayload::default()
            }
            .extend(),
            Some(Extend::Forward)
        );
        assert_eq!(
            ChannelPayload {
                extend_left: true,
                ..ChannelPayload::default()
            }
            .extend(),
            Some(Extend::Backward)
        );
        assert_eq!(
            ChannelPayload {
                extend_left: true,
                extend_right: true,
                ..ChannelPayload::default()
            }
            .extend(),
            Some(Extend::Both)
        );
    }

    /// A channel anchored far past the chart (a point kept in bar space
    /// across a bar-size change can sit a hundred thousand bars out) costs
    /// the dashes across the chart, not along its length: two rails plus at
    /// most one dash per stride across the chart, whichever build paints it.
    #[test]
    fn a_channel_far_past_the_chart_paints_only_the_midline_it_can_see() {
        let chart = PxRect::from_min_size(Px::ZERO, vec2(800.0, 600.0));
        let points = [
            pos2(-1.0e6, 100.0),
            pos2(1.0e6, 100.0),
            pos2(-1.0e6, 160.0),
        ];
        let scale = quantick_chart::geometry::PriceScale::from_range(0.0, 600.0, 0.0, 600.0);
        let ctxt = DrawContext {
            appearance: quantick_appearance::ResolvedTheme::bundled_dark(),
            payload: &ChannelPayload::default(),
            anchors: &[],
            scale: &scale,
            px_per_bar: 1.0,
            unit: super::super::ValueUnit::Price,
            primary_band: true,
            style: DrawingStyle::default(),
            selected: false,
            halo: false,
            content_editing: false,
            text: &crate::UNMEASURED,
        };
        let mut scene = MarkScene::default();
        TOOL.paint(&mut scene, chart, DrawingStyle::default(), &points, &ctxt);
        let rails = 2;
        let strides = (chart.width() / (MIDLINE_DASH_PX + MIDLINE_GAP_PX)).ceil() as usize;
        assert!(
            scene.shapes.len() > rails && scene.shapes.len() <= rails + strides + 3,
            "{} shapes for an {} px chart",
            scene.shapes.len(),
            chart.width()
        );
    }

    /// The midline is exactly halfway on the rails' normal — the level a
    /// trader reads as "the middle of the channel", not an eyeballed one.
    #[test]
    fn the_middle_line_sits_halfway_between_the_rails() {
        let points = [
            pos2(100.0, 100.0),
            pos2(200.0, 100.0),
            pos2(100.0, 160.0),
        ];
        let offset = channel_offset(&points);
        assert_eq!(offset, vec2(0.0, 60.0));
        assert_eq!(points[0] + offset / 2.0, pos2(100.0, 130.0));
    }

    /// Extending is a view affordance: the caps still mark the anchors, so
    /// the trader can always see where the channel was actually defined.
    #[test]
    fn extending_moves_the_rails_but_not_the_anchors() {
        let chart = PxRect::from_min_size(Px::ZERO, vec2(800.0, 600.0));
        let points = [
            pos2(100.0, 100.0),
            pos2(200.0, 100.0),
            pos2(100.0, 160.0),
        ];
        let (start, end) = baseline(
            chart,
            &points,
            ChannelPayload {
                extend_left: true,
                extend_right: true,
                ..ChannelPayload::default()
            }
            .extend(),
        );
        assert_eq!(start.x, 0.0);
        assert_eq!(end.x, 800.0);
        assert_eq!(points[0], pos2(100.0, 100.0));
        assert_eq!(points[1], pos2(200.0, 100.0));
    }

    /// A channel is a corridor, not a box. Closing the ends with cross-rail
    /// connectors made it read as a rectangle — the two tools became the same
    /// mark on the chart. Nothing the object is made of may join one rail to
    /// the other.
    #[test]
    fn a_channel_is_never_closed_at_its_ends() {
        let chart = PxRect::from_min_size(Px::ZERO, vec2(800.0, 600.0));
        let points = [
            pos2(100.0, 100.0),
            pos2(300.0, 160.0),
            pos2(100.0, 200.0),
        ];
        let channel = Channel::new(chart, &points, ChannelPayload::default()).expect("three anchors");
        let baseline_direction = (points[1] - points[0]).normalized();
        for (start, end) in channel.segments() {
            let direction = (end - start).normalized();
            let along = direction.dot(baseline_direction).abs();
            assert!(
                (along - 1.0).abs() < 1e-3,
                "every segment runs along the channel, never across it: {start:?} -> {end:?}"
            );
        }
    }

    /// Three strokes with the middle line, two without — and never a fourth.
    #[test]
    fn a_channel_is_two_rails_plus_the_middle_line() {
        let chart = PxRect::from_min_size(Px::ZERO, vec2(800.0, 600.0));
        let points = [
            pos2(100.0, 100.0),
            pos2(300.0, 160.0),
            pos2(100.0, 200.0),
        ];
        assert_eq!(
            Channel::new(chart, &points, ChannelPayload::default())
                .expect("anchors")
                .segments()
                .count(),
            3
        );
        assert_eq!(
            Channel::new(
                chart,
                &points,
                ChannelPayload {
                    midline: false,
                    ..ChannelPayload::default()
                }
            )
            .expect("anchors")
            .segments()
            .count(),
            2
        );
    }

    /// Extension is a view affordance. The handles stay on the span the
    /// trader anchored, so widening never means chasing a ring to the edge of
    /// the chart.
    #[test]
    fn the_rail_handles_ignore_extension() {
        let points = [
            pos2(100.0, 100.0),
            pos2(300.0, 100.0),
            pos2(100.0, 160.0),
        ];
        let extended = ChannelPayload {
            extend_left: true,
            extend_right: true,
            ..ChannelPayload::default()
        };
        let chart = PxRect::from_min_size(Px::ZERO, vec2(800.0, 600.0));
        let (start, end) = baseline(chart, &points, extended.extend());
        assert!(start.x < points[0].x && end.x > points[1].x, "it extends");
        let handles = channel_handles(&points).expect("three anchors");
        assert_eq!(handles[HANDLE_NEAR_CENTRE], pos2(200.0, 100.0));
    }

    /// Dragging the far rail widens the channel from that edge alone: the
    /// trend line the trader drew stays exactly where they drew it.
    #[test]
    fn widening_by_the_far_rail_leaves_the_trend_line_alone() {
        let points = [
            pos2(100.0, 100.0),
            pos2(300.0, 100.0),
            pos2(100.0, 160.0),
        ];
        let moved = drag(&points, HANDLE_FAR_CENTRE, pos2(240.0, 200.0))
            .expect("the far rail moves");
        assert_eq!(moved[0], points[0]);
        assert_eq!(moved[1], points[1]);
        assert_eq!(
            channel_offset(&moved),
            vec2(0.0, 100.0),
            "only the component across the baseline counts, so sliding along it changes no width"
        );
    }

    /// The other half of the request: grabbing the *near* rail grows the
    /// channel on that side, and the far rail does not budge.
    #[test]
    fn widening_by_the_near_rail_pins_the_far_one() {
        let points = [
            pos2(100.0, 100.0),
            pos2(300.0, 100.0),
            pos2(100.0, 160.0),
        ];
        let far_before = points[0] + channel_offset(&points);
        let moved = drag(&points, HANDLE_NEAR_CENTRE, pos2(200.0, 60.0))
            .expect("the near rail moves");
        assert_eq!(moved[0], pos2(100.0, 60.0));
        assert_eq!(moved[1], pos2(300.0, 60.0));
        assert_eq!(
            moved[0] + channel_offset(&moved),
            far_before,
            "the far rail is pinned: the corridor grew, it did not slide"
        );
    }

    /// A rail drag is a width gesture, never a rotation: sliding along the
    /// rails leaves the corridor exactly where it was.
    ///
    /// The *corridor* — not necessarily the stored anchors. Only the
    /// component of the width anchor across the baseline is geometry, so a
    /// rail drag is free to rewrite it to the foot of the perpendicular. What
    /// the trader may never see move is the two rails.
    #[test]
    fn a_rail_drag_never_re_angles_the_channel() {
        let points = [
            pos2(100.0, 100.0),
            pos2(300.0, 160.0),
            pos2(100.0, 200.0),
        ];
        let rails = |points: &[Px]| {
            (points[0], points[1], points[0] + channel_offset(points))
        };
        let (near_start, near_end, far) = rails(&points);
        let along = (points[1] - points[0]).normalized() * 50.0;
        let handles = channel_handles(&points).expect("three anchors");
        for handle in [HANDLE_NEAR_CENTRE, HANDLE_FAR_CENTRE] {
            // From where the handle *is*: a slide is a gesture that starts on
            // the ring under the pointer.
            let moved = drag(&points, handle, handles[handle] + along)
                .expect("a rail moves");
            let (moved_start, moved_end, moved_far) = rails(&moved);
            for (before, after) in [
                (near_start, moved_start),
                (near_end, moved_end),
                (far, moved_far),
            ] {
                assert!(
                    (after - before).length() < 0.05,
                    "sliding along the rails is not a gesture: {before:?} -> {after:?}"
                );
            }
        }
    }

    /// A width drag changes the width, and says so honestly in the numbers:
    /// the Coordinates tab shows the width anchor by bar and price, so the
    /// bar it sits on must survive a gesture that never moved it sideways.
    #[test]
    fn a_width_drag_leaves_the_width_anchors_bar_alone() {
        let points = [
            pos2(100.0, 100.0),
            pos2(300.0, 160.0),
            pos2(220.0, 220.0),
        ];
        let handles = channel_handles(&points).expect("three anchors");
        for handle in [HANDLE_NEAR_CENTRE, HANDLE_FAR_CENTRE] {
            let moved = drag(&points, handle, handles[handle] + vec2(0.0, 40.0))
                .expect("a rail moves");
            assert!(
                (moved[2].x - points[2].x).abs() < 1e-3,
                "handle {handle} moved the width anchor's bar: {:?} -> {:?}",
                points[2],
                moved[2]
            );
        }
    }

    /// A channel whose trend line is vertical — both ends on one bar. There
    /// is no bar to preserve then, so the width anchor simply lands on the
    /// rail, and the geometry must still come out as the trader dragged it.
    #[test]
    fn a_vertical_channel_still_widens_from_either_rail() {
        let points = [
            pos2(100.0, 100.0),
            pos2(100.0, 300.0),
            pos2(160.0, 200.0),
        ];
        let handles = channel_handles(&points).expect("three anchors");
        assert_eq!(handles[HANDLE_NEAR_CENTRE], pos2(100.0, 200.0));
        assert_eq!(handles[HANDLE_FAR_CENTRE], pos2(160.0, 200.0));

        let widened = drag(&points, HANDLE_FAR_CENTRE, pos2(200.0, 240.0))
            .expect("the far rail moves");
        assert_eq!(widened[0], points[0], "the trend line is untouched");
        assert_eq!(channel_offset(&widened), vec2(100.0, 0.0));

        let far_before = points[0] + channel_offset(&points);
        let grown = drag(&points, HANDLE_NEAR_CENTRE, pos2(60.0, 200.0))
            .expect("the near rail moves");
        assert_eq!(grown[0], pos2(60.0, 100.0));
        assert_eq!(
            grown[0] + channel_offset(&grown),
            far_before,
            "the far rail is pinned"
        );
    }

    /// Angling by a corner of the trend line: that corner goes where the
    /// trader put it, the far end of the same rail stays, and the corridor
    /// keeps the width it had. Angle and width are separate gestures.
    #[test]
    fn a_corner_of_the_trend_line_angles_the_channel_at_constant_width() {
        let points = [
            pos2(100.0, 100.0),
            pos2(300.0, 100.0),
            pos2(100.0, 160.0),
        ];
        let width = signed_width(&points);
        let moved =
            drag(&points, HANDLE_NEAR_START, pos2(120.0, 40.0)).expect("it angles");
        assert_eq!(moved[0], pos2(120.0, 40.0), "the held corner");
        assert_eq!(moved[1], points[1], "the other end of the rail stays");
        assert!(
            (signed_width(&moved) - width).abs() < 1e-3,
            "angling never changes the width: {width} -> {}",
            signed_width(&moved)
        );
    }

    /// The session's second ask: the same angling gesture on the *other*
    /// rail. Four corners, so the trader can grab whichever rail price is
    /// respecting instead of reaching across the corridor every time.
    #[test]
    fn a_corner_of_the_far_rail_angles_the_channel_too() {
        let points = [
            pos2(100.0, 100.0),
            pos2(300.0, 100.0),
            pos2(100.0, 160.0),
        ];
        let width = signed_width(&points);
        let handles = channel_handles(&points).expect("three anchors");
        let far_end_before = handles[HANDLE_FAR_END];

        let moved = drag(&points, HANDLE_FAR_START, pos2(120.0, 200.0))
            .expect("the far corner angles it");
        let after = channel_handles(&moved).expect("three anchors");
        assert!(
            (after[HANDLE_FAR_START] - pos2(120.0, 200.0)).length() < 1e-3,
            "the held corner goes where the trader put it: {:?}",
            after[HANDLE_FAR_START]
        );
        assert!(
            (after[HANDLE_FAR_END] - far_end_before).length() < 1e-3,
            "the other end of that rail stays: {far_end_before:?} -> {:?}",
            after[HANDLE_FAR_END]
        );
        assert!(
            (signed_width(&moved) - width).abs() < 1e-3,
            "and the corridor keeps its width"
        );
    }

    /// The far rail's corners really are on the far rail — a corner handle
    /// that sat on the trend line would be a second grab point for a rail
    /// that already has two.
    #[test]
    fn the_far_corners_sit_on_the_far_rail() {
        let points = [
            pos2(100.0, 100.0),
            pos2(300.0, 160.0),
            pos2(140.0, 220.0),
        ];
        let handles = channel_handles(&points).expect("three anchors");
        let offset = channel_offset(&points);
        assert_eq!(handles.len(), 6);
        assert_eq!(handles[HANDLE_FAR_START], points[0] + offset);
        assert_eq!(handles[HANDLE_FAR_END], points[1] + offset);
        let midpoint = handles[HANDLE_FAR_START]
            + (handles[HANDLE_FAR_END] - handles[HANDLE_FAR_START]) / 2.0;
        assert!(
            (handles[HANDLE_FAR_CENTRE] - midpoint).length() < 1e-3,
            "the far centre is the midpoint of the far corners: {:?} vs {midpoint:?}",
            handles[HANDLE_FAR_CENTRE]
        );
    }

    #[test]
    fn a_preset_round_trips_every_flag() {
        let source = ChannelPayload {
            midline: false,
            extend_left: true,
            extend_right: false,
        };
        let exported = source.export_preset().expect("the channel exports one");
        let mut target = ChannelPayload::default();
        assert!(target.import_preset(&exported));
        assert_eq!(target, source);
    }

    /// A preset written before a flag existed must not reset it: applying an
    /// old preset changes what it names and nothing else.
    #[test]
    fn an_older_preset_leaves_flags_it_never_knew_about_alone() {
        let mut table = toml::value::Table::new();
        table.insert("midline".to_owned(), toml::Value::Boolean(false));
        let mut target = ChannelPayload {
            extend_right: true,
            ..ChannelPayload::default()
        };
        assert!(target.import_preset(&toml::Value::Table(table)));
        assert!(!target.midline);
        assert!(target.extend_right, "the flag it never named survives");
    }

    /// The trend line a shaping test measures across.
    fn baseline_ends() -> (Px, Px) {
        (pos2(100.0, 200.0), pos2(300.0, 140.0))
    }

    /// The defect this port exists for, reported from the running build: the
    /// drag lets go with the pointer still standing **on** the trend line,
    /// width is measured across that line and nowhere else, so the width the
    /// pointer implies is exactly zero. The preview drew a corridor of no
    /// width — a straight line — and the click that looked like it confirmed
    /// the shape committed one.
    #[test]
    fn a_channel_is_never_born_with_no_width_at_all() {
        let (start, end) = baseline_ends();
        let shaped = TOOL.pending_anchor(&[start, end], end, Constrain::Free);
        let width = signed_width(&[start, end, shaped]);
        // A pixel of corridor is still a line to the eye. Asserted against a
        // number of its own rather than against the constant, so shrinking
        // the floor to nothing fails here instead of passing vacuously.
        assert!(
            width.abs() > 1.0,
            "a channel let go of on its own trend line still opens a corridor, width was {width}"
        );
        assert!(
            (width.abs() - MIN_BORN_WIDTH_PX).abs() < 1e-3,
            "and it opens exactly at the floor, width was {width}"
        );
    }

    /// Flooring the width must not slide the anchor *along* the rails: the
    /// bar the trader put it on is the one the Coordinates tab reports, and
    /// the same rule already governs a width drag on a finished channel.
    #[test]
    fn flooring_the_width_keeps_the_bar_the_pointer_was_on() {
        let (start, end) = baseline_ends();
        let cursor = pos2(220.0, 176.0);
        let shaped = TOOL.pending_anchor(&[start, end], cursor, Constrain::Free);
        let direction = (end - start).normalized();
        let along = |point: Px| (point - start).dot(direction);
        assert!(
            (along(shaped) - along(cursor)).abs() < 1e-3,
            "only the distance across the line moved: {} vs {}",
            along(shaped),
            along(cursor)
        );
    }

    /// A pointer that has already declared a width keeps it exactly. The
    /// floor is for the collapsed case alone — it must not quietly become a
    /// minimum channel width the trader cannot draw under.
    #[test]
    fn a_pointer_clear_of_the_trend_line_is_left_exactly_where_it_is() {
        let (start, end) = baseline_ends();
        let cursor = pos2(200.0, 260.0);
        assert_eq!(TOOL.pending_anchor(&[start, end], cursor, Constrain::Free), cursor);
    }

    /// The side the trader started opening the corridor on is the side it
    /// opens on, however little they had moved when the floor caught them.
    #[test]
    fn the_corridor_opens_on_the_side_the_pointer_chose() {
        let (start, end) = baseline_ends();
        let normal = unit_normal(end - start);
        for side in [-1.0_f32, 1.0] {
            let cursor = start + normal * (2.0 * side);
            let shaped = TOOL.pending_anchor(&[start, end], cursor, Constrain::Free);
            let width = signed_width(&[start, end, shaped]);
            assert!(
                (width - side * MIN_BORN_WIDTH_PX).abs() < 1e-3,
                "a nudge to side {side} floors to that side, got {width}"
            );
        }
    }

    /// Before two anchors are down there is no trend line to measure across,
    /// so the pointer means exactly itself — the first two anchors of a
    /// channel are placed like any other tool's.
    #[test]
    fn nothing_is_shaped_before_the_trend_line_exists() {
        let cursor = pos2(42.0, 84.0);
        assert_eq!(TOOL.pending_anchor(&[], cursor, Constrain::Free), cursor);
        assert_eq!(TOOL.pending_anchor(&[pos2(1.0, 1.0)], cursor, Constrain::Free), cursor);
    }

    /// Shift while the trend line is being dragged lays it level with the
    /// anchor it started from — a range, which is the channel a trader draws
    /// most and the one a free hand can never get quite flat.
    #[test]
    fn shift_lays_the_trend_line_level_with_where_it_started() {
        let start = pos2(100.0, 200.0);
        let cursor = pos2(340.0, 137.0);
        let shaped = TOOL.pending_anchor(&[start], cursor, Constrain::Level);
        assert!(
            (shaped.y - start.y).abs() < 1e-3,
            "the far end sits at the price the near end is on, y was {}",
            shaped.y
        );
        assert!(
            (shaped.x - cursor.x).abs() < 1e-3,
            "and it still slides freely along the tape"
        );
    }

    /// Without the modifier the trend line is exactly where the hand put it.
    #[test]
    fn an_unheld_trend_line_follows_the_pointer_exactly() {
        let start = pos2(100.0, 200.0);
        let cursor = pos2(340.0, 137.0);
        assert_eq!(
            TOOL.pending_anchor(&[start], cursor, Constrain::Free),
            cursor
        );
    }

    /// Straightening is a corner drag, so the constraint has to live there
    /// too: a corridor that came out a degree off is exactly the one the
    /// trader wants level, and by then it already exists.
    #[test]
    fn shift_on_a_corner_lays_the_whole_corridor_level() {
        let points = [
            pos2(100.0, 200.0),
            pos2(300.0, 140.0),
            pos2(100.0, 260.0),
        ];
        let moved = channel_drag(
            &points,
            HANDLE_NEAR_END,
            pos2(320.0, 95.0),
            Constrain::Level,
        )
        .expect("the channel owns its corners");
        assert!(
            (moved[1].y - moved[0].y).abs() < 1e-3,
            "the trend line came out level: {:?} vs {:?}",
            moved[0],
            moved[1]
        );
        // Parallel rails: levelling one levels the other, which is the whole
        // reason one corner is enough to straighten a channel.
        let far = channel_offset(&moved);
        assert!(
            far.x.abs() < 1e-3,
            "the far rail is level too, offset was {far:?}"
        );
    }

    /// Width is measured across the trend line and never along it, so the
    /// rail-centre handles have no angle for the constraint to hold — and
    /// must not silently gain one.
    #[test]
    fn shift_leaves_a_width_drag_alone() {
        let points = [
            pos2(100.0, 200.0),
            pos2(300.0, 140.0),
            pos2(100.0, 260.0),
        ];
        let to = pos2(210.0, 240.0);
        for handle in [HANDLE_NEAR_CENTRE, HANDLE_FAR_CENTRE] {
            assert_eq!(
                channel_drag(&points, handle, to, Constrain::Level),
                channel_drag(&points, handle, to, Constrain::Free),
                "handle {handle} must not care about the modifier"
            );
        }
    }
}
