//! Answering on the chart: a label, an arrow, a zone or a range profile placed
//! against resolved chart coordinates, attributed to whoever placed it, and
//! removable in one action.
//!
//! This is the half of the loop the observer tier could not carry. Everything
//! here is an *addition*: a placement folds through [`quantick_drawings::update`]
//! as the same click door the pointer uses, and the only object a removal can
//! take is one an operator other than the trader placed. Nothing in this
//! family can discard work done by hand (plan §2.6), which is what keeps the
//! annotate tier below the cockpit.
//!
//! What is decided here is the whole capability: the input's parse, the
//! pane it names, every anchor resolved before anything is placed, the
//! intent folded into that pane's marks, the journal entry and the answer.
//! The window lends its tabs and panes as the [`Annotate`] family (an
//! [`AnnotateOwner`] built from the lent calls) and
//! [`AnnotatedPane`], and the replayed author through [`JournalAccess`].
//!
//! Rate class: a human or an agent placing a mark. Never per trade, never
//! per frame.

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::{Family, Lend};
use quantick_chart_interaction::{
    annotation::{self as resolver, InputAnchor, Refusal, Series, horizontal_level_anchors},
    pane::PaneSide,
    quick_range::{Action, Owner, PlaceRequest, RangeContext},
};
use quantick_control::registry::CapabilityDescriptor;
use quantick_control::{
    annotation::{
        ANNOTATE_CHART_PERMISSION_ID, ANNOTATE_MODULE_ID, ANNOTATION_CREATED_EVENT_KIND,
        ANNOTATION_PRICE_DECIMALS, ANNOTATION_REMOVED_EVENT_KIND, AnnotationBand, AnnotationInput,
        AnnotationResult, AnnotationTarget, CAPABILITY_VERSION, ChartAnnotationAnchor,
        ChartAnnotationInput, ChartAnnotationResult, ChartAnnotationSetResult, ChartReference,
        HORIZONTAL_LEVELS_CAPABILITY_ID, HORIZONTAL_LINE_TOOL_ID, PROFILE_CAPABILITY_ID,
        PROFILE_CAPABILITY_VERSION, PaneSideDto, PositionLeg, PositionPlanResult,
        RECTANGLE_CAPABILITY_ID, REMOVE_CAPABILITY_ID, RemoveInput, RemoveResult, ResolvedAnchor,
        canonical_bar_position, parse_price,
    },
    envelope::{ActorContext, ActorKind},
    error::{ControlError, codes},
    registry::{IdempotencyPolicy, RegistryError},
    wire::{WireU64, canonical_f64, wire_usize},
};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::{
    ANNOTATE_EFFECT_ID, ANNOTATE_PERMISSION_ID, DURABLE, Posture, Spec,
};
use quantick_control_host::{
    admission::known_error,
    journal::NewEvent,
    wire::{acting_author, actor_kind_name, chart_resolved_anchor},
};
use quantick_control_wire::command::{CommandId, Invoke};
use quantick_control_wire::held::Invariant as _;
use quantick_drawings::{
    ChartPoint, DrawingAuthor, DrawingBand, DrawingEffect, DrawingId, DrawingIntent, DrawingTool,
    Drawings, NewDrawing, PaneKey, Placement, PlacementFailure, PositionMeasured, position_plan,
    update,
};
use serde::Serialize;
use serde_json::{Value, json};
use std::marker::PhantomData;

use crate::tabs::{TabDirectory, pane_side_dto, tab_index};

/// One chart pane as an annotation lands on it: the series its anchors
/// resolve against, and its marks.
pub trait AnnotatedPane {
    /// Whether an adopted workspace and named layout own new marks.
    fn drawing_scope_ready(&self) -> bool;
    /// The pane's stable id.
    fn pane_id(&self) -> u64;
    /// The saved layout the pane belongs to, if any.
    fn layout_id(&self) -> Option<u64>;
    /// The revision a rewrite of the closed-bar prefix advances.
    fn pagination_revision(&self) -> u64;
    /// Slots holding a bar, the forming one included.
    fn slots(&self) -> usize;
    /// The slot whose bar covers the market time `time_ms`.
    fn slot_at_time(&self, time_ms: i64) -> Option<usize>;
    /// When the bar in `slot` opened.
    fn slot_open_time(&self, slot: usize) -> Option<i64>;
    /// The market time a bar position names, where a bar exists there.
    fn anchor_time(&self, bar: f32) -> Option<i64>;
    /// Name the market time behind `point`'s bar as the trader's hand does
    /// (`PaneSeriesRead::stamp`): a projected one past the newest bar of a
    /// chart that does not cut by time, marked so.
    fn stamp(&self, point: &mut ChartPoint);
    /// The pane's marks.
    fn drawings(&self) -> &Drawings<DrawingTool>;
    /// The pane's marks, to fold an intent into.
    fn drawings_mut(&mut self) -> &mut Drawings<DrawingTool>;
    /// Why the pane takes no anchor on `band` right now, `None` when it
    /// does: the rule the window's own carve reads
    /// (`quantick_drawings::gesture::band_refusal`).
    fn band_refusal(&self, band: &DrawingBand) -> Option<&'static str>;
    /// Let go whatever rode a mark that is gone: a strategy armed on a
    /// removed annotation, the same sweep every removal path makes.
    fn sweep_orphans(&mut self);
}

