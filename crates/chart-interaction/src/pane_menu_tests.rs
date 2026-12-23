use super::*;
use crate::pane::{ContextPress, Effect, Intent, update};
use quantick_orderflow_core::lane_window::LANE_WINDOW_PRESETS_MS;
fn facts() -> Facts {
    Facts {
        drawing_autosave: true,
        layers: vec![],
        flow_opening: None,
        flow_settings: false,
        tape: None,
        drawing: None,
        places: vec![],
        indicators: vec![],
        objects: vec![],
        trades: TradeDisplay::default(),
    }
}
fn object(id: u64, index: usize) -> ObjectFact {
    ObjectFact {
        id: DrawingId(id),
        index,
        name: format!("object {id}"),
        selected: false,
        hidden: false,
        locked: true,
        author: Some("agent".into()),
        band: None,
        foreign_market: true,
        off_series: true,
        shared: true,
        origin: None,
    }
}
/// A row's chips in one order for both lists: the band after visibility, the
/// merge's origin between market and series reach, and the submenu paints
/// exactly the chips the manager does.
#[test]
fn object_chips_carry_the_origin_in_order_and_both_lists_share_them() {
    let fact = ObjectFact {
        origin: Some("from Levels".into()),
        band: Some(ChipFact {
            label: "cvd".into(),
            hint: None,
            amber: false,
            support: false,
        }),
        ..object(5, 0)
    };
    let chips = object_chips(&fact);
    let shared: Vec<_> = chips
        .iter()
        .map(|chip| (chip.label.as_str(), chip.hint.as_deref()))
        .collect();
    assert_eq!(
        shared.iter().map(|(label, _)| *label).collect::<Vec<_>>(),
        [
            "assistant",
            "locked",
            "cvd",
            "other market",
            "from Levels",
            "off series",
            "all timeframes"
        ]
    );
    assert_eq!(
        shared[4].1,
        Some("Merged into this market: from Levels, where it used to be kept")
    );
    let rows = object_entries(&[fact]);
    let Kind::Row { children, .. } = &rows[0].kind else {
        panic!("row")
    };
    let painted: Vec<_> = children[1..=shared.len()]
        .iter()
        .map(|entry| (entry.label.as_str(), entry.hint.as_deref()))
        .collect();
    assert_eq!(painted, shared, "the submenu paints the manager's chips");
}
#[test]
fn descriptors_pin_empty_sections_utf8_and_captured_tape_order() {
    let mut model = Model::default();
    let _ = update(
        &mut model,
        Intent::OpenMenu(ContextPress {
            price: 123.0,
            on_tape: true,
            drawing: None,
            places: vec![],
        }),
    );
    let mut facts = facts();
    facts.tape = Some(TapeFact {
        window: LaneWindow::Fixed { ms: 60_000 },
        reference_ms: Some(20_000),
        window_setting: LaneWindow::Fixed { ms: 60_000 },
    });
    let entries = describe(&model, &facts);
    assert_eq!(
        entries.iter().map(|e| e.label.as_str()).collect::<Vec<_>>(),
        [
            "chart layers",
            "Show trades",
            "objects (0)",
            "clear objects\u{2026}",
            "Save drawing",
            "",
            "",
            "",
            "tape",
            "tape window: 1 min",
            ""
        ]
    );
    assert_eq!(
        entries[0].hint.as_deref(),
        Some("what the candles beside the tape draw")
    );
    assert_eq!(
        entries[2].disabled.as_deref(),
        Some("nothing is drawn on this chart")
    );
    assert!(matches!(entries[6].kind, Kind::Trade(123.0)));
    let Kind::Submenu(windows) = &entries[9].kind else {
        panic!("window submenu")
    };
    let choices: Vec<_> = windows
        .iter()
        .filter_map(|e| match &e.kind {
            Kind::Select {
                selected, choice, ..
            } => Some((*selected, choice.clone())),
            _ => None,
        })
        .collect();
    assert_eq!(choices.len(), 6);
    // The fixed window in force is marked and still files itself as the setting,
    // as `set_live_lane_window` does; every other line picks too.
    for (i, ms) in LANE_WINDOW_PRESETS_MS.into_iter().enumerate() {
        let pick = MenuIntent::SetLaneWindow(LaneWindow::Fixed { ms });
        assert_eq!(choices[i + 1], (ms == 60_000, Some(pick)));
    }
    assert_eq!(
        choices[0],
        (
            false,
            Some(MenuIntent::SetLaneWindow(LaneWindow::default()))
        )
    );
    assert!(matches!(
        windows.last().unwrap().kind,
        Kind::Seconds {
            value: 60.0,
            minimum: 0.2,
            ..
        }
    ));
    let progress = bar_progress_entry(true);
    assert_eq!(progress.label, "Bar progress on the price tag");
    assert!(matches!(
        progress.kind,
        Kind::Check {
            checked: true,
            choice: MenuIntent::SetBarProgress(false),
            ..
        }
    ));
    let inverted = inverted_entry(false);
    assert_eq!(inverted.label, "Inverted chart");
    assert_eq!(
        inverted.hint.as_deref(),
        Some(
            "flip the chart upside down \u{2014} low prices at the top. Also reached by dragging the axis down until the bars flatten and turn over"
        )
    );
    // Checked, a switch row sets it off; unchecked, on.
    for on in [true, false] {
        let row = pane_switch_entry("some_switch", "Some switch", "why", on);
        assert_eq!(
            (row.label.as_str(), row.hint.as_deref()),
            ("Some switch", Some("why"))
        );
        assert!(
            matches!(
                row.kind,
                Kind::Check { checked, choice: MenuIntent::SetPaneSwitch { ref id, on: next }, shortcut: None }
                    if checked == on && next == !on && id == "some_switch"
            ),
            "{on}"
        );
    }
}
/// A choice row is a radio submenu: the value in force is selected and asks
/// nothing; every other value asks the one generic choice intent.
#[test]
fn a_pane_choice_is_a_radio_submenu_of_its_values() {
    let choices = [("upright", "Upright"), ("inverted", "Upside down")];
    let row = pane_choice_entry("orientation", "Orientation", "why", choices, "inverted");
    assert_eq!(
        (row.label.as_str(), row.hint.as_deref()),
        ("Orientation", Some("why"))
    );
    let Kind::Submenu(rows) = row.kind else {
        panic!("a submenu: {row:?}")
    };
    let picks: Vec<_> = rows
        .iter()
        .map(|row| match &row.kind {
            Kind::Select {
                selected,
                choice,
                weak: false,
            } => (row.label.as_str(), *selected, choice.clone()),
            other => panic!("a radio row: {other:?}"),
        })
        .collect();
    let upright = MenuIntent::SetPaneChoice {
        id: "orientation".into(),
        value: "upright".into(),
    };
    assert_eq!(
        picks,
        [
            ("Upright", false, Some(upright)),
            ("Upside down", true, None)
        ]
    );
}
/// A region already carrying bots still offers another — instances stack —
/// and offers Disarm and Re-arm together when one watches and one ended.
#[test]
fn a_region_with_a_strategy_still_offers_another() {
    let mut facts = facts();
    facts.drawing = Some(DrawingMenuFact {
        drawing: DrawingFact {
            id: DrawingId(7),
            name: "region".into(),
            locked: false,
        },
        label: "rectangle".into(),
        hidden: false,
        strategy_region: true,
        strategy: Some(StrategyFact {
            status: "armed".into(),
            disarmable: true,
            rearmable: true,
            retest_resting: false,
            footed: true,
            span_alive: true,
        }),
    });
    let entries = describe(&Model::default(), &facts);
    let labels: Vec<_> = entries[..7].iter().map(|e| e.label.as_str()).collect();
    assert_eq!(
        labels,
        [
            "rectangle",
            "name this object",
            "armed",
            "Disarm",
            "Re-arm",
            "Remove strategy",
            "Add strategy\u{2026}"
        ],
        "a watching bot and an ended one on one drawing: both verbs"
    );
    assert!(matches!(
        entries[6].kind,
        Kind::Button {
            event: Event::Choice(MenuIntent::StrategyAdd(DrawingId(7))),
            ..
        }
    ));
}
#[test]
fn locked_drawing_and_objects_keep_verbs_stable_ids_and_chip_order() {
    let mut facts = facts();
    facts.drawing = Some(DrawingMenuFact {
        drawing: DrawingFact {
            id: DrawingId(7),
            name: "region".into(),
            locked: true,
        },
        label: "rectangle".into(),
        hidden: true,
        strategy_region: true,
        strategy: None,
    });
    let entries = describe(&Model::default(), &facts);
    assert_eq!(
        entries[..6]
            .iter()
            .map(|e| e.label.as_str())
            .collect::<Vec<_>>(),
        [
            "rectangle",
            "name this object",
            "Add strategy\u{2026}",
            "Unlock",
            "Show",
            "Delete"
        ]
    );
    assert_eq!(
        entries[5].disabled.as_deref(),
        Some("unlock first \u{2014} a locked object never deletes by accident")
    );
    let rows = object_entries(&[object(7, 0), object(99, 1)]);
    let Kind::Row { children, .. } = &rows[0].kind else {
        panic!("row")
    };
    assert_eq!(
        children[..6]
            .iter()
            .map(|e| e.label.as_str())
            .collect::<Vec<_>>(),
        [
            "object 99",
            "assistant",
            "locked",
            "other market",
            "off series",
            "all timeframes"
        ]
    );
    assert!(matches!(
        children[0].kind,
        Kind::Select {
            choice: Some(MenuIntent::ObjectsAsk(ObjectAction::Select(DrawingId(99)))),
            ..
        }
    ));
    let Kind::Row {
        children: actions,
        reverse,
    } = &children[6].kind
    else {
        panic!("actions")
    };
    assert!(*reverse);
    assert_eq!(
        actions.iter().map(|e| e.label.as_str()).collect::<Vec<_>>(),
        ["Delete", "Front", "Unlock", "Hide"]
    );
    assert!(actions.iter().all(|e| e.disabled.is_none()));
}
#[test]
fn stale_capture_discards_draft_and_clear_requires_fresh_confirmation() {
    let mut model = Model::default();
    let _ = update(
        &mut model,
        Intent::OpenMenu(ContextPress {
            price: 100.0,
            on_tape: false,
            drawing: Some(DrawingFact {
                id: DrawingId(7),
                name: "old".into(),
                locked: false,
            }),
            places: vec![],
        }),
    );
    let _ = update(
        &mut model,
        Intent::RenameDraft {
            text: "half typed".into(),
            blur: false,
            drawing: None,
        },
    );
    assert!(update(&mut model, Intent::RefreshMenu { drawing: None }).is_empty());
    assert_eq!(model.menu.drawing, None);
    assert!(model.menu.rename.is_empty());
    let _ = update(&mut model, Intent::AskClear { count: 2 });
    assert!(
        update(
            &mut model,
            Intent::AnswerClear {
                count: 0,
                answer: true
            }
        )
        .is_empty()
    );
    let _ = update(&mut model, Intent::AskClear { count: 2 });
    assert!(
        update(
            &mut model,
            Intent::AnswerClear {
                count: 2,
                answer: false
            }
        )
        .is_empty()
    );
    let _ = update(&mut model, Intent::AskClear { count: 2 });
    assert_eq!(
        update(
            &mut model,
            Intent::AnswerClear {
                count: 2,
                answer: true
            }
        ),
        [Effect::Menu(MenuIntent::ObjectsAsk(
            ObjectAction::DeleteAll
        ))]
    );
    assert!(
        update(
            &mut model,
            Intent::AnswerClear {
                count: 2,
                answer: true
            }
        )
        .is_empty()
    );
}
#[test]
fn axis_mode_resets_once_per_change() {
    use crate::pane_axis::{ScaleAction, ScaleTarget};
    let mut model = Model::default();
    assert!(
        update(
            &mut model,
            Intent::PriceAxisMode {
                tape_only: false,
                native_tape: false
            }
        )
        .is_empty()
    );
    assert_eq!(
        update(
            &mut model,
            Intent::PriceAxisMode {
                tape_only: false,
                native_tape: true
            }
        ),
        [false, true].map(|tape| Effect::Scale {
            target: ScaleTarget::Price { tape },
            action: ScaleAction::Reset
        })
    );
    assert!(
        update(
            &mut model,
            Intent::PriceAxisMode {
                tape_only: false,
                native_tape: true
            }
        )
        .is_empty()
    );
    assert_eq!(
        update(
            &mut model,
            Intent::Menu {
                choice: MenuIntent::SetPriceInverted(true),
                drawing: None
            }
        ),
        [Effect::Menu(MenuIntent::SetPriceInverted(true))]
    );
}

