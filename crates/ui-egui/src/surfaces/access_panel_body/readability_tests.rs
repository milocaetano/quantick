use super::*;
use crate::control::ControlAccess;
use crate::panel_test_support::ShowInRoot as _;
use crate::panel_test_support::TestPass as _;
use eframe::egui;
use quantick_gateway::AccessState;

fn native_frame(
    access: &mut ControlAccess,
    panel: &mut crate::surfaces::access_panel::AccessPanelSurface,
    ctx: &egui::Context,
    events: Vec<egui::Event>,
    facts: Option<Facts>,
) -> egui::FullOutput {
    ctx.test_pass(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(1000.0, 3000.0),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            panel.with_updates(
                |response| assert!(response.model_effects.is_empty()),
                |_, session| {
                    session.update(Intent::Observe(
                        facts.unwrap_or_else(|| access.panel_facts()),
                    ));
                    crate::surfaces::access_panel::paint_window(access, ctx, session);
                },
            )
        },
    )
}

fn native_text(output: &egui::FullOutput, label: &str) -> Option<egui::Pos2> {
    output
        .shapes
        .iter()
        .find_map(|clipped| match &clipped.shape {
            egui::Shape::Text(text)
                if text.galley.text().contains(label)
                    && clipped.clip_rect.contains_rect(text.visual_bounding_rect()) =>
            {
                Some(text.visual_bounding_rect().center())
            }
            _ => None,
        })
}

fn native_pointer(
    access: &mut ControlAccess,
    panel: &mut crate::surfaces::access_panel::AccessPanelSurface,
    ctx: &egui::Context,
    at: egui::Pos2,
    facts: Option<Facts>,
) -> egui::FullOutput {
    let events = |pressed| {
        vec![
            egui::Event::PointerMoved(at),
            egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            },
        ]
    };
    native_frame(access, panel, ctx, events(true), facts);
    native_frame(access, panel, ctx, events(false), facts)
}

fn native_click(
    access: &mut ControlAccess,
    panel: &mut crate::surfaces::access_panel::AccessPanelSurface,
    ctx: &egui::Context,
    label: &str,
    facts: Option<Facts>,
) -> egui::FullOutput {
    let output = native_frame(access, panel, ctx, vec![], facts);
    let at =
        native_text(&output, label).unwrap_or_else(|| panic!("visible native control {label}"));
    native_pointer(access, panel, ctx, at, facts)
}

/// C34's real widget path, with only the external gateway replaced by a command channel.
pub(crate) fn assert_native_panel_widgets() {
    use quantick_control::id::{ConnectionId, InstanceId, ProfileId};
    use quantick_gateway::{ConnectedClient, GatewayCommand, GatewayPublicInfo, GatewayRuntime};
    let ctx = egui::Context::default();
    let mut access = crate::control::new_access();
    access.seat_mut_for_test().forget_identity(); // No worker or real discovery publication can start in this fixture.
    let mut panel = crate::surfaces::Surfaces::default().access_panel;
    panel.update(Intent::Open);
    native_frame(&mut access, &mut panel, &ctx, vec![], None);
    let scope = PermissionId::new("observe.chart").unwrap();
    assert!(access.seat_mut_for_test().scopes().contains(&scope));
    native_click(&mut access, &mut panel, &ctx, "observe.chart", None);
    assert!(
        !access.seat_mut_for_test().scopes().contains(&scope),
        "native checkbox reaches the host membership edit"
    );

    access.seat_mut_for_test().scopes_mut().clear();
    let generation = access.seat_mut_for_test().grant_generation();
    native_click(
        &mut access,
        &mut panel,
        &ctx,
        "Enable observer access",
        Some(Facts {
            identity_available: true,
            ..Facts::default()
        }),
    );
    assert!(
        !panel.model_state.facts.identity_available,
        "enable click receives the authoritative refusal"
    );
    assert!(access.seat_mut_for_test().is_disabled());
    assert_eq!(access.seat_mut_for_test().grant_generation(), generation);

    access.seat_mut_for_test().put_state(AccessState::Enabling);
    native_click(
        &mut access,
        &mut panel,
        &ctx,
        "Cancel and keep access off",
        None,
    );
    assert_eq!(
        access.seat_mut_for_test().grant_generation(),
        generation + 1
    );
    assert_eq!(panel.model_state.facts.phase, Phase::Disabling);

    let (_, requests) = crossbeam_channel::bounded(1);
    let (_, statuses) = crossbeam_channel::bounded(1);
    let (commands, received) = crossbeam_channel::bounded(2);
    access
        .seat_mut_for_test()
        .put_state(AccessState::Enabled(GatewayRuntime {
            grant_generation: generation + 1,
            requests,
            statuses,
            commands,
            cancellation: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false)),
            public: GatewayPublicInfo {
                instance_id: InstanceId::from_bytes([1; 16]),
                port: 0,
                descriptor_path: std::path::PathBuf::new(),
                published_at_unix_ms: 0,
            },
        }));
    let client = |id: ConnectionId| ConnectedClient {
        connection_id: id,
        client_name: "Native fixture".to_owned(),
        connected_at_unix_ms: 0,
        requested_profile: ProfileId::new("observer").unwrap(),
        effective_profile: ProfileId::new("observer").unwrap(),
        effective_scopes: BTreeSet::new(),
        last_request_at_unix_ms: None,
    };
    let id = ConnectionId::from_bytes([7; 16]);
    access.seat_mut_for_test().connect(client(id.clone()));
    native_click(&mut access, &mut panel, &ctx, "Revoke", None);
    assert!(access.seat_mut_for_test().connections().is_empty());
    assert!(access.seat_mut_for_test().is_revoked(&id));
    assert!(matches!(received.try_recv().unwrap(), GatewayCommand::Revoke(found) if found == id));
    assert!(
        received.try_recv().is_err(),
        "one native revoke sends one command"
    );

    let id = ConnectionId::from_bytes([8; 16]);
    access.seat_mut_for_test().connect(client(id.clone()));
    let output = native_click(
        &mut access,
        &mut panel,
        &ctx,
        "Disable and revoke all clients",
        None,
    );
    assert_eq!(
        access.seat_mut_for_test().grant_generation(),
        generation + 2
    );
    assert!(access.seat_mut_for_test().connections().is_empty());
    assert!(access.seat_mut_for_test().is_revoked(&id));
    assert!(matches!(
        received.try_recv().unwrap(),
        GatewayCommand::Shutdown
    ));
    assert!(received.try_recv().is_err());
    assert_eq!(panel.model_state.facts.phase, Phase::Disabling);
    assert!(
        native_text(&output, "No authenticated clients.").is_some(),
        "disable settles before the following client section paints"
    );

    let output = native_frame(&mut access, &mut panel, &ctx, vec![], None);
    let title = native_text(&output, "Local agent access").unwrap();
    let rect = ctx.memory(|memory| {
        memory
            .area_rect(egui::Id::unique("control_access_panel"))
            .unwrap()
    });
    // egui's native titlebar puts the square close control on this diagonal.
    let close = egui::pos2(rect.right() - (title.y - rect.top()), title.y);
    native_pointer(&mut access, &mut panel, &ctx, close, None);
    assert!(
        !panel.model_state.open,
        "native window close updates the registered model"
    );
    assert!(
        matches!(
            access.seat_mut_for_test().state(),
            AccessState::Disabling(_)
        ),
        "closing presentation leaves host lifecycle alone"
    );
}

