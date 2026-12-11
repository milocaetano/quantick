//! The one place an integer narrowing that cannot fail is asserted.
//!
//! Arena offsets, node ids and slot counts are produced by this crate from a
//! bounded script, so they always fit; routing the conversion through one
//! helper keeps the `expect` lint armed everywhere else.

use std::fmt::Debug;

/// Narrow an integer the compiler or arena has already bounded.
#[track_caller]
#[allow(
    clippy::expect_used,
    reason = "arena offsets, node ids and slot counts come from a script bounded far below u32::MAX; failure is a compiler bug, not script input"
)]
pub(crate) fn narrow<T, U: TryFrom<T>>(value: T) -> U
where
    U::Error: Debug,
{
    U::try_from(value).expect("bounded index fits the target integer type")
}

/// A value an earlier step of the same pass has just put in place.
#[track_caller]
#[allow(
    clippy::expect_used,
    reason = "callers name a value the same pass pushed or recorded a moment earlier; absence is a compiler bug, not script input"
)]
pub(crate) fn present<T>(value: Option<T>, what: &'static str) -> T {
    value.expect(what)
}
