use super::*;
use quantick_session::script_strategies::ScriptPlacement;

pub(super) fn context() -> Arc<Context> {
    Arc::new(Context {
        workspace: quantick_workspace::lifetime::WorkspaceId(7),
        tab: 11,
        pane: 24,
        feed: "recorded".into(),
        symbol: "TEST".into(),
        bars: "renko:1".into(),
        placement: ScriptPlacement::Anywhere,
        indicators: vec![],
        drawings: vec![],
        availability: vec!["POC optional".into()],
        history: vec![],
    })
}
fn submit(state: &mut State, text: &str) -> Request {
    let revision = state.status.revision;
    let Effects::Request(request) = update(
        state,
        Intent::Command(Command::Submit {
            revision,
            text: text.into(),
        }),
    ) else {
        panic!("expected request")
    };
    request
}
fn candidate(state: &mut State, revision: u64) -> Draft {
    let draft = Draft {
        source: "script".into(),
        summary: "A tested alarm".into(),
        markers: vec![],
    };
    assert!(matches!(
        update(
            state,
            Intent::Replied {
                revision,
                reply: Ok(Reply::Candidate {
                    source: draft.source.clone(),
                    summary: draft.summary.clone()
                })
            }
        ),
        Effects::Preview { .. }
    ));
    draft
}
#[test]
fn clarification_retains_chart_context() {
    let chart = context();
    let mut state = State::default();
    update(&mut state, Intent::Opened(chart.clone()));
    let initial = submit(&mut state, "Alert on reversal");
    update(
        &mut state,
        Intent::Replied {
            revision: initial.revision,
            reply: Ok(Reply::Question("Both sides?".into())),
        },
    );
    let next = submit(&mut state, "Yes");
    assert!(Arc::ptr_eq(&initial.context, &next.context));
    assert!(Arc::ptr_eq(&chart, &next.context));
    assert_ne!(initial.revision, next.revision);
    assert_eq!(
        next.transcript,
        [
            Turn::Trader("Alert on reversal".into()),
            Turn::Assistant("Both sides?".into()),
            Turn::Trader("Yes".into())
        ]
    );
    assert_eq!(
        update(
            &mut state,
            Intent::Replied {
                revision: initial.revision,
                reply: Err("stale".into())
            }
        ),
        Effects::None
    );
    assert_eq!(state.status.phase, Phase::Waiting);
}
#[test]
fn compile_feedback_stops_after_three_repairs() {
    let mut state = State::default();
    update(&mut state, Intent::Opened(context()));
    let mut request = submit(&mut state, "Alert me");
    let problem = Diagnostic {
        line: Some(3),
        code: "JS_THROWN".into(),
        message: "Invalid type".into(),
    };
    for attempt in 0..=MAX_REPAIRS {
        let draft = candidate(&mut state, request.revision);
        let effect = update(
            &mut state,
            Intent::Previewed {
                revision: request.revision,
                result: Err(vec![problem.clone()]),
            },
        );
        if attempt == MAX_REPAIRS {
            assert_eq!(effect, Effects::None);
            break;
        }
        let Effects::Request(next) = effect else {
            panic!("expected repair")
        };
        assert_eq!(next.repair, Some((draft.source, vec![problem.clone()])));
        assert!(Arc::ptr_eq(&request.context, &next.context));
        assert_eq!(next.transcript, request.transcript);
        request = next;
    }
    assert_eq!(state.status.phase, Phase::Failed);
    assert!(state.status.message.contains("JS_THROWN"));
    assert!(state.status.draft.is_none());
}
#[test]
fn only_current_valid_drafts_are_saveable() {
    let mut state = State::default();
    update(&mut state, Intent::Opened(context()));
    let first = submit(&mut state, "alert");
    let draft = candidate(&mut state, first.revision);
    update(&mut state, Intent::TargetChanged);
    assert_eq!(
        update(
            &mut state,
            Intent::Previewed {
                revision: first.revision,
                result: Ok(draft.clone())
            }
        ),
        Effects::None
    );
    assert!(state.status.draft.is_none());
    update(&mut state, Intent::Opened(context()));
    let second = submit(&mut state, "alert again");
    let valid = candidate(&mut state, second.revision);
    update(
        &mut state,
        Intent::Previewed {
            revision: second.revision,
            result: Ok(valid.clone()),
        },
    );
    assert_eq!(state.status.draft, Some(valid));
    let pinned = state.context().unwrap();
    let mut live = pinned.clone();
    let trade = quantick_engine::Trade {
        agg_id: 4,
        timestamp_ms: 2000,
        price: 10.into(),
        quantity: 1.into(),
        side: quantick_engine::Side::Buy,
    };
    live.history.push(HistoricalClose {
        close: quantick_session::strategies::LiveClose {
            slot: 12,
            bar: quantick_engine::Bar::opened_by(&trade),
            poc: None,
        },
        region: None,
    });
    let matches = |chart: &Context| {
        pinned.matches_chart(
            chart.workspace,
            chart.tab,
            chart.pane,
            (&chart.feed, &chart.symbol),
            &chart.bars,
        )
    };
    assert!(matches(&live));
    assert!(pinned.history.is_empty());
    live.pane += 1;
    assert!(!matches(&live));
    let save = Command::Save {
        revision: second.revision,
        id: "mine.js".into(),
    };
    assert!(matches!(
        update(&mut state, Intent::Command(save.clone())),
        Effects::Save { .. }
    ));
    assert_eq!(
        update(&mut state, Intent::Command(save.clone())),
        Effects::None
    );
    update(
        &mut state,
        Intent::Saved {
            revision: second.revision,
            result: Ok("mine.js".into()),
        },
    );
    assert_eq!(update(&mut state, Intent::Command(save)), Effects::None);
    assert_eq!(state.status.saved_id.as_deref(), Some("mine.js"));
    update(&mut state, Intent::Opened(context()));
    let third = submit(&mut state, "cancel");
    update(
        &mut state,
        Intent::Command(Command::Cancel {
            revision: third.revision,
        }),
    );
    update(
        &mut state,
        Intent::Replied {
            revision: third.revision,
            reply: Err("obsolete".into()),
        },
    );
    assert_eq!(state.status.phase, Phase::Cancelled);
    assert!(!state.status.message.contains("obsolete"));
}