/// The window's tabs and panes as the annotate tier reaches them.
pub trait AnnotateOwner: TabDirectory {
    /// How many tabs are open.
    fn tab_count(&self) -> usize;
    /// The pane drawings go to on the tab at `index`.
    fn drawing_side(&self, index: usize) -> PaneSide;
    /// How many context charts the tab at `index` stacks.
    fn time_pane_count(&self, index: usize) -> usize;
    /// Every pane side of the tab at `index`, in the tab's order.
    fn sides(&self, index: usize) -> Vec<PaneSide>;
    /// What a fresh object of `tool` opens with on the pane at `side` of the
    /// tab at `index`, through the door the click path uses — that pane's
    /// ground of saved defaults, named preset and all.
    fn new_drawing(&self, index: usize, side: PaneSide, tool: DrawingTool) -> NewDrawing;
    /// The pane on `side` of the tab at `index`, a position this port gave.
    fn pane_mut(&mut self, index: usize, side: PaneSide) -> &mut dyn AnnotatedPane;
}

/// The annotate family: every call, and `annotate.text.*` in
/// `crate::drawing_text`, borrows the window's [`AnnotateOwner`] for its length.
pub struct Annotate;

impl Family for Annotate {
    type Lent<'a> = Box<dyn AnnotateOwner + 'a>;
}

/// Lent calls that are themselves the owner convert as they are.
impl<'a, T: AnnotateOwner + 'a> From<T> for Box<dyn AnnotateOwner + 'a> {
    fn from(owner: T) -> Self {
        Box::new(owner)
    }
}

/// An annotation adds one object and edits nothing, behind the annotate
/// grant and its chart scope.
const ANNOTATE: Posture = Posture {
    effect: ANNOTATE_EFFECT_ID,
    idempotency: IdempotencyPolicy::Forbidden,
    ..DURABLE
};

/// A placement: what an annotation call publishes besides its shapes.
const fn placing(id: &'static str, title: &'static str, description: &'static str) -> CallSpec {
    CallSpec::traced(Spec {
        id,
        module: ANNOTATE_MODULE_ID,
        title,
        description,
        permissions: &[ANNOTATE_PERMISSION_ID, ANNOTATE_CHART_PERMISSION_ID],
        // An annotation adds an object and overwrites none, so a stale caller
        // can only place the wrong thing — visible, attributed, and removed
        // in one action.
        stale_input_safety: Some(
            "An annotation adds one object and edits nothing; a stale caller places an object that is visibly attributed and removed in one action.",
        ),
        posture: ANNOTATE,
        pagination: None,
    })
}

/// A placement on market-time anchors, the v1 shape.
pub struct Place<T>(PhantomData<T>);

/// A placement on chart anchors, future space included.
pub struct Chart<T>(PhantomData<T>);

/// Two chart anchors in, one horizontal line per distinct price out.
pub struct HorizontalLevels;

/// Dock the annotate tier's actions.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: Lend<Annotate> + ?Sized,
    A: JournalAccess,
{
    tools::dock_tools(registry)?;
    dock_call::<Place<tools::MarketProfile>, _, _>(registry)?;
    dock_call::<Chart<tools::ChartProfile>, _, _>(registry)?;
    dock_call::<Place<tools::Zone>, _, _>(registry)?;
    dock_call::<Chart<tools::Rectangle>, _, _>(registry)?;
    dock_call::<HorizontalLevels, _, _>(registry)?;
    dock_call::<RemoveAnnotation, _, _>(registry)
}

impl<H: Lend<Annotate> + ?Sized, T: ToolCall> Call<H> for Place<T> {
    type Input = AnnotationInput;
    type Answer = AnnotationResult;
    const SPEC: CallSpec = T::SPEC;

