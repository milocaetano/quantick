use super::*;

#[test]
fn push_row_appends_across_all_columns() {
    let mut buffer = PlotBuffer::new(2);
    buffer.push_row(&[1.0, 10.0]);
    buffer.push_row(&[2.0, 20.0]);
    assert_eq!(buffer.len(), 2);
    assert_eq!(buffer.column(PlotId::new(0)), &[1.0, 2.0]);
    assert_eq!(buffer.column(PlotId::new(1)), &[10.0, 20.0]);
    assert_eq!(buffer.value(PlotId::new(1), 0), 10.0);
    assert!(buffer.value(PlotId::new(1), 5).is_nan());
}

#[test]
#[should_panic(expected = "2 values but 3 plots")]
fn wrong_row_shape_is_rejected_loudly() {
    let mut buffer = PlotBuffer::new(3);
    buffer.push_row(&[1.0, 2.0]);
}

#[test]
fn zero_plot_indicators_still_count_rows() {
    let mut buffer = PlotBuffer::new(0);
    buffer.push_row(&[]);
    buffer.push_row(&[]);
    assert_eq!(buffer.len(), 2, "rows exist even with no plot columns");
    buffer.clear();
    assert!(buffer.is_empty());
}

#[test]
fn clear_keeps_the_layout() {
    let mut buffer = PlotBuffer::new(1);
    buffer.push_row(&[1.0]);
    buffer.clear();
    assert!(buffer.is_empty());
    assert_eq!(buffer.plot_count(), 1);
}

#[test]
fn an_indicator_that_never_paints_carries_no_paint_channel() {
    let mut buffer = PlotBuffer::new(1);
    buffer.push_row(&[1.0]);
    buffer.push_row(&[2.0]);
    assert!(!buffer.paints_any(), "no bar asked for paint");
    assert_eq!(buffer.bar_paint(0), None);
    assert_eq!(buffer.bar_paint(1), None);
}

#[test]
fn paint_lands_on_its_own_bar_and_the_gaps_read_as_none() {
    let red = Rgba8::opaque(255, 0, 0);
    let mut buffer = PlotBuffer::new(1);
    buffer.push_row_painted(&[1.0], None);
    buffer.push_row_painted(&[2.0], Some(red));
    buffer.push_row_painted(&[3.0], None);
    assert_eq!(buffer.len(), 3);
    assert!(buffer.paints_any());
    assert_eq!(buffer.bar_paint(0), None, "before the first painted bar");
    assert_eq!(buffer.bar_paint(1), Some(red));
    assert_eq!(buffer.bar_paint(2), None, "after it, unpainted again");
    assert_eq!(buffer.bar_paint(99), None, "past history entirely");
}

#[test]
fn painting_leaves_the_plot_columns_alone() {
    // The channel rides beside the values; it must not shift them.
    let mut buffer = PlotBuffer::new(2);
    buffer.push_row_painted(&[1.0, 10.0], Some(Rgba8::opaque(0, 255, 0)));
    buffer.push_row_painted(&[2.0, 20.0], None);
    assert_eq!(buffer.column(PlotId::new(0)), &[1.0, 2.0]);
    assert_eq!(buffer.column(PlotId::new(1)), &[10.0, 20.0]);
}

#[test]
fn clear_drops_the_paint_channel_too() {
    let mut buffer = PlotBuffer::new(1);
    buffer.push_row_painted(&[1.0], Some(Rgba8::opaque(255, 0, 0)));
    buffer.clear();
    assert!(!buffer.paints_any(), "a replay starts unpainted");
    assert_eq!(buffer.bar_paint(0), None);
}

#[test]
fn fully_transparent_paint_reads_as_no_paint() {
    // Both put zero pixels on screen, so collapsing them loses nothing —
    // and it is what keeps the channel four bytes a bar.
    let mut buffer = PlotBuffer::new(1);
    buffer.push_row_painted(&[1.0], Some(Rgba8::new(0, 0, 0, 0)));
    assert_eq!(buffer.bar_paint(0), None);
}

#[test]
fn a_fresh_preview_frame_asks_for_no_paint() {
    assert_eq!(PreviewFrame::new(vec![1.0]).paint, None);
}

#[test]
fn the_last_request_in_the_stack_wins() {
    let red = Rgba8::opaque(255, 0, 0);
    let blue = Rgba8::opaque(0, 0, 255);
    assert_eq!(resolve_bar_paint([Some(red), Some(blue)]), Some(blue));
    assert_eq!(
        resolve_bar_paint([Some(red), None]),
        Some(red),
        "the top of the stack asking for nothing uncovers the one below"
    );
    assert_eq!(resolve_bar_paint([None, None]), None);
    assert_eq!(resolve_bar_paint(Vec::new()), None, "an empty chart");
}

fn spec(index: usize, title: &str) -> PlotSpec {
    PlotSpec {
        id: PlotId::new(index),
        title: title.to_owned(),
        style: PlotStyle::Line,
        base_color: Rgba8::opaque(255, 255, 255),
        width: 1.0,
        offset: 0,
        marker: None,
    }
}

#[test]
fn for_plots_sizes_the_buffer_from_the_declared_specs() {
    let plots = vec![spec(0, "upper"), spec(1, "lower")];
    let buffer = PlotBuffer::for_plots(&plots);
    assert_eq!(buffer.plot_count(), plots.len());
}

#[test]
#[should_panic(expected = "sits at position")]
fn for_plots_rejects_an_id_that_disagrees_with_its_position() {
    // The golden writer takes headers from iteration order and values from
    // `spec.id`; a disagreement would label a column with another's title.
    let plots = vec![spec(0, "upper"), spec(0, "lower")];
    let _ = PlotBuffer::for_plots(&plots);
}

#[test]
fn rgba8_round_trips_through_u32() {
    let c = Rgba8::new(0x12, 0x34, 0x56, 0x78);
    assert_eq!(c.to_u32(), 0x1234_5678);
    assert_eq!(Rgba8::from_u32(0x1234_5678), c);
    assert_eq!(Rgba8::opaque(1, 2, 3).a, 255);
}
