use super::*;
use quantick_appearance::scene::{self, Ink};
use quantick_engine::bar_registry::definitions::{TICK, TIME, VOLUME};

const AT: Option<i64> = Some(5_000);

fn facts(link: Link) -> MarketFacts {
    MarketFacts {
        view: LaneView::Beside,
        link,
        setting: true,
        last_data_at: AT,
    }
}

/// A hold that has seen the print at [`AT`], and whether it is held.
fn settled(held: bool) -> MarketHold {
    MarketHold {
        held,
        closed_spell: held,
        seen_print_at: AT,
        ..MarketHold::default()
    }
}

fn held_after(hold: MarketHold, facts: MarketFacts) -> bool {
    next_hold(hold, facts).held
}

/// Each link, each view and each thing that forbids a start.
#[test]
fn it_starts_only_beside_on_quiet_or_offline_with_the_setting_on() {
    for (link, starts) in [
        (Link::Quiet, true),
        (Link::Offline, true),
        (Link::Attempting, false),
        (Link::Live, false),
        (Link::NoTransport, false),
    ] {
        assert_eq!(held_after(settled(false), facts(link)), starts, "{link:?}");
    }
    for link in [Link::Quiet, Link::Offline] {
        for view in [LaneView::CandlesOnly, LaneView::TapeOnly] {
            let alone = MarketFacts {
                view,
                ..facts(link)
            };
            assert!(!held_after(settled(false), alone), "{view:?}");
        }
        let off = MarketFacts {
            setting: false,
            ..facts(link)
        };
        assert!(!held_after(settled(false), off));
    }
}

/// The first print releases, whatever the link; a change of link alone never
/// does, so Offline to Attempting does not flicker.
#[test]
fn the_first_print_releases_and_a_link_change_does_not() {
    for link in [Link::Attempting, Link::Live, Link::Quiet, Link::Offline] {
        assert!(held_after(settled(true), facts(link)), "{link:?}");
    }
    for link in [Link::Attempting, Link::Live, Link::Quiet, Link::Offline] {
        let printed = MarketFacts {
            last_data_at: Some(6_000),
            ..facts(link)
        };
        assert!(!held_after(settled(true), printed), "{link:?}");
    }
}

/// A new timeline forgets its dates, which is not a print.
#[test]
fn a_timeline_that_forgot_its_prints_does_not_release() {
    let forgot = MarketFacts {
        last_data_at: None,
        ..facts(Link::Attempting)
    };
    assert!(held_after(settled(true), forgot));
}

/// Replay has no transport: never a fold, and a source switched under a hold
/// ends it.
#[test]
fn a_source_with_no_transport_never_folds() {
    assert!(!held_after(settled(false), facts(Link::NoTransport)));
    assert!(!held_after(settled(true), facts(Link::NoTransport)));
}

#[test]
fn turning_the_setting_off_releases_and_on_folds_again() {
    let off = MarketFacts {
        setting: false,
        ..facts(Link::Quiet)
    };
    let released = next_hold(settled(true), off);
    assert!(!released.held);
    assert!(next_hold(released, facts(Link::Quiet)).held, "still closed");
}

#[test]
fn a_view_change_releases() {
    for view in [LaneView::CandlesOnly, LaneView::TapeOnly] {
        let moved = MarketFacts {
            view,
            ..facts(Link::Attempting)
        };
        assert!(!held_after(settled(true), moved), "{view:?}");
    }
}

/// A hand opened it: it stays open through the rest of the spell, a retry
/// included, and folds again only at the next entry.
#[test]
fn a_hand_holds_it_off_until_the_next_entry() {
    let mut hold = settled(true);
    hold.stand_down();
    assert!(!hold.held && hold.stood_down);
    for link in [
        Link::Offline,
        Link::Attempting,
        Link::Offline,
        Link::Quiet,
        Link::Attempting,
        Link::Quiet,
    ] {
        hold = next_hold(hold, facts(link));
        assert!(!hold.held, "{link:?}: the same spell");
    }
    hold = next_hold(hold, facts(Link::Live));
    assert!(!hold.held && hold.stood_down, "open is not an entry");
    hold = next_hold(hold, facts(Link::Quiet));
    assert!(hold.held && !hold.stood_down, "the next entry");
}