/// The panel's requests reach the seat and read its answer back; what the
/// seat allows in each phase is `quantick-gateway`'s seat tests.
#[test]
fn access_panel_permission_requests_cannot_bypass_host_state() {
    let ctx = egui::Context::default();
    let mut access = crate::control::new_access();
    let mut panel = crate::surfaces::Surfaces::default().access_panel;
    let permission = PermissionId::new("observe.chart").unwrap();
    let initial = access.seat_mut_for_test().scopes().clone();
    panel.with_updates(
        |response| assert!(response.model_effects.is_empty()),
        |_, session| {
            access.seat_mut_for_test().put_state(AccessState::Enabling);
            // Stale presentation cannot widen or remove the host's grant.
            session.update(Intent::Observe(Facts::default()));
            access.panel_request(
                &ctx,
                session,
                Intent::RequestPermission(permission.clone(), false),
            );
            assert_eq!(access.seat_mut_for_test().scopes(), &initial);
            assert_eq!(session.state().facts, access.panel_facts());
            access.seat_mut_for_test().put_state(AccessState::Disabled);
            access.seat_mut_for_test().scopes_mut().clear();
            for (row, id, granted) in [
                ("offered", "observe.chart", true),
                ("a tier, not a permission", "observe", false),
                ("not offered", "unknown.permission", false),
            ] {
                access.seat_mut_for_test().scopes_mut().clear();
                let id = PermissionId::new(id).unwrap();
                access.panel_request(&ctx, session, Intent::RequestPermission(id.clone(), true));
                assert_eq!(
                    access.seat_mut_for_test().scopes().contains(&id),
                    granted,
                    "{row}"
                );
            }
            access.seat_mut_for_test().forget_identity();
            session.update(Intent::Observe(Facts {
                identity_available: true,
                ..Facts::default()
            }));
            access.panel_request(&ctx, session, Intent::RequestEnable);
            assert!(access.seat_mut_for_test().is_disabled());
            assert!(!session.state().facts.identity_available);
            access.seat_mut_for_test().put_state(AccessState::Enabling);
            let generation = access.seat_mut_for_test().grant_generation();
            access.panel_request(&ctx, session, Intent::RequestDisable);
            assert_eq!(
                access.seat_mut_for_test().grant_generation(),
                generation + 1,
                "one request executes once"
            );
            assert_eq!(session.state().facts.phase, Phase::Disabling);
            access.panel_request(&ctx, session, Intent::RequestDisable);
            assert_eq!(
                access.seat_mut_for_test().grant_generation(),
                generation + 1,
                "transition readiness remains host-owned"
            );
            let connection = quantick_control::id::ConnectionId::from_bytes([7; 16]);
            access.panel_request(&ctx, session, Intent::RequestRevoke(connection.clone()));
            assert!(access.seat_mut_for_test().is_revoked(&connection));
        },
    );
}

