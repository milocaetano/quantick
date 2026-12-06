use super::*;

fn scopes(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

fn captured(inputs: &[(&str, &str)]) -> ControlLaunch {
    ControlLaunch::capture(|name| {
        let found = inputs.iter().find(|(key, _)| *key == name);
        found.map(|(_, value)| std::ffi::OsString::from(value))
    })
}

#[test]
fn a_capture_reads_the_panel_scopes_and_a_bare_mark() {
    let mut launch = captured(&[
        ("QUANTICK_CONTROL_PANEL", "1"),
        ("QUANTICK_CONTROL_SCOPES", "observe"),
        ("QUANTICK_CONTROL_ACCESS", "1"),
        ("QUANTICK_CONTROL_MARK", "1"),
        ("QUANTICK_CONTROL_NOTIFY", "  "),
    ]);
    assert!(launch.panel);
    assert_eq!(launch.scopes.as_deref(), Some("observe"));
    assert!(launch.scenarios.take_enable());
    assert_eq!(launch.scenarios.take_mark().as_deref(), Some(""));
    assert!(
        launch.scenarios.notification().is_none(),
        "a blank hook is unset"
    );
    let quiet = captured(&[("QUANTICK_CONTROL_PANEL", "0")]);
    assert!(!quiet.panel && quiet.scopes.is_none());
}

/// The hook grammar, row by row: the panel and access switches take exactly
/// `1`, a blank text hook is unset, and every other text is kept raw.
#[test]
fn launch_hooks_parse_exactly() {
    let rows: &[(&str, &str, &str, Option<&str>)] = &[
        ("panel padded", "QUANTICK_CONTROL_PANEL", " 1 ", None),
        ("access padded", "QUANTICK_CONTROL_ACCESS", " 1", None),
        ("access word", "QUANTICK_CONTROL_ACCESS", "true", None),
        ("blank mark", "QUANTICK_CONTROL_MARK", "   ", None),
        ("padded mark", "QUANTICK_CONTROL_MARK", " 1 ", Some(" 1 ")),
        ("blank annotation", "QUANTICK_CONTROL_ANNOTATE", " ", None),
        (
            "raw annotation",
            "QUANTICK_CONTROL_ANNOTATE",
            " a b ",
            Some(" a b "),
        ),
        ("blank evidence", "QUANTICK_CONTROL_EVIDENCE", "  ", None),
        (
            "raw evidence",
            "QUANTICK_CONTROL_EVIDENCE",
            " all , ",
            Some(" all , "),
        ),
    ];
    for (row, hook, raw, kept) in rows {
        let launch = captured(&[(hook, raw)]);
        let pending = launch.scenarios.pending();
        let read = match *hook {
            "QUANTICK_CONTROL_PANEL" => launch.panel.then_some(*raw),
            "QUANTICK_CONTROL_ACCESS" => pending.enable.then_some(*raw),
            "QUANTICK_CONTROL_MARK" => pending.mark,
            "QUANTICK_CONTROL_ANNOTATE" => pending.annotation,
            _ => pending.evidence,
        };
        assert_eq!(read, *kept, "{row}");
    }
}

#[test]
fn each_notification_channel_names_its_capability() {
    for (request, capability, message) in [
        ("hello", "notify.toast", "hello"),
        ("toast:hi", "notify.toast", "hi"),
        ("popup:hi", "notify.popup", "hi"),
        ("sound: hi", "notify.sound", " hi"),
        (" popup :a:b ", "notify.popup", "a:b "),
    ] {
        let mut launch = LaunchScenarios::default();
        launch.queue_notification(request.to_owned());
        let Some(NotificationStep::Ready {
            capability: got,
            input,
        }) = launch.notification()
        else {
            panic!("{request} is a known channel");
        };
        assert_eq!(got, capability, "{request}");
        assert_eq!(input["message"], message, "{request}");
        assert_eq!(input["title"], "From your assistant", "{request}");
    }
}

#[test]
fn an_unknown_notification_channel_is_a_typed_refusal() {
    let mut launch = LaunchScenarios::default();
    launch.queue_notification(" unknown :message".to_owned());
    let Some(NotificationStep::Refused { channel }) = launch.notification() else {
        panic!("an unknown channel must be a typed refusal");
    };
    assert_eq!(channel, "unknown");
    assert!(launch.notification().is_none());
}

#[test]
fn enable_and_mark_are_consumed_once() {
    let mut launch = LaunchScenarios::new(LaunchRequests {
        enable_access: true,
        mark: Some(" 1 ".to_owned()),
        ..LaunchRequests::default()
    });
    assert!(launch.take_enable());
    assert!(!launch.take_enable());
    assert_eq!(launch.take_mark().as_deref(), Some(" 1 "));
    assert_eq!(launch.take_mark(), None);
}

#[test]
fn an_explicit_scope_list_never_asks_for_the_readable_scopes() {
    let mut launch = LaunchScenarios::default();
    launch.queue_evidence("observe.chart".to_owned());
    let capture = launch
        .prepare_evidence(
            || panic!("an explicit scope list needs no expansion"),
            false,
        )
        .unwrap();
    assert_eq!(capture.scopes, BTreeSet::from(["observe.chart".to_owned()]));
    assert!(matches!(
        launch.finish_evidence(capture, false),
        EvidenceStep::Capture {
            screenshot: false,
            image_timed_out: false,
            ..
        }
    ));
}

#[test]
fn an_empty_request_reads_every_readable_scope() {
    let mut launch = LaunchScenarios::default();
    launch.queue_evidence(" , ".to_owned());
    let capture = launch
        .prepare_evidence(|| scopes(&["observe.chart", "observe.feed"]), true)
        .unwrap();
    assert_eq!(capture.scopes.len(), 2);
}

#[test]
fn the_evidence_hook_waits_its_budget_and_then_stops() {
    let mut scenarios = LaunchScenarios::default();
    for frame in 1..=CONTROL_EVIDENCE_HOOK_FRAMES {
        assert!(
            scenarios.evidence_frame_waited(),
            "frame {frame} is within the budget"
        );
    }
    assert!(
        !scenarios.evidence_frame_waited(),
        "the window never delivered a frame to rasterise"
    );
}

#[test]
fn annotation_retains_raw_text_until_an_anchor_exists() {
    let mut launch = captured(&[("QUANTICK_CONTROL_ANNOTATE", " keep this ")]);
    assert!(launch.scenarios.annotation_at(None).is_none());
    assert!(launch.scenarios.has_annotation());
    let close = rust_decimal::Decimal::new(1008, 1);
    assert_eq!(
        launch.scenarios.annotation_at(Some((1800, close))),
        Some(json!({
            "anchors": [{"time_unix_ms": 1800, "price": "100.8"}],
            "text": " keep this ",
        }))
    );
    assert!(!launch.scenarios.has_annotation());
    assert!(
        launch
            .scenarios
            .annotation_at(Some((1800, close)))
            .is_none(),
        "the annotation is consumed once"
    );
}

#[test]
fn an_annotation_anchors_on_the_exact_canonical_close() {
    let rows = [
        ("plain", "128450.25", "128450.25"),
        ("trailing zeros", "100.80", "100.8"),
        ("whole after scale", "128450.00", "128450"),
        ("beyond f64", "12345678901234.56789", "12345678901234.56789"),
        ("negative zero", "-0.00", "0"),
    ];
    for (row, close, expected) in rows {
        let mut launch = captured(&[("QUANTICK_CONTROL_ANNOTATE", "note")]);
        let close: Decimal = close.parse().expect(row);
        let input = launch.scenarios.annotation_at(Some((1800, close)));
        let price = input
            .as_ref()
            .and_then(|input| input["anchors"][0]["price"].as_str());
        assert_eq!(price, Some(expected), "{row}");
    }
}

#[test]
fn an_evidence_summary_counts_what_the_manifest_covered() {
    let manifest = json!({
        "evidence_id": "ev-1",
        "content_digest": "sha256:ab",
        "encoded_bytes": "512",
        "chunk_count": 2,
        "source_scopes": ["observe.chart", "observe.feed", "observe.layout"],
        "coverage": {
            "omitted_scopes": ["observe.orders"],
            "not_captured": [],
            "unavailable_fields": ["a", "b"],
        },
        "screenshot": {"format": "png"},
    });
    assert_eq!(
        EvidenceSummary::from_manifest(&manifest),
        EvidenceSummary {
            evidence_id: "ev-1".to_owned(),
            content_digest: "sha256:ab".to_owned(),
            encoded_bytes: "512".to_owned(),
            chunk_count: 2,
            captured_scopes: 3,
            omitted_scopes: 1,
            not_captured: 0,
            unavailable_fields: 2,
            screenshot: true,
        }
    );
    assert_eq!(
        EvidenceSummary::from_manifest(&json!({ "screenshot": null })),
        EvidenceSummary::default(),
        "a bare manifest counts as empty"
    );
}