/// A print ends a spell whatever the link it arrives under, so what follows
/// is an entry; and it never starts a hold on its own frame.
#[test]
fn a_print_ends_the_spell() {
    let mut hold = settled(true);
    hold.stand_down();
    hold = next_hold(
        hold,
        MarketFacts {
            last_data_at: Some(6_000),
            ..facts(Link::Attempting)
        },
    );
    assert!(!hold.closed_spell && !hold.held);
    let printed_quiet = MarketFacts {
        last_data_at: Some(7_000),
        ..facts(Link::Quiet)
    };
    assert!(!held_after(settled(false), printed_quiet));
    hold = next_hold(
        hold,
        MarketFacts {
            last_data_at: Some(6_000),
            ..facts(Link::Quiet)
        },
    );
    assert!(hold.held);
}

/// The hold is a display: through a whole hold the stored view and share stay
/// what the trader left, a side the trader closed is not taken over, and the
/// first print shows the band at the width it had.
#[test]
fn a_hold_leaves_the_stored_view_and_share_untouched() {
    let quiet = ConnectionState {
        link: Link::Quiet,
        feed: crate::connection_state::Stream::Idle,
        book: crate::connection_state::Book::Off,
        trades: crate::connection_state::Stream::Idle,
        last_connected_at: None,
        last_data_at: None,
        current_job: None,
    };
    let mut lane = LiveLaneStyle {
        width_share: 0.42,
        ..LiveLaneStyle::default()
    };
    let band = lane.resolved_width_px(1_000.0);
    lane.market_hold = next_for(&lane, quiet);
    assert!(lane.market_held());
    assert_eq!(lane.shown_view(), LaneView::CandlesOnly);
    assert_eq!(lane.view(), LaneView::Beside);
    assert_eq!(lane.width_share, 0.42);

    let printed = ConnectionState {
        last_data_at: AT,
        ..quiet
    };
    lane.market_hold = next_for(&lane, printed);
    assert!(!lane.market_held(), "the first print");
    assert_eq!(lane.shown_view(), LaneView::Beside);
    assert_eq!(lane.resolved_width_px(1_000.0), band, "the width it had");

    for view in [LaneView::CandlesOnly, LaneView::TapeOnly] {
        let mut closed = LiveLaneStyle::default();
        closed.set_view(view);
        closed.market_hold = next_for(&closed, quiet);
        assert!(!closed.market_held(), "{view:?}");
        assert_eq!(closed.view(), view);
    }
}

#[test]
fn the_seam_marks_a_closed_tape_that_is_on_screen() {
    for (view, link, shown) in [
        (LaneView::TapeOnly, Some(Link::Quiet), true),
        (LaneView::TapeOnly, Some(Link::Offline), true),
        (LaneView::Beside, Some(Link::Quiet), true),
        (LaneView::CandlesOnly, Some(Link::Quiet), false),
        (LaneView::TapeOnly, Some(Link::Live), false),
        (LaneView::TapeOnly, Some(Link::Attempting), true),
        (LaneView::TapeOnly, Some(Link::NoTransport), false),
        (LaneView::TapeOnly, None, true),
    ] {
        assert_eq!(seam_shown(view, link, None), shown, "{view:?} {link:?}");
        // Heat that has stopped while its book goes on is said on any link.
        let tape = view != LaneView::CandlesOnly;
        assert_eq!(
            seam_shown(view, link, Some(9_000)),
            tape,
            "{view:?} {link:?}, held"
        );
    }
}

fn state_printed_at(at: i64) -> ChartState {
    let mut state = ChartState::new(TICK.of(100));
    state.ingest_live(&quantick_engine::Trade {
        agg_id: 1,
        timestamp_ms: at,
        price: 100.into(),
        quantity: 1.into(),
        side: quantick_engine::Side::Buy,
    });
    state
}

