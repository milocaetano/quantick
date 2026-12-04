//! Seeding a draft: the refusals that keep the trader's work in progress,
//! and the one opening look the seeded draft wears.

use crate::{
    ChartPoint, DRAWING_TOOLS, DrawingBand, DrawingStyle, DrawingTool, Drawings, NewDrawing,
};

fn tool(id: &str) -> DrawingTool {
    DRAWING_TOOLS
        .into_iter()
        .find(|tool| tool.id() == id)
        .expect("registered test tool")
}

fn opening(tool: DrawingTool) -> NewDrawing {
    let mut style = DrawingStyle::default();
    style.width_px += 3.0;
    NewDrawing::explicit(style, tool.default_payload())
}

#[test]
fn a_seed_drafts_its_points_unless_a_draft_stands_or_they_finish_the_object() {
    let channel = tool("parallel-channel");
    let points = |count: usize| -> Vec<ChartPoint> {
        (0..count)
            .map(|bar| ChartPoint::at(bar as f32, 1.0))
            .collect()
    };
    // (row, tool, a draft already held, points seeded, seeded)
    let rows = [
        ("two of three anchors", channel, false, 2, true),
        ("a draft already held", channel, true, 2, false),
        ("enough points to finish", channel, false, 3, false),
        ("a freehand tool", tool("brush"), false, 2, false),
    ];
    for (row, tool, held, count, seeded) in rows {
        let mut drawings = Drawings::default();
        if held {
            assert!(!drawings.place(tool, ChartPoint::at(9.0, 2.0)), "{row}");
        }
        let draft_before = drawings.draft_len();
        let points = points(count);
        assert_eq!(
            drawings.seed_draft(tool, &DrawingBand::Price, &points, opening(tool)),
            seeded,
            "{row}"
        );
        if seeded {
            let draft = drawings.draft().expect(row);
            assert_eq!(draft.points, points, "{row}");
            assert_eq!(draft.style, opening(tool).style, "{row}");
        } else {
            assert_eq!(drawings.draft_len(), draft_before, "{row}: draft untouched");
            assert!(drawings.items().is_empty(), "{row}: nothing placed");
        }
    }
}
