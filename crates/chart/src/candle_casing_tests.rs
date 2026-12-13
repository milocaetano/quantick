use super::*;
use crate::candle_pixels::DeviceRect;

#[test]
fn the_plates_grow_the_body_and_span_the_wick_by_the_width() {
    let geometry = CandleGeometry {
        body: PixelRect {
            left: 10.0,
            right: 16.0,
            top: 40.0,
            bottom: 60.0,
        },
        upper_wick: Some(VerticalSegment {
            x: 13.0,
            top: 20.0,
            bottom: 40.0,
        }),
        lower_wick: None,
    };
    let [body, wick] = candle_casing(&geometry, 13.0, 1.5);
    assert_eq!(
        (body.left, body.right, body.top, body.bottom),
        (8.5, 17.5, 38.5, 61.5)
    );
    assert_eq!(
        (wick.left, wick.right, wick.top, wick.bottom),
        (11.0, 15.0, 18.5, 61.5)
    );
}

/// A whole-pixel candle's plates hug the device pixels it was placed on.
#[test]
fn whole_pixel_plates_hug_the_placed_pixels() {
    let rect = |left, top, right, bottom| DeviceRect {
        left,
        top,
        right,
        bottom,
    };
    let pixels = CandlePixels {
        body: rect(20, 80, 32, 120),
        solid: false,
        fill: None,
        bands: [None; 4],
        upper_wick: Some(rect(25, 40, 27, 80)),
        lower_wick: None,
    };
    let [body, wick] = pixel_casing(&pixels, 2.0, 1.5);
    assert_eq!(
        (body.left, body.right, body.top, body.bottom),
        (8.5, 17.5, 38.5, 61.5)
    );
    assert_eq!(
        (wick.left, wick.right, wick.top, wick.bottom),
        (11.0, 15.0, 18.5, 61.5)
    );
}

/// A hidden wick, or one painted fully transparent, lays no plate.
#[test]
fn a_hidden_wick_lays_no_plate() {
    let geometry = CandleGeometry {
        body: PixelRect {
            left: 10.0,
            right: 16.0,
            top: 40.0,
            bottom: 60.0,
        },
        upper_wick: Some(VerticalSegment {
            x: 13.0,
            top: 20.0,
            bottom: 40.0,
        }),
        lower_wick: None,
    };
    let laid = LaidCandle::Geometry(geometry);
    let paint = |wick| ResolvedCandlePaint {
        fill: Some([0, 0, 0, 255]),
        outline: [0; 4],
        wick,
        outline_width: 1.0,
        wick_width: 1.0,
        corner_radius: 0.0,
        min_body_height: 1.0,
    };
    let plates = |wick| bar_casing(&laid, 13.0, &paint(wick), (1.0, 1.5)).map(|p| p.is_some());
    assert_eq!(plates(Some([0, 0, 0, 255])), [true, true]);
    assert_eq!(plates(Some([0, 0, 0, 0])), [true, false]);
    assert_eq!(plates(None), [true, false]);
}
