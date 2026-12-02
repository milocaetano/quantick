//! The window's one write lend: every family's owner is built from what it
//! lends for one call.
//!
//! Contract: [`WorkspaceLender`] is implemented once, by the window
//! (`ControlWindow` in the app, over its bound workspace) and by a test
//! window; never per family. A family that writes through the window adds
//! no impl on it. It declares, in its own file here, its owner port and a
//! blanket host over this trait (`trade::PaperHost` is the exemplar), and
//! the app adds one `From` from the lent calls to that owner in the
//! family's wiring file (`app/src/app/paper_wiring.rs`). Handlers keep
//! naming the family host, never this trait. This module names no family,
//! so every family may import it without a module cycle.

/// The window, lending its split borrow for the length of one call.
pub trait WorkspaceLender {
    /// The fields a call reaches, borrowed apart for `'a`.
    type Calls<'a>: 'a
    where
        Self: 'a;
    /// Lend the calls; each family's host turns them into its owner.
    fn calls(&mut self) -> Self::Calls<'_>;
}
