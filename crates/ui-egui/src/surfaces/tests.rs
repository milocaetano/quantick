#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::unreachable,
    reason = "test code: a failed expectation panics like `assert!`"
)]
use super::*;
use quantick_workspace::market_list::PaletteIntent;

/// Test probes reading the typed host effects a response carries.
impl SurfaceResponse {
    /// Every ask, folded the way the frame host folds them.
    pub(crate) fn late(self) -> quantick_ui_model::late_effects::LateEffects {
        quantick_ui_model::late_effects::LateEffects::fold(self.model_effects)
    }
    /// The paper pass's asks, merged, if any surface made one.
    pub(crate) fn paper_panel(self) -> Option<PaperPanelEffects> {
        self.model_effects
            .into_iter()
            .filter_map(|effect| match effect {
                HostEffect::PaperPanel(paper) => Some(paper),
                _ => None,
            })
            .reduce(|mut first, later| {
                first.merge(later);
                first
            })
    }
    pub(crate) fn undo_drawing(&self) -> bool {
        self.model_effects.iter().any(
            |effect| matches!(effect, HostEffect::Toast(toast) if !toast.undo_drawing.is_empty()),
        )
    }
    /// The first call the trader's hand made, if any.
    pub(crate) fn hand(self) -> Option<quantick_control_wire::command::Invoke> {
        self.late().hand.into_iter().next()
    }
    pub(crate) fn market(self) -> Option<PaletteIntent> {
        self.model_effects
            .into_iter()
            .find_map(|effect| match effect {
                HostEffect::MarketPalette(intent) => intent,
                _ => None,
            })
    }
}

/// A response is built once per registered surface and once for the
/// fold, **every frame**, and returned by value each time. So its size is
/// a per-frame cost, and the way it grows is by someone adding a field
/// that carries a whole configuration by value instead of boxing it —
/// which is exactly what [`FootprintChange::Applied`] and
/// [`ArmRequest::form`] box for.
///
/// The ceiling is generous rather than exact: struct layout is the
/// compiler's business and pinning today's number would fail on a
/// harmless field reorder. It is set where an unboxed configuration
/// would break it and ordinary growth would not — 264 bytes today, and
/// one unboxed `StoredPreset` is over 300 on its own.
const RESPONSE_SIZE_CEILING: usize = 512;

/// See [`RESPONSE_SIZE_CEILING`].
#[test]
fn a_response_stays_small_enough_to_return_every_frame() {
    let size = std::mem::size_of::<SurfaceResponse>();
    assert!(
        size <= RESPONSE_SIZE_CEILING,
        "SurfaceResponse is {size} bytes, over the {RESPONSE_SIZE_CEILING} ceiling — a new \
             request is carrying a configuration by value where it should box it"
    );
}

/// Order must not decide the outcome: a later surface with nothing to ask
/// cannot clear an earlier surface's request. Folding with `|=` rather
/// than assignment is what buys that, and this pins it.
#[test]
fn a_quiet_surface_cannot_cancel_an_earlier_request() {
    let mut merged = SurfaceResponse {
        model_effects: vec![HostEffect::Toast(quantick_ui_model::toast::Effects {
            undo_drawing: vec![(0, Default::default())],
        })],
    };
    merged.merge(SurfaceResponse::default());
    assert!(merged.undo_drawing());
}
