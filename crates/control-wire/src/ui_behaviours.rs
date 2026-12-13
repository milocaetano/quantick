//! The UI behaviours no handler module owns: none now, every row lives in the
//! `BEHAVIOURS` of its handler. [`FAMILIES`] stays as the join's first slice. Read [`quantick_operability`] for why the rows are written
//! and the drift guard is mechanical.
//!
//! A new behaviour is a row in the `BEHAVIOURS` of the handler module whose
//! call performs it (see the manifest's `ui:`); the
//! guard tells you when a row is missing — it names the registry entry
//! nothing claims — and it will not tell you what the row should say, because
//! that is the decision the table exists to record: either a capability
//! performs the behaviour, or somebody has written down why none does.

use quantick_operability::UiBehaviour;

/// Rows no handler owns.
pub const FAMILIES: &[&[UiBehaviour]] = &[];
