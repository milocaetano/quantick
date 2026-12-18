//! The Home tab through its owner, which the window lends ([`HomeTabHost`]).
use crate::call::{answer, parse};
use crate::lend::WorkspaceLender;
use quantick_control::{envelope::ActorContext, error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use quantick_control_wire::home_tab::{
    HOME_LEAVE, HOME_SHOW, HomeLeaveInput, HomeLeaveResult, HomeShowInput, HomeShowResult,
};
use quantick_control_wire::scene::ActiveSurfaceDto;
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_workspace::arrangement::strip::{MarketShown, StripSurface};
use serde_json::Value;

const NO_HOME: &str = "the Home tab is unavailable";

/// What the window lends the Home calls.
pub trait HomeTabHost {
    /// The owner, borrowed for one call; `None` for a host without a strip.
    fn home_tab(&mut self) -> Option<HomeTab<'_>> {
        None
    }
}

/// Every window that lends its calls lends Home: the calls convert into
/// the strip's owner through the app's wiring.
impl<H: WorkspaceLender + ?Sized> HomeTabHost for H
where
    for<'a> H::Calls<'a>: Into<HomeTab<'a>>,
{
    fn home_tab(&mut self) -> Option<HomeTab<'_>> {
        Some(self.calls().into())
    }
}

/// Home's owner for one call: the strip's surface and the market on screen,
/// which Home holds while it hides it.
pub struct HomeTab<'a> {
    surface: &'a mut StripSurface,
    shown: MarketShown<'a>,
}

impl<'a> HomeTab<'a> {
    #[must_use]
    pub fn new(surface: &'a mut StripSurface, shown: MarketShown<'a>) -> Self {
        Self { surface, shown }
    }
    /// Bring Home over the market on screen.
    pub fn show(self) {
        self.surface.show_home(self.shown);
    }
    /// Put the market Home hid back on screen.
    pub fn leave(self) {
        self.surface.show_market();
    }
}

/// Bring Home over the market on screen.
///
/// # Errors
/// A window that lends no Home.
pub fn show_home<H: HomeTabHost + ?Sized>(app: &mut H) -> Result<(), ControlError> {
    lent(app).map(HomeTab::show)
}

/// Put the market Home hid back on screen.
///
/// # Errors
/// A window that lends no Home.
pub fn leave_home<H: HomeTabHost + ?Sized>(app: &mut H) -> Result<(), ControlError> {
    lent(app).map(HomeTab::leave)
}

fn lent<H: HomeTabHost + ?Sized>(app: &mut H) -> Result<HomeTab<'_>, ControlError> {
    (app.home_tab()).ok_or_else(|| ControlError::invalid_request(NO_HOME))
}

/// Outside the replay trace: Home works during a replay because it changes no
/// market, and a recorded call must not bring Home up when a session re-runs.
pub fn register<H: HomeTabHost + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register_outside_replay(
        spec_descriptor::<HomeShowInput, HomeShowResult>(&HOME_SHOW),
        show,
    )?;
    registry.register_outside_replay(
        spec_descriptor::<HomeLeaveInput, HomeLeaveResult>(&HOME_LEAVE),
        leave,
    )
}

fn show<H: HomeTabHost + ?Sized, A>(
    app: &mut H,
    _: &mut A,
    _: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let _: HomeShowInput = parse(value)?;
    show_home(app)?;
    answer(&HomeShowResult {
        active_surface: ActiveSurfaceDto::Home,
    })
}

fn leave<H: HomeTabHost + ?Sized, A>(
    app: &mut H,
    _: &mut A,
    _: &ActorContext,
    value: &Value,
) -> Result<Value, ControlError> {
    let _: HomeLeaveInput = parse(value)?;
    leave_home(app)?;
    answer(&HomeLeaveResult {
        active_surface: ActiveSurfaceDto::Market,
    })
}

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "home.show",
        title: "Show the Home tab",
        reach: "first tab of the market title strip, Ctrl+1, Ctrl+Shift+H",
        keys: &[
            (Source::TabAction, "Home"),
            (Source::Hotkey, "HOME_SHORTCUT"),
            (Source::Hotkey, "HOME_ALT_SHORTCUT"),
        ],
        mapping: Mapping::Capabilities(&["home.show"]),
    },
    UiBehaviour {
        id: "home.leave",
        title: "Leave the Home tab",
        reach: "the active market's chip, Ctrl+Tab and Ctrl+Shift+Tab while Home shows",
        keys: &[(
            Source::Authored,
            "market chip click and tab cycling while Home shows",
        )],
        mapping: Mapping::Capabilities(&["home.leave"]),
    },
];

#[cfg(test)]
#[path = "home_tab_tests.rs"]
mod tests;
