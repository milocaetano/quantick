//! Pointer meaning and current UI selection projections.

use crate::app::TabsPort;
use eframe::egui::{Pos2, pos2};
use quantick_control::wire::WireU64;
use quantick_control_handlers::interaction::{InteractionLens, journaled_trade_selection};

pub(crate) use quantick_control_handlers::wire::interaction::{
    CursorSnapshot, DrawingHitSnapshot, PaperTradeSelectionSnapshot, PointerSnapshot,
    SelectionSnapshot,
};

use crate::{
    pane::{ChartPane, ControlDrawingHit, ControlPointerHit, PaneSide},
    shell::Tab,
};

use super::{
    chart::{self, BarStateDto},
    scene,
    types::{
        SCREEN_DECIMAL_PLACES, available, canonical_f64, finite_f32, unavailable, visible_panes,
        wire_usize,
    },
};

impl<P: TabsPort + ?Sized> InteractionLens<P> for super::registry::Lens {
    fn cursor(host: &P) -> CursorSnapshot {
        active_cursor(host)
    }
    fn selection(host: &P) -> SelectionSnapshot {
        selection_snapshot(host)
    }
}

const AXIS_DECIMAL_PLACES: u32 = 10;

fn active_cursor<P: TabsPort + ?Sized>(app: &P) -> CursorSnapshot {
    let reads = app.tab_reads();
    cursor_snapshot(active_tab(app), reads.tabs().active_id(), reads.config())
}

/// What is under the pointer on `tab`, whose stable id is `tab_id`.
pub(crate) fn cursor_snapshot(
    tab: &Tab,
    tab_id: u64,
    config: &crate::config::AppConfig,
) -> CursorSnapshot {
    let focused_side = tab.focused_side();
    let focused_pane = tab.pane(focused_side);
    let pointer = visible_panes(tab).into_iter().find_map(|(pane, side)| {
        pane.hit_test()
            .control_pointer_hit()
            .map(|hit| pointer_snapshot(config, tab_id, tab, pane, side, hit))
    });
    let pointer_availability = if pointer.is_some() {
        available()
    } else {
        unavailable("pointer_is_not_over_a_painted_chart")
    };
    CursorSnapshot {
        active_tab_id: WireU64::new(tab_id),
        focused_pane_id: WireU64::new(focused_pane.id),
        focused_pane_side: quantick_control_handlers::tab_doors::pane_side_dto(focused_side),
        pointer,
        pointer_availability,
        semantic_scene: available(),
    }
}

fn pointer_snapshot(
    config: &crate::config::AppConfig,
    tab_id: u64,
    tab: &Tab,
    pane: &ChartPane,
    side: PaneSide,
    hit: ControlPointerHit,
) -> PointerSnapshot {
    let bar = hit.slot.zip(hit.bar.as_ref()).map(|(slot, bar)| {
        let state = if slot < pane.closed_slots() {
            BarStateDto::Closed
        } else {
            BarStateDto::InProgress
        };
        chart::bar_snapshot(tab, pane, slot, bar, state, config)
    });
    let axis_value = hit
        .axis_value
        .and_then(|value| canonical_f64(value, AXIS_DECIMAL_PLACES));
    let pointer_position = pos2(hit.screen_x_px, hit.screen_y_px);
    let drawing = hit
        .drawing
        .map(|drawing| drawing_hit_snapshot(pane, side, false, drawing))
        .or_else(|| shared_drawing_hit(tab, pane, side, pointer_position));
    PointerSnapshot {
        tab_id: WireU64::new(tab_id),
        pane_id: WireU64::new(pane.id),
        pane_side: quantick_control_handlers::tab_doors::pane_side_dto(side),
        pane_focused: tab.focused_side() == side,
        feed_id: tab.core.feed_id.clone(),
        symbol: tab.core.symbol.clone(),
        screen_x_px: finite_f32(hit.screen_x_px, SCREEN_DECIMAL_PLACES),
        screen_y_px: finite_f32(hit.screen_y_px, SCREEN_DECIMAL_PLACES),
        band: hit.band,
        price: (hit.axis_unit == "price")
            .then(|| axis_value.clone())
            .flatten(),
        axis_value,
        axis_unit: hit.axis_unit,
        slot: hit.slot.map(wire_usize),
        bar,
        flow_cell: hit.flow_cell.map(flow_cell_snapshot),
        drawing,
        // The scene's own identifier for this canvas, produced by the scene:
        // the control the pointer resolves to and the control the scene lists
        // are one string from one place, so they cannot drift apart.
        control_id: Some(scene::pane_canvas_control_id(pane.id)),
        control_id_availability: available(),
    }
}

