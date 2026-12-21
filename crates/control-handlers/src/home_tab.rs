//! The Home tab through its owner, which the window lends ([`HomeTabHost`]).
use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use crate::lend::{Family, Lend};
use quantick_control::{error::ControlError, registry::RegistryError};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_wire::home_tab::{
    HOME_LEAVE, HOME_SHOW, HomeLeaveInput, HomeLeaveResult, HomeShowInput, HomeShowResult,
};
use quantick_control_wire::scene::ActiveSurfaceDto;
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_workspace::arrangement::strip::{MarketShown, StripSurface};

const NO_HOME: &str = "the Home tab is unavailable";

/// Home's family: every call borrows the strip's [`HomeTab`], `None` for a
/// window without a strip.
pub struct Home;

impl Family for Home {
    type Lent<'a> = Option<HomeTab<'a>>;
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
pub fn show_home<H: Lend<Home> + ?Sized>(app: &mut H) -> Result<(), ControlError> {
    lent(app).map(HomeTab::show)
}

/// Put the market Home hid back on screen.
///
/// # Errors
/// A window that lends no Home.
pub fn leave_home<H: Lend<Home> + ?Sized>(app: &mut H) -> Result<(), ControlError> {
    lent(app).map(HomeTab::leave)
}

fn lent<H: Lend<Home> + ?Sized>(app: &mut H) -> Result<HomeTab<'_>, ControlError> {
    (app.lend()).ok_or_else(|| ControlError::invalid_request(NO_HOME))
}

/// Outside the replay trace: Home works during a replay because it changes no
/// market, and a recorded call must not bring Home up when a session re-runs.
pub fn register<H: Lend<Home> + ?Sized, A: JournalAccess>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    dock_call::<HomeShowInput, H, A>(registry)?;
    dock_call::<HomeLeaveInput, H, A>(registry)
}

impl<H: Lend<Home> + ?Sized> Call<H> for HomeShowInput {
    type Input = Self;
    type Answer = HomeShowResult;
    const SPEC: CallSpec = CallSpec::untraced(HOME_SHOW);

    fn run<A: JournalAccess>(
        _: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<HomeShowResult, ControlError> {
        show_home(host)?;
        Ok(HomeShowResult {
            active_surface: ActiveSurfaceDto::Home,
        })
    }
}

impl<H: Lend<Home> + ?Sized> Call<H> for HomeLeaveInput {
    type Input = Self;
    type Answer = HomeLeaveResult;
    const SPEC: CallSpec = CallSpec::untraced(HOME_LEAVE);

    fn run<A: JournalAccess>(
        _: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<HomeLeaveResult, ControlError> {
        leave_home(host)?;
        Ok(HomeLeaveResult {
            active_surface: ActiveSurfaceDto::Market,
        })
    }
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
