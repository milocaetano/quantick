use super::*;
use crate::scratch_dir::ScratchDir;

#[test]
fn painter_calls_count_on_painter_receivers_only() {
    let source = "\
fn paint(ui: &mut egui::Ui, painter: &egui::Painter, ink: &Painter) {
    painter.rect_filled(rect, 2.0, fill);
    ui.painter().text(at, Align2::LEFT_TOP, \"label\", font, fill);
    ui.ctx().layer_painter(id)
        .line_segment([a, b], stroke);
    self.painter.galley(at, galley, fill);
    ink.circle_filled(at, 3.0, fill);
    let clip = painter.with_clip_rect(rect);
    clip.hline(range, y, stroke);
    p.add(shape);
    ui.add(egui::Slider::new(&mut value, 0.0..=1.0).text(\"opacity\"));
    ui.text_edit_singleline(&mut words);
    galley.text();
    let area = history.intersect(painter.clip_rect());
    area.rect(rest);
}
";
    assert_eq!(calls_of(source), 7);
}

#[test]
fn shapes_and_mesh_pushes_count_once_each() {
    let source = "\
fn paint(painter: &egui::Painter) {
    painter.add(egui::Shape::convex_polygon(points, ink, egui::Stroke::NONE));
    let triangle = egui::Shape::convex_polygon(points, ink, egui::Stroke::NONE);
    let vertex = egui::epaint::Vertex { pos, uv, color };
    let mut mesh = egui::Mesh::default();
    mesh.colored_vertex(at, ink);
    mesh.add_triangle(0, 1, 2);
    let headless = quantick_appearance::scene::Mesh::default();
    let other = Mesh::default();
}
fn shape() -> egui::Shape {
    unreachable!()
}
";
    // The painter call, the free polygon, the vertex, the egui mesh and its
    // two pushes; the polygon inside `painter.add` is that call, and neither
    // the headless mesh nor a return type paints.
    assert_eq!(calls_of(source), 6);
}

#[test]
fn test_code_comments_and_strings_are_not_counted() {
    let source = "\
// painter.rect_filled(rect, 0.0, fill);
fn label() -> &'static str {
    \"painter.text(at, anchor, words, font, ink)\"
}
#[cfg(test)]
mod tests {
    fn paint(painter: &egui::Painter) {
        painter.rect_filled(rect, 0.0, fill);
    }
}
";
    assert_eq!(calls_of(source), 0);
}

fn tree(files: &[(&str, &str)], baseline: &str) -> ScratchDir {
    let root = ScratchDir::new("direct-paint");
    fs::create_dir_all(root.join("crates/ui-egui/src/app/tests")).unwrap();
    fs::create_dir_all(root.join("crates/guards")).unwrap();
    for (path, source) in files {
        fs::write(root.join(path), source).unwrap();
    }
    crate::guard_manifest::write_section(root.path(), BASELINE_FILE, POLICY.section, baseline)
        .unwrap();
    root
}

const PAINTS_TWICE: &str = "fn f(painter: &Painter) { painter.rect(r); painter.text(t); }\n";
const PAINTS_ONCE: &str = "fn f(painter: &Painter) { painter.rect(r); }\n";
const AT_TWO: &str = "!budget 2\ncrates/ui-egui/src/chart.rs 2\n";

#[test]
fn the_backend_and_test_files_are_not_counted() {
    let root = tree(
        &[
            ("crates/ui-egui/src/chart.rs", PAINTS_TWICE),
            ("crates/ui-egui/src/scene_painter.rs", PAINTS_TWICE),
            ("crates/ui-egui/src/app/tests/app_tests.rs", PAINTS_TWICE),
            ("crates/ui-egui/src/chart_tests.rs", PAINTS_TWICE),
        ],
        AT_TWO,
    );
    assert_eq!(measured(&root).unwrap(), 2);
    assert!(check(&root).is_empty());
    assert!(check_file(&root, BACKEND).is_empty());
}

#[test]
fn a_file_painting_more_fails_naming_the_scene_painter() {
    let root = tree(
        &[(
            "crates/ui-egui/src/chart.rs",
            "fn f(p: &Painter) { p.rect(r); p.text(t); p.line(l); }\n",
        )],
        AT_TWO,
    );
    let findings = check(&root);
    assert!(
        findings.iter().any(|f| f
            .line
            .contains("chart.rs: 3 direct painter calls, ceiling 2")),
        "{:?}",
        findings.iter().map(|f| &f.line).collect::<Vec<_>>()
    );
    assert!(findings[0].remedy.contains("scene_painter.rs"));
    assert_eq!(
        check_file(&root, "crates/ui-egui/src/chart.rs").len(),
        1,
        "the edit-time check sees the same growth"
    );
}

#[test]
fn a_new_file_that_paints_fails() {
    let root = tree(
        &[
            ("crates/ui-egui/src/chart.rs", PAINTS_TWICE),
            ("crates/ui-egui/src/fresh.rs", PAINTS_ONCE),
        ],
        AT_TWO,
    );
    let findings = check(&root);
    assert_eq!(findings.len(), 1, "{:?}", findings.iter().map(|f| &f.line));
    assert!(
        findings[0]
            .line
            .contains("fresh.rs: 1 direct painter calls")
    );
    assert!(findings[0].line.contains("absent from the baseline"));
    assert_eq!(check_file(&root, "crates/ui-egui/src/fresh.rs").len(), 1);
}

#[test]
fn a_fall_asks_for_tighten_and_tighten_writes_it() {
    let root = tree(&[("crates/ui-egui/src/chart.rs", PAINTS_ONCE)], AT_TWO);
    let findings = check(&root);
    assert!(
        findings.iter().any(|f| f.line.contains("tighten")),
        "{:?}",
        findings.iter().map(|f| &f.line).collect::<Vec<_>>()
    );
    tighten(&root).unwrap();
    assert!(check(&root).is_empty());
    let raises = fs::read_dir(root.join(POLICY.raises_dir()))
        .unwrap()
        .count();
    assert_eq!(raises, 1, "the cut is a fragment, never a baseline edit");
}