/// The zero-allocation identity of the selection, compared by the frame
/// emitter every frame; [`selection_snapshot`] is the owned projection an
/// event or a capture carries, built only when this changed.
pub(crate) use quantick_control_handlers::semantic::SelectionIdentity;

pub(crate) fn selection_identity<P: TabsPort + ?Sized>(app: &P) -> SelectionIdentity {
    let tab = active_tab(app);
    let focused_side = tab.focused_side();
    let drawing_pane = tab.pane(tab.drawing_side());
    SelectionIdentity {
        active_tab_id: app.tab_reads().tabs().active_id(),
        focused_pane_id: tab.pane(focused_side).id,
        focused_pane_side: focused_side,
        drawing: drawing_pane
            .drawings
            .selected()
            .and_then(|index| drawing_pane.drawings.items().get(index))
            .map(|drawing| (drawing_pane.id, drawing.id.0)),
        paper_trade_row: tab.paper.account().report.selected_trade(),
        journaled_trade: journaled_trade_selection(tab.paper.account().report.chart_pick()),
    }
}

pub(crate) fn selection_snapshot<P: TabsPort + ?Sized>(app: &P) -> SelectionSnapshot {
    let tab = active_tab(app);
    let focused_side = tab.focused_side();
    let focused_pane = tab.pane(focused_side);
    let drawing_side = tab.drawing_side();
    let drawing_pane = tab.pane(drawing_side);
    let drawing = drawing_pane
        .drawings
        .selected()
        .and_then(|index| {
            drawing_pane
                .drawings
                .items()
                .get(index)
                .map(|drawing| (index, drawing))
        })
        .map(|(index, drawing)| {
            let side = quantick_control_handlers::tab_doors::pane_side_dto(drawing_side);
            drawing_selection(drawing_pane.id, side, index, drawing)
        });
    SelectionSnapshot {
        active_tab_id: WireU64::new(app.tab_reads().tabs().active_id()),
        focused_pane_id: WireU64::new(focused_pane.id),
        focused_pane_side: quantick_control_handlers::tab_doors::pane_side_dto(focused_side),
        drawing,
        paper_trade_row: (tab.paper.account().report.selected_trade()).map(|row_index| {
            PaperTradeSelectionSnapshot {
                row_index: wire_usize(row_index),
                provenance: "paper_trading_session_ledger".to_owned(),
            }
        }),
        journaled_trade: journaled_trade_selection(tab.paper.account().report.chart_pick()),
        event_row: unavailable("event_stream_selection_is_not_available"),
    }
}

fn drawing_hit_snapshot(
    owner: &ChartPane,
    owner_side: PaneSide,
    mirrored: bool,
    hit: ControlDrawingHit,
) -> DrawingHitSnapshot {
    DrawingHitSnapshot {
        owner_pane_id: WireU64::new(owner.id),
        owner_pane_side: quantick_control_handlers::tab_doors::pane_side_dto(owner_side),
        mirrored,
        drawing_id: WireU64::new(hit.id.0),
        tool_id: hit.tool_id.to_owned(),
        label: hit.label,
        user_label_present: hit.user_label_present,
        handle_index: hit.handle_index.map(wire_usize),
        selected: hit.selected,
        locked: hit.locked,
    }
}

pub(crate) use quantick_control_handlers::wire::interaction::flow_cell_snapshot;

pub(crate) use quantick_control_handlers::analysis::{drawing_band_name, drawing_selection};

fn active_tab<P: TabsPort + ?Sized>(app: &P) -> &Tab {
    &app.tab_reads().tabs()[app.tab_reads().active_tab_index()]
}

fn shared_drawing_hit(
    tab: &Tab,
    pane: &ChartPane,
    side: PaneSide,
    position: Pos2,
) -> Option<DrawingHitSnapshot> {
    // Every other pane of the tab may own the mark under the pointer — with a
    // context stack there is more than one other, and the first hit wins in
    // the order the tab walks its panes.
    let (owner, owner_side, index, handle_index) = tab
        .panes()
        .filter(|(_, owner_side)| *owner_side != side)
        .find_map(|(owner, owner_side)| {
            pane.hit_test()
                .shared_pick(&owner.drawings, position)
                .map(|(index, handle)| (owner, owner_side, index, handle))
        })?;
    let drawing = owner.drawings.items().get(index)?;
    Some(drawing_hit_snapshot(
        owner,
        owner_side,
        true,
        ControlDrawingHit {
            id: drawing.id,
            tool_id: drawing.tool.id(),
            label: drawing.public_label(index),
            user_label_present: drawing.has_typed_name(),
            handle_index,
            selected: owner.drawings.selected() == Some(index),
            locked: drawing.locked,
        },
    ))
}
