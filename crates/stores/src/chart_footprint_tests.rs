use super::*;

fn window(style: FootprintStyle, stacked: usize) -> FootprintConfig {
    FootprintConfig {
        style,
        stacked_count: stacked,
        ..FootprintConfig::default()
    }
}

#[test]
fn a_pinned_style_stays_while_every_other_knob_follows_the_window() {
    let first = window(FootprintStyle::Split, 3);
    let mut chart = ChartFootprint::default();
    assert_eq!(chart.resolve(&first), &first, "a fresh chart follows");
    chart.pin_current_style(&first);
    assert_eq!(chart.resolve(&first), &first, "pinning changes no pixel");
    assert!(!chart.is_own());

    let edited = window(FootprintStyle::Ladder, 5);
    chart.follow(&edited);
    assert_eq!(chart.resolve(&edited).style, FootprintStyle::Split);
    assert_eq!(chart.resolve(&edited).stacked_count, 5);
}

#[test]
fn a_chart_of_its_own_keeps_its_knobs_and_takes_a_style() {
    let first = window(FootprintStyle::Split, 3);
    let mut chart = ChartFootprint::default();
    chart.set_own(Some(window(FootprintStyle::Split, 2)));
    chart.pin_style(FootprintStyle::Ladder, &first);
    chart.follow(&window(FootprintStyle::Split, 9));
    assert!(chart.is_own());
    assert_eq!(chart.resolve(&first).style, FootprintStyle::Ladder);
    assert_eq!(chart.resolve(&first).stacked_count, 2);
    chart.set_own(None);
    assert_eq!(chart.resolve(&first), &first);
}
