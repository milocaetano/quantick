//! Version 2 of the layout calls that answer with the arrangement: the
//! same acts, with the context column's share carried as an exact decimal.
//!
//! Version 1 declares `fraction` as a JSON number, and the control wire
//! refuses floating-point JSON in both directions (`quantick_control::codec`).
//! So a v1 `layout.pane.resize` can only be sent the integers 0 and 1, and
//! every v1 call that answers a `LayoutResult` — `layout.focus.set`,
//! `layout.pane.collapse`, `layout.pane.expand`, `layout.flow.collapse`,
//! `layout.flow.expand`, `layout.pane.move`,
//! `layout.preset.apply`, `layout.pane.set_interval`,
//! `layout.pane.set_bar_spec` and a successful `layout.pane.resize` — acts, and then the gateway cannot encode the answer
//! and tells the client `control.capability_unavailable`. The retry matrix's
//! transport tests found it: the call applied, and the client was told it
//! had not.
//!
//! Changing v1's field is a breaking change to a published capability, which
//! the contract answers by bumping the capability's version and keeping the
//! previous one (`docs/control-plane/control-contract.md` §4). So v1 stays
//! registered and unchanged, and this module docks v2 beside it: one more
//! descriptor per call, derived from the v1 descriptor rather than restated,
//! and one call per v1 call that runs it and re-encodes its answer.
//!
//! # Why a decimal string and not integer millionths
//!
//! `CanonicalDecimal` is how this contract already writes an exact decimal:
//! prices, and `workspace.summary`'s own `split_fraction` — the very value
//! this field reports. Integer millionths would be a second encoding of one
//! quantity with a unit nothing else uses, and the answer and its readback
//! could then disagree in format. Both sides here round the stored `f32` to
//! [`FRACTION_DECIMAL_PLACES`] exactly as `workspace.summary` does, and an
//! input is refused past that many places, so any fraction a client sends is
//! the fraction it reads back: an `f32` in 0..1 is accurate to far better
//! than half a unit in the sixth place.

use std::marker::PhantomData;

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec};
use crate::lend::Lend;
use quantick_control::wire::canonical_f64;
use quantick_control::{
    error::ControlError,
    registry::CapabilityDescriptor,
    wire::{CanonicalDecimal, WireU64},
};
use rust_decimal::{Decimal, prelude::ToPrimitive};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

// Decimal places `fraction` is written and accepted with: `workspace.summary`'s
// own, so the answer and the readback are one number written one way.
use quantick_control_wire::workspace::SPLIT_FRACTION_DECIMAL_PLACES as FRACTION_DECIMAL_PLACES;

use super::{LayoutResult, Layouts, ResizeInput, TabTarget, tab_index};

/// The version this module registers.
pub const VERSION: u32 = 2;

/// What a v2 layout call answers with: v1's `LayoutResult`, with `fraction`
/// exact.
#[derive(Debug, Clone, Serialize, JsonSchema)]
pub struct LayoutResultV2 {
    /// The tab that changed.
    pub tab_id: WireU64,
    /// The preset the canvas now matches.
    pub preset_id: String,
    /// How many panes it draws.
    pub pane_count: WireU64,
    /// The focused pane's address.
    pub focused_pane: WireU64,
    /// The context column's share of the canvas, 0..1, to six places — the
    /// same number `workspace.summary` reports as `split_fraction`.
    pub fraction: CanonicalDecimal,
    /// Whether the context column is collapsed to its rail.
    pub collapsed: bool,
    /// Whether the right flow chart is folded to its rail.
    pub flow_collapsed: bool,
    /// Whether the call changed anything. `false` is a real answer: applying
    /// the layout that is already showing is a no-op, not a failure.
    pub changed: bool,
}

/// `layout.pane.resize` v2's input: v1's, with `fraction` exact.
#[derive(Debug, Clone, Deserialize, Serialize, JsonSchema)]
pub struct ResizeInputV2 {
    #[serde(flatten)]
    pub target: TabTarget,
    /// The share, 0..1, as an exact decimal with at most six places. Held
    /// inside the same floor a drag is held to.
    pub fraction: CanonicalDecimal,
}