#[test]
fn blocked_layer_retains_requested_check_and_explanation() {
    let entry = layer_entry(LayerFact {
        layer: ChartLayer::TapeHeatmap,
        visible: true,
        blocked: Some(LayerBlock::new("book", "this feed has no book")),
    });
    assert_eq!(entry.label, "L2 heatmap");
    assert_eq!(entry.disabled.as_deref(), Some("this feed has no book"));
    assert!(matches!(
        entry.kind,
        Kind::Check {
            checked: true,
            choice: MenuIntent::SetLayerVisible {
                layer: ChartLayer::TapeHeatmap,
                visible: false
            },
            ..
        }
    ));
}

/// Following the bars at a zoom of its own, the `auto` line is in force: a click
/// on it asks for nothing, so it cannot reset the zoom. A fixed window in force
/// still files itself: the wheel may have reached it without filing it.
#[test]
fn only_auto_in_force_picks_nothing() {
    let filed = |window, window_setting| {
        let mut facts = facts();
        facts.tape = Some(TapeFact {
            window,
            reference_ms: None,
            window_setting,
        });
        window_lines(&facts)
    };
    let windows = |window| filed(window, window);
    let auto = windows(LaneWindow::Auto { zoom: 2.0 });
    assert_eq!(auto[0], (true, None));
    // Navigated to `auto` over a filed fixed window: the pick files `auto`.
    let navigated = filed(
        LaneWindow::Auto { zoom: 2.0 },
        LaneWindow::Fixed { ms: 60_000 },
    );
    assert_eq!(
        navigated[0],
        (true, Some(MenuIntent::SetLaneWindow(LaneWindow::default())))
    );
    let minute = LaneWindow::Fixed { ms: 60_000 };
    let fixed = windows(minute);
    assert_eq!(fixed[3], (true, Some(MenuIntent::SetLaneWindow(minute))));
    assert_eq!(
        fixed[0],
        (
            false,
            Some(MenuIntent::SetLaneWindow(LaneWindow::default()))
        )
    );
}

