#[cfg(test)]
mod cases {
    use super::super::*;
    use crate::Model as _;
    use quantick_chart::indicator_views::IndicatorViews;
    use quantick_chart_interaction::pane::PaneSide;
    use quantick_workspace::lifetime::WorkspaceId;

    /// A case: its name, the new version's inputs, what the chart then runs, and
    /// the edited values the window holds.
    type Row<'a> = (&'a str, &'a [&'a str], &'a [i64], &'a [i64]);

    fn target() -> TabSlot {
        TabSlot {
            workspace: WorkspaceId(42),
            tab: 9,
            pane: 12,
            side: PaneSide::from_index(1),
            slot: IndicatorViews::default().allocate_slot("test"),
        }
    }

    fn opened() -> State {
        let mut state = State::default();
        assert_eq!(
            Model::update(
                &mut state,
                Intent::Open {
                    target: target(),
                    title: "Length".to_owned(),
                    declared: vec![],
                    values: vec![InputValue::Int(10)],
                }
            ),
            Effects::default()
        );
        state
    }

    fn paint(state: &mut State, changed: bool, outcome: SettingsOutcome) -> Effects {
        Model::update(
            state,
            Intent::FinishPaint {
                changed,
                style_changed: false,
                outcome,
                window_closed: false,
                escape: false,
            },
        )
    }

    fn edit(state: &mut State, value: i64) {
        assert_eq!(
            Model::update(
                state,
                Intent::EditInput {
                    index: 0,
                    value: InputValue::Int(value),
                }
            ),
            Effects::default()
        );
    }

    fn inputs(value: i64, commit: bool) -> Effects {
        Effects {
            local_operation: None,
            changes: vec![Change::Inputs {
                target: target(),
                values: vec![InputValue::Int(value)],
                commit,
            }],
        }
    }

    fn declared(names: &[&str]) -> Vec<InputSpec> {
        let spec = |name: &&str| InputSpec::Int {
            name: (*name).to_owned(),
            title: (*name).to_owned(),
            default: 1,
            min: None,
            max: None,
            step: None,
            options: vec![],
        };
        names.iter().map(spec).collect()
    }

    /// The script behind an open window is replaced while `Length` 7 is only
    /// previewed over the applied 5: Apply sends the edit and Discard the
    /// applied value, each under its input's name in the new declaration, and
    /// an input new there keeps what the chart runs it with.
    #[test]
    fn a_new_declaration_rebinds_the_open_window_by_name() {
        let rows: [Row<'_>; 3] = [
            ("added", &["Length", "Shift", "Scale"], &[5, 1200, 2], &[7, 1200, 2]),
            ("removed", &["Scale"], &[2], &[2]),
            ("reordered", &["Scale", "Length"], &[2, 5], &[2, 7]),
        ];
        let ints = |values: &[i64]| -> Vec<_> { values.iter().copied().map(InputValue::Int).collect() };
        for (row, names, runs, edited) in rows {
            let replaced = || {
                let mut state = State::default();
                let open = Intent::Open {
                    target: target(),
                    title: "Line".to_owned(),
                    declared: declared(&["Length", "Scale"]),
                    values: ints(&[5, 2]),
                };
                Model::update(&mut state, open);
                paint(&mut state, false, SettingsOutcome::Open);
                edit(&mut state, 7);
                Model::update(&mut state, Intent::Preview);
                let redeclared = Intent::Running {
                    declared: declared(names),
                    values: ints(runs),
                    by_name: true,
                };
                let effects = Model::update(&mut state, redeclared);
                (state, effects)
            };
            let sends = |values: &[i64], commit| Effects {
                local_operation: None,
                changes: vec![Change::Inputs {
                    target: target(),
                    values: ints(values),
                    commit,
                }],
            };
            let (mut state, effects) = replaced();
            assert_eq!(effects, sends(edited, false), "{row}: previewed again");
            let applied = Model::update(&mut state, Intent::Apply);
            assert_eq!(applied, sends(edited, true), "{row}: Apply");
            let (mut state, _) = replaced();
            let discarded = Model::update(&mut state, Intent::Close);
            assert_eq!(discarded, sends(runs, false), "{row}: Discard");
        }
    }

    /// A window on inputs `names` at `values`, its paint settled.
    fn window(names: &[&str], values: &[i64]) -> State {
        let mut state = State::default();
        let open = Intent::Open {
            target: target(),
            title: "Line".to_owned(),
            declared: declared(names),
            values: values.iter().copied().map(InputValue::Int).collect(),
        };
        Model::update(&mut state, open);
        paint(&mut state, false, SettingsOutcome::Open);
        state
    }

    fn runs(state: &mut State, names: &[&str], values: &[i64], by_name: bool) -> Effects {
        let running = Intent::Running {
            declared: declared(names),
            values: values.iter().copied().map(InputValue::Int).collect(),
            by_name,
        };
        Model::update(state, running)
    }

    /// A reload with the same inputs puts the chart back on the applied
    /// values, so the draft the window marks as previewed is sent again: once,
    /// and not for the preview's own answer.
    #[test]
    fn a_reload_under_the_same_inputs_previews_the_draft_again() {
        let mut state = window(&["Length"], &[5]);
        edit(&mut state, 7);
        assert_eq!(Model::update(&mut state, Intent::Preview), inputs(7, false));
        assert_eq!(runs(&mut state, &["Length"], &[7], true), Effects::default());
        assert_eq!(runs(&mut state, &["Length"], &[5], true), inputs(7, false));
        assert!(state.previewed());
        assert_eq!(runs(&mut state, &["Length"], &[7], true), Effects::default());

        let mut state = window(&["Length"], &[5]);
        edit(&mut state, 7);
        Model::update(&mut state, Intent::Apply);
        assert_eq!(runs(&mut state, &["Length"], &[5], true), Effects::default());
    }

    /// A chart that binds by position keeps each value at its place, two
    /// inputs of one title included; the draft and the applied values do as
    /// the chart does, with one value per input whatever the new count.
    #[test]
    fn a_chart_that_binds_by_position_keeps_the_window_by_position() {
        let ints = |values: &[i64]| -> Vec<_> { values.iter().copied().map(InputValue::Int).collect() };
        let old = ["Length", "Length"];
        let rows: [Row<'_>; 3] = [
            ("added", &["Length", "Length", "Shift"], &[5, 3, 1], &[7, 3, 1]),
            ("renamed", &["Scale", "Length"], &[5, 3], &[7, 3]),
            ("removed", &["Length"], &[5], &[7]),
        ];
        for (row, names, applied, drafted) in rows {
            let mut state = window(&old, &[5, 3]);
            edit(&mut state, 7);
            Model::update(&mut state, Intent::Preview);
            runs(&mut state, names, applied, false);
            let dialog = state.dialog().unwrap();
            assert_eq!(dialog.draft, ints(drafted), "{row}");
            assert_eq!(dialog.committed, ints(applied), "{row}");
        }
    }

    /// With nothing edited the window shows what the chart runs, a default
    /// the new version changed included.
    #[test]
    fn an_unedited_window_shows_what_the_new_version_runs() {
        for by_name in [true, false] {
            let mut state = window(&["Length"], &[5]);
            runs(&mut state, &["Length", "Shift"], &[8, 1], by_name);
            let dialog = state.dialog().unwrap();
            assert_eq!(dialog.draft, [8, 1].map(InputValue::Int));
            assert_eq!(dialog.committed, dialog.draft);
        }
    }

    #[test]
    fn indicator_settings_keeps_one_address_and_preview_lifecycle() {
        let mut state = opened();
        assert_eq!(
            paint(&mut state, false, SettingsOutcome::Open),
            Effects::default()
        );
        edit(&mut state, 20);
        assert_eq!(
            paint(&mut state, true, SettingsOutcome::Open),
            inputs(20, false)
        );
        assert!(state.previewed());
        let at = target();
        assert_eq!(state.previewed_slot(at.tab, at.side), Some(at.slot));
        assert_eq!(state.previewed_slot(at.tab, PaneSide::from_index(0)), None);
        assert_eq!(state.previewed_slot(at.tab + 1, at.side), None);
        assert_eq!(state.target(), Some(target()));
        assert_eq!(state.dialog().unwrap().committed, vec![InputValue::Int(10)]);
        assert_eq!(Model::update(&mut state, Intent::Apply), inputs(20, true));
        assert!(!state.previewed());
        assert_eq!(state.previewed_slot(at.tab, at.side), None);
        assert_eq!(state.dialog().unwrap().committed, vec![InputValue::Int(20)]);
        edit(&mut state, 30);
        assert_eq!(
            Model::update(&mut state, Intent::Preview),
            inputs(30, false)
        );
        assert_eq!(Model::update(&mut state, Intent::Close), inputs(20, false));
        assert!(state.dialog().is_none());
        assert!(state.target().is_none());
        assert!(!state.previewed());
        for intent in [Intent::Apply, Intent::Preview, Intent::Close] {
            assert_eq!(Model::update(&mut state, intent), Effects::default());
        }
    }

    #[test]
    fn indicator_settings_normalization_and_outcome_precedence() {
        let mut state = opened();
        edit(&mut state, 11);
        assert_eq!(
            paint(&mut state, true, SettingsOutcome::Open),
            Effects::default()
        );
        assert!(state.dialog().unwrap().settled);
        assert_eq!(state.dialog().unwrap().committed, vec![InputValue::Int(11)]);
        assert!(!state.previewed());
        Model::update(
            &mut state,
            Intent::PresetSaved {
                target: target(),
                name: "named".into(),
            },
        );
        edit(&mut state, 12);
        assert_eq!(
            paint(&mut state, true, SettingsOutcome::Apply),
            inputs(12, true)
        );
        assert_eq!(
            state.dialog().unwrap().preset_label.as_deref(),
            Some("named")
        );
        edit(&mut state, 13);
        let effects = Model::update(
            &mut state,
            Intent::FinishPaint {
                changed: true,
                style_changed: true,
                outcome: SettingsOutcome::Open,
                window_closed: false,
                escape: false,
            },
        );
        assert_eq!(effects, inputs(13, false));
        assert!(state.dialog().unwrap().preset_label.is_none());
        assert_eq!(
            Model::update(
                &mut state,
                Intent::FinishPaint {
                    changed: false,
                    style_changed: true,
                    outcome: SettingsOutcome::Open,
                    window_closed: false,
                    escape: false,
                }
            ),
            Effects {
                local_operation: None,
                changes: vec![Change::Style(target())]
            }
        );
        for close_by_escape in [false, true] {
            let mut state = opened();
            for candidate in [
                SettingsOutcome::LoadPreset(None),
                SettingsOutcome::SavePreset("saved".into()),
                SettingsOutcome::DeletePreset("saved".into()),
                SettingsOutcome::Apply,
            ] {
                let effects = Model::update(
                    &mut state,
                    Intent::FinishPaint {
                        changed: true,
                        style_changed: true,
                        outcome: candidate,
                        window_closed: !close_by_escape,
                        escape: close_by_escape,
                    },
                );
                assert_eq!(
                    effects,
                    Effects::default(),
                    "close overrides every candidate before IO"
                );
                assert!(state.target().is_none());
                state = opened();
            }
        }
        let mut state = opened();
        edit(&mut state, 15);
        assert_eq!(
            paint(&mut state, true, SettingsOutcome::Apply),
            inputs(15, true)
        );
        assert_eq!(Model::update(&mut state, Intent::Close), Effects::default());
    }

    #[test]
    fn indicator_settings_preset_receipts_preserve_positional_values() {
        let mut state = opened();
        paint(&mut state, false, SettingsOutcome::Open);
        assert_eq!(
            paint(
                &mut state,
                false,
                SettingsOutcome::LoadPreset(Some("pair".into()))
            ),
            Effects {
                local_operation: Some(LocalOperation::Load {
                    target: target(),
                    name: Some("pair".into())
                }),
                changes: vec![],
            }
        );
        // The authoritative binder supplies both positions, including the default
        // substituted at the unreadable cell. This model must not rebind or filter.
        let values = vec![InputValue::Int(10), InputValue::Int(77)];
        assert_eq!(
            Model::update(
                &mut state,
                Intent::PresetLoaded {
                    target: target(),
                    values: values.clone(),
                    label: "pair".into(),
                }
            ),
            Effects {
                local_operation: None,
                changes: vec![Change::Inputs {
                    target: target(),
                    values: values.clone(),
                    commit: false,
                }]
            }
        );
        assert_eq!(state.dialog().unwrap().draft, values);
        assert_eq!(state.dialog().unwrap().committed, vec![InputValue::Int(10)]);
        assert_eq!(
            state.dialog().unwrap().preset_label.as_deref(),
            Some("pair")
        );
        Model::update(&mut state, Intent::EditPresetName(" saved ".into()));
        assert_eq!(
            paint(
                &mut state,
                false,
                SettingsOutcome::SavePreset("saved".into())
            ),
            Effects {
                local_operation: Some(LocalOperation::Save {
                    target: target(),
                    name: "saved".into(),
                    values
                }),
                changes: vec![],
            }
        );
        assert_eq!(state.dialog().unwrap().preset_name_draft, " saved ");
        Model::update(
            &mut state,
            Intent::PresetSaved {
                target: target(),
                name: " saved ".into(),
            },
        );
        assert_eq!(
            state.dialog().unwrap().preset_label.as_deref(),
            Some("saved")
        );
        assert!(state.dialog().unwrap().preset_name_draft.is_empty());
        Model::update(
            &mut state,
            Intent::PresetDeleted {
                target: target(),
                name: "other".into(),
            },
        );
        assert_eq!(
            state.dialog().unwrap().preset_label.as_deref(),
            Some("saved")
        );
        assert_eq!(
            paint(
                &mut state,
                false,
                SettingsOutcome::DeletePreset("saved".into())
            ),
            Effects {
                local_operation: Some(LocalOperation::Delete {
                    target: target(),
                    name: "saved".into()
                }),
                changes: vec![],
            }
        );
        Model::update(
            &mut state,
            Intent::PresetDeleted {
                target: target(),
                name: "saved".into(),
            },
        );
        assert!(state.dialog().unwrap().preset_label.is_none());
    }

    #[test]
    fn indicator_settings_invalid_target_closes_without_retargeting() {
        let mut state = opened();
        Model::update(&mut state, Intent::SelectTab(SettingsTab::Style));
        Model::update(
            &mut state,
            Intent::ObserveTarget {
                valid: true,
                label: "updated".into(),
                has_style: false,
            },
        );
        assert_eq!(state.dialog().unwrap().title, "updated");
        assert_eq!(state.dialog().unwrap().tab, SettingsTab::Inputs);
        assert_eq!(state.target(), Some(target()));
        edit(&mut state, 99);
        Model::update(&mut state, Intent::Preview);
        assert_eq!(
            Model::update(
                &mut state,
                Intent::ObserveTarget {
                    valid: false,
                    label: "focused other pane".into(),
                    has_style: true
                }
            ),
            Effects::default()
        );
        assert!(state.target().is_none());
        assert_eq!(
            Model::update(
                &mut state,
                Intent::PresetLoaded {
                    target: target(),
                    values: vec![InputValue::Int(1)],
                    label: "late".into()
                }
            ),
            Effects::default()
        );
        assert!(state.dialog().is_none());
        let mut state = opened();
        let mut other = target();
        other.pane += 1;
        assert_eq!(
            Model::update(
                &mut state,
                Intent::PresetLoaded {
                    target: other,
                    values: vec![InputValue::Int(99)],
                    label: "foreign".into()
                }
            ),
            Effects::default()
        );
        assert_eq!(state.dialog().unwrap().draft, vec![InputValue::Int(10)]);
    }

    #[test]
    fn indicator_settings_move_context_remaps_only_its_side() {
        let mut state = opened();
        Model::update(
            &mut state,
            Intent::ContextPaneMoved {
                tab: 10,
                from: 1,
                to: 2,
            },
        );
        assert_eq!(state.target(), Some(target()));
        Model::update(
            &mut state,
            Intent::ContextPaneMoved {
                tab: 9,
                from: 1,
                to: 2,
            },
        );
        let mut moved = target();
        moved.side = PaneSide::from_index(2);
        assert_eq!(state.target(), Some(moved));
        assert_eq!(state.target().unwrap().pane, target().pane);
        Model::update(
            &mut state,
            Intent::ContextPaneMoved {
                tab: 9,
                from: 3,
                to: 1,
            },
        );
        moved.side = remap_side(moved.side, 3, 1);
        assert_eq!(state.target(), Some(moved));
        Model::update(&mut state, Intent::Close);
        Model::update(
            &mut state,
            Intent::ContextPaneMoved {
                tab: 9,
                from: 1,
                to: 2,
            },
        );
        assert!(state.target().is_none());
    }

    fn stepped_float(title: &str) -> InputSpec {
        InputSpec::Float {
            name: "x".to_owned(),
            title: title.to_owned(),
            default: 0.1,
            min: Some(0.0),
            max: Some(0.5),
            step: Some(0.05),
            options: Vec::new(),
        }
    }

    #[test]
    fn display_rows_hoist_to_the_top_in_render_order_only() {
        let specs = vec![
            stepped_float("1 Context: max height (×ATR)"),
            InputSpec::Bool {
                name: "show".to_owned(),
                title: "Display: context semaphore".to_owned(),
                default: true,
            },
            stepped_float("Advanced: min bar body (×ATR)"),
        ];
        assert_eq!(row_order(&specs), vec![1, 0, 2]);
    }

    #[test]
    fn titles_split_into_section_and_label() {
        assert_eq!(
            split_section("1 Context: window (bars)"),
            ("1 Context", "window (bars)")
        );
        assert_eq!(split_section("Length"), ("", "Length"));
    }

    #[test]
    fn a_change_persists_only_a_commit_and_reaches_the_worker_only_with_inputs() {
        use crate::indicator_layout::IndicatorEdit;
        use quantick_chart::indicator_session::IndicatorCommand;
        let values = vec![InputValue::Int(37)];
        let inputs = |commit| Change::Inputs {
            target: target(),
            values: values.clone(),
            commit,
        };
        let rows = [
            (inputs(false), "preview", false, true),
            (inputs(true), "commit", true, true),
            (Change::Style(target()), "style", true, false),
        ];
        for (change, row, persists, sends) in rows {
            let (edit, command) = change.route(&[]);
            assert_eq!(edit.is_some(), persists, "{row}: persists");
            match edit {
                Some(IndicatorEdit::Inputs(at, saved)) => {
                    assert_eq!((at, saved), (target(), values.clone()), "{row}");
                }
                Some(IndicatorEdit::Style(at)) => assert_eq!(at, target(), "{row}"),
                Some(_) => panic!("{row}: unexpected edit"),
                None => {}
            }
            assert_eq!(command.is_some(), sends, "{row}: reaches the worker");
            if let Some(command) = command {
                assert!(
                    matches!(command, IndicatorCommand::SetInputs { slot, values: sent, .. }
                        if slot == target().slot && sent == values),
                    "{row}: the slot's worker hears the values"
                );
            }
        }
    }
}