/// v1 call `C` at version 2: its input and act, its answer exact.
pub struct V2<C>(PhantomData<C>);

impl<H, C> Call<H> for V2<C>
where
    H: Lend<Layouts> + ?Sized,
    C: Call<H, Answer = LayoutResult>,
{
    type Input = C::Input;
    type Answer = LayoutResultV2;
    const SPEC: CallSpec = C::SPEC;
    const PUBLISH: fn(&mut CapabilityDescriptor) = versioned;

    fn run<A: JournalAccess>(
        input: C::Input,
        app: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<LayoutResultV2, ControlError> {
        exact(C::run(input, app, cx)?)
    }
}

/// Resize, with the share read as an exact decimal and handed to the v1 body
/// as the number it has always taken — in process, where no wire is crossed.
impl<H: Lend<Layouts> + ?Sized> Call<H> for ResizeInputV2 {
    type Input = Self;
    type Answer = LayoutResultV2;
    const SPEC: CallSpec = <ResizeInput as Call<H>>::SPEC;
    const PUBLISH: fn(&mut CapabilityDescriptor) = versioned;

    fn run<A: JournalAccess>(
        input: Self,
        app: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<LayoutResultV2, ControlError> {
        let fraction: Decimal = input
            .fraction
            .as_str()
            .parse()
            .map_err(|error| ControlError::invalid_request(format!("fraction: {error}")))?;
        if fraction.scale() > FRACTION_DECIMAL_PLACES {
            return Err(ControlError::invalid_request(format!(
                "a share is written with at most {FRACTION_DECIMAL_PLACES} decimal places, so the \
                 one read back is the one sent"
            )));
        }
        // The v1 body clamps to 0..1 and only its canvas-width floor would refuse
        // an out-of-range share — a floor it skips on a tab not drawn yet. v1
        // could never carry anything but 0 or 1; v2 can, so it refuses here what
        // clamping would otherwise quietly rewrite into a different share.
        if fraction < Decimal::ZERO || fraction > Decimal::ONE {
            return Err(ControlError::invalid_request(format!(
                "a share is between 0 and 1; {fraction} is not"
            )));
        }
        // The width floor a drag is held to is checked against the canvas the tab
        // last drew, and a tab not drawn yet — a background tab after a restore —
        // has none. v1 could only send 0 or 1 there; v2 can send any share, and
        // one under the floor would be stored as a width no drag can reach, which
        // the trader's next nudge then collapses. So v2 refuses until the tab has
        // been shown.
        let mut lent = app.lend();
        let index = tab_index(&*lent, input.target)?;
        let drawn = lent
            .layout_tab(index)
            .is_some_and(|tab| tab.last_canvas_width() > 0.0);
        drop(lent);
        if !drawn {
            return Err(ControlError::invalid_request(
                "this tab has not been drawn yet, so no share can be held to the floor a drag is held to; resize it once the tab is shown",
            ));
        }
        let fraction = fraction
            .to_f64()
            .ok_or_else(|| ControlError::invalid_request("fraction is out of range"))?;
        let v1 = ResizeInput {
            target: input.target,
            fraction,
        };
        exact(<ResizeInput as Call<H>>::run(v1, app, cx)?)
    }
}

/// The v1 descriptor, at this version.
pub(super) fn versioned(v1: &mut CapabilityDescriptor) {
    v1.version = VERSION;
    v1.description = format!(
        "{} Version 2 carries the context column's share as an exact decimal; version 1's number cannot cross the wire.",
        v1.description
    );
}

/// v1's answer, re-encoded: `fraction` from the number v1 computed to the
/// exact decimal v2 publishes.
fn exact(v1: LayoutResult) -> Result<LayoutResultV2, ControlError> {
    let fraction = canonical_f64(v1.fraction, FRACTION_DECIMAL_PLACES)
        .ok_or_else(|| ControlError::invalid_request("the layout result carries no fraction"))?;
    Ok(LayoutResultV2 {
        tab_id: v1.tab_id,
        preset_id: v1.preset_id,
        pane_count: v1.pane_count,
        focused_pane: v1.focused_pane,
        fraction,
        collapsed: v1.collapsed,
        flow_collapsed: v1.flow_collapsed,
        changed: v1.changed,
    })
}
