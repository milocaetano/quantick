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
    /// Within the lane divider's grip, a folded side's rail or a split's grab.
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

/// One thing the hand did within a frame, in the order the window heard it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum HandEvent<K> {
    Moved([f32; 2]),
    /// The primary button went down (`true`) or up here, with these keys held.
    Button([f32; 2], bool, K),
    Keys(K),
    /// The window lost the focus.
    Blurred,
}

/// The hand a frame leaves behind. On the frame that lets the button go, place
/// and keys are the release's own, not what the hand did next.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Hand<K> {
    pub at: Option<[f32; 2]>,
    pub keys: K,
    /// Where the button last went down within the frame.
    pub pressed_at: Option<[f32; 2]>,
    /// Within the frame, and with the button down, the hand travelled past a
    /// click, changed its keys or lost the window: its press is no click.
    pub broken: bool,
}

impl<K: Copy + PartialEq> Hand<K> {
    /// Read `events`. `at`, `keys` and `down` are how the frame ends, `from` is
    /// where a press still held from an earlier frame went down, and `travel`
    /// is how far a click may stray.
    #[must_use]
    pub fn read(
        events: impl IntoIterator<Item = HandEvent<K>>,
        (at, keys, down): (Option<[f32; 2]>, K, bool),
        from: Option<[f32; 2]>,
        travel: f32,
    ) -> Self {
        let mut hand = Self {
            at,
            keys,
            pressed_at: None,
            broken: false,
        };
        let mut origin = from;
        let mut held_keys = None;
        for event in events {
            match event {
                HandEvent::Button(at, true, keys) => {
                    (origin, held_keys) = (Some(at), Some(keys));
                    (hand.pressed_at, hand.broken) = (Some(at), false);
                }
                HandEvent::Button(at, false, keys) => {
                    if let Some(from) = origin.take() {
                        hand.broken |= strays(from, at, travel);
                        hand.broken |= held_keys.is_some_and(|held| held != keys);
                    }
                    if !down {
                        (hand.at, hand.keys) = (Some(at), keys);
                    }
                }
                HandEvent::Moved(at) => {
                    hand.broken |= origin.is_some_and(|from| strays(from, at, travel));
                }
                HandEvent::Keys(keys) if origin.is_some() => {
                    hand.broken |= held_keys.is_some_and(|held| held != keys);
                    held_keys = Some(keys);
                }
                HandEvent::Blurred => hand.broken |= origin.is_some(),
                HandEvent::Keys(_) => {}
            }
        }
        hand
    }
}

fn strays(from: [f32; 2], to: [f32; 2], travel: f32) -> bool {
    (to[0] - from[0]).hypot(to[1] - from[1]) > travel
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
#[path = "paper_press_tests.rs"]
mod paper_press_tests;
