//! Home driven by real input: the strip's first tab and its shortcuts.
use super::*;
use quantick_control_handlers::home_tab::show_home;

mod home_tab_navigation;
mod home_tab_paint_and_logo;
mod home_tab_shortcuts_and_commands;

const WINDOW: egui::Vec2 = egui::vec2(1400.0, 760.0);
const CTRL_SHIFT: egui::Modifiers = egui::Modifiers::CTRL.plus(egui::Modifiers::SHIFT);

fn frame(app: &mut QuantickApp, ctx: &egui::Context) -> egui::FullOutput {
    run_frame_sized(app, ctx, WINDOW, Vec::new(), egui::Modifiers::NONE)
}

fn press(app: &mut QuantickApp, ctx: &egui::Context, key: egui::Key, modifiers: egui::Modifiers) {
    run_frame_sized(
        app,
        ctx,
        WINDOW,
        vec![key_press_with(key, modifiers)],
        modifiers,
    );
    frame(app, ctx);
}

fn on_home(app: &QuantickApp) -> bool {
    app.chrome.title_bar.surface.is_home()
}

fn home_rect(app: &QuantickApp) -> egui::Rect {
    app.chrome
        .title_bar
        .strip
        .home
        .expect("the Home tab is painted")
}

fn chip_rect(app: &QuantickApp, index: usize) -> egui::Rect {
    let tabs = &app.chrome.title_bar.strip.tabs;
    tabs.iter()
        .find(|(at, _)| *at == index)
        .expect("chip is painted")
        .1
}

fn preset_layout(index: usize) -> CanvasLayout {
    CanvasLayout::from_preset(&crate::canvas_layout::LAYOUT_PRESETS[index])
}

fn two_tabs(app: &mut QuantickApp, ctx: &egui::Context) -> TabEnds {
    let second = open_second_tab(app, ctx, "ETHUSDT");
    frame(app, ctx);
    second
}

/// The first painted image, which is the Home tab's Q.
fn logo_mesh(output: &egui::FullOutput) -> &egui::Mesh {
    output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Mesh(mesh) if mesh.texture_id != egui::TextureId::default() => Some(mesh),
            _ => None,
        })
        .expect("the logo is painted")
}

/// The Q is untinted at full opacity, and shows the logo's Q and nothing else.
fn assert_plain_q(output: &egui::FullOutput, state: &str) {
    let mesh = logo_mesh(output);
    let white = mesh
        .vertices
        .iter()
        .all(|v| v.color == egui::Color32::WHITE);
    assert!(white, "{state}: {:?}", mesh.vertices[0].color);
    let uv = egui::Rect::from_points(&mesh.vertices.iter().map(|v| v.uv).collect::<Vec<_>>());
    let whole = egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0));
    assert_eq!(uv, whole, "{state}: the whole q-bare frame");
}

/// The painted galley whose whole text is `wanted`.
fn painted_text<'a>(output: &'a egui::FullOutput, wanted: &str) -> &'a egui::epaint::TextShape {
    fn walk<'a>(shape: &'a egui::Shape, wanted: &str) -> Option<&'a egui::epaint::TextShape> {
        match shape {
            egui::Shape::Text(text) if text.galley.text() == wanted => Some(text),
            egui::Shape::Vec(shapes) => shapes.iter().find_map(|shape| walk(shape, wanted)),
            _ => None,
        }
    }
    output
        .shapes
        .iter()
        .find_map(|clipped| walk(&clipped.shape, wanted))
        .unwrap_or_else(|| panic!("{wanted:?} is painted"))
}

/// The wordmark's two halves' colours: (`uan`, `tick`).
fn wordmark_colors(output: &egui::FullOutput) -> (egui::Color32, egui::Color32) {
    (
        painted_text(output, "uan").fallback_color,
        painted_text(output, "tick").fallback_color,
    )
}

/// The Home tab's own widget, to focus it directly rather than by Tab order.
fn home_widget(ctx: &egui::Context, home: egui::Rect) -> egui::Id {
    ctx.viewport(|viewport| {
        let passes = [&viewport.this_pass, &viewport.prev_pass];
        let mut widgets = passes
            .into_iter()
            .flat_map(|pass| pass.widgets.layers().flat_map(|(_, rects)| rects.iter()));
        widgets
            .find(|widget| widget.sense.is_focusable() && widget.rect == home)
            .map(|widget| widget.id)
    })
    .expect("the Home tab is a focusable widget")
}

/// The fill of the tab surface that starts at `rect`'s top-left corner, if any.
fn surface_fill(output: &egui::FullOutput, rect: egui::Rect) -> Option<egui::Color32> {
    output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Rect(shape) if shape.rect.min == rect.min => Some(shape.fill),
            _ => None,
        })
}

/// The untextured mesh centred inside `home`: the glow behind the Q.
fn glow_mesh(output: &egui::FullOutput, home: egui::Rect) -> Option<std::sync::Arc<egui::Mesh>> {
    flat_shapes(output)
        .into_iter()
        .find_map(|shape| match shape {
            egui::Shape::Mesh(mesh)
                if mesh.texture_id == egui::TextureId::default()
                    && mesh.vertices.first().is_some_and(|v| home.contains(v.pos)) =>
            {
                Some(mesh)
            }
            _ => None,
        })
}

/// The glow's colour at its centre, if one is painted.
fn glow_peak(output: &egui::FullOutput, home: egui::Rect) -> Option<egui::Color32> {
    glow_mesh(output, home).map(|mesh| mesh.vertices[0].color)
}

/// Every painted shape, nested groups opened.
fn flat_shapes(output: &egui::FullOutput) -> Vec<egui::Shape> {
    fn open(shape: &egui::Shape, into: &mut Vec<egui::Shape>) {
        match shape {
            egui::Shape::Vec(shapes) => shapes.iter().for_each(|shape| open(shape, into)),
            shape => into.push(shape.clone()),
        }
    }
    let mut shapes = Vec::new();
    for clipped in &output.shapes {
        open(&clipped.shape, &mut shapes);
    }
    shapes
}

fn count_painted(output: &egui::FullOutput, wanted: &str) -> usize {
    fn walk(shape: &egui::Shape, wanted: &str) -> usize {
        match shape {
            egui::Shape::Text(text) => usize::from(text.galley.text() == wanted),
            egui::Shape::Vec(shapes) => shapes.iter().map(|shape| walk(shape, wanted)).sum(),
            _ => 0,
        }
    }
    let shapes = output.shapes.iter();
    shapes.map(|clipped| walk(&clipped.shape, wanted)).sum()
}

/// The Home strip under `source` at `ppp`: the logo mesh's bounds, the
/// texture's name and size, and where the "uan" galley starts.
fn home_strip(source: &str, ppp: f32) -> (egui::Rect, String, [usize; 2], f32) {
    let (mut app, _, _, _) = test_app();
    let ctx = egui::Context::default();
    ctx.set_pixels_per_point(ppp);
    app.runtime
        .appearance
        .apply_candidate(source, false)
        .unwrap();
    frame(&mut app, &ctx);
    let output = frame(&mut app, &ctx);
    assert_plain_q(&output, source);
    let mesh = logo_mesh(&output);
    let manager = ctx.tex_manager();
    let meta = manager
        .read()
        .meta(mesh.texture_id)
        .expect("loaded")
        .clone();
    let uan = painted_text(&output, "uan").pos.x;
    (mesh.calc_bounds(), meta.name, meta.resolution, uan)
}