/// A link delivering prints, and a replay, leave the window to the clock; the
/// other three hold it, on the last print's time.
#[test]
fn only_a_link_with_nothing_coming_holds_the_window() {
    let state = state_printed_at(100_000);
    for (link, holds) in [
        (Link::Live, false),
        (Link::NoTransport, false),
        (Link::Quiet, true),
        (Link::Attempting, true),
        (Link::Offline, true),
    ] {
        let hold = tape_hold(Some(link), &state, || 15_000);
        assert_eq!(hold.is_some(), holds, "{link:?}");
        if let Some(hold) = hold {
            assert_eq!(hold.last_print_ms, 100_000);
            assert_eq!(hold.window_end_ms(160_000), 106_750, "{link:?}");
        }
    }
    let empty = ChartState::new(TICK.of(100));
    let quiet = Some(Link::Quiet);
    assert_eq!(tape_hold(quiet, &empty, || 15_000), None, "no print yet");
}

/// A live tape pays nothing for the question: the window is not worked out.
#[test]
fn a_link_delivering_prints_never_asks_for_the_window() {
    let state = state_printed_at(100_000);
    for link in [Link::Live, Link::NoTransport] {
        let asked = || panic!("{link:?} asked for the window");
        assert_eq!(tape_hold(Some(link), &state, asked), None);
    }
}

/// A retry of a dead feed, not yet spoken and with no word to keep, stays held
/// and keeps its seam: neither walks on for two seconds and back.
#[test]
fn an_attempt_with_no_word_to_keep_holds_the_window_and_the_seam() {
    let state = state_printed_at(100_000);
    assert!(tape_hold(None, &state, || 15_000).is_some());
    assert!(seam_shown(LaneView::TapeOnly, None, None));
}

/// A transport blip, step by step: from Live it starts nothing, from Quiet it
/// ends nothing, and a tape a hand opened stays open.
#[test]
fn a_blip_cannot_move_the_fold() {
    let mut live = settled(false);
    for link in [Link::Live, Link::Attempting, Link::Live] {
        live = next_hold(live, facts(link));
        assert!(!live.held, "{link:?}");
    }
    let mut quiet = next_hold(settled(false), facts(Link::Quiet));
    let mut opened = quiet;
    opened.stand_down();
    for link in [Link::Attempting, Link::Quiet] {
        quiet = next_hold(quiet, facts(link));
        opened = next_hold(opened, facts(link));
        assert!(quiet.held, "{link:?}");
        assert!(!opened.held, "{link:?}");
    }
}

/// Only a synced book with an event past the cap is a book held.
#[test]
fn a_book_is_held_only_when_it_went_on_past_the_cap() {
    let cap = Some(10_000);
    assert_eq!(book_held_at(cap, Some(10_001), Book::Synced), Some(10_000));
    assert_eq!(book_held_at(cap, Some(10_000), Book::Synced), None, "at it");
    assert_eq!(book_held_at(cap, None, Book::Synced), None);
    assert_eq!(
        book_held_at(None, Some(10_001), Book::Synced),
        None,
        "no hold"
    );
    for book in [Book::Off, Book::Lost, Book::Connecting, Book::Idle] {
        assert_eq!(book_held_at(cap, Some(10_001), book), None, "{book:?}");
    }
}

#[test]
fn the_seams_two_lines_are_separate() {
    const UTC: TzOffset = TzOffset::new(0);
    let at = Some(3_723_000);
    let words = seam_words(Some("No trades on WIN"), at, UTC);
    assert_eq!(words.line.as_deref(), Some("No trades on WIN"));
    assert_eq!(words.book_held.as_deref(), Some("book held at 01:02:03"));
    let none = seam_words(None, None, UTC);
    assert_eq!((none.line, none.book_held), (None, None));
}