    fn run<A: JournalAccess>(
        input: AnnotationInput,
        app: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<AnnotationResult, ControlError> {
        place(&mut *app.lend(), cx.access, cx.actor, input, T::TOOL)
    }
}

impl<H: Lend<Annotate> + ?Sized, T: ToolCall> Call<H> for Chart<T> {
    type Input = ChartAnnotationInput;
    type Answer = ChartAnnotationResult;
    const SPEC: CallSpec = T::SPEC;
    const PUBLISH: fn(&mut CapabilityDescriptor) = |descriptor| descriptor.version = T::VERSION;

    fn run<A: JournalAccess>(
        input: ChartAnnotationInput,
        app: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<ChartAnnotationResult, ControlError> {
        place_chart(&mut *app.lend(), cx.access, cx.actor, input, T::TOOL)
    }
}

impl<H: Lend<Annotate> + ?Sized> Call<H> for HorizontalLevels {
    type Input = ChartAnnotationInput;
    type Answer = ChartAnnotationSetResult;
    const SPEC: CallSpec = placing(
        HORIZONTAL_LEVELS_CAPABILITY_ID,
        "Place horizontal levels",
        "Draws a horizontal line at the top and at the bottom price of two chart coordinates; one line when both prices are equal.",
    );

    fn run<A: JournalAccess>(
        input: ChartAnnotationInput,
        app: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<ChartAnnotationSetResult, ControlError> {
        place_horizontal_levels(&mut *app.lend(), cx.access, cx.actor, input)
    }
}

/// Remove an annotation, over [`RemoveInput`]: a local marker, since the wire
/// input's crate is not this one (the orphan rule; the marker keeps a `Call` move legal).
pub struct RemoveAnnotation;

impl<H: Lend<Annotate> + ?Sized> Call<H> for RemoveAnnotation {
    type Input = RemoveInput;
    type Answer = RemoveResult;
    const SPEC: CallSpec = CallSpec::traced(Spec {
        id: REMOVE_CAPABILITY_ID,
        module: ANNOTATE_MODULE_ID,
        title: "Remove an annotation",
        description: "Removes one object placed by an operator other than the trader. An object the trader drew by hand is never removable through this tier.",
        permissions: &[ANNOTATE_PERMISSION_ID, ANNOTATE_CHART_PERMISSION_ID],
        stale_input_safety: Some(
            "Removing an already-removed annotation reports that it was not there; no other object can be reached.",
        ),
        posture: ANNOTATE,
        pagination: None,
    });

