#[test]
fn dark_logo_coordinates_keep_the_original_greys_and_light_recolors_them() {
    let dark = super::palette(&quantick_appearance::ResolvedTheme::default());
    let light = super::palette(
        &quantick_appearance::ResolvedTheme::parse(quantick_appearance::LIGHT).unwrap(),
    );
    for grey in 150..=210_u8 {
        assert_eq!(dark[usize::from(grey)].to_array(), [grey, grey, grey, 255]);
        assert_ne!(dark[usize::from(grey)], light[usize::from(grey)]);
    }
}
use super::*;

/// A disc on a clear square: a logo with no plate.
fn disc(side: usize) -> Vec<u8> {
    let centre = side as f32 / 2.0;
    (0..side * side)
        .map(|index| {
            let (x, y) = ((index % side) as f32 + 0.5, (index / side) as f32 + 0.5);
            if (x - centre).hypot(y - centre) < centre * 0.8 {
                255
            } else {
                0
            }
        })
        .collect()
}

fn grid(width: f32, height: f32) -> Shatter {
    Shatter::new(width, height, &disc(64), 64, symbol_seed("DOGEUSDT"))
}

fn at_rest(shatter: &mut Shatter) -> Vec<CellPose> {
    let mut poses = Vec::new();
    shatter.poses(0.0, &mut poses);
    poses
}

#[test]
fn the_cell_count_is_stable_for_a_fixed_grid() {
    let mut one = grid(900.0, 500.0);
    let two = grid(900.0, 500.0);
    assert_eq!(one.len(), two.len());
    // 500 * 0.42 = 210 points, a 5-point cell, a 42 by 42 grid: the disc
    // covers about half of it and no plate fills the corners.
    assert_eq!(one.cell_px(), 5.0);
    assert!((600..1_400).contains(&one.len()), "{}", one.len());
    let mut poses = Vec::new();
    for cycle in 0..4 {
        one.poses(f64::from(cycle) * CYCLE_S, &mut poses);
        assert_eq!(poses.len(), two.len(), "every loop starts whole");
    }
    assert_eq!(grid(40.0, 30.0).cell_px(), MIN_CELL_PX);
}

/// Each beat is as long as its own delays and flights: 2.0 s hold, the
/// crack's 3.3 s less a 1.0 s overlap, then a 3.8 s rebuild.
#[test]
fn phase_boundaries_follow_the_loop() {
    assert!((CYCLE_S - 8.1).abs() < 1e-5, "{CYCLE_S}");
    let at = |t: f64| {
        let (cycle, phase, _) = phase_at(t);
        (cycle, phase)
    };
    assert_eq!(at(0.0), (0, Phase::Hold));
    assert_eq!(at(1.99), (0, Phase::Hold));
    assert_eq!(at(2.01), (0, Phase::Shatter));
    assert_eq!(at(4.29), (0, Phase::Shatter));
    assert_eq!(at(4.31), (0, Phase::Rebuild));
    assert_eq!(at(8.09), (0, Phase::Rebuild));
    assert_eq!(at(8.11), (1, Phase::Hold));
    assert_eq!(at(-5.0), (0, Phase::Hold), "before the start is the start");
}

/// The least share of the resting logo's ink a frame may show.
const MIN_INK: f32 = 0.2;

/// No blank beat: from the crack to the loop's end a good part of the
/// logo's ink is always on the canvas, flying out or flying home.
#[test]
fn the_canvas_is_never_blank() {
    for (width, height) in [(900.0, 500.0), (270.0, 600.0), (1_600.0, 260.0)] {
        let mut shatter = grid(width, height);
        let ink = |poses: &[CellPose]| poses.iter().map(|pose| pose.alpha).sum::<f32>();
        let whole = ink(&at_rest(&mut shatter));
        let mut poses = Vec::new();
        for step in 0..(2.0 * CYCLE_S / 0.02) as usize {
            let t = step as f64 * 0.02;
            shatter.poses(t, &mut poses);
            let share = ink(&poses) / whole;
            assert!(share > MIN_INK, "{width}x{height} at {t}: {share}");
        }
    }
}

/// The loop's end finds every cell home, so the next hold does not snap
/// anything: no flight is cut off by a boundary.
#[test]
fn the_loop_ends_with_every_cell_home() {
    let mut shatter = grid(900.0, 500.0);
    let rest = at_rest(&mut shatter);
    for cycle in 0..3 {
        let mut end = Vec::new();
        shatter.poses((f64::from(cycle) + 1.0) * CYCLE_S - 1e-4, &mut end);
        assert_eq!(end.len(), rest.len(), "loop {cycle}");
        for (end, rest) in end.iter().zip(&rest) {
            assert!((end.center[0] - rest.center[0]).abs() < 0.5);
            assert!((end.center[1] - rest.center[1]).abs() < 0.5);
            assert!((end.alpha - rest.alpha).abs() < 0.01);
            assert!(end.rotation.abs() < 0.01);
        }
    }
}