fn facts<'a>(
    drawings: &'a quantick_drawings::Drawings<DrawingTool>,
    labels: &[&'a str],
) -> ChartFacts<'a> {
    ChartFacts {
        workspace: quantick_workspace::lifetime::WorkspaceId(7),
        tab: 11,
        pane: 24,
        market: ("recorded", "TEST"),
        bars: "renko:1".into(),
        indicators: labels.to_vec(),
        drawings,
        closed_slots: 1,
    }
}

/// One two-anchor `tool` over bars 0.5 … 1.5, selected.
fn selected(tool: &str) -> quantick_drawings::Drawings<DrawingTool> {
    use quantick_drawings::ChartPoint;
    let tool = DrawingTool::by_id(tool).expect("registered tool");
    let mut drawings = quantick_drawings::Drawings::default();
    drawings.place(tool, ChartPoint::at_time(0.5, 40.0, Some(1_000)));
    drawings.place(tool, ChartPoint::at_time(1.5, 60.0, Some(2_000)));
    drawings.select(Some(0));
    drawings
}

#[test]
fn only_an_armable_selection_places_the_strategy() {
    for (row, tool, region) in [
        ("rectangle", quantick_drawings::RECTANGLE_TOOL_ID, true),
        ("trend line", "trend-line", false),
    ] {
        let drawings = selected(tool);
        let id = drawings.items()[0].id;
        let mut asked = None;
        let context = Context::assemble(facts(&drawings, &[]), |placement| {
            asked = Some(placement);
            vec![]
        });
        let expected = if region {
            ScriptPlacement::Region(id)
        } else {
            ScriptPlacement::Anywhere
        };
        assert_eq!(
            (context.placement, asked),
            (expected, Some(expected)),
            "{row}"
        );
        assert_eq!(
            context.drawings,
            vec![format!("{} #{}", drawings.items()[0].tool.name(), id.0)],
            "{row}"
        );
    }
}

#[test]
fn context_lists_are_capped_and_labels_truncated() {
    let long = "x".repeat(200);
    let labels = vec![long.as_str(); MAX_CONTEXT_ITEMS + 1];
    let mut drawings = quantick_drawings::Drawings::default();
    let line = DrawingTool::by_id("horizontal-line").expect("registered tool");
    for at in 0..=MAX_CONTEXT_ITEMS {
        drawings.place(
            line,
            quantick_drawings::ChartPoint::at_time(at as f32, 10.0, None),
        );
    }
    let context = Context::assemble(facts(&drawings, &labels), |_| vec![]);
    assert_eq!(context.indicators.len(), MAX_CONTEXT_ITEMS);
    assert_eq!(context.indicators[0].chars().count(), 128);
    assert_eq!(context.drawings.len(), MAX_CONTEXT_ITEMS);
    assert_eq!(
        (
            context.feed.as_str(),
            context.symbol.as_str(),
            context.bars.as_str()
        ),
        ("recorded", "TEST", "renko:1")
    );
}

#[test]
fn availability_counts_the_closes_carrying_a_poc() {
    use super::conversation::tests::close;
    let drawings = quantick_drawings::Drawings::default();
    let context = Context::assemble(facts(&drawings, &[]), |_| {
        let mut with_poc = close(1, 10, 12);
        with_poc.close.poc = Some(11.into());
        vec![close(0, 10, 9), with_poc]
    });
    assert_eq!(
        context.availability,
        vec!["Footprint POC on 1 of 2 captured closes".to_owned()]
    );
    assert_eq!(context.history.len(), 2);
}