/// The window submenu's lines: marked or not, and what a click asks for.
fn window_lines(facts: &Facts) -> Vec<(bool, Option<MenuIntent>)> {
    let mut model = Model::default();
    let _ = update(
        &mut model,
        Intent::OpenMenu(ContextPress {
            price: 1.0,
            on_tape: true,
            drawing: None,
            places: vec![],
        }),
    );
    let entries = describe(&model, facts);
    let windows = entries
        .iter()
        .find_map(|entry| match &entry.kind {
            Kind::Submenu(windows) if entry.label.starts_with("tape window") => Some(windows),
            _ => None,
        })
        .expect("the window submenu");
    windows
        .iter()
        .filter_map(|line| match &line.kind {
            Kind::Select {
                selected, choice, ..
            } => Some((*selected, choice.clone())),
            _ => None,
        })
        .collect()
}

fn footprint_row(blocked: Option<LayerBlock>) -> LayerFact {
    LayerFact {
        layer: ChartLayer::Footprint,
        blocked,
        visible: false,
    }
}

fn labels(entries: &[Entry]) -> Vec<&str> {
    entries.iter().map(|e| e.label.as_str()).collect()
}

fn choice(entry: &Entry) -> Option<&MenuIntent> {
    match &entry.kind {
        Kind::Button {
            event: Event::Choice(choice),
            ..
        } => Some(choice),
        _ => None,
    }
}

