use quantick_drawings::Unmeasured;
use serde_json::json;

use super::*;

#[test]
fn a_mark_off_screen_pins_to_the_edge_it_lies_beyond() {
    let scale = PriceScale::from_range(100.0, 200.0, 0.0, 400.0);
    let across = [0.0, 500.0, 500.0, 560.0];
    let dot = |y: i32| json!({ "shapes": [["circle", ["end", -9], y, 2, "bad"]] });
    let marks: Vec<_> = [150, 500, -50]
        .map(|price| json!({ "price": price, "on": dot(0), "above": dot(1), "below": dot(2) }))
        .into();
    let label = |_| String::new();
    let (drawing, _) = lay(
        &marks,
        across,
        [&scale, &scale],
        (None, false),
        None,
        label,
        &Unmeasured,
    );
    let centres: Vec<_> = (drawing.prims.iter())
        .filter_map(|prim| match prim {
            ScenePrim::Circle(centre, ..) => Some(*centre),
            _ => None,
        })
        .collect();
    assert_eq!(centres, [[551.0, 200.0], [551.0, 7.0], [551.0, 396.0]]);
}
