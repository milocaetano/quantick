//! The window's write lend: a family's owner is built from what the window lends for one call.
//! - Owner: the family's port, the trait its handlers act through.
//! - Host: lends one borrow of that owner per call (an `Option` where a window may have none).
//! - `lent_host!`: writes the host's blanket over [`WorkspaceLender`], which only the window and
//!   test windows implement, so a family adds no impl on the window. Handlers name the host.

/// The window, lending its split borrow for the length of one call.
pub trait WorkspaceLender {
    /// The fields a call reaches, borrowed apart for `'a`.
    type Calls<'a>: 'a
    where
        Self: 'a;
    /// Lend the calls; each family's host turns them into its owner.
    fn calls(&mut self) -> Self::Calls<'_>;
}

/// The shape of a lent family host: the host trait as written, the blanket
/// lending its owner from any [`WorkspaceLender`] and, after `impl From;`, a
/// `From` boxing any owner as it is. The first method lends the owner, boxed
/// or as an `Option` (`Some` from a lender); further trait items pass through.
macro_rules! lent_host {
    (
        $(#[$m:meta])*
        $vis:vis trait $host:ident {
            $(#[$fm:meta])*
            fn $lend:ident(&mut self) -> Box<dyn $($port:ident)::+ + '_> $body:tt
            $($rest:tt)*
        }
        $(impl $from:ident;)?
    ) => {
        $(#[$m])*
        $vis trait $host {
            $(#[$fm])*
            fn $lend(&mut self) -> Box<dyn $($port)::+ + '_> $body
            $($rest)*
        }

        /// Every window that lends its calls lends this family's owner.
        impl<H: $crate::lend::WorkspaceLender + ?Sized> $host for H
        where
            for<'a> H::Calls<'a>: Into<Box<dyn $($port)::+ + 'a>>,
        {
            fn $lend(&mut self) -> Box<dyn $($port)::+ + '_> {
                self.calls().into()
            }
        }

        $crate::lend::lent_host!(@from [$($from)?] $($port)::+);
    };
    (
        $(#[$m:meta])*
        $vis:vis trait $host:ident {
            $(#[$fm:meta])*
            fn $lend:ident(&mut self) -> Option<Box<dyn $($port:ident)::+ + '_>> $body:tt
            $($rest:tt)*
        }
        $(impl $from:ident;)?
    ) => {
        $(#[$m])*
        $vis trait $host {
            $(#[$fm])*
            fn $lend(&mut self) -> Option<Box<dyn $($port)::+ + '_>> $body
            $($rest)*
        }

        /// Every window that lends its calls lends this family's owner.
        impl<H: $crate::lend::WorkspaceLender + ?Sized> $host for H
        where
            for<'a> H::Calls<'a>: Into<Box<dyn $($port)::+ + 'a>>,
        {
            fn $lend(&mut self) -> Option<Box<dyn $($port)::+ + '_>> {
                Some(self.calls().into())
            }
        }

        $crate::lend::lent_host!(@from [$($from)?] $($port)::+);
    };
    (@from [] $($port:ident)::+) => {};
    (@from [From] $($port:ident)::+) => {
        /// Lent calls that are themselves the owner convert as they are.
        impl<'a, T: $($port)::+ + 'a> From<T> for Box<dyn $($port)::+ + 'a> {
            fn from(owner: T) -> Self {
                Box::new(owner)
            }
        }
    };
}
pub(crate) use lent_host;