#[test]
fn every_chart_offers_its_footprint_settings_beside_the_layers_not_inside() {
    let mut facts = facts();
    facts.layers = vec![footprint_row(None)];
    let entries = describe(&Model::default(), &facts);
    assert_eq!(
        labels(&entries),
        [
            "chart layers",
            "Show trades",
            "configure footprint\u{2026}",
            "",
            "objects (0)",
            "clear objects\u{2026}",
            "Save drawing",
            "",
        ]
    );
    assert_eq!(
        choice(&entries[2]),
        Some(&MenuIntent::OpenFootprintSettings)
    );
    assert_eq!(entries[2].disabled, None);
    assert!(matches!(entries[3].kind, Kind::Separator));
    let Kind::Submenu(layers) = &entries[0].kind else {
        panic!("layers submenu")
    };
    assert_eq!(
        labels(layers),
        ["candle footprint"],
        "the submenu keeps the switch only"
    );
}

#[test]
fn a_blocked_footprint_keeps_its_settings_door_disabled_with_the_reason() {
    let mut facts = facts();
    facts.layers = vec![footprint_row(Some(LayerBlock::new("bars", "no bars yet")))];
    let entries = describe(&Model::default(), &facts);
    assert_eq!(entries[2].label, "configure footprint\u{2026}");
    assert_eq!(entries[2].disabled.as_deref(), Some("no bars yet"));
}

