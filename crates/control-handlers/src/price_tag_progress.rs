//! The forming bar's progress on the last-price tag, over the chart look
//! owner's port ([`ChartStyleOwner`]). The setting belongs to the market the
//! addressed pane shows; the port resolves that market and keeps it.
//!
//! A display preference with no market-data side effect, docked outside
//! every replay: a replay's control trace never re-runs it.
//!
//! Rate class: a human or an agent changing a preference. Never per trade.
use crate::call::{answer, parse};
use crate::chart_settings::ChartStyleHost;
use crate::wire::price_tag_progress::{
    PRICE_TAG_PROGRESS, PriceTagProgressInput, PriceTagProgressResult,
};
use quantick_control::{error::ControlError, registry::RegistryError, wire::ActorContext};
use quantick_control_host::actions::ActionRegistry;
use quantick_control_host::authority::spec_descriptor;
use serde_json::Value;

pub fn register<H: ChartStyleHost + ?Sized, A>(
    registry: &mut ActionRegistry<H, A>,
) -> Result<(), RegistryError> {
    registry.register_outside_replay(
        spec_descriptor::<PriceTagProgressInput, PriceTagProgressResult>(&PRICE_TAG_PROGRESS),
        set,
    )
}

fn set<H: ChartStyleHost + ?Sized, A>(
    host: &mut H,
    _access: &mut A,
    _actor: &ActorContext,
    input: &Value,
) -> Result<Value, ControlError> {
    let input: PriceTagProgressInput = parse(input)?;
    let changed = host.style_owner().set_price_tag_progress(
        input.tab_id.get(),
        input.pane_id.get(),
        input.on,
    )?;
    answer(&input.result(changed))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// One market, two panes of it, one pane of another.
    #[derive(Default)]
    struct Markets {
        off: Vec<&'static str>,
    }

    impl crate::chart_settings::ChartStyleHost for Markets {
        fn style_owner(&mut self) -> Box<dyn crate::chart_settings::ChartStyleOwner + '_> {
            Box::new(self)
        }
    }

    impl crate::chart_settings::ChartStyleOwner for &mut Markets {
        fn apply_chart_settings(
            &mut self,
            _: crate::wire::chart_settings::ChartSettingsInput,
        ) -> Result<
            crate::wire::chart_settings::ChartSettingsResult,
            quantick_stores::candle_presets::PresetError,
        > {
            unreachable!("the price-tag call never opens chart settings")
        }
        fn switch_chart_layer(&mut self, _: u64, _: u64, _: &str, _: bool) {
            unreachable!("the price-tag call never switches a layer")
        }
        fn set_price_tag_progress(
            &mut self,
            tab: u64,
            pane: u64,
            on: bool,
        ) -> Result<bool, ControlError> {
            let market = match (tab, pane) {
                (1, 0 | 1) => "WIN",
                (2, 0) => "BTC",
                _ => return Err(crate::invalid("the call names an unknown pane")),
            };
            let was_on = !self.off.contains(&market);
            self.off.retain(|kept| *kept != market);
            if !on {
                self.off.push(market);
            }
            Ok(was_on != on)
        }
    }

    fn call(host: &mut Markets, input: &Value) -> Result<Value, ControlError> {
        let actor = crate::test_support::FakeWindow::assistant();
        set(host, &mut (), &actor, input)
    }

    /// Off then off again is one change; the answer names the pane and the
    /// value; the other market is untouched.
    #[test]
    fn the_switch_is_idempotent_and_answers_what_stands() {
        let mut host = Markets::default();
        let off = json!({"tab_id": "1", "pane_id": "1", "on": false});
        let first = call(&mut host, &off).unwrap();
        assert_eq!(
            first,
            json!({"tab_id": "1", "pane_id": "1", "on": false, "changed": true})
        );
        assert_eq!(call(&mut host, &off).unwrap()["changed"], false);
        assert_eq!(host.off, ["WIN"]);
    }

    /// An unknown pane, an unknown field and a missing value are refused
    /// before anything is kept.
    #[test]
    fn a_bad_address_or_input_is_refused_and_keeps_nothing() {
        let mut host = Markets::default();
        for input in [
            json!({"tab_id": "9", "pane_id": "0", "on": false}),
            json!({"tab_id": "1", "pane_id": "0", "on": false, "extra": 1}),
            json!({"tab_id": "1", "pane_id": "0"}),
            json!({"tab_id": "1", "pane_id": "0", "on": "no"}),
        ] {
            assert!(call(&mut host, &input).is_err(), "{input}");
        }
        assert!(host.off.is_empty());
    }
}
