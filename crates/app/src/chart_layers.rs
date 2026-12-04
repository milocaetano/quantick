//! Which chart layers are painted, and where each choice is persisted.
//!
//! The canvas stacks a dozen independent things — resting liquidity, candles,
//! bubbles, indicator plots, drawings, the axes' grid, the last-price line, the
//! backfill divider, the crosshair. The right-click layer menu is one place to
//! switch any of them off.
//!
//! It is deliberately *not* a second copy of their state. Each entry resolves
//! to the one field that already owns that layer (see
//! [`crate::pane::ChartPane::layer_read`]), so the menu and the toolbar/dock
//! can never disagree about a pixel. This module only names the layers and
//! stores the switches nothing else stores.
//!
//! The layers belong to the pane that draws them (§11: the flow pane has the
//! tape and everything read off it, the time pane has neither), so the menu is
//! the pane's and each pane answers for its own canvas. Two of them are not the
//! pane's to switch — the grid lives in the window's shared chart style, and
//! hiding an indicator has to reach the state file the app owns — so the menu
//! records those as [`quantick_layers::LayerActions`] and the app settles them.
//!
//! One layer is switchable here but persisted elsewhere: the live lane's marks
//! belong to the order-flow preset, which a feed may declare and the dock
//! saves as a unit. Writing them here too would give one field two files to
//! disagree over, so the preset stays their home.
//!
//! The tape's own three — whether it is on the canvas at all, and which of its
//! two flow layers it draws — *are* stored here, and for the opposite reason:
//! the preset explicitly refuses to carry them (a look may not switch a layer),
//! which left them with no home at all and the tape opening on its defaults
//! every launch. They resolve to the fields on
//! [`quantick_orderflow::LiveLaneStyle`], same as every other entry resolves to
//! the one field that already owns its layer.
//!
//! The file itself — its shipped default, the overlay of the trader's answers
//! on it, and the write — is [`quantick_stores::chart_layers`]'s. This module
//! locates it and walks the live panes.

use std::path::PathBuf;

use quantick_layers::LAYERS_FILE;

mod session;
pub(crate) mod shortcuts;
pub(crate) use session::{maintain, restore};

/// The layer-visibility file the app opens with and writes back to.
///
/// Under test it is a scratch file of its own per app instead. The app's own
/// tests build many apps and draw many frames in one process, and a store
/// rooted in the working directory would have them restoring one another's
/// canvas — and rewriting the repo's copy while they did it.
#[must_use]
pub(crate) fn default_path() -> PathBuf {
    if cfg!(test) {
        return crate::store_home::test_path(LAYERS_FILE);
    }
    crate::store_home::resolve(LAYERS_FILE)
}