#[test]
fn the_flow_pane_groups_footprint_l2_and_bubbles_settings_together() {
    let mut facts = facts();
    facts.layers = vec![footprint_row(None)];
    facts.flow_settings = true;
    let entries = describe(&Model::default(), &facts);
    assert_eq!(
        labels(&entries[..6]),
        [
            "chart layers",
            "Show trades",
            "configure footprint\u{2026}",
            "configure L2\u{2026}",
            "configure bubbles\u{2026}",
            "",
        ]
    );
    assert_eq!(
        choice(&entries[3]),
        Some(&MenuIntent::OpenLayerSettings(ChartLayer::Heatmap))
    );
    assert_eq!(
        choice(&entries[4]),
        Some(&MenuIntent::OpenLayerSettings(ChartLayer::Bubbles))
    );
    assert!(matches!(entries[3].trace, Trace::Button("configure L2")));
    assert!(matches!(
        entries[4].trace,
        Trace::Button("configure bubbles")
    ));
    assert_eq!(entries[6].label, "objects (0)");
}

#[test]
fn a_blocked_flow_layer_greys_its_own_door_only() {
    let mut facts = facts();
    facts.flow_settings = true;
    facts.layers = vec![
        footprint_row(None),
        LayerFact {
            layer: ChartLayer::Heatmap,
            blocked: Some(LayerBlock::new("book", "this feed has no book")),
            visible: false,
        },
    ];
    let entries = describe(&Model::default(), &facts);
    assert_eq!(entries[3].label, "configure L2\u{2026}");
    assert_eq!(
        entries[3].disabled.as_deref(),
        Some("this feed has no book")
    );
    assert_eq!(entries[4].label, "configure bubbles\u{2026}");
    assert_eq!(entries[4].disabled, None);
}

#[test]
fn a_chart_without_the_flow_panel_offers_no_l2_or_bubbles_door() {
    let mut facts = facts();
    facts.layers = vec![footprint_row(None)];
    let entries = describe(&Model::default(), &facts);
    assert!(
        !entries
            .iter()
            .any(|e| matches!(choice(e), Some(MenuIntent::OpenLayerSettings(_)))),
        "the gear's panel lives on the flow pane only"
    );
}