#[cfg(test)]
mod numeric_controls {
    use super::super::*;

    fn int(min: Option<i64>, max: Option<i64>, options: Vec<i64>) -> InputSpec {
        InputSpec::Int {
            name: "length".to_owned(),
            title: "Length".to_owned(),
            default: 3,
            min,
            max,
            step: None,
            options,
        }
    }

    fn float(min: Option<f64>, max: Option<f64>, step: Option<f64>) -> InputSpec {
        InputSpec::Float {
            name: "factor".to_owned(),
            title: "Factor".to_owned(),
            default: 1.0,
            min,
            max,
            step,
            options: Vec::new(),
        }
    }

    /// A declared option list is a closed set, even under a declared range:
    /// only a choice cannot produce a value outside it.
    #[test]
    fn a_closed_set_is_a_choice_and_a_closed_range_a_slider() {
        let closed = int(Some(1), Some(9), vec![1, 3, 5]);
        assert_eq!(
            NumericControl::of(&closed),
            Some(NumericControl::Options(&[1, 3, 5][..]))
        );
        let range = float(Some(0.5), Some(4.0), Some(0.25));
        assert_eq!(
            NumericControl::of(&range),
            Some(NumericControl::Slider {
                lo: 0.5,
                hi: 4.0,
                step: Some(0.25)
            })
        );
        assert_eq!(
            NumericControl::<i64>::of(&range),
            None,
            "a float spec is no int control"
        );
    }