#[test]
fn permission_guidance_and_locked_endpoint_are_reachable_by_wheel() {
    for source in [quantick_appearance::LIGHT, quantick_appearance::DARK] {
        for width in [1000.0, 1280.0] {
            let ctx = egui::Context::default();
            let mut appearance = quantick_appearance::Appearance::default();
            appearance.apply(source).unwrap();
            crate::theme::sync(&ctx, &appearance);
            let mut access = crate::control::new_access();
            let mut panel = crate::surfaces::Surfaces::default().access_panel;
            panel.update(Intent::Open);
            access.seat_mut_for_test().put_state(AccessState::Enabling);
            let original = access.seat_mut_for_test().scopes().clone();
            let expected = [
                "Current grants are read-only",
                "Still reading only:",
                "Objects an assistant",
                "Changes which charts",
                "Disable access before changing scopes;",
                "Cancel and keep access off",
            ];
            let mut visible = [false; 6];
            for frame in 0..120 {
                let events = if frame > 5 && frame % 6 == 0 {
                    vec![
                        // The panel opens centred (`crate::popup`).
                        egui::Event::PointerMoved(egui::pos2(width / 2.0, 390.0)),
                        egui::Event::MouseWheel {
                            phase: egui::TouchPhase::Move,
                            source: egui::MouseWheelSource::Unknown,
                            unit: egui::MouseWheelUnit::Point,
                            delta: egui::vec2(0.0, -120.0),
                            modifiers: egui::Modifiers::NONE,
                        },
                    ]
                } else {
                    vec![]
                };
                let output = ctx.test_pass(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            egui::Pos2::ZERO,
                            egui::vec2(width, 780.0),
                        )),
                        time: Some(f64::from(frame) / 60.0),
                        events,
                        ..Default::default()
                    },
                    |ctx| {
                        panel.with_updates(
                            |_| {},
                            |_, session| {
                                session.update(Intent::Observe(access.panel_facts()));
                                crate::surfaces::access_panel::paint_window(
                                    &mut access,
                                    ctx,
                                    session,
                                );
                            },
                        )
                    },
                );
                for clipped in output.shapes {
                    if let egui::Shape::Text(text) = clipped.shape {
                        let bounds = text.galley.rect.translate(text.pos.to_vec2());
                        for (index, prefix) in expected.iter().enumerate() {
                            if text.galley.job.text.starts_with(prefix)
                                && clipped.clip_rect.contains_rect(bounds)
                            {
                                visible[index] = true;
                            }
                        }
                    }
                }
            }
            assert_eq!(
                visible, [true; 6],
                "every full paragraph and endpoint: {expected:?}"
            );
            assert_eq!(access.seat_mut_for_test().scopes(), &original);
            assert!(matches!(
                access.seat_mut_for_test().state(),
                AccessState::Enabling
            ));
        }
    }
}

#[test]
fn supporting_guidance_fits_narrow_surfaces() {
    for source in [quantick_appearance::LIGHT, quantick_appearance::DARK] {
        for width in [320.0, 520.0] {
            let ctx = egui::Context::default();
            let mut appearance = quantick_appearance::Appearance::default();
            appearance.apply(source).unwrap();
            crate::theme::sync(&ctx, &appearance);
            let mut access = crate::control::new_access();
            let original = access.seat_mut_for_test().scopes().clone();
            let mut panel = crate::surfaces::Surfaces::default().access_panel;
            let output = ctx.test_pass(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 3000.0),
                    )),
                    ..Default::default()
                },
                |ctx| {
                    panel.with_updates(
                        |_| {},
                        |_, session| {
                            session.update(Intent::Observe(access.panel_facts()));
                            egui::CentralPanel::default()
                                .show_in_root(ctx, |ui| access.draw_panel_body(ui, session));
                        },
                    );
                },
            );
            assert_eq!(access.seat_mut_for_test().scopes(), &original);
            let mut paragraphs = 0;
            for shape in output.shapes {
                if let egui::Shape::Text(text) = shape.shape
                    && [
                        "Still reading only:",
                        "Objects an assistant",
                        "Changes which charts",
                    ]
                    .iter()
                    .any(|prefix| text.galley.job.text.starts_with(prefix))
                {
                    paragraphs += 1;
                    assert!(text.pos.x + text.galley.rect.right() <= width + 0.5);
                    assert!(text.galley.job.sections[0].format.font_id.size >= 12.0);
                }
            }
            assert_eq!(paragraphs, 3);
            let _ = ctx.test_pass(egui::RawInput::default(), |ctx| {
                egui::CentralPanel::default().show_in_root(ctx, |ui| {
                    draw_scope_section(
                        ui,
                        access.contract().selectable_permissions(),
                        access.seat().scopes(),
                        false,
                    );
                });
            });
            assert_eq!(
                access.seat_mut_for_test().scopes(),
                &original,
                "read-only grants are immutable"
            );
        }
    }
}
