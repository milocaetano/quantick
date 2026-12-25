//! The read lists what the chart's composer paints: the same drawings, in the
//! same order, with the badge's counts, and the forming bar's set while one
//! is live. A pane with no script, or an address that names nothing, is
//! refused in words a caller can branch on.
use super::*;
use crate::analysis::AnalysisPaneEntry;
use crate::call::{answer, parse};
use crate::test_support::TabsWindow;
use quantick_chart::indicator_session::{IndicatorEvent, SlotId};
use quantick_control::annotation::PaneSideDto;
use quantick_drawings::{DrawingTool, Drawings};
use quantick_indicators::{
    Anchor, Area, DrawStatus, Drawing, IndicatorDescriptor, MAX_DRAWINGS_PER_KIND, ObjectSnapshot,
    PreviewFrame, Rgba8, Shape, TextAnchor, TextSize,
};
use serde_json::{Value, json};

struct Pane {
    id: u64,
    indicators: IndicatorViews,
    drawings: Drawings<DrawingTool>,
}

impl AnalysisPane for Pane {
    fn pane_id(&self) -> u64 {
        self.id
    }
    fn indicators(&self) -> &IndicatorViews {
        &self.indicators
    }
    fn drawings(&self) -> &Drawings<DrawingTool> {
        &self.drawings
    }
}

struct Tab(Vec<Pane>);

impl AnalysisTab for Tab {
    fn analysis_panes(&self) -> Vec<AnalysisPaneEntry<'_>> {
        (self.0.iter())
            .map(|pane| AnalysisPaneEntry {
                side: PaneSideDto::Time,
                pane,
            })
            .collect()
    }
}

/// Add a view of `kind` titled `title`, as the worker's first answer does.
fn add(views: &mut IndicatorViews, kind: &str, title: &str, overlay: bool) -> SlotId {
    let slot = views.allocate_slot(kind);
    views.apply(IndicatorEvent::Rebuilt {
        slot,
        descriptor: IndicatorDescriptor {
            title: title.to_owned(),
            short_title: None,
            overlay,
            plots: Vec::new(),
            inputs: Vec::new(),
            fills: Vec::new(),
        },
        columns: Vec::new(),
        bar_paint: Vec::new(),
        rows: 0,
        inputs: Vec::new(),
        stale: None,
    });
    slot
}

fn at(bar: i64, price: f64) -> Anchor {
    Anchor {
        bar,
        time: 60_000 * bar,
        price,
    }
}

fn line(key: &str, area: Area) -> Drawing {
    Drawing {
        key: key.to_owned(),
        kind: "line",
        area,
        shape: Shape::Line {
            from: at(3, 101.25),
            to: at(5, 101.25),
            color: Rgba8::opaque(255, 0, 0),
            width: 1.5,
            dashed: true,
        },
    }
}

/// The fixture script's set: one of each shape, refused twice and replaced
/// once.
fn drawn() -> ObjectSnapshot {
    let shapes = vec![
        line("level", Area::Trail),
        Drawing {
            key: "range".to_owned(),
            kind: "box",
            area: Area::Both,
            shape: Shape::Box {
                from: at(4, 102.0),
                to: at(5, 100.5),
                border: Rgba8::new(0, 128, 255, 255),
                fill: Rgba8::new(0, 128, 255, 64),
            },
        },
        Drawing {
            key: "t300000".to_owned(),
            kind: "text",
            area: Area::Tape,
            shape: Shape::Text {
                at: at(5, 102.0),
                text: "bar 105".to_owned(),
                color: Rgba8::opaque(255, 255, 255),
                size: TextSize::Large,
                anchor: TextAnchor::Below,
            },
        },
        Drawing {
            key: "high".to_owned(),
            kind: "circle",
            area: Area::Trail,
            shape: Shape::Circle {
                at: at(5, 102.0),
                radius: 5.0,
                color: Rgba8::opaque(0, 255, 0),
                filled: false,
            },
        },
    ];
    ObjectSnapshot::new(shapes, counted(4, 2, 1))
}

fn counted(kept: usize, refused: u64, replaced: u64) -> DrawStatus {
    DrawStatus {
        kept,
        limit: MAX_DRAWINGS_PER_KIND,
        refused,
        replaced,
    }
}

/// Tab 1, pane 7: an EMA and the fixture script, its drawings committed.
fn window() -> (TabsWindow<Tab>, SlotId) {
    let mut indicators = IndicatorViews::new();
    add(&mut indicators, "native.ema", "EMA", true);
    let slot = add(&mut indicators, "script.probe", "drawings probe", true);
    indicators.apply(IndicatorEvent::Objects {
        slot,
        objects: drawn(),
    });
    let pane = Pane {
        id: 7,
        indicators,
        drawings: Drawings::default(),
    };
    let bare = Pane {
        id: 8,
        indicators: IndicatorViews::new(),
        drawings: Drawings::default(),
    };
    (TabsWindow::new(vec![(1, Tab(vec![pane, bare]))]), slot)
}

fn request(window: &TabsWindow<Tab>, input: &Value) -> Result<Value, ControlError> {
    answer(&read(window, &parse(input)?)?)
}

fn views(window: &mut TabsWindow<Tab>) -> &mut IndicatorViews {
    &mut window.tabs[0].1.0[0].indicators
}

/// The set the chart's composer reads for `slot`, as the read spells it:
/// marked painted where [`objects_scene`] draws it, on the candle side.
///
/// [`objects_scene`]: quantick_chart::indicator_scene::objects_scene
fn painted(views: &IndicatorViews, slot: SlotId) -> Vec<wire::Drawing> {
    let view = views.all().iter().find(|view| view.slot == slot).unwrap();
    let drawn = |drawing: &Drawing| wire::drawing(drawing, drawing.area.on_trail());
    view.render_objects().drawings().map(drawn).collect()
}