    /// A half-open range clamps the declared side only, and its hint names it.
    #[test]
    fn a_half_open_range_is_a_field_clamped_on_its_declared_side() {
        for (spec, range, hint) in [
            (
                int(Some(2), None, vec![]),
                Some(2..=i64::MAX),
                Some("2 or more"),
            ),
            (
                int(None, Some(50), vec![]),
                Some(i64::MIN..=50),
                Some("up to 50"),
            ),
            (int(None, None, vec![]), None, None),
        ] {
            assert_eq!(
                NumericControl::of(&spec),
                Some(NumericControl::Field {
                    range,
                    speed: None,
                    hint: hint.map(str::to_owned)
                }),
                "{hint:?}"
            );
        }
        assert_eq!(
            NumericControl::of(&float(None, Some(2.5), None)),
            Some(NumericControl::Field {
                range: Some(f64::MIN..=2.5),
                speed: Some(DEFAULT_FLOAT_DRAG_SPEED),
                hint: Some("up to 2.5".to_owned()),
            }),
            "a float without a step drags at the default speed"
        );
    }

    #[test]
    fn the_hint_spells_both_bounds() {
        assert_eq!(
            range_hint(Some(0.5), Some(4.0)).as_deref(),
            Some("0.5 to 4")
        );
    }
}

#[test]
fn a_pending_preview_renames_the_closing_button() {
    assert_eq!(crate::indicator_settings::close_words(true).0, "Discard");
    assert_eq!(crate::indicator_settings::close_words(false).0, "Close");
}
