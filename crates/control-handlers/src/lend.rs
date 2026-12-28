//! The window's write lend: a family's owner is built from what the window lends for one call.
//! - Owner: the family's port, the trait its handlers act through.
//! - [`Family`]: names what one call borrows of that owner; a command over it is bound
//!   `H: Lend<F>`, and the one blanket below lends it from any [`WorkspaceLender`], so a family
//!   adds no impl on the window and no host trait of its own.

/// The window, lending its split borrow for the length of one call.
pub trait WorkspaceLender {
    /// The fields a call reaches, borrowed apart for `'a`.
    type Calls<'a>: 'a
    where
        Self: 'a;
    /// Lend the calls; each family's host turns them into its owner.
    fn calls(&mut self) -> Self::Calls<'_>;
}

/// A family of commands over one owner port.
pub trait Family {
    /// What one call borrows of the owner, most often its port boxed. Never an
    /// `Option`: a window has every owner it lends.
    type Lent<'a>;
}

/// A host that lends family `F`'s owner for one call. With two families in
/// one bound, name the one meant: `Lend::<F>::lend(host)`.
pub trait Lend<F: Family> {
    fn lend(&mut self) -> F::Lent<'_>;
}

/// Every window that lends its calls lends each family its calls convert into.
/// To find the owner behind a `Lend<X>` bound, search for `impl Family for X`: its `Lent` is
/// what the call borrows.
impl<H: WorkspaceLender + ?Sized, F: Family> Lend<F> for H
where
    for<'a> H::Calls<'a>: Into<F::Lent<'a>>,
{
    fn lend(&mut self) -> F::Lent<'_> {
        self.calls().into()
    }
}
