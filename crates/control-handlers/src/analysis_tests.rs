//! The drawings scope lists what each pane shows: a mark on all timeframes
//! that another layout owns is held for merges, never listed there.
use super::*;
use quantick_drawings::{
    ChartPoint, DRAWING_TOOLS, DrawingBand, DrawingScope, DrawingStyle, NewDrawing,
};
use quantick_workspace::layout_document::LayoutId;
use serde_json::json;

use crate::test_support::TabsWindow;

const LEVELS: LayoutId = LayoutId(1);
const FLOWS: LayoutId = LayoutId(2);

struct Pane {
    indicators: IndicatorViews,
    drawings: Drawings<DrawingTool>,
}

impl Pane {
    fn on(&self, side: PaneSideDto) -> AnalysisPane<'_> {
        AnalysisPane {
            side,
            pane_id: 7,
            indicators: &self.indicators,
            drawings: &self.drawings,
        }
    }
}

fn pane(drawings: Drawings<DrawingTool>) -> Pane {
    Pane {
        indicators: IndicatorViews::default(),
        drawings,
    }
}

/// The revision key of a pane holding `drawings`.
fn revised(drawings: Drawings<DrawingTool>) -> PaneAnalysisRevisionKey {
    pane_revision(&pane(drawings).on(PaneSideDto::Flow))
}

/// A dated level on all timeframes, owned by the store's layout.
fn level(drawings: &mut Drawings<DrawingTool>, price: f64) {
    let tool = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "horizontal-line")
        .unwrap();
    let point = ChartPoint::at_time(3.0, price, Some(1_700_000_000_000));
    let fresh =
        |tool: DrawingTool| NewDrawing::explicit(DrawingStyle::default(), tool.default_payload());
    assert!(drawings.place_with(tool, &DrawingBand::Price, point, fresh));
    let index = drawings.items().len() - 1;
    let before = drawings.items()[index].clone();
    drawings.items_mut()[index].set_scope(DrawingScope::AllCharts);
    drawings.record_edit_of(index, before);
}

/// The same marks as a pane on `layout` holds them.
fn held_on(layout: LayoutId, owner: &Drawings<DrawingTool>) -> Drawings<DrawingTool> {
    let mut held = Drawings::default();
    held.set_layout(Some(layout));
    held.adopt(owner.items().iter().cloned());
    held
}

#[test]
fn a_pane_lists_only_the_marks_its_layout_shows_and_reads_all_windows() {
    let mut drawings = Drawings::default();
    drawings.set_layout(Some(LEVELS));
    level(&mut drawings, 100.0);
    level(&mut drawings, 90.0);
    assert!(drawings.set_all_windows_at(1, true));
    let mut held = held_on(FLOWS, &drawings);
    held.select(Some(1));

    let owner = pane_drawings(&pane(drawings).on(PaneSideDto::Time));
    assert_eq!(owner.drawing_count.get(), 2);
    assert!(!owner.drawings[0].all_windows);
    assert!(owner.drawings[1].all_windows);
    assert_eq!(
        owner.drawings[0].layout_id.map(WireU64::get),
        Some(LEVELS.0)
    );

    let other = pane_drawings(&pane(held).on(PaneSideDto::Flow));
    assert_eq!(
        other.drawing_count.get(),
        1,
        "the other layout's mark is not listed"
    );
    assert_eq!(other.drawings.len(), 1);
    assert!(other.drawings[0].all_windows);
    assert_eq!(
        other.selected_index.map(WireU64::get),
        Some(0),
        "the selection names its row"
    );
}

/// The revision moves when the listed rows do, and only then: a mark the pane
/// holds for merges and does not show moves nothing, and one that comes into
/// the list, or the layout the list is for, moves it.
#[test]
fn the_revision_follows_the_listed_rows_and_not_the_held_ones() {
    let mut owner = Drawings::default();
    owner.set_layout(Some(LEVELS));
    level(&mut owner, 100.0);
    let mut held = held_on(FLOWS, &owner);
    let quiet = revised(held_on(FLOWS, &owner));
    assert!(quiet.drawings.is_empty(), "nothing listed");

    held.set_locked_at(0, true);
    assert_eq!(revised(held), quiet, "a held mark's lock lists nothing");

    assert!(owner.set_all_windows_at(0, true));
    let mut shown = held_on(FLOWS, &owner);
    let listed = revised(held_on(FLOWS, &owner));
    assert_ne!(listed, quiet, "a mark that comes into the list moves it");
    assert_eq!(listed.drawings.len(), 1);

    shown.set_layout(Some(LEVELS));
    assert_ne!(
        revised(shown),
        listed,
        "and so does the layout it lists for"
    );
}

