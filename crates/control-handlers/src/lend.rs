//! The window's write lend, which every writing family migrates onto: the
//! family's owner is built from what the window lends for one call.
//!
//! Contract: [`WorkspaceLender`] is implemented once, by the window
//! (`ControlWindow` in the app, over its bound workspace) and by test
//! windows; never per family. The family blanket's `for<'a>` bound holds
//! only for a `'static` lender, as the window and every fake are. A fake
//! that lends no owner (`FakeWindow`) may implement a family host directly,
//! only while it implements no lender. A family that writes through the
//! window adds no impl on it. It declares, in its own file here, its owner
//! port, a blanket host over this trait and a `From` boxing any owner
//! (`trade::PaperHost` is the exemplar); the app implements the owner on the
//! lent calls in the family's wiring file (`app/src/app/paper_wiring.rs`),
//! or converts them into an adapter owner there. Handlers keep naming the
//! family host, never this trait. This module names no family, so every
//! family may import it without a module cycle.

/// The window, lending its split borrow for the length of one call.
pub trait WorkspaceLender {
    /// The fields a call reaches, borrowed apart for `'a`.
    type Calls<'a>: 'a
    where
        Self: 'a;
    /// Lend the calls; each family's host turns them into its owner.
    fn calls(&mut self) -> Self::Calls<'_>;
}
