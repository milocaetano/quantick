//! What a frame painted, read back the one way tests ask: every string, nested
//! shape lists included, in paint order.

use eframe::egui;

/// Every string the frame painted, panels and chart alike.
pub(crate) fn painted_text(output: &egui::FullOutput) -> Vec<String> {
    (painted_texts_at(output).into_iter())
        .map(|(text, _)| text)
        .collect()
}

/// Every string the frame painted with its visual centre, in paint order.
pub(crate) fn painted_texts_at(output: &egui::FullOutput) -> Vec<(String, egui::Pos2)> {
    fn walk(shape: &egui::Shape, found: &mut Vec<(String, egui::Pos2)>) {
        match shape {
            egui::Shape::Text(text) => {
                let center = text.visual_bounding_rect().center();
                found.push((text.galley.text().to_owned(), center));
            }
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| walk(shape, found)),
            _ => {}
        }
    }
    let mut found = Vec::new();
    for clipped in &output.shapes {
        walk(&clipped.shape, &mut found);
    }
    found
}

/// The visual centre of the first painted string that is exactly `wanted`.
pub(crate) fn painted_text_center(output: &egui::FullOutput, wanted: &str) -> Option<egui::Pos2> {
    (painted_texts_at(output).into_iter())
        .find(|(text, _)| text == wanted)
        .map(|(_, center)| center)
}