    fn run<A: JournalAccess>(
        input: RemoveInput,
        app: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<RemoveResult, ControlError> {
        remove(&mut *app.lend(), cx.access, cx.actor, input)
    }
}

/// The v1 placement path: resolve the target pane, resolve every anchor's
/// market time against that pane's series, then fold the placement through
/// the drawings' update exactly as a click places.
fn place<H: AnnotateOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: AnnotationInput,
    tool_id: &str,
) -> Result<AnnotationResult, ControlError> {
    let tool = registered_tool(tool_id)?;
    let required = tool.required_points();
    if input.anchors.len() != required {
        return Err(ControlError::invalid_request(format!(
            "`{}` takes exactly {required} anchor(s), not {}",
            tool.name(),
            input.anchors.len()
        )));
    }
    let (tab_id, side) = resolve_target(app, input.target.as_ref())?;
    // Only an operator other than the trader is stamped. `None` is the
    // trader's own hand, which is what every surface reads to decide whether
    // to say anything at all: an object the trader placed through this very
    // action — the hotkey path, a test — is theirs, not an assistant's.
    let author = annotation_author(access, actor);
    // The look a fresh object opens with is read before the pane is borrowed
    // mutably: an annotation looks like what the trader would have drawn.
    let opening = opening_on(app, tab_id, side, tool)?;
    let pane = target_pane(app, tab_id, side)?;
    let pane_id = pane.pane_id();
    // The trader is mid-gesture: placing would push this call's anchor onto
    // *their* draft or replace it outright, which is exactly the "discards
    // work done by hand" this tier may not do. Refused, retryable.
    if pane.drawings().draft().is_some() {
        return Err(refused(Refusal::DraftInProgress));
    }
    let series = PaneSeries {
        tab: tab_id,
        pane: &*pane,
    };
    let mut resolved = Vec::with_capacity(input.anchors.len());
    let mut points = Vec::with_capacity(input.anchors.len());
    for anchor in &input.anchors {
        let (slot, time_ms) = slot_of(&series, anchor.time_unix_ms)?;
        let price = parse_price(&anchor.price)?;
        points.push(ChartPoint::at_time(
            slot as f32 + 0.5,
            price,
            series.open_time(slot),
        ));
        resolved.push(ResolvedAnchor {
            slot: wire_usize(slot),
            time_unix_ms: time_ms,
            price: canonical_f64(price, ANNOTATION_PRICE_DECIMALS).ok_or_else(|| {
                ControlError::invalid_request("an anchor price is not a finite decimal")
            })?,
        });
    }
    let placement = Placement {
        tool,
        points,
        band: DrawingBand::Price,
        opening,
        author,
        name: input.name,
        text: input.text,
    };
    let effects = update(pane.drawings_mut(), DrawingIntent::Place(placement));
    let (annotation_id, label) = placed(effects, tool, required)?;
    let result = AnnotationResult {
        annotation_id: WireU64::new(annotation_id),
        tab_id: WireU64::new(tab_id),
        pane_id: WireU64::new(pane_id),
        pane_side: pane_side_dto(side),
        tool_id: tool.id().to_owned(),
        anchors: resolved,
        author: acting_author(actor),
        label,
    };
    journal(access, actor, ANNOTATION_CREATED_EVENT_KIND, &result)?;
    Ok(result)
}

/// The v2 placement path: anchors in chart coordinates, future space
/// included, validated completely before the placement is folded in.
fn place_chart<H: AnnotateOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: ChartAnnotationInput,
    tool_id: &str,
) -> Result<ChartAnnotationResult, ControlError> {
    let tool = registered_tool(tool_id)?;
    // A count the tool still accepts (a legacy three-anchor projection) is
    // placed as given; anything else is refused against the current count.
    // The input schema already bounds the call to two or three anchors.
    let required = if tool.accepts_points(input.anchors.len()) {
        input.anchors.len()
    } else {
        tool.required_points()
    };
    let (tab_id, side) = resolve_target(app, input.target.as_ref())?;
    let author = annotation_author(access, actor);
    let opening = opening_on(app, tab_id, side, tool)?;
    let pane = target_pane(app, tab_id, side)?;
    let band = resolve_band(&*pane, tool, &input.band)?;
    let validated = resolve_chart(&*pane, tab_id, &input, required)?;
    let points: Vec<_> = validated
        .iter()
        .map(|anchor| chart_point(&*pane, anchor))
        .collect();
    if let Some(reason) = tool.placement_refusal(&points) {
        return Err(ControlError::invalid_request(reason));
    }
    let anchors: Vec<_> = validated
        .iter()
        .map(|anchor| anchor.slot)
        .zip(points.clone())
        .collect();
    let placement = Placement {
        tool,
        points,
        band: band.clone(),
        opening,
        author,
        name: input.name,
        text: None,
    };
    let effects = update(pane.drawings_mut(), DrawingIntent::Place(placement));
    let placed = placed(effects, tool, required)?;
    let position = position_readback(pane.drawings(), placed.0);
    let target = (tab_id, pane.pane_id(), side, &band);
    let result = ChartAnnotationResult {
        position,
        ..chart_result(placed, target, tool, &anchors, actor)
    };
    journal(access, actor, ANNOTATION_CREATED_EVENT_KIND, &result)?;
    Ok(result)
}

/// One horizontal line per distinct price of the two anchors, each anchored
/// at the earlier bar. Every coordinate resolves before anything is placed,
/// the lines go on all or none, and each line is journaled as its own
/// created object, exactly as a single-shape create journals one.
fn place_horizontal_levels<H: AnnotateOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: ChartAnnotationInput,
) -> Result<ChartAnnotationSetResult, ControlError> {
    let tool = registered_tool(HORIZONTAL_LINE_TOOL_ID)?;
    let (tab_id, side) = resolve_target(app, input.target.as_ref())?;
    let author = annotation_author(access, actor);
    let openings = [
        opening_on(app, tab_id, side, tool)?,
        opening_on(app, tab_id, side, tool)?,
    ];
    let pane = target_pane(app, tab_id, side)?;
    let band = resolve_band(&*pane, tool, &input.band)?;
    let validated = resolve_chart(&*pane, tab_id, &input, 2)?;
    let levels: Vec<_> = horizontal_level_anchors([validated[0], validated[1]])
        .map(|anchor| (anchor.slot, chart_point(&*pane, &anchor)))
        .collect();
    let placements = levels
        .iter()
        .zip(openings)
        .map(|((_, point), opening)| Placement {
            tool,
            points: vec![*point],
            band: band.clone(),
            opening,
            author: author.clone(),
            name: input.name.clone(),
            text: None,
        })
        .collect();
    let effects = update(pane.drawings_mut(), DrawingIntent::PlaceAll(placements));
    let placed = placed_all(effects, tool, 1)?;
    let target = (tab_id, pane.pane_id(), side, &band);
    let annotations: Vec<_> = placed
        .into_iter()
        .zip(&levels)
        .map(|(placed, anchor)| {
            chart_result(placed, target, tool, std::slice::from_ref(anchor), actor)
        })
        .collect();
    for annotation in &annotations {
        journal(access, actor, ANNOTATION_CREATED_EVENT_KIND, annotation)?;
    }
    Ok(ChartAnnotationSetResult { annotations })
}

/// Remove one annotation — and only an annotation. An object the trader drew
/// stays where it is, whatever id was asked for (plan §2.6: this tier cannot
/// discard work done by hand).
fn remove<H: AnnotateOwner + ?Sized, A: JournalAccess>(
    app: &mut H,
    access: &mut A,
    actor: &ActorContext,
    input: RemoveInput,
) -> Result<RemoveResult, ControlError> {
    let id = DrawingId(input.annotation_id.get());
    let mut found = None;
    'tabs: for index in 0..app.tab_count() {
        for side in app.sides(index) {
            let pane = app.pane_mut(index, side);
            match update(pane.drawings_mut(), DrawingIntent::RemoveAuthored(id)).first() {
                None => continue,
                Some(DrawingEffect::RemovalRefused { .. }) => {
                    return Err(permission_denied(
                        "that object was drawn by the trader; the annotate tier removes only what an operator placed",
                    ));
                }
                Some(_) => {
                    pane.sweep_orphans();
                    found = Some((index, pane.pane_id()));
                    break 'tabs;
                }
            }
        }
    }
    let Some((index, pane_id)) = found else {
        return Ok(RemoveResult {
            annotation_id: input.annotation_id,
            tab_id: WireU64::new(0),
            pane_id: WireU64::new(0),
            removed: false,
        });
    };
    let result = RemoveResult {
        annotation_id: input.annotation_id,
        tab_id: WireU64::new(app.tab_id_at(index)),
        pane_id: WireU64::new(pane_id),
        removed: true,
    };
    journal(access, actor, ANNOTATION_REMOVED_EVENT_KIND, &result)?;
    Ok(result)
}

