//! What every crate's tests share and no shipped binary carries.
//!
//! Only ever a `[dev-dependencies]` entry — the graph guard refuses it in any
//! other table — so a release build never compiles a line of it. That is why
//! the helpers live in a crate rather than in a file each crate mounts with
//! `#[path]`: a dev edge costs a test build one small crate and costs the
//! shipped binary nothing.
//!
//! It depends on nothing but `std`. A fixture that needs a domain type
//! (`engine`'s seventh bar, `control`'s published schemas) stays with the
//! crate that owns the type, because linking it here would hand every crate
//! that tests on disk that domain crate too.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    reason = "a dev-only crate: a failed check or fixture panics like `assert!`"
)]

pub mod scratch;
