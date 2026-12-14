use super::*;
#[test]
fn partial_marker_height_grows_with_reduction_fraction() {
    let band = EventBand {
        x: 50.0,
        top: 10.0,
        bottom: 30.0,
    };
    let quiet = marker_band(band, 0.1, false);
    let strong = marker_band(band, 0.8, false);
    assert!(quiet.height() < strong.height());
    assert!(strong.height() < band.height());
    assert_eq!(marker_band(band, 0.2, true).height(), band.height());
}
