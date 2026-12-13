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
#[path = "parallel_channel_tests.rs"]
mod parallel_channel_tests;
