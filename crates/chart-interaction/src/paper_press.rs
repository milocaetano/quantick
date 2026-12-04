//! What a pane tells the paper desk about the pointer before the desk
//! arbitrates the primary button: whether the pointer sits on chrome, whether
//! a drawing handle may claim the press, and which wheel axis carries the
//! ruler's travel. The pane measures the geometry; the desk decides the rest.

/// The pointer facts a pane measured this frame.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PanePointer {
    /// Over floating chrome: a flyout or panel above the canvas.
    pub over_floating: bool,
    /// On the pane's own chrome: an indicator pane's header, chevron or
    /// divider, or a layer capsule.
    pub on_pane_chrome: bool,
    /// Within the lane divider's grip or a folded side's rail.
    pub on_lane_handle: bool,
    /// The pointer tool is the armed tool.
    pub pointer_tool: bool,
    pub shift: bool,
    pub command: bool,
    pub alt: bool,
}

impl PanePointer {
    /// Whether the pointer sits on chrome, modifier or not: those pixels
    /// already mean something to a press, so the desk starts no paper press
    /// and shows no paper cursor there.
    #[must_use]
    pub fn on_chrome(self) -> bool {
        self.over_floating || self.on_pane_chrome || self.on_lane_handle
    }

    /// Whether the pane should ask if a drawing handle lies under the
    /// pointer, which then claims the press from the paper aim.
    ///
    /// The aim claims the whole plot, so it yields to a handle; only a
    /// handle, never a body, since a body may be huge (a fixed-range profile
    /// claims its whole strip) and moves with no modifier. The pick runs only
    /// with a modifier down, the bounded pick the pointer tool performs.
    #[must_use]
    pub fn handle_may_claim(self) -> bool {
        self.pointer_tool && !self.on_chrome() && (self.shift || self.command || self.alt)
    }
}

/// The wheel travel the paper ruler reads from a raw scroll delta.
///
/// Windows turns a vertical wheel into horizontal scroll while a modifier is
/// held, so the travel arrives on `x` for exactly the gesture the ruler is
/// made of; reading only `y` left the ruler blind whenever the key was held.
#[must_use]
pub fn wheel_travel(x: f32, y: f32) -> f32 {
    if y.abs() > f32::EPSILON { y } else { x }
}

#[cfg(test)]
mod paper_press_tests {
    use super::*;

    #[test]
    fn chrome_under_the_pointer_comes_from_any_of_its_sources() {
        let rows: [(&str, PanePointer, bool); 4] = [
            ("bare canvas", PanePointer::default(), false),
            (
                "floating panel",
                PanePointer {
                    over_floating: true,
                    ..PanePointer::default()
                },
                true,
            ),
            (
                "pane chrome",
                PanePointer {
                    on_pane_chrome: true,
                    ..PanePointer::default()
                },
                true,
            ),
            (
                "lane handle",
                PanePointer {
                    on_lane_handle: true,
                    ..PanePointer::default()
                },
                true,
            ),
        ];
        for (name, pointer, want) in rows {
            assert_eq!(pointer.on_chrome(), want, "{name}");
        }
    }

    #[test]
    fn a_handle_may_claim_only_under_the_pointer_tool_with_a_modifier_off_chrome() {
        let tool = PanePointer {
            pointer_tool: true,
            ..PanePointer::default()
        };
        let rows: [(&str, PanePointer, bool); 7] = [
            (
                "shift",
                PanePointer {
                    shift: true,
                    ..tool
                },
                true,
            ),
            (
                "command",
                PanePointer {
                    command: true,
                    ..tool
                },
                true,
            ),
            ("alt", PanePointer { alt: true, ..tool }, true),
            ("no modifier", tool, false),
            (
                "another tool",
                PanePointer {
                    shift: true,
                    ..PanePointer::default()
                },
                false,
            ),
            (
                "floating chrome",
                PanePointer {
                    shift: true,
                    over_floating: true,
                    ..tool
                },
                false,
            ),
            (
                "lane handle",
                PanePointer {
                    alt: true,
                    on_lane_handle: true,
                    ..tool
                },
                false,
            ),
        ];
        for (name, pointer, want) in rows {
            assert_eq!(pointer.handle_may_claim(), want, "{name}");
        }
    }

    #[test]
    fn the_wheel_travel_falls_back_to_x_when_a_modifier_turned_it() {
        let rows: [(&str, (f32, f32), f32); 4] = [
            ("vertical", (0.0, 3.0), 3.0),
            ("both, vertical wins", (5.0, -2.0), -2.0),
            ("turned horizontal by a modifier", (-4.0, 0.0), -4.0),
            ("still", (0.0, 0.0), 0.0),
        ];
        for (name, (x, y), want) in rows {
            assert_eq!(wheel_travel(x, y), want, "{name}");
        }
    }
}