/// The seam at 200 of a side 300 wide: 100 of room less the padding fits 86.
const WIDE: Option<f32> = Some(80.0);
const TOO_WIDE: Option<f32> = Some(90.0);

fn plates(height: f32, widths: [Option<f32>; 2]) -> [Option<(f32, f32)>; 2] {
    seam_plates(200.0, 300.0, 0.0..=height, widths)
}

#[test]
fn both_lines_fit_and_stack_the_book_held_underneath() {
    let [line, held] = plates(400.0, [WIDE, WIDE]);
    let ((line_x, line_y), (held_x, held_y)) = (line.unwrap(), held.unwrap());
    assert_eq!(line_x, held_x);
    let plate = crate::pane_header::CAPSULE_HEIGHT_PX;
    assert!(line_y + plate <= held_y, "the book held is underneath");
    assert_eq!(line_y + held_y + plate, 400.0, "centred on the side");
}

#[test]
fn a_line_that_does_not_fit_leaves_the_other_centred() {
    let [line, held] = plates(400.0, [TOO_WIDE, WIDE]);
    assert_eq!(line, None);
    let (_, y) = held.expect("the book held fits on its own");
    let plate = crate::pane_header::CAPSULE_HEIGHT_PX;
    assert_eq!(y, 200.0 - plate / 2.0);
    let [line, held] = plates(400.0, [WIDE, TOO_WIDE]);
    assert!(line.is_some(), "the muted line fits on its own");
    assert_eq!(held, None);
}

#[test]
fn a_side_with_room_for_one_line_gives_it_to_the_book_held() {
    let plate = crate::pane_header::CAPSULE_HEIGHT_PX;
    let [line, held] = plates(plate + 1.0, [WIDE, WIDE]);
    assert_eq!(line, None);
    assert!(held.is_some());
}

#[test]
fn no_line_stands_when_neither_fits() {
    assert_eq!(plates(400.0, [TOO_WIDE, TOO_WIDE]), [None, None]);
    assert_eq!(plates(1.0, [WIDE, WIDE]), [None, None]);
    assert_eq!(plates(400.0, [None, None]), [None, None]);
}

/// Every run 80 wide and 14 tall, whatever its words.
struct Eighty;

impl TextMeasure for Eighty {
    fn measure(&self, _: &str, _: FontRole, _: f32) -> [f32; 2] {
        [80.0, 14.0]
    }
}

/// The dash stands once nothing is coming, and a book held on a first attempt
/// is said without it; each line rides its own casing plate while the
/// side is tall enough, and the plates drop on a short side.
#[test]
fn the_seam_dashes_and_plates_its_lines_while_the_side_has_room() {
    let lines = [Some("No trades on WIN"), Some("book held at 01:02:03")];
    let plate = crate::pane_header::CAPSULE_HEIGHT_PX;
    for (height, shown) in [
        (400.0, &["No trades on WIN", "book held at 01:02:03"][..]),
        (plate + 1.0, &["book held at 01:02:03"][..]),
        (1.0, &[][..]),
    ] {
        let scene = |link| seam_scene(200.0, [0.0, 0.0, 300.0, height], Some(link), lines, &Eighty);
        let prims = scene(Link::Quiet);
        assert_eq!(scene(Link::Live), prims[1..], "{height}: words, no dash");
        let dash = Stroke {
            width: 1.0,
            ink: Token::Amber.into(),
        };
        let seam = ScenePrim::Dashed(vec![[200.0, 0.0], [200.0, height]], dash, 4.0, 5.0);
        assert_eq!(prims.first(), Some(&seam), "{height}");
        assert_eq!(scene::texts(&prims).collect::<Vec<_>>(), shown, "{height}");
        let casing = Ink::from(Token::Casing);
        let plates = prims
            .iter()
            .filter(|prim| matches!(prim, ScenePrim::Rect(_, _, ink) if *ink == casing));
        assert_eq!(plates.count(), shown.len(), "{height}");
    }
}