/// At rest, which reduced motion draws: every cell home, square, unturned.
#[test]
fn reduced_motion_is_the_home_grid() {
    let mut shatter = grid(900.0, 500.0);
    let home = at_rest(&mut shatter);
    let mut held = Vec::new();
    shatter.poses(1.0, &mut held);
    assert_eq!(home, held);
    assert_eq!(home.len(), shatter.len());
    let cell = shatter.cell_px();
    for pose in &home {
        assert_eq!(pose.rotation, 0.0);
        assert_eq!(pose.side, cell - 1.0);
        assert!((150..=210).contains(&pose.grey));
        assert!(pose.alpha > 0.0 && pose.alpha <= GLOBAL_ALPHA);
    }
}

/// Every corner of every cell stays inside the overlay at every sampled
/// moment of two loops, wide and narrow.
#[test]
fn every_cell_stays_inside_the_canvas() {
    for (width, height) in [(900.0, 500.0), (270.0, 600.0), (1_600.0, 260.0)] {
        let mut shatter = grid(width, height);
        let mut poses = Vec::new();
        for step in 0..(2.0 * CYCLE_S / 0.05) as usize {
            shatter.poses(step as f64 * 0.05, &mut poses);
            for pose in &poses {
                for [x, y] in pose.corners() {
                    assert!(
                        (0.0..=width).contains(&x) && (0.0..=height).contains(&y),
                        "{width}x{height} at {}: {x},{y}",
                        step as f64 * 0.05
                    );
                }
            }
        }
    }
}

/// Same seed, same frame; another symbol breaks another way; each loop
/// re-seeds.
#[test]
fn the_scatter_is_seeded() {
    let frame = |seed: u64, t: f64| {
        let mut shatter = Shatter::new(900.0, 500.0, &disc(64), 64, seed);
        let mut poses = Vec::new();
        shatter.poses(t, &mut poses);
        poses
    };
    let doge = symbol_seed("DOGEUSDT");
    assert_eq!(frame(doge, 3.5), frame(doge, 3.5));
    assert_ne!(frame(doge, 3.5), frame(symbol_seed("BTCUSDT"), 3.5));
    assert_ne!(frame(doge, 3.5), frame(doge, 3.5 + CYCLE_S));
}

#[test]
fn mid_shatter_cells_fly_turn_shrink_and_fade() {
    let mut shatter = grid(900.0, 500.0);
    let home = at_rest(&mut shatter);
    let mut flying = Vec::new();
    shatter.poses(f64::from(HOLD_S) + 1.5, &mut flying);
    assert!(!flying.is_empty() && flying.len() <= home.len());
    assert!(flying.iter().any(|pose| pose.rotation != 0.0));
    assert!(
        flying
            .iter()
            .any(|pose| pose.side < shatter.cell_px() - 1.0)
    );
    let faded = flying.iter().map(|pose| pose.alpha).sum::<f32>();
    assert!(faded < home.iter().map(|pose| pose.alpha).sum::<f32>());
}

/// The run keeps its clock while drawn on consecutive frames, restarts
/// whole when a frame went by without it, asks for a frame only when the
/// picture changes, and re-cuts on a resize past a step.
#[test]
fn a_run_restarts_whole_and_repaints_only_on_change() {
    let logo = disc(64);
    let mut run = LogoRun::default();
    let size = [900.0, 500.0];
    let (cells, next) = run.frame(size, 7, (&logo, 64), 10_000, 1, false);
    let whole = cells.len();
    assert_eq!(next, Some(2.0), "the hold's whole length");
    let (_, next) = run.frame(size, 7, (&logo, 64), 11_500, 2, false);
    assert_eq!(next, Some(0.5), "the hold's rest");
    let (_, next) = run.frame(size, 7, (&logo, 64), 13_000, 3, false);
    assert_eq!(next, Some(0.0), "moving: every frame");
    let mut still = run.clone();
    let (cells, next) = still.frame(size, 7, (&logo, 64), 13_016, 4, true);
    assert_eq!((cells.len(), next), (whole, None));
    // A frame without the overlay: it comes back whole, at the hold.
    let (cells, next) = run.frame(size, 7, (&logo, 64), 13_032, 9, false);
    assert_eq!((cells.len(), next), (whole, Some(2.0)));
    // A drag inside one step keeps the grid; past it, it is cut again.
    let (_, next) = run.frame([903.0, 501.0], 7, (&logo, 64), 13_048, 10, false);
    assert!(next.is_some_and(|left| left < 2.0), "same run, same clock");
    let narrow = run.frame([270.0, 600.0], 7, (&logo, 64), 13_064, 11, false);
    assert!(narrow.0.len() < whole, "a smaller logo is fewer cells");
}

#[test]
fn a_short_image_is_no_logo_rather_than_a_panic() {
    assert!(Shatter::new(900.0, 500.0, &[0; 3], 4, 1).is_empty());
    assert!(Shatter::new(900.0, 500.0, &[], 0, 1).is_empty());
    assert!(Shatter::new(0.0, 0.0, &disc(8), 8, 1).is_empty());
}