/// One tab: its panes, each with its side.
struct Tab(Vec<(PaneSideDto, Pane)>);

impl AnalysisTab for Tab {
    fn analysis_panes(&self) -> Vec<AnalysisPane<'_>> {
        self.0.iter().map(|(side, pane)| pane.on(*side)).collect()
    }
}

/// The drawings scope walks the open tabs in screen order under their ids,
/// each pane with its side, and publishes the magnet the window lends.
#[test]
fn the_drawings_scope_reads_each_open_tab_and_the_rails_magnet() {
    let mut marks = Drawings::default();
    level(&mut marks, 100.0);
    let mut window = TabsWindow::new(vec![
        (
            4,
            Tab(vec![
                (PaneSideDto::Flow, pane(Drawings::default())),
                (PaneSideDto::Time, pane(marks)),
            ]),
        ),
        (9, Tab(Vec::new())),
    ]);
    window.magnet = true;

    let snapshot = drawings_snapshot(&window);
    assert!(snapshot.magnet);
    let ids: Vec<u64> = snapshot.tabs.iter().map(|tab| tab.tab_id.get()).collect();
    assert_eq!(ids, [4, 9]);
    let panes: Vec<(PaneSideDto, u64)> = snapshot.tabs[0]
        .panes
        .iter()
        .map(|pane| (pane.side, pane.drawing_count.get()))
        .collect();
    assert_eq!(panes, [(PaneSideDto::Flow, 0), (PaneSideDto::Time, 1)]);

    let (magnet, keys) = revision(&window);
    assert!(magnet);
    assert_eq!(
        keys.iter().map(|key| key.tab_id).collect::<Vec<_>>(),
        [4, 9]
    );
}

#[test]
fn a_selected_drawing_reads_its_pane_band_and_scope() {
    let mut drawings = Drawings::default();
    level(&mut drawings, 100.0);
    let drawing = &drawings.items()[0];
    let read = drawing_selection(7, PaneSideDto::Flow, 0, drawing);
    assert_eq!(read.pane_id.get(), 7);
    assert_eq!(read.pane_side, PaneSideDto::Flow);
    assert_eq!(read.drawing_id.get(), drawing.id.0);
    assert_eq!(read.tool_id, "horizontal-line");
    assert_eq!(read.label, drawing.public_label(0));
    assert_eq!(
        (read.band.as_str(), read.scope.as_str()),
        ("price", "all_charts")
    );
    assert!(
        read.annotation_band.is_some(),
        "a price mark has a value axis"
    );
    assert!(!read.locked && !read.hidden && !read.foreign_market && !read.off_series);
}

