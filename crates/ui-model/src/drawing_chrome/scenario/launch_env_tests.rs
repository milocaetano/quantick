use super::*;

/// The hooks this module declares that `keep` accepts, sorted.
fn declared(keep: impl Fn(&str) -> bool) -> Vec<&'static str> {
    let mut names: Vec<_> = HOOKS.iter().map(|hook| hook.name).collect();
    names.retain(|name| keep(name));
    names.sort_unstable();
    names
}

fn demos(values: &[(&str, &str)]) -> DrawingDemoLaunch {
    DrawingDemoLaunch::capture(|name| {
        values
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.into())
    })
}

#[test]
fn every_declared_hook_is_read_once_and_parsed() {
    let mut reads = Vec::new();
    let input = DrawingChromeLaunch::capture(|name| {
        reads.push(name.to_owned());
        Some(
            match name {
                "QUANTICK_DRAWING_INSPECTOR_TAB" => " coordinates ",
                "QUANTICK_DRAWING_INSPECTOR_POS" => " -4, 200.5 ",
                "QUANTICK_CONTEXT_BAR_POS" => "0,-8",
                _ => "1",
            }
            .into(),
        )
    });
    reads.sort_unstable();
    assert_eq!(reads, declared(|_| true));
    let launch = &input.launch;
    assert!(launch.manager && launch.inspector && launch.note);
    assert_eq!(launch.tab, Some(InspectorTab::Coordinates));
    assert_eq!(launch.inspector_position, Some([-4.0, 200.5]));
    assert_eq!(launch.bar_position, Some([0.0, -8.0]));
    assert!(input.rejected_tab.is_none());
}

#[test]
fn grammar_keeps_exact_values_and_the_raw_rejected_tab() {
    for raw in ["", "0", "true", " 1 "] {
        let input = DrawingChromeLaunch::capture(|_| Some(raw.into()));
        let launch = &input.launch;
        assert!(
            !launch.manager && !launch.inspector && !launch.note,
            "{raw:?}"
        );
        assert!(launch.tab.is_none(), "{raw:?}");
        assert_eq!(input.rejected_tab.as_deref(), Some(raw.trim()), "{raw:?}");
    }
    for (raw, expected) in [
        ("style", Some(InspectorTab::Style)),
        (" extra ", Some(InspectorTab::Extra)),
        ("coordinates", Some(InspectorTab::Coordinates)),
        ("STYLE", None),
        (" unknown ", None),
        ("   ", None),
    ] {
        let input = DrawingChromeLaunch::capture(|name| {
            (name == "QUANTICK_DRAWING_INSPECTOR_TAB").then(|| raw.into())
        });
        assert_eq!(input.launch.tab, expected, "{raw:?}");
        let rejected = expected.is_none().then(|| raw.trim());
        assert_eq!(input.rejected_tab.as_deref(), rejected, "{raw:?}");
    }
    assert_eq!(
        DrawingChromeLaunch::capture(|_| None),
        DrawingChromeLaunch::default()
    );
}

#[cfg(windows)]
#[test]
fn non_unicode_inputs_are_absent_without_lossy_conversion() {
    use std::os::windows::ffi::OsStringExt;
    let mut reads = Vec::new();
    let input = DrawingChromeLaunch::capture(|name| {
        reads.push(name.to_owned());
        Some(OsString::from_wide(&[0xD800]))
    });
    assert_eq!(input, DrawingChromeLaunch::default());
    let subordinate = [
        "QUANTICK_DRAWINGS_DEMO_SHARED",
        "QUANTICK_DRAWINGS_DEMO_SELECT",
        "QUANTICK_DRAWINGS_DEMO_ONLY",
        "QUANTICK_FRVP_DEMO_SELECT",
        "QUANTICK_DRAWING_CONSTRAIN",
    ];
    reads.sort_unstable();
    assert_eq!(
        reads,
        declared(|name| !subordinate.contains(&name)),
        "no demo's subordinate hook is read"
    );
}

/// Retained original position-parser assertions, with finite edge cases.
#[test]
fn the_popup_position_hook_refuses_what_is_not_a_point() {
    assert_eq!(parse_point("420,200"), Some([420.0, 200.0]));
    assert_eq!(parse_point(" 420 , 200.5 "), Some([420.0, 200.5]));
    assert_eq!(parse_point("-1,0"), Some([-1.0, 0.0]));
    for raw in [
        "", "420", "420,", ",200", "left,top", "420x200", "1,2,3", "NaN,0", "0,inf",
    ] {
        assert_eq!(parse_point(raw), None, "{raw:?} is not a point");
    }
}

#[test]
fn demo_capture_retains_conditional_reads_and_exact_grammars() {
    for absent in [None, Some(""), Some("0"), Some("bad")] {
        let mut reads = Vec::new();
        let input = DrawingDemoLaunch::capture(|name| {
            reads.push(name.to_owned());
            absent.map(Into::into)
        });
        assert_eq!(input, DrawingDemoLaunch::default(), "{absent:?}");
        assert_eq!(
            reads,
            [
                "QUANTICK_DRAWINGS_DEMO",
                "QUANTICK_DRAWINGS_DEMO_RECUT",
                "QUANTICK_FRVP_DEMO",
                "QUANTICK_AVWAP_DEMO",
                "QUANTICK_DRAWING_DRAFT"
            ]
        );
    }
    let input = demos(&[
        ("QUANTICK_DRAWINGS_DEMO", "bands"),
        ("QUANTICK_DRAWINGS_DEMO_SHARED", " 1 "),
        ("QUANTICK_DRAWINGS_DEMO_SELECT", " trend-line "),
        ("QUANTICK_DRAWINGS_DEMO_RECUT", "1"),
        ("QUANTICK_FRVP_DEMO", " compare "),
        ("QUANTICK_FRVP_DEMO_SELECT", " 1 "),
        ("QUANTICK_AVWAP_DEMO", " 1 "),
        ("QUANTICK_DRAWING_DRAFT", " 2 "),
        ("QUANTICK_DRAWING_CONSTRAIN", " 1 "),
    ]);
    let gallery = input.gallery.unwrap();
    assert!(gallery.bands && gallery.shared.is_none());
    assert_eq!(gallery.select_tool.as_deref(), Some(" trend-line "));
    assert!(input.recut && input.avwap);
    assert_eq!(
        input.profile,
        Some(FrvpDemo {
            compare: true,
            stress: false,
            select: true
        })
    );
    assert_eq!(
        input.draft,
        Some(DrawingDraft {
            anchors: 2,
            constrain: false
        })
    );
    assert!(
        demos(&[("QUANTICK_DRAWINGS_DEMO", " 1 ")])
            .gallery
            .is_none()
    );
    assert!(demos(&[("QUANTICK_DRAWING_DRAFT", "0")]).draft.is_none());
}
