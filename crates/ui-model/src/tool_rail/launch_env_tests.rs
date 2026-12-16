#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]
use super::*;

fn pending(rail: &State) -> (Option<f32>, Option<&str>) {
    (rail.requested_scroll, rail.requested_flyout.as_deref())
}

/// A rail holding one star, the recipient every grammar row starts from.
fn starred() -> State {
    let mut rail = State::default();
    Model::update(&mut rail, Intent::RestoreFavorites(vec!["measure".into()]));
    rail
}

#[test]
fn launch_capture_reads_each_input_once_in_legacy_order_without_mutation() {
    let mut reads = Vec::new();
    let launch = RailLaunch::capture(|name| {
        reads.push(name.to_owned());
        match name {
            "QUANTICK_DRAWING_TOOL" => Some(" horizontal-line ".into()),
            "QUANTICK_DRAWING_MAGNET" => Some("1".into()),
            "QUANTICK_TOOL_FAVORITES" => Some("measure,measure,unknown".into()),
            "QUANTICK_TOOLBOX_DOCK" => Some(" top ".into()),
            "QUANTICK_TOOLBAR_SCROLL" => Some(" end ".into()),
            "QUANTICK_TOOLBOX_FLYOUT" => Some(" lines ".into()),
            _ => unreachable!(),
        }
    });
    assert_eq!(
        reads,
        [
            "QUANTICK_DRAWING_TOOL",
            "QUANTICK_DRAWING_MAGNET",
            "QUANTICK_TOOL_FAVORITES",
            "QUANTICK_TOOLBOX_DOCK",
            "QUANTICK_TOOLBAR_SCROLL",
            "QUANTICK_TOOLBOX_FLYOUT",
        ]
    );
    let mut rail = State::default();
    assert_eq!(rail.tool, Tool::Pointer);
    assert!(!rail.magnet);
    assert!(rail.favorites.is_empty());
    assert!(rail.apply_launch(launch), "favorites were staged");
    assert_eq!(rail.tool.id(), "horizontal-line");
    assert!(rail.magnet);
    assert_eq!(
        rail.favorites
            .iter()
            .map(|tool| tool.id())
            .collect::<Vec<_>>(),
        ["measure"]
    );
    assert_eq!(rail.dock, ToolboxDock::Top);
    assert_eq!(pending(&rail), (Some(f32::INFINITY), Some("lines")));
}

#[test]
fn absent_or_invalid_launch_inputs_preserve_the_existing_recipient_state() {
    let mut rail = starred();
    let measure = DrawingTool::by_id("measure").unwrap();
    Model::update(&mut rail, Intent::Arm(Tool::Drawing(measure)));
    rail.switch_rail_magnet(true);
    Model::update(&mut rail, Intent::SetDock(ToolboxDock::Bottom));
    Model::update(&mut rail, Intent::RequestScroll(27.0));
    Model::update(&mut rail, Intent::RequestFlyout("lines".into()));
    let staged = rail.apply_launch(RailLaunch::capture(|name| match name {
        "QUANTICK_DRAWING_TOOL" => Some("unknown".into()),
        "QUANTICK_DRAWING_MAGNET" => Some(" 1 ".into()),
        "QUANTICK_TOOLBOX_DOCK" => Some("right".into()),
        "QUANTICK_TOOLBAR_SCROLL" => Some("NaN".into()),
        _ => None,
    }));
    assert!(!staged);
    assert_eq!(rail.tool.id(), "measure");
    assert!(rail.magnet);
    assert_eq!(rail.favorites.len(), 1);
    assert_eq!(rail.dock, ToolboxDock::Bottom);
    assert_eq!(pending(&rail), (Some(27.0), Some("lines")));
}

#[test]
fn malformed_unicode_is_absence_for_every_launch_input() {
    #[cfg(windows)]
    let invalid = {
        use std::os::windows::ffi::OsStringExt;
        std::ffi::OsString::from_wide(&[0xd800])
    };
    #[cfg(unix)]
    let invalid = {
        use std::os::unix::ffi::OsStringExt;
        std::ffi::OsString::from_vec(vec![0xff])
    };
    let mut rail = starred();
    let staged = rail.apply_launch(RailLaunch::capture(|_| Some(invalid.clone())));
    assert!(!staged);
    assert_eq!(rail.tool, Tool::Pointer);
    assert!(!rail.magnet);
    assert_eq!(rail.favorites.len(), 1);
    assert_eq!(rail.dock, ToolboxDock::Left);
    assert_eq!(pending(&rail), (None, None));
}

/// The grammar row by row, on a rail holding one star: a switch takes exactly
/// `1`, a dock exactly its lowercase name, a scroll a finite number (clamped
/// at zero) or `end`, and a favorites list that names nothing known still
/// replaces the stars.
#[test]
fn each_launch_input_parses_exactly() {
    type Read = (
        bool,
        ToolboxDock,
        Option<f32>,
        Option<&'static str>,
        usize,
        bool,
    );
    let rows: &[(&str, &str, &str, Read)] = &[
        (
            "magnet padded",
            "QUANTICK_DRAWING_MAGNET",
            " 1 ",
            (false, ToolboxDock::Left, None, None, 1, false),
        ),
        (
            "magnet zero",
            "QUANTICK_DRAWING_MAGNET",
            "0",
            (false, ToolboxDock::Left, None, None, 1, false),
        ),
        (
            "dock uppercase",
            "QUANTICK_TOOLBOX_DOCK",
            "TOP",
            (false, ToolboxDock::Left, None, None, 1, false),
        ),
        (
            "dock bottom",
            "QUANTICK_TOOLBOX_DOCK",
            "bottom",
            (false, ToolboxDock::Bottom, None, None, 1, false),
        ),
        (
            "scroll negative",
            "QUANTICK_TOOLBAR_SCROLL",
            "-40",
            (false, ToolboxDock::Left, Some(0.0), None, 1, false),
        ),
        (
            "scroll inf",
            "QUANTICK_TOOLBAR_SCROLL",
            "inf",
            (false, ToolboxDock::Left, None, None, 1, false),
        ),
        (
            "scroll word",
            "QUANTICK_TOOLBAR_SCROLL",
            "far",
            (false, ToolboxDock::Left, None, None, 1, false),
        ),
        (
            "flyout blank",
            "QUANTICK_TOOLBOX_FLYOUT",
            " ",
            (false, ToolboxDock::Left, None, Some(""), 1, false),
        ),
        (
            "favorites blank",
            "QUANTICK_TOOL_FAVORITES",
            " , ",
            (false, ToolboxDock::Left, None, None, 0, true),
        ),
        (
            "favorites unknown",
            "QUANTICK_TOOL_FAVORITES",
            "no-such-tool",
            (false, ToolboxDock::Left, None, None, 0, true),
        ),
    ];
    for (row, hook, raw, expected) in rows {
        let mut rail = starred();
        let staged = rail.apply_launch(RailLaunch::capture(|name| {
            (name == *hook).then(|| (*raw).into())
        }));
        let (target, flyout) = pending(&rail);
        let read = (
            rail.magnet,
            rail.dock,
            target,
            flyout,
            rail.favorites.len(),
            staged,
        );
        assert_eq!(read, *expected, "{row}");
    }
}