/// The call a quick-range action places through, at the version it publishes.
#[must_use]
pub const fn quick_range_command(action: Action) -> CommandId<ChartAnnotationInput> {
    let (id, version) = match action {
        Action::Profile => (PROFILE_CAPABILITY_ID, PROFILE_CAPABILITY_VERSION),
        Action::Retracement => (tools::FIB_RETRACEMENT_CAPABILITY_ID, CAPABILITY_VERSION),
        Action::Projection => (tools::FIB_PROJECTION_CAPABILITY_ID, CAPABILITY_VERSION),
        Action::Rectangle => (RECTANGLE_CAPABILITY_ID, CAPABILITY_VERSION),
        Action::TrendLine => (tools::TREND_LINE_CAPABILITY_ID, CAPABILITY_VERSION),
        Action::Horizontal => (HORIZONTAL_LEVELS_CAPABILITY_ID, CAPABILITY_VERSION),
        Action::Channel => (tools::PARALLEL_CHANNEL_CAPABILITY_ID, CAPABILITY_VERSION),
        Action::LongPosition => (tools::LONG_POSITION_CAPABILITY_ID, CAPABILITY_VERSION),
        Action::ShortPosition => (tools::SHORT_POSITION_CAPABILITY_ID, CAPABILITY_VERSION),
    };
    CommandId::versioned(id, version)
}

/// A quick-range gesture's exact operation as the call it runs through, run
/// as the trader's hand, so the gesture and an agent's call share one path;
/// `None` when its coordinates cannot be encoded.
#[must_use]
pub fn by_hand(request: &PlaceRequest, side: PaneSide) -> Option<Invoke> {
    let input = quick_range_chart_input(request, side)?;
    Some(Invoke::new(quick_range_command(request.action), &input))
}

/// [`by_hand`]'s input alone, as the wire carries it.
#[must_use]
pub fn quick_range_input(request: &PlaceRequest, side: PaneSide) -> Option<Value> {
    by_hand(request, side).map(|call| call.input)
}

