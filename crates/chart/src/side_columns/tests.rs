use super::*;
use quantick_appearance::ResolvedTheme;
use quantick_appearance::scene::testkit::FixedMeasure;

/// "+ columns" in 10 pt at half an em a character, with its room either side.
const WHOLE_DOOR_PX: f32 = 9.0 * 5.0 + 12.0;
const SHORT_DOOR_PX: f32 = 5.0 + 12.0;

fn strip(left: f32, right: f32) -> FlowRect {
    FlowRect {
        left,
        top: 0.0,
        right,
        bottom: 400.0,
    }
}

fn time_row(right: f32) -> FlowRect {
    FlowRect {
        left: 0.0,
        top: 400.0,
        right,
        bottom: 420.0,
    }
}

fn boxes(strip: FlowRect, shown: impl Fn(ChartLayer) -> bool) -> Vec<(&'static str, f32, f32)> {
    (places(strip, shown).iter())
        .map(|place| (place.column.name, place.rect.left, place.rect.right))
        .collect()
}

#[test]
fn every_column_is_named_wide_and_switched_by_a_layer_of_its_own() {
    for (index, column) in COLUMNS.iter().enumerate() {
        assert!(column.width_px > 0.0 && !column.name.is_empty());
        let twin = COLUMNS[..index]
            .iter()
            .any(|other| other.layer.id() == column.layer.id() || other.name == column.name);
        assert!(!twin, "{} repeats a column", column.name);
    }
    let layers = ChartLayer::ALL.into_iter().chain(extension_layers());
    quantick_layers::LayerRegistry::new(layers).expect("columns register beside the built-ins");
    assert!(
        !listed_alone(ChartLayer::LiveStrip),
        "it keeps its menu row"
    );
}

#[test]
fn the_candle_column_alone_is_the_strip_it_always_was() {
    let live = |layer| layer == ChartLayer::LiveStrip;
    assert_eq!(width(live), candle::LIVE_STRIP_WIDTH_PX);
    assert_eq!(boxes(strip(300.0, 384.0), live), [("candle", 300.0, 384.0)]);
    assert_eq!(width(|_| false), 0.0);
    assert_eq!(boxes(strip(300.0, 384.0), |_| false), []);
}

#[test]
fn a_cramped_strip_narrows_the_leftmost_column_then_drops_it() {
    let every = width(|_| true);
    let row = |room: f32| boxes(strip(500.0 - room, 500.0), |_| true);
    assert_eq!(
        row(every),
        [("book now", 500.0 - every, 416.0), ("candle", 416.0, 500.0)]
    );
    assert_eq!(
        row(100.0),
        [("book now", 400.0, 416.0), ("candle", 416.0, 500.0)]
    );
    assert_eq!(row(84.0), [("candle", 416.0, 500.0)]);
    assert_eq!(row(30.0), [("candle", 470.0, 500.0)]);
}

#[test]
fn the_door_stands_left_of_the_columns_and_gives_way_as_the_row_narrows() {
    let place = |left, right| places(strip(left, right), |layer| layer == ChartLayer::LiveStrip);
    let chip = |left| {
        Some(FlowRect {
            left,
            right: left + 40.0,
            ..time_row(0.0)
        })
    };
    // (row, candles end, columns, chip) to (the door's edges, the names written)
    for (what, row, candles, columns, chip, door, names) in [
        (
            "beside the tape",
            500.0,
            416.0,
            place(416.0, 500.0),
            None,
            Some((416.0 - WHOLE_DOOR_PX, 416.0)),
            1,
        ),
        (
            "without a tape the names have no row to stand on",
            416.0,
            416.0,
            place(416.0, 500.0),
            None,
            Some((416.0 - WHOLE_DOOR_PX, 416.0)),
            0,
        ),
        (
            "no column shown",
            500.0,
            500.0,
            vec![],
            None,
            Some((500.0 - WHOLE_DOOR_PX, 500.0)),
            0,
        ),
        (
            "narrow candles leave the short door",
            200.0,
            116.0,
            place(116.0, 200.0),
            None,
            Some((116.0 - SHORT_DOOR_PX, 116.0)),
            1,
        ),
        (
            "the way back to live covers the name, not the door",
            500.0,
            416.0,
            place(416.0, 500.0),
            chip(455.0),
            Some((416.0 - WHOLE_DOOR_PX, 416.0)),
            0,
        ),
        (
            "and moves the door where they would meet",
            500.0,
            500.0,
            vec![],
            chip(455.0),
            Some((455.0 - WHOLE_DOOR_PX, 455.0)),
            0,
        ),
        ("no room at all", 90.0, 10.0, vec![], None, None, 0),
    ] {
        let laid = column_row(
            &ColumnRowInputs {
                strip: time_row(row),
                candles_right: candles,
                places: &columns,
                chip,
            },
            &FixedMeasure,
        );
        let edges = laid.as_ref().map(|row| (row.door.left, row.door.right));
        assert_eq!(edges, door, "{what}");
        let words = laid.map_or(0, |row| {
            row_prims(&row, false, &ResolvedTheme::default()).len()
        });
        assert_eq!(words, usize::from(door.is_some()) + names, "{what}");
    }
}

#[test]
fn the_close_mark_stays_inside_its_column_or_is_not_there() {
    let column = strip(416.0, 500.0);
    let mark = close_mark(column).expect("room for a mark");
    assert_eq!(mark.intersect(column), mark);
    assert_eq!(close_mark(strip(400.0, 416.0)), None);
}