#[test]
fn save_drawing_checkbox_reads_the_preference_and_emits_an_explicit_choice() {
    let mut model = Model::default();
    let mut facts = facts();
    for on in [true, false] {
        facts.drawing_autosave = on;
        let entries = describe(&model, &facts);
        let entry = entries
            .iter()
            .find(|entry| entry.label == "Save drawing")
            .unwrap();
        assert!(
            entry.disabled.is_none(),
            "an empty chart still has its preference"
        );
        let Kind::Check {
            checked, choice, ..
        } = &entry.kind
        else {
            panic!("checkbox")
        };
        assert_eq!(*checked, on);
        assert_eq!(*choice, MenuIntent::SetDrawingAutosave(!on));
        assert_eq!(
            update(
                &mut model,
                Intent::Menu {
                    choice: choice.clone(),
                    drawing: None
                }
            ),
            [Effect::Menu(MenuIntent::SetDrawingAutosave(!on))]
        );
    }
}
/// Every choice a check or select row offers, in every menu, travels the
/// `chart.pane_menu.invoke` wire unchanged, so a new boolean or select row
/// needs no capability, handler or schema file of its own. Layer rows keep
/// `layers.visibility.set`, Save drawing `chart.drawings.autosave.set`.
#[test]
fn every_check_and_select_choice_round_trips_the_menu_wire() {
    fn walk(entries: &[Entry], out: &mut Vec<MenuIntent>) {
        for entry in entries {
            match &entry.kind {
                Kind::Check { choice, .. } => out.push(choice.clone()),
                Kind::Select {
                    choice: Some(choice),
                    ..
                } => out.push(choice.clone()),
                Kind::Submenu(children)
                | Kind::Indent { children, .. }
                | Kind::Scroll { children, .. }
                | Kind::Row { children, .. } => walk(children, out),
                _ => {}
            }
        }
    }
    let mut model = Model::default();
    let press = ContextPress {
        price: 1.0,
        on_tape: true,
        drawing: None,
        places: vec![],
    };
    let _ = update(&mut model, Intent::OpenMenu(press));
    let mut facts = facts();
    facts.flow_opening = Some(false);
    facts.layers = vec![LayerFact {
        layer: ChartLayer::Bubbles,
        blocked: None,
        visible: true,
    }];
    facts.tape = Some(TapeFact {
        window: LaneWindow::Fixed { ms: 60_000 },
        reference_ms: None,
        window_setting: LaneWindow::Fixed { ms: 60_000 },
    });
    let lock = LockMarkFact {
        lock_heading: "DAY LOCK".into(),
        lock_dashed: false,
        break_even: true,
        break_even_heading: Some("BREAK-EVEN".into()),
        break_even_dashed: true,
    };
    let mut entries = describe(&model, &facts);
    entries.extend([
        bar_progress_entry(true),
        inverted_entry(false),
        pane_switch_entry("flip_on_drag", "Flip on drag", "", true),
    ]);
    entries.extend(lock_mark_entries(&lock));
    let mut choices = Vec::new();
    walk(&entries, &mut choices);
    let own = |choice: &MenuIntent| {
        matches!(
            choice,
            MenuIntent::SetLayerVisible { .. } | MenuIntent::SetDrawingAutosave(_)
        )
    };
    choices.retain(|choice| !own(choice));
    let mut kinds = Vec::new();
    for kind in choices.iter().map(std::mem::discriminant) {
        if !kinds.contains(&kind) {
            kinds.push(kind);
        }
    }
    assert_eq!(kinds.len(), 7, "every kind of row is offered: {choices:?}");
    for choice in choices {
        let wire = serde_json::to_value(&choice).expect("a menu choice is on the wire");
        let back: MenuIntent = serde_json::from_value(wire.clone()).expect("and comes back");
        assert_eq!(back, choice, "{wire}");
    }
}

/// "Show trades": the scope picks name only a change, and the sources go grey
/// while nothing is shown, each row naming the switch a click sets.
#[test]
fn show_trades_offers_the_scope_and_the_sources_beside_the_layers() {
    let rows = |display: TradeDisplay| {
        let facts = Facts {
            trades: display,
            ..facts()
        };
        let entries = describe(&Model::default(), &facts);
        assert_eq!(labels(&entries)[..2], ["chart layers", "Show trades"]);
        let Kind::Submenu(rows) = entries[1].kind.clone() else {
            panic!("Show trades is a submenu")
        };
        rows
    };
    let shown = rows(TradeDisplay::default());
    assert_eq!(
        labels(&shown),
        [
            "All",
            "This session",
            "None",
            "",
            "sources",
            "Live",
            "Replay",
            "Broker"
        ]
    );
    let picks: Vec<_> = shown[..3]
        .iter()
        .map(|row| match &row.kind {
            Kind::Select {
                selected, choice, ..
            } => (*selected, choice.clone()),
            _ => panic!("{} is a pick", row.label),
        })
        .collect();
    assert_eq!(
        picks,
        [
            (true, None),
            (false, Some(MenuIntent::SetTradeScope(TradeScope::Session))),
            (false, Some(MenuIntent::SetTradeScope(TradeScope::None))),
        ]
    );
    let Kind::Check {
        checked, choice, ..
    } = &shown[7].kind
    else {
        panic!("Broker is a check")
    };
    assert!(!checked, "broker is off by default");
    assert_eq!(
        choice,
        &MenuIntent::SetPaneSwitch {
            id: "trades_broker".into(),
            on: true
        }
    );
    assert!(
        shown[5].disabled.is_none(),
        "a source filters while trades show"
    );
    let hidden = rows(TradeDisplay {
        shown: false,
        ..TradeDisplay::default()
    });
    assert!(
        hidden[5..].iter().all(|row| row.disabled.is_some()),
        "with None in force the sources have nothing to filter"
    );
}
