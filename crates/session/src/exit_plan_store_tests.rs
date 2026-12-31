use super::*;
use crate::scratch::ScratchDir;
use quantick_paper::order_strategies::StrategyRow;
use rust_decimal::Decimal;

fn plan(name: &str, ticks: Option<u32>, points: Option<u32>) -> OrderStrategy {
    OrderStrategy {
        name: name.to_owned(),
        rows: vec![StrategyRow {
            share_percent: Decimal::ONE_HUNDRED,
            gain_ticks: ticks,
            loss_ticks: ticks,
            gain_points: points.map(Decimal::from),
            loss_points: points.map(Decimal::from),
        }],
    }
}

fn state(plans: &[OrderStrategy], selected: &str) -> PaperState {
    PaperState {
        order_strategies: Some(plans.to_vec()),
        selected_order_strategy: Some(selected.to_owned()),
        ..PaperState::default()
    }
}

#[test]
fn a_ticks_only_file_is_left_as_it_was() {
    let home = ScratchDir::new("exit-plans-ticks");
    let sidecar = home.path().join(quantick_paper::state::STATE_FILE);
    quantick_paper::state::save(&sidecar, &state(&[plan("A", Some(20), None)], "A"));
    let before = std::fs::read_to_string(&sidecar).expect("written");

    save(&sidecar, &load(&sidecar));

    assert_eq!(std::fs::read_to_string(&sidecar).expect("kept"), before);
}

#[test]
fn points_plans_and_the_choice_live_in_their_own_file() {
    let home = ScratchDir::new("exit-plans-points");
    let sidecar = home.path().join(quantick_paper::state::STATE_FILE);
    let plans = [plan("P", None, Some(100)), plan("A", Some(20), None)];

    save(&sidecar, &state(&plans, "P"));

    let loaded = load(&sidecar);
    assert_eq!(loaded.order_strategies.as_deref(), Some(&plans[..]));
    assert_eq!(loaded.selected_order_strategy.as_deref(), Some("P"));
    // An older build reads paper-state alone: tick plans, nothing selected.
    let old = quantick_paper::state::load(&sidecar);
    assert_eq!(old.order_strategies.as_deref(), Some(&plans[1..]));
    assert_eq!(old.selected_order_strategy, None);
}

#[test]
fn a_plan_moves_between_the_files_and_is_never_lost() {
    let home = ScratchDir::new("exit-plans-move");
    let sidecar = home.path().join(quantick_paper::state::STATE_FILE);
    let ticks = [plan("A", Some(20), None)];
    let points = [plan("A", None, Some(100))];
    quantick_paper::state::save(&sidecar, &state(&ticks, "A"));

    save(&sidecar, &state(&points, "A"));
    assert_eq!(
        load(&sidecar).order_strategies.as_deref(),
        Some(&points[..])
    );
    let old = quantick_paper::state::load(&sidecar);
    assert_eq!(old.order_strategies.as_deref(), Some(&[][..]));

    // A crash between the two writes leaves the old copy behind: points win.
    let file = sidecar.with_file_name(EXIT_PLANS_FILE);
    let mut moving = versioned_store::read(&file, parse)
        .expect("readable")
        .expect("written");
    moving.superseded = ticks.to_vec();
    assert!(write(&file, &moving));
    quantick_paper::state::save(&sidecar, &state(&ticks, "A"));
    assert_eq!(
        load(&sidecar).order_strategies.as_deref(),
        Some(&points[..])
    );

    save(&sidecar, &state(&ticks, "A"));
    assert_eq!(load(&sidecar).order_strategies.as_deref(), Some(&ticks[..]));
}

#[test]
fn a_plan_of_the_same_name_from_an_older_build_is_kept() {
    let home = ScratchDir::new("exit-plans-same-name");
    let sidecar = home.path().join(quantick_paper::state::STATE_FILE);
    save(&sidecar, &state(&[plan("A", None, Some(100))], "A"));
    let older = [plan("A", Some(20), None), plan("A", Some(30), None)];
    quantick_paper::state::save(&sidecar, &state(&older, "A"));

    let loaded = load(&sidecar);

    let names: Vec<_> = (loaded.order_strategies.iter().flatten())
        .map(|plan| plan.name.as_str())
        .collect();
    assert_eq!(names, ["A 2", "A", "A"]);
    assert_eq!(loaded.selected_order_strategy.as_deref(), Some("A 2"));
}

#[test]
fn a_damaged_plans_file_is_kept_and_said() {
    let home = ScratchDir::new("exit-plans-damaged");
    let sidecar = home.path().join(quantick_paper::state::STATE_FILE);
    let file = sidecar.with_file_name(EXIT_PLANS_FILE);
    std::fs::write(&file, "version = [").expect("scratch");

    assert!(load(&sidecar).plans_unread);

    let kept = file.with_file_name(format!("{EXIT_PLANS_FILE}.unreadable-1"));
    assert_eq!(std::fs::read_to_string(kept).expect("kept"), "version = [");
}
