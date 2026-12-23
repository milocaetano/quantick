use super::*;
use rust_decimal::Decimal;

const ROW: RowKey = (true, 7);
const OTHER: RowKey = (false, 9);
const SPAN: (f64, f64) = (0.2, 0.3);

fn scope(multiple: i64) -> Scope {
    let window = PriceWindow::new(Decimal::from(100), Decimal::from(200 * multiple));
    assert!(window.is_some());
    let grouping = EffectiveGrouping {
        base_width: Decimal::ONE,
        multiple: 1,
        bucket_width: Decimal::ONE,
    };
    (grouping, window)
}

fn ink(level: u8) -> PremultipliedRgba {
    PremultipliedRgba::from_premultiplied([level, level, level, level])
}

/// The alpha byte of `row` after one more frame asking for `targets`.
fn frame(glide: &StripGlide, targets: &[(RowKey, u8)]) -> BTreeMap<u64, u8> {
    let asked = targets
        .iter()
        .map(|&(key, level)| (key, (SPAN, ink(level))));
    (glide.step(scope(1), asked).into_iter())
        .map(|(rows, colour)| (rows.0.to_bits(), colour.a()))
        .collect()
}

fn shown(glide: &StripGlide, targets: &[(RowKey, u8)]) -> Option<u8> {
    frame(glide, targets).get(&SPAN.0.to_bits()).copied()
}

/// The first frame, and the first after a pan, a zoom or a regrouping, paints
/// the book as it is: nothing fades in from black.
#[test]
fn rows_read_anew_are_painted_at_once() {
    let glide = StripGlide::default();
    assert_eq!(shown(&glide, &[(ROW, 200)]), Some(200));
    let moved = glide.step(scope(2), [(ROW, (SPAN, ink(90)))]);
    assert_eq!(moved, vec![(SPAN, ink(90))]);
}

/// A wall that appears reads within 100 ms (six frames at sixty a second) and
/// never passes through a darker colour than the one it left.
#[test]
fn a_change_glides_from_the_colour_on_screen_and_arrives() {
    let glide = StripGlide::default();
    shown(&glide, &[(ROW, 40)]);
    let mut last = 40;
    for frame in 1..=6 {
        let now = shown(&glide, &[(ROW, 240)]).unwrap();
        assert!(now > last && now <= 240, "frame {frame}: {last} then {now}");
        last = now;
    }
    assert!(
        last >= 40 + 180,
        "ninety per cent of the way in six frames: {last}"
    );
    for _ in 0..12 {
        last = shown(&glide, &[(ROW, 240)]).unwrap();
    }
    assert_eq!(last, 240, "it arrives, and a still book stops moving");
    assert_eq!(shown(&glide, &[(ROW, 240)]), Some(240));
}

/// An update during a glide goes on from the colour on screen: no restart
/// from the old colour, no jump to the new one.
#[test]
fn an_update_during_a_glide_goes_on_from_where_it_is() {
    let glide = StripGlide::default();
    shown(&glide, &[(ROW, 40)]);
    let up = shown(&glide, &[(ROW, 240)]).unwrap();
    let back = shown(&glide, &[(ROW, 40)]).unwrap();
    assert!(up > 40 && up < 240, "{up}");
    assert!(back < up && back > 40, "from {up} towards 40: {back}");
}

/// A level that is pulled fades out and is then forgotten; one that appears
/// fades in; neither moves the row beside it.
#[test]
fn a_pulled_level_fades_out_and_a_new_one_fades_in() {
    let glide = StripGlide::default();
    frame(&glide, &[(ROW, 200)]);
    let after = frame(&glide, &[(OTHER, 200)]);
    let key = SPAN.0.to_bits();
    assert_eq!(after.len(), 1, "both rows share a span in this fixture");
    assert!(after[&key] > 0 && after[&key] < 200);
    let mut frames = 0;
    while glide.0.borrow().rows.contains_key(&ROW) {
        frame(&glide, &[(OTHER, 200)]);
        frames += 1;
        assert!(frames < 40, "the pulled row never left");
    }
    assert_eq!(glide.0.borrow().rows.len(), 1);
    assert_eq!(shown(&glide, &[(OTHER, 200)]), Some(200));
}

/// A row whose side changes, as the spread moves over it, goes on from the
/// colour on screen: one row, never thinner than it was.
#[test]
fn a_row_that_changes_side_never_thins() {
    let glide = StripGlide::default();
    frame(&glide, &[((false, 7), 200)]);
    for pass in 0..4 {
        let after = frame(&glide, &[((true, 7), 200)]);
        assert_eq!(after.len(), 1, "pass {pass}");
        assert_eq!(
            glide.0.borrow().rows.len(),
            1,
            "pass {pass}: the old side is gone"
        );
        assert_eq!(after[&SPAN.0.to_bits()], 200, "pass {pass}");
    }
}

/// A strip that was not painted for a while comes back as the book is.
#[test]
fn a_strip_painted_again_starts_from_the_book() {
    let glide = StripGlide::default();
    shown(&glide, &[(ROW, 200)]);
    glide.rest();
    assert_eq!(shown(&glide, &[(ROW, 60)]), Some(60));
}
