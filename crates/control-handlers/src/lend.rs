//! The window's write lend: a family's owner is built from what the window lends for one call.
//! - Owner: the family's port, the trait its handlers act through.
//! - [`Family`]: names what one call borrows of that owner; a command over it is bound
//!   `H: Lend<F>`, and the one blanket below lends it from any [`WorkspaceLender`], so a family
//!   adds no impl on the window and no host trait of its own.
//! - Trade alone still names a host trait instead, `PaperHost`, written by `lent_host!`.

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
    /// What one call borrows of the owner: boxed, or an `Option` where a
    /// window may have none.
    type Lent<'a>;
}

/// A host that lends family `F`'s owner for one call. With two families in
/// one bound, name the one meant: `Lend::<F>::lend(host)`.
pub trait Lend<F: Family> {
    fn lend(&mut self) -> F::Lent<'_>;
}

/// Every window that lends its calls lends each family its calls convert into.
impl<H: WorkspaceLender + ?Sized, F: Family> Lend<F> for H
where
    for<'a> H::Calls<'a>: Into<F::Lent<'a>>,
{
    fn lend(&mut self) -> F::Lent<'_> {
        self.calls().into()
    }
}

/// The trade family's host: the trait as written, the blanket lending its
/// owner from any [`WorkspaceLender`] and a `From` boxing any owner as it is.
/// No other family may use it; a new one is a [`Family`].
macro_rules! lent_host {
    (
        $(#[$m:meta])*
        $vis:vis trait $host:ident {
            fn $lend:ident(&mut self) -> Box<dyn $port:ident + '_>;
        }
        impl From;
    ) => {
        $(#[$m])*
        $vis trait $host {
            fn $lend(&mut self) -> Box<dyn $port + '_>;
        }

        /// Every window that lends its calls lends this family's owner.
        impl<H: $crate::lend::WorkspaceLender + ?Sized> $host for H
        where
            for<'a> H::Calls<'a>: Into<Box<dyn $port + 'a>>,
        {
            fn $lend(&mut self) -> Box<dyn $port + '_> {
                self.calls().into()
            }
        }

        /// Lent calls that are themselves the owner convert as they are.
        impl<'a, T: $port + 'a> From<T> for Box<dyn $port + 'a> {
            fn from(owner: T) -> Self {
                Box::new(owner)
            }
        }
    };
}
pub(crate) use lent_host;
