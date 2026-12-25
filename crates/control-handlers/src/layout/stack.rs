//! Wire-to-canvas adapter for the addressed vertical splitter operation.

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec};
use crate::lend::Lend;
use quantick_control::wire::canonical_f32;
use quantick_control::{error::ControlError, wire::WireU64};
use quantick_control_wire::held::Invariant as _;
use quantick_control_wire::workspace::SPLIT_FRACTION_DECIMAL_PLACES;
use rust_decimal::{Decimal, prelude::ToPrimitive};

use super::{Layouts, RESIZE_PAIR, ResizePairInput, ResizePairResult, tab_at, tab_index};

impl<H: Lend<Layouts> + ?Sized> Call<H> for ResizePairInput {
    type Input = Self;
    type Answer = ResizePairResult;
    const SPEC: CallSpec = RESIZE_PAIR;

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<ResizePairResult, ControlError> {
        let app = &mut *host.lend();
        let fraction: Decimal = input
            .fraction
            .as_str()
            .parse()
            .map_err(|error| ControlError::invalid_request(format!("fraction: {error}")))?;
        if fraction.scale() > SPLIT_FRACTION_DECIMAL_PLACES
            || fraction < Decimal::ZERO
            || fraction > Decimal::ONE
        {
            return Err(ControlError::invalid_request(
                "fraction must be between 0 and 1 with at most six decimal places",
            ));
        }
        let fraction = fraction
            .to_f32()
            .ok_or_else(|| ControlError::invalid_request("fraction is out of range"))?;
        let index = tab_index(app, input.target)?;
        let tab_id = app.tab_id_at(index);
        let pair = (input.upper_pane_id.get(), input.lower_pane_id.get());
        let (fraction, changed) = tab_at(app, index)?
            .resize_context_pair(tab_id, pair, fraction, cx.actor.actor_kind)
            .ok_or_else(|| {
                ControlError::invalid_request(
                    "the current context stack must be visible and drawn before resizing",
                )
            })?
            .map_err(crate::invalid)?;
        Ok(ResizePairResult {
            tab_id: WireU64::new(tab_id),
            upper_pane_id: input.upper_pane_id,
            lower_pane_id: input.lower_pane_id,
            fraction: canonical_f32(fraction, SPLIT_FRACTION_DECIMAL_PLACES)
                .invariant("a clamped canvas fraction is a finite canonical decimal"),
            changed,
        })
    }
}