#[test]
fn the_read_lists_the_drawings_and_counts_the_chart_paints() {
    let (mut window, slot) = window();
    let read = read(
        &window,
        &parse(&json!({"tab_id": "1", "pane_id": "7"})).unwrap(),
    )
    .unwrap();
    assert_eq!(read.scripts_total.get(), 1, "the EMA is no script");
    let script = &read.scripts[0];
    assert_eq!(script.slot_id.get(), slot.0);
    assert_eq!(
        (script.kind.as_str(), script.title.as_str()),
        ("script.probe", "drawings probe")
    );
    assert!(script.painted && !script.preview);
    assert_eq!(script.drawings, painted(views(&mut window), slot));
    let counts = [
        &script.kept,
        &script.limit,
        &script.refused,
        &script.replaced,
    ]
    .map(|n| n.get());
    assert_eq!(counts, [4, MAX_DRAWINGS_PER_KIND as u64, 2, 1]);
    assert_eq!(script.drawings_total.get(), 4);

    let wire = serde_json::to_value(&script.drawings).unwrap();
    assert_eq!(
        wire[0],
        json!({"key": "level", "area": "trail", "painted": true, "shape": {"kind": "line",
            "from": {"bar": 3, "time_unix_ms": 180_000, "price": "101.25"},
            "to": {"bar": 5, "time_unix_ms": 300_000, "price": "101.25"},
            "color": "#ff0000ff", "width": "1.5", "dashed": true}})
    );
    assert_eq!(wire[1]["shape"]["fill"], "#0080ff40");
    assert_eq!(
        (wire[2]["area"].as_str(), wire[2]["shape"]["size"].as_str()),
        (Some("tape"), Some("large"))
    );
    assert_eq!(wire[3]["shape"]["radius"], "5");
    let painted: Vec<bool> = script.drawings.iter().map(|d| d.painted).collect();
    assert_eq!(
        painted,
        [true, true, false, true],
        "the tape-only text is kept but not painted"
    );
}

/// While a bar forms the chart paints the preview's set in place of the
/// committed one, and the read follows it; a hidden script still lists what
/// it holds but says the chart does not paint it.
#[test]
fn the_read_follows_the_forming_set_and_says_when_nothing_is_painted() {
    let (mut window, slot) = window();
    let mut frame = PreviewFrame::new(Vec::new());
    frame.objects = Some(ObjectSnapshot::new(
        vec![line("forming", Area::Both)],
        counted(1, 3, 1),
    ));
    views(&mut window).apply(IndicatorEvent::Preview {
        slot,
        frame: Some(frame),
    });
    let input = json!({"tab_id": "1", "pane_id": "7"});
    let read = request(&window, &input).unwrap();
    let script = &read["scripts"][0];
    assert_eq!(script["preview"], true);
    assert_eq!(script["refused"], "3");
    assert_eq!(
        serde_json::to_value(painted(views(&mut window), slot)).unwrap(),
        script["drawings"]
    );
    assert_eq!(script["drawings"][0]["key"], "forming");

    views(&mut window).toggle_hidden(slot);
    let read = request(&window, &input).unwrap();
    assert_eq!(read["scripts"][0]["painted"], false);
    assert_eq!(read["scripts"][0]["drawings"][0]["painted"], false);
    assert_eq!(read["scripts"][0]["drawings_total"], "1");
}

fn reason(refusal: &ControlError) -> Option<&str> {
    refusal.context.details.as_ref()?["reason"].as_str()
}

#[test]
fn a_pane_with_no_script_or_an_unknown_address_is_refused() {
    let (window, _) = window();
    let refused = |input: Value| request(&window, &input).unwrap_err();

    let bare = refused(json!({"tab_id": "1", "pane_id": "8"}));
    assert_eq!(reason(&bare), Some("no_script"));
    assert!(bare.message.contains("pane 8 holds no script"));
    let ema = refused(json!({"tab_id": "1", "pane_id": "7", "slot_id": "0"}));
    assert_eq!(reason(&ema), Some("no_script"), "slot 0 is the EMA");
    let pane = refused(json!({"tab_id": "1", "pane_id": "9"}));
    assert_eq!(reason(&pane), Some("unknown_pane"));
    let tab = refused(json!({"tab_id": "4", "pane_id": "7"}));
    assert!(tab.message.contains("no open tab has id 4"));
    for refusal in [bare, ema, pane, tab] {
        assert_eq!(
            refusal.code.as_str(),
            quantick_control::error::codes::INVALID_REQUEST
        );
    }
}

/// Past the cap the answer lists [`MAX_DRAWINGS`] and the total, and an
/// offset pages the rest.
#[test]
fn a_long_list_is_capped_and_paged_by_offset() {
    let (mut window, slot) = window();
    let many: Vec<Drawing> = (0..600)
        .map(|n| line(&format!("k{n}"), Area::Trail))
        .collect();
    views(&mut window).apply(IndicatorEvent::Objects {
        slot,
        objects: ObjectSnapshot::new(many, counted(600, 0, 0)),
    });
    let first = request(&window, &json!({"tab_id": "1", "pane_id": "7"})).unwrap();
    let script = &first["scripts"][0];
    assert_eq!(script["drawings"].as_array().unwrap().len(), MAX_DRAWINGS);
    assert_eq!(script["drawings_total"], "600");

    let input =
        json!({"tab_id": "1", "pane_id": "7", "slot_id": slot.0.to_string(), "offset": "512"});
    let rest = request(&window, &input).unwrap();
    let drawings = rest["scripts"][0]["drawings"].as_array().unwrap();
    assert_eq!(drawings.len(), 88);
    assert_eq!(drawings[0]["key"], "k512");
}
