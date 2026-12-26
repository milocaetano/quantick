use super::*;

const ALL: [Mark; 7] = [
    Mark::Heat,
    Mark::Matched,
    Mark::Unattributed,
    Mark::Gap,
    Mark::Buy,
    Mark::Sell,
    Mark::Both,
];

/// Every mark keeps its row; its family on either side and its own switch
/// decide whether it reads on.
#[test]
fn every_mark_has_a_row_and_reads_off_when_nothing_draws_it() {
    type Edit = fn(&mut OrderflowRenderStyle);
    let cases: [(&str, Edit, bool, &[Mark]); 9] = [
        ("everything on", |_| {}, false, &ALL),
        (
            "own switches",
            |s| (s.show_liquidity, s.show_sell, s.show_unattributed) = (false, false, false),
            false,
            &[Mark::Matched, Mark::Gap, Mark::Buy],
        ),
        (
            "the notch off keeps the arc",
            |s| (s.show_aligned, s.show_gaps, s.show_buy) = (false, false, false),
            false,
            &[Mark::Heat, Mark::Matched, Mark::Unattributed, Mark::Sell],
        ),
        (
            "both reductions off",
            |s| (s.show_aligned, s.show_unattributed) = (false, false),
            false,
            &[Mark::Heat, Mark::Gap, Mark::Buy, Mark::Sell, Mark::Both],
        ),
        (
            "FLOW draws the candles' trades whatever the tape's bubbles do",
            |s| (s.aggression_layer, s.lane_aggression_layer) = (false, false),
            true,
            &ALL,
        ),
        (
            "FLOW reads no side switch",
            |s| (s.show_buy, s.show_sell) = (false, false),
            true,
            &ALL,
        ),
        (
            "no book",
            |s| (s.depth_layer, s.lane_depth_layer) = (false, false),
            false,
            &[Mark::Buy, Mark::Sell, Mark::Both],
        ),
        (
            "no trades",
            |s| (s.aggression_layer, s.lane_aggression_layer) = (false, false),
            false,
            &[Mark::Heat, Mark::Matched, Mark::Unattributed, Mark::Gap],
        ),
        (
            "the tape alone",
            |s| (s.depth_layer, s.aggression_layer) = (false, false),
            false,
            &ALL,
        ),
    ];
    for (name, edit, flow, want) in cases {
        let mut style = OrderflowRenderStyle::default();
        edit(&mut style);
        let rows: Vec<_> = mark_rows(&style, flow, 1)
            .into_iter()
            .flat_map(|(_, rows)| rows)
            .collect();
        let listed: Vec<_> = rows.iter().map(|row| row.mark).collect();
        assert_eq!(listed, ALL, "{name}: no row leaves");
        let on: Vec<_> = rows.iter().filter(|r| r.on).map(|r| r.mark).collect();
        assert_eq!(on, want, "{name}");
    }
}

/// The words claim no more than the data: no reduction is called a
/// cancellation, a match is not a cause, and a grouped book says so.
#[test]
fn the_words_keep_to_what_the_data_shows() {
    let words = |multiple| {
        let [(_, book), (_, trades)] = mark_rows(&OrderflowRenderStyle::default(), false, multiple);
        let rows = book.into_iter().chain(trades);
        rows.map(|row| (row.name, row.says)).collect::<Vec<_>>()
    };
    let native = words(1);
    assert!(
        native
            .iter()
            .all(|(name, says)| !format!("{name} {says}").to_lowercase().contains("cancel"))
    );
    assert!(native[1].1.contains("not proof"), "{:?}", native[1]);
    assert_eq!(native[2].0, "Unattributed L2 reduction");
    assert!(!native[0].1.contains("joins"));
    assert!(words(5)[0].1.contains("joins 5 price steps"));
}