fn quick_range_chart_input(request: &PlaceRequest, side: PaneSide) -> Option<ChartAnnotationInput> {
    let pane_slot = match side {
        PaneSide::Flow => None,
        PaneSide::Time(slot) => Some(WireU64::new(u64::try_from(slot).ok()?)),
    };
    let anchors = request
        .anchors
        .into_iter()
        .map(|anchor| {
            Some(ChartAnnotationAnchor {
                time_unix_ms: anchor.time_ms,
                bar_position: canonical_bar_position(anchor.bar)?,
                price: canonical_f64(anchor.price, ANNOTATION_PRICE_DECIMALS)?,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    Some(ChartAnnotationInput {
        target: Some(AnnotationTarget {
            tab_id: Some(WireU64::new(request.context.owner.tab)),
            pane_side: Some(pane_side_dto(side)),
            pane_slot,
        }),
        anchors,
        name: None,
        chart_reference: Some(ChartReference {
            pane_id: WireU64::new(request.context.owner.pane),
            series_revision: WireU64::new(request.context.revision),
            layout_id: request.context.owner.layout.map(WireU64::new),
        }),
        band: band_dto(&request.band),
    })
}

/// The band a chart annotation names, as the pane's marks key it — refused
/// when the pane does not show it, or when the tool would carry the values
/// onto another axis (a volume profile is price; a CVD value is not one).
fn resolve_band(
    pane: &dyn AnnotatedPane,
    tool: DrawingTool,
    band: &AnnotationBand,
) -> Result<DrawingBand, ControlError> {
    let resolved = match band {
        AnnotationBand::Price => DrawingBand::Price,
        AnnotationBand::Indicator { kind, ordinal } => {
            let refuse = |reason: &str| {
                let mut error = capability_unavailable(format!(
                    "the `{kind}` indicator pane with ordinal {ordinal} takes no anchor: {reason}"
                ));
                error
                    .context
                    .next_steps
                    .push(UNKNOWN_BAND_NEXT_STEP.to_owned());
                error
            };
            let band = u8::try_from(*ordinal)
                .map(|ordinal| {
                    DrawingBand::Indicator(PaneKey {
                        kind: kind.as_str().into(),
                        ordinal,
                    })
                })
                .map_err(|_| refuse(quantick_drawings::gesture::ABSENT_BAND_REFUSAL))?;
            if let Some(reason) = pane.band_refusal(&band) {
                return Err(refuse(reason));
            }
            band
        }
    };
    if !tool.holds_band(&resolved) {
        return Err(ControlError::invalid_request(format!(
            "`{}` is placed only on the price band; omit `band` or pick another tool",
            tool.name()
        )));
    }
    Ok(resolved)
}

const UNKNOWN_BAND_NEXT_STEP: &str = "read the pane's indicators snapshot and name a non-overlay, visible, expanded indicator by its `kind` and `ordinal`";

/// A mark's band on the wire.
fn band_dto(band: &DrawingBand) -> AnnotationBand {
    annotation_band(band).unwrap_or_default()
}

/// A mark's band in the shape an annotate call takes as `band`, so a listed
/// drawing's band can be handed straight back. `None` for a time-only mark,
/// which has no value axis to name.
#[must_use]
pub fn annotation_band(band: &DrawingBand) -> Option<AnnotationBand> {
    match band {
        DrawingBand::Price => Some(AnnotationBand::Price),
        DrawingBand::Indicator(key) => Some(AnnotationBand::Indicator {
            kind: key.kind.to_string(),
            ordinal: u32::from(key.ordinal),
        }),
        DrawingBand::AllBands => None,
    }
}

fn registered_tool(tool_id: &str) -> Result<DrawingTool, ControlError> {
    DrawingTool::by_id(tool_id).ok_or_else(|| {
        capability_unavailable(format!(
            "the `{tool_id}` drawing tool is not registered in this build"
        ))
    })
}

/// A resolved anchor as the pane holds it; one with no time (past the
/// newest bar) is named its time as the hand's would be, a projected one
/// included.
fn chart_point(pane: &dyn AnnotatedPane, anchor: &resolver::ResolvedAnchor) -> ChartPoint {
    let mut point = ChartPoint::at_time(anchor.point.bar, anchor.point.price, anchor.point.time_ms);
    if point.time_ms.is_none() {
        pane.stamp(&mut point);
    }
    point
}

/// The marks one placement intent left, or the refusal for the one that
/// failed; `anchors` is what each placement was given.
fn placed_all(
    effects: Vec<DrawingEffect>,
    tool: DrawingTool,
    anchors: usize,
) -> Result<Vec<(u64, String)>, ControlError> {
    effects
        .into_iter()
        .map(|effect| match effect {
            DrawingEffect::Placed { id, label } => Ok((id.0, label)),
            DrawingEffect::NotPlaced {
                failure: PlacementFailure::Unreadable,
                ..
            } => Err(capability_unavailable(
                "the placed annotation could not be read back",
            )),
            DrawingEffect::NotPlaced {
                failure: PlacementFailure::DraftInProgress,
                ..
            } => Err(refused(Refusal::DraftInProgress)),
            DrawingEffect::NotPlaced {
                failure: PlacementFailure::BandRefused,
                ..
            } => Err(ControlError::invalid_request(format!(
                "`{}` cannot hold that band; omit `band` or pick another tool",
                tool.name()
            ))),
            _ => Err(capability_unavailable(format!(
                "the `{}` tool did not complete from {anchors} anchor(s)",
                tool.name()
            ))),
        })
        .collect()
}

/// [`placed_all`] for an intent of exactly one placement.
fn placed(
    effects: Vec<DrawingEffect>,
    tool: DrawingTool,
    anchors: usize,
) -> Result<(u64, String), ControlError> {
    let [placement] = <[_; 1]>::try_from(placed_all(effects, tool, anchors)?)
        .map_err(|_| capability_unavailable("the placed annotation could not be read back"))?;
    Ok(placement)
}

/// The legs of the position plan `id` names, as it was placed.
fn position_readback(drawings: &Drawings<DrawingTool>, id: u64) -> Option<PositionPlanResult> {
    let drawing = drawings.items().iter().find(|drawing| drawing.id.0 == id)?;
    let plan = position_plan(drawing.tool, &drawing.points, drawing.payload.as_ref())?;
    let price = |value: f64| canonical_f64(value, ANNOTATION_PRICE_DECIMALS);
    Some(PositionPlanResult {
        entry: price(plan.entry)?,
        stop: price(plan.stop)?,
        target: price(plan.target)?,
        ratio: price(plan.ratio())?,
        measured: match plan.measured {
            PositionMeasured::Stop => PositionLeg::Stop,
            PositionMeasured::Target => PositionLeg::Target,
        },
    })
}

fn chart_result(
    (annotation_id, label): (u64, String),
    (tab_id, pane_id, side, band): (u64, u64, PaneSide, &DrawingBand),
    tool: DrawingTool,
    anchors: &[(Option<usize>, ChartPoint)],
    actor: &ActorContext,
) -> ChartAnnotationResult {
    let anchors = anchors
        .iter()
        .map(|(slot, point)| {
            let time = (point.time_ms, point.time_projected);
            chart_resolved_anchor(*slot, time, point.bar, point.price)
                .invariant("a validated anchor is finite and a market one has time")
        })
        .collect();
    ChartAnnotationResult {
        annotation_id: WireU64::new(annotation_id),
        tab_id: WireU64::new(tab_id),
        pane_id: WireU64::new(pane_id),
        pane_side: pane_side_dto(side),
        tool_id: tool.id().to_owned(),
        anchors,
        author: acting_author(actor),
        label,
        band: band_dto(band),
        position: None,
    }
}

fn journal<A: JournalAccess, T: Serialize>(
    access: &mut A,
    actor: &ActorContext,
    kind: &str,
    payload: &T,
) -> Result<(), ControlError> {
    let payload = serde_json::to_value(payload)
        .map_err(|error| ControlError::invalid_request(format!("annotation event: {error}")))?;
    let payload = json!({ "annotation": payload });
    access.record_event(NewEvent::by(ANNOTATE_MODULE_ID, kind, actor, payload));
    Ok(())
}

/// Which tab and pane an annotation addresses, defaulting to the chart the
/// trader is looking at.
fn resolve_target<H: AnnotateOwner + ?Sized>(
    app: &H,
    target: Option<&AnnotationTarget>,
) -> Result<(u64, PaneSide), ControlError> {
    let count = app.tab_count();
    if count == 0 {
        return Err(capability_unavailable("this window has no chart open"));
    }
    let named = target.and_then(|target| target.tab_id);
    let index = tab_index(app, named)?;
    // The active position can outlive a closing tab by a frame.
    let index = if named.is_none() {
        index.min(count - 1)
    } else {
        index
    };
    let side = match target.and_then(|target| target.pane_side) {
        None => app.drawing_side(index),
        Some(PaneSideDto::Flow) => PaneSide::Flow,
        Some(PaneSideDto::Time) => {
            let slot = target
                .and_then(|target| target.pane_slot)
                .map_or(0, |slot| slot.get() as usize);
            let open = app.time_pane_count(index);
            if slot >= open {
                return Err(capability_unavailable(format!(
                    "that tab has no time pane at slot {slot} ({open} open)"
                )));
            }
            PaneSide::Time(slot)
        }
    };
    Ok((app.tab_id_at(index), side))
}

/// The look a fresh object opens with on the target pane, read before the pane
/// is borrowed mutably.
fn opening_on<H: AnnotateOwner + ?Sized>(
    app: &H,
    tab_id: u64,
    side: PaneSide,
    tool: DrawingTool,
) -> Result<NewDrawing, ControlError> {
    let index = app
        .tab_position(tab_id)
        .ok_or_else(|| ControlError::invalid_request("the target tab closed"))?;
    Ok(app.new_drawing(index, side, tool))
}

fn target_pane<H: AnnotateOwner + ?Sized>(
    app: &mut H,
    tab_id: u64,
    side: PaneSide,
) -> Result<&mut dyn AnnotatedPane, ControlError> {
    let index = app
        .tab_position(tab_id)
        .ok_or_else(|| ControlError::invalid_request("the target tab closed"))?;
    let pane = app.pane_mut(index, side);
    if !pane.drawing_scope_ready() {
        return Err(capability_unavailable("drawing ownership is not ready"));
    }
    Ok(pane)
}

pub(crate) fn annotation_author<A: JournalAccess>(
    access: &A,
    actor: &ActorContext,
) -> Option<DrawingAuthor> {
    // A replay attributes to whoever the recorded run named.
    let (kind, client) = access
        .recorded_actor()
        .unwrap_or((actor.actor_kind, actor.client_name.as_str()));
    (kind != ActorKind::HumanUi).then(|| DrawingAuthor {
        actor_kind: actor_kind_name(kind).to_owned(),
        client_name: client.to_owned(),
    })
}

/// One pane read as the anchor resolver's series.
struct PaneSeries<'a> {
    tab: u64,
    pane: &'a dyn AnnotatedPane,
}

impl Series for PaneSeries<'_> {
    fn context(&self) -> RangeContext {
        RangeContext {
            owner: Owner {
                tab: self.tab,
                pane: self.pane.pane_id(),
                layout: self.pane.layout_id(),
            },
            revision: self.pane.pagination_revision(),
        }
    }
    fn slots(&self) -> usize {
        self.pane.slots()
    }
    fn slot_at_time(&self, time: i64) -> Option<usize> {
        self.pane.slot_at_time(time)
    }
    fn open_time(&self, slot: usize) -> Option<i64> {
        self.pane.slot_open_time(slot)
    }
    fn time_at_position(&self, bar: f32) -> Option<i64> {
        self.pane.anchor_time(bar)
    }
    fn draft_in_progress(&self) -> bool {
        self.pane.drawings().draft().is_some()
    }
}

/// v2's chart anchors, resolved against the pane's series.
fn resolve_chart(
    pane: &dyn AnnotatedPane,
    tab: u64,
    input: &ChartAnnotationInput,
    required: usize,
) -> Result<Vec<resolver::ResolvedAnchor>, ControlError> {
    let anchors = input
        .anchors
        .iter()
        .map(|anchor| {
            Ok(InputAnchor {
                bar: anchor.validation_bar(input.chart_reference.is_some())?,
                price: parse_price(&anchor.price)?,
                time_ms: anchor.time_unix_ms,
            })
        })
        .collect::<Result<Vec<_>, ControlError>>()?;
    let reference = input
        .chart_reference
        .map(|reference| resolver::ChartReference {
            pane_id: reference.pane_id.get(),
            revision: reference.series_revision.get(),
            layout_id: reference.layout_id.map(|id| id.get()),
        });
    resolver::resolve(&PaneSeries { tab, pane }, &anchors, reference, required).map_err(refused)
}

/// v1's time-only anchor: the slot a market time falls on, and the time that
/// slot opened.
fn slot_of(series: &impl Series, time_unix_ms: i64) -> Result<(usize, i64), ControlError> {
    if series.slots() == 0 {
        return Err(refused(Refusal::NoBars));
    }
    let slot = series
        .slot_at_time(time_unix_ms)
        .ok_or_else(|| refused(Refusal::NoCoveringBar))?;
    Ok((slot, series.open_time(slot).unwrap_or(time_unix_ms)))
}

/// One refusal, one answer, whichever wire version asked.
fn refused(refusal: Refusal) -> ControlError {
    let mut error = if refusal.is_unavailable() {
        capability_unavailable(refusal.message())
    } else {
        ControlError::invalid_request(refusal.message())
    };
    error
        .context
        .next_steps
        .extend(refusal.next_step().map(str::to_owned));
    error
}

/// A capability that exists but cannot act right now — a pane that is not
/// open, a chart with no bars yet. Retryable: the condition is the session's,
/// not the request's.
fn capability_unavailable(message: impl AsRef<str>) -> ControlError {
    known_error(codes::CAPABILITY_UNAVAILABLE, message, true)
}

/// The refusal that keeps this tier under the cockpit: an operator asked for
/// something only the trader's own hand may do.
fn permission_denied(message: impl AsRef<str>) -> ControlError {
    known_error(codes::PERMISSION_DENIED, message, false)
}

mod behaviours;
pub mod tools;
pub use behaviours::BEHAVIOURS;
pub use tools::READBACKS;
use tools::ToolCall;
#[cfg(test)]
#[path = "annotate_tests.rs"]
mod annotate_tests;
