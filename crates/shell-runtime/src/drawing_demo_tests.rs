use super::*;
use quantick_drawings::{ChartPoint, DrawingBand};
use quantick_ui_model::drawing_chrome::scenario::{DrawingDraft, DrawingsDemo, FrvpDemo};

fn facts() -> SeriesFacts {
    SeriesFacts {
        slots: 200,
        last_close: Some(100.0),
        auto_range: Some((90.0, 110.0)),
    }
}

#[derive(Default)]
struct RefusingRecipient {
    points: Vec<(&'static str, ChartPoint)>,
    selections: Vec<usize>,
    finishes: usize,
    shares: usize,
}
impl DrawingRecipient for RefusingRecipient {
    fn place(&mut self, tool: DrawingTool, _: &DrawingBand, point: ChartPoint, _: Look) -> bool {
        self.points.push((tool.id(), point));
        false
    }
    fn finish(&mut self) -> bool {
        self.finishes += 1;
        false
    }
    fn scope_selected(&mut self, _: bool) {
        self.shares += 1;
    }
    fn selected(&self) -> Option<usize> {
        None
    }
    fn select(&mut self, index: usize) {
        self.selections.push(index);
    }
    fn selected_center(&self) -> Option<f32> {
        None
    }
    fn len(&self) -> usize {
        0
    }
}

#[test]
fn gallery_executor_projects_every_anchor_and_preserves_failed_placement() {
    use quantick_ui_model::Model as _;
    let mut owner = quantick_ui_model::drawing_chrome::State::default();
    use quantick_ui_model::drawing_chrome::{Intent, Model};
    Model::update(
        &mut owner,
        Intent::Scenario(scenario::Intent::RequestGallery(DrawingsDemo {
            shared: Some(true),
            ..Default::default()
        })),
    );
    let effect = Model::update(
        &mut owner,
        Intent::Scenario(scenario::Intent::GalleryReady {
            series: facts(),
            tools: DRAWING_TOOLS.to_vec(),
            samples: vec![],
        }),
    )
    .take_scenario()
    .unwrap();
    let scenario::Effect::Gallery(mut plan) = effect else {
        panic!("gallery plan")
    };
    let mut projected = Vec::new();
    project_gallery_times(&mut plan, |slot| {
        projected.push(slot);
        Some(slot as i64 * 17)
    });
    let mut target = RefusingRecipient::default();
    assert!(
        apply_gallery_main(&plan, &mut target, |intent| {
            let mut effect = quantick_ui_model::drawing_chrome::Model::update(
                &mut owner,
                quantick_ui_model::drawing_chrome::Intent::Scenario(intent),
            );
            effect.take_scenario()
        })
        .is_none()
    );
    apply_gallery_bands(&plan, &mut target);
    assert!(!target.points.is_empty());
    assert_eq!(target.points.len(), projected.len());
    for ((_, point), slot) in target.points.iter().zip(projected) {
        assert_eq!(point.time_ms, Some(slot as i64 * 17));
    }
    assert_eq!(target.shares, 0);
    assert!(target.finishes > 0);
}
#[test]
fn draft_adapter_maps_the_normalized_hand_and_applies_empty_plan() {
    let tool = DrawingTool::by_id("horizontal-line").unwrap();
    let plan = DrawingDraft {
        anchors: 2,
        constrain: true,
    }
    .plan(tool, facts());
    let mut target = RefusingRecipient::default();
    apply_draft(&plan, &mut target);
    assert!(target.points.is_empty());
    let chart = PixelRect {
        left: 100.0,
        right: 900.0,
        top: 100.0,
        bottom: 500.0,
    };
    assert_eq!(draft_hand(&plan, chart).position, Px { x: 660.0, y: 240.0 });
    assert_eq!(
        draft_hand(&plan, chart).constrain,
        quantick_drawings::Constrain::Level
    );
}
#[test]
fn profile_executor_selects_after_each_pair_even_when_placement_fails() {
    use quantick_ui_model::Model as _;
    use quantick_ui_model::drawing_chrome::{Intent, Model, State};
    let mut state = State::default();
    Model::update(
        &mut state,
        Intent::Scenario(scenario::Intent::QueueLaunch(scenario::Launch {
            demos: scenario::DrawingDemoLaunch {
                profile: Some(FrvpDemo {
                    compare: true,
                    select: true,
                    stress: false,
                }),
                ..Default::default()
            },
            ..Default::default()
        })),
    );
    Model::update(&mut state, Intent::Scenario(scenario::Intent::ApplyLaunch));
    let effect = Model::update(
        &mut state,
        Intent::Scenario(scenario::Intent::ProfileReady(ProfileFacts {
            slots: 100,
            prefix: 40,
        })),
    )
    .take_scenario()
    .unwrap();
    let scenario::Effect::Profile(geometry) = effect else {
        panic!("profile geometry")
    };
    let mut plan = geometry.plan(
        DrawingTool::by_id(quantick_drawings::frvp::TOOL_ID).unwrap(),
        None,
    );
    project_profile_times(&mut plan, |slot| Some(slot as i64));
    let mut target = RefusingRecipient::default();
    apply_profile(&plan, &mut target);
    assert_eq!(
        target.selections,
        [0, 0],
        "select len.saturating_sub(1) even when placement fails"
    );
    assert_eq!(
        target
            .points
            .iter()
            .map(|(_, p)| p.time_ms)
            .collect::<Vec<_>>(),
        [Some(50), Some(74), Some(75), Some(99)]
    );
}

#[test]
fn avwap_lookup_waits_for_model_readiness_and_is_not_retried_after_missing_tool() {
    use quantick_ui_model::Model as _;
    use quantick_ui_model::drawing_chrome::{Intent, Model, State};
    let mut owner = State::default();
    Model::update(
        &mut owner,
        Intent::Scenario(scenario::Intent::QueueLaunch(scenario::Launch {
            demos: scenario::DrawingDemoLaunch {
                avwap: true,
                ..Default::default()
            },
            ..Default::default()
        })),
    );
    Model::update(&mut owner, Intent::Scenario(scenario::Intent::ApplyLaunch));
    let mut advance = |slots| {
        Model::update(
            &mut owner,
            Intent::Scenario(scenario::Intent::AvwapReady { slots }),
        )
        .take_scenario()
    };
    assert!(resolve_avwap(advance(11), || panic!("not ready")).is_none());
    assert!(resolve_avwap(advance(12), || None).is_none());
    assert!(resolve_avwap(advance(200), || panic!("already consumed")).is_none());
}