/// The indicators scope reads a rebuilt indicator's descriptor, newest
/// committed reading and inputs, every number as an exact string.
#[test]
fn a_pane_lists_each_indicator_with_its_inputs_and_latest_reading() {
    use quantick_indicators::{IndicatorDescriptor, InputSpec, PlotId, PlotSpec, PlotStyle, Rgba8};
    let mut pane = pane(Drawings::default());
    let slot = pane.indicators.allocate_slot("native.ema");
    let descriptor = IndicatorDescriptor {
        title: "EMA".to_owned(),
        short_title: Some("ema".to_owned()),
        overlay: true,
        plots: vec![PlotSpec {
            id: PlotId::new(0),
            title: "EMA".to_owned(),
            style: PlotStyle::Line,
            base_color: Rgba8::opaque(1, 2, 3),
            width: 1.0,
            offset: 0,
            marker: None,
        }],
        fills: Vec::new(),
        inputs: vec![InputSpec::Int {
            name: "len".to_owned(),
            title: "Length".to_owned(),
            default: 9,
            min: Some(1),
            max: Some(500),
            step: Some(1),
            options: Vec::new(),
        }],
    };
    let columns = vec![vec![1.5, 2.25, 3.125]];
    (pane.indicators).apply(crate::test_support::rebuilt(slot, descriptor, columns));

    let read = pane_indicators(&pane.on(PaneSideDto::Flow));
    let wire = serde_json::to_value(&read).expect("the pane serializes");
    assert_eq!(wire["indicator_count"], "1");
    assert_eq!(wire["indicators_truncated"], false);
    let indicator = &wire["indicators"][0];
    assert_eq!(indicator["kind"], "native.ema");
    assert_eq!(
        indicator["source_kind"], "native",
        "a native kernel's diagnostics are ours, not the trader's"
    );
    assert_eq!(
        (&indicator["title"], &indicator["short_title"]),
        (&json!("EMA"), &json!("ema"))
    );
    assert_eq!(indicator["overlay"], true);
    assert_eq!(indicator["committed_bar_count"], "3");
    assert!(indicator["failure"].is_null(), "a clean evaluation");
    let plot = &indicator["plots"][0];
    assert_eq!(
        (&plot["style"], &plot["base_color"]),
        (&json!("line"), &json!("#010203ff"))
    );
    assert_eq!(
        plot["latest_value"], "3.125",
        "the newest committed reading crosses as an exact decimal string"
    );
    let input = &indicator["inputs"][0];
    assert_eq!(
        [
            &input["name"],
            &input["title"],
            &input["kind"],
            &input["default"]
        ],
        [&json!("len"), &json!("Length"), &json!("int"), &json!("9")]
    );
    assert_eq!(input["text_present"], false, "an int holds no free text");
}

/// The listing says that a mark was named, and where it sits, and never
/// what the trader wrote: neither the typed name nor a note's own words.
/// "Hide all" is the pane's own switch, read beside each mark's eye.
#[test]
fn the_listing_says_a_mark_was_named_without_its_text_and_reads_hide_all() {
    const NAME: &str = "CANARY_NAME_C:\\Users\\Trader\\secret";
    const WORDS: &str = "CANARY_NOTE_inline words";
    let mut drawings = Drawings::default();
    level(&mut drawings, 100.0);
    drawings.rename_at(0, NAME);
    let note = DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == "text")
        .unwrap();
    let point = ChartPoint::at_time(4.0, 95.0, Some(1_700_000_000_000));
    let fresh =
        |tool: DrawingTool| NewDrawing::explicit(DrawingStyle::default(), tool.default_payload());
    assert!(drawings.place_with(note, &DrawingBand::Price, point, fresh));
    let payload = drawings.items_mut()[1].payload.as_any_mut();
    let text = payload.downcast_mut::<quantick_drawings::TextPayload>();
    text.expect("a note carries text").text = WORDS.to_owned();

    let mut shown = pane(drawings);
    let listed = pane_drawings(&shown.on(PaneSideDto::Flow));
    assert_eq!(
        listed
            .drawings
            .iter()
            .map(|mark| mark.tool_id.as_str())
            .collect::<Vec<_>>(),
        ["horizontal-line", "text"],
        "the note is listed, so its words had a way to cross"
    );
    let wire = serde_json::to_string(&listed).expect("the pane serializes");
    assert!(!wire.contains(NAME), "the typed name never crosses");
    assert!(!wire.contains(WORDS), "the note's words never cross");
    let mark = &listed.drawings[0];
    assert_eq!(mark.tool_id, "horizontal-line");
    assert_eq!(
        (mark.scope.as_str(), mark.band.as_str()),
        ("all_charts", "price")
    );
    assert!(mark.user_label_present, "named, without saying what");
    assert!(mark.author.is_none(), "placed by hand: no other author");
    assert!(!listed.layer_hidden && !mark.hidden, "drawn");

    shown.drawings.set_all_hidden(true);
    let hidden = pane_drawings(&shown.on(PaneSideDto::Flow));
    assert!(hidden.layer_hidden, "the pane says its whole layer is off");
    assert!(
        !hidden.drawings[0].hidden,
        "without rewriting each mark's own eye, which `show all` restores"
    );
}