/// Held, the seam stands at 55 % of the window and the tape never empties, a
/// minute on or an hour; the first print puts the window back on the clock.
#[test]
fn a_held_seam_parks_at_fifty_five_percent_and_the_first_print_frees_it() {
    let quiet = Some(Link::Quiet);
    let hold = tape_hold(quiet, &state_printed_at(100_000), || 15_000).unwrap();
    let tape = (0.0, 0.0, 1_000.0);
    for now in [106_750, 160_000, 3_700_000] {
        let end = hold.window_end_ms(now);
        let x = seam_x_px(tape, end, 100_000, 15_000).unwrap();
        assert!((x - 550.0).abs() < 0.5, "{now}: {x}");
    }
    let early = seam_x_px(tape, hold.window_end_ms(103_000), 100_000, 15_000).unwrap();
    assert!((early - 800.0).abs() < 0.5, "it walks there first: {early}");
    let freed = tape_hold(quiet, &state_printed_at(160_000), || 15_000).unwrap();
    assert_eq!(freed.window_end_ms(160_000), 160_000);
}

/// The line stands in the empty part or nowhere, and a held seam leaves room for
/// it where the one just after the last print does not.
#[test]
fn the_seams_line_shows_once_the_empty_part_has_room() {
    let words = 110.0;
    assert_eq!(seam_words_x(460.0, 500.0, words), None, "at the edge");
    let held = seam_words_x(275.0, 500.0, words).expect("45 % of the side");
    assert!(held > 275.0 && held + words < 500.0);
    assert!((held + words / 2.0 - 387.5).abs() < 0.01, "centred");
}

/// The tape's clock is the newest print's time, on every bar rule, whether a
/// bar is forming, just closed or still at the print before it.
#[test]
fn the_tape_clock_reads_the_newest_print_on_every_bar_rule() {
    use quantick_engine::{Side, Trade};
    for spec in [TICK.of(2), TIME.of(60_000), VOLUME.of(2)] {
        let mut state = ChartState::new(spec);
        assert_eq!(last_print_ms(&state), None, "{spec:?}");
        for (id, at) in [(1, 1_000), (2, 2_500), (3, 61_000), (4, 61_700)] {
            state.ingest_live(&Trade {
                agg_id: id,
                timestamp_ms: at,
                price: 100.into(),
                quantity: 1.into(),
                side: Side::Buy,
            });
            assert_eq!(last_print_ms(&state), Some(at), "{spec:?}");
            let bar = state.partial().or_else(|| state.bars().last());
            assert_eq!(bar.map(|bar| bar.close_time), Some(at), "{spec:?}");
        }
    }
}

/// An ordinary lane's window fills its side.
#[test]
fn an_ordinary_lanes_seam_spans_the_whole_side() {
    let config = quantick_orderflow::HeatmapConfig::default();
    let side = [100.0, 200.0, 300.0];
    assert_eq!(tape_seam_x(&config, side, (1_000, 500, 1_000)), Some(200.0));
}

#[test]
fn the_seam_stands_at_the_prints_age_along_the_window() {
    let tape = (100.0, 10.0, 200.0);
    assert_eq!(seam_x_px(tape, 1_000, 1_000, 1_000), Some(310.0), "at NOW");
    assert_eq!(seam_x_px(tape, 1_500, 1_000, 1_000), Some(210.0));
    assert_eq!(seam_x_px(tape, 9_000, 1_000, 1_000), Some(110.0), "older");
    assert_eq!(seam_x_px(tape, 500, 1_000, 1_000), Some(310.0), "no future");
    assert_eq!(seam_x_px(tape, 1_000, 1_000, 0), None);
}

/// Only a silent link says the market closed; a link that is down says it is
/// offline, and a retry keeps the last word.
#[test]
fn a_hold_over_a_link_that_is_down_is_offline() {
    let down = next_hold(settled(false), facts(Link::Offline));
    assert!(down.held && down.offline);
    let retrying = next_hold(down, facts(Link::Attempting));
    assert!(retrying.offline);
    assert!(!next_hold(retrying, facts(Link::Quiet)).offline);
}
