use serde_json::json;

use super::*;

#[test]
fn a_mark_off_screen_pins_to_the_edge_it_lies_beyond() {
    let scale = PriceScale::new(100.0, 200.0, 0.0, 400.0);
    let pane = Pane {
        across: [0.0, 500.0, 500.0, 560.0],
        scale: &scale,
        axis: &scale,
        pointer: None,
    };
    let dot = |y: i32| json!({ "shapes": [["circle", ["end", -9], y, 2, "bad"]] });
    let marks: Vec<_> = [150, 500, -50]
        .map(|price| json!({ "price": price, "on": dot(0), "above": dot(1), "below": dot(2) }))
        .into();
    let centres: Vec<_> = (lay(&marks, &pane, false, None, |_| String::new()).iter())
        .filter_map(|prim| match prim {
            ScenePrim::Circle(centre, ..) => Some(*centre),
            _ => None,
        })
        .collect();
    assert_eq!(centres, [[551.0, 200.0], [551.0, 7.0], [551.0, 396.0]]);
}
