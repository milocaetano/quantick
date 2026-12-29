//! The whole-look and tick sphere calls through the fake window: the rule
//! decides before the pane's view wears anything.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]
#![allow(clippy::unreachable)]
use super::*;
use crate::bubble_pane::TickSpherePane;
use crate::owner_fault::OwnerFault;
use crate::test_support::{FakeBubbles, FakePane, FakeTab, FakeWindow, call_as_assistant};
use quantick_control_wire::bubble_preset::ListResult;
use serde_json::{Value, json};

/// One tab (id 1) whose pane (id 2) has these facts and an order-flow view.
fn window(facts: TickSpherePane) -> FakeWindow {
    let mut pane = FakePane::with_trades(2, 50, []);
    pane.sphere_facts = facts;
    pane.bubbles = Some(FakeBubbles::default());
    let mut tab = FakeTab::new(1, "BTCUSDT");
    tab.panes.push(pane);
    FakeWindow::new(vec![tab])
}

fn look(window: &FakeWindow) -> &FakeBubbles {
    window.tabs[0].panes[0]
        .bubbles
        .as_ref()
        .expect("the pane has a view")
}

fn look_mut(window: &mut FakeWindow) -> &mut FakeBubbles {
    window.tabs[0].panes[0]
        .bubbles
        .as_mut()
        .expect("the pane has a view")
}

#[test]
fn a_whole_look_is_worn_on_every_chart_and_never_asks_the_sphere_rule() {
    let input = json!({"tab_id": "1", "pane_id": "2", "preset": "mini index"});
    for (tick_chart, asset_mode) in [(false, true), (true, false), (true, true)] {
        let mut pane = window(TickSpherePane::new(tick_chart, asset_mode));
        let answer = call_as_assistant::<Apply, _>(&mut pane, &input).unwrap();
        assert_eq!(answer["changed"], true);
        assert_eq!(look(&pane).preset.as_deref(), Some("mini index"));
        let address = json!({"tab_id": "1", "pane_id": "2"});
        let reset = call_as_assistant::<Reset, _>(&mut pane, &address).unwrap();
        assert_eq!(reset["changed"], true);
        assert_eq!(look(&pane).preset, None);
    }
    let mut no_view = window(TickSpherePane::new(true, true));
    no_view.tabs[0].panes[0].bubbles = None;
    let error = call_as_assistant::<Apply, _>(&mut no_view, &input).unwrap_err();
    assert!(format!("{error:?}").contains(NO_VIEW), "{error:?}");
    let mut elsewhere = json!({"tab_id": "1", "pane_id": "9", "preset": "mini index"});
    assert!(call_as_assistant::<Apply, _>(&mut no_view, &elsewhere).is_err());
    elsewhere["tab_id"] = json!("7");
    assert!(call_as_assistant::<Apply, _>(&mut no_view, &elsewhere).is_err());
}

#[test]
fn tick_set_asks_the_rule_before_the_pane_wears_anything() {
    let input = |preset: Value| json!({"tab_id": "1", "pane_id": "2", "preset": preset});
    let mut volume_chart = window(TickSpherePane {
        tick_chart: false,
        asset_mode: true,
    });
    let refused = call_as_assistant::<Tick, _>(&mut volume_chart, &input(json!("Crypto default")));
    let violated = |error: ControlError| {
        assert_eq!(error.context.next_steps.len(), 1, "{error:?}");
        error
            .context
            .violated_precondition
            .map(|id| id.as_str().to_owned())
    };
    assert_eq!(
        violated(refused.unwrap_err()).as_deref(),
        Some(quantick_control_wire::bubble_scale::TICK_CHART_PRECONDITION)
    );
    assert_eq!(look(&volume_chart).worn, None, "refused before any edit");
    let mut no_mode = window(TickSpherePane {
        tick_chart: true,
        asset_mode: false,
    });
    let refused = call_as_assistant::<Tick, _>(&mut no_mode, &input(json!("Crypto default")));
    assert_eq!(
        violated(refused.unwrap_err()).as_deref(),
        Some(quantick_control_wire::tick_bubbles::ASSET_MODE_PRECONDITION)
    );
    assert_eq!(look(&no_mode).worn, None, "refused before any edit");
    let mut plain_asset = window(TickSpherePane {
        tick_chart: true,
        asset_mode: false,
    });
    let dropped = call_as_assistant::<Tick, _>(&mut plain_asset, &input(Value::Null)).unwrap();
    assert_eq!(
        look(&plain_asset).worn,
        Some(None),
        "spheres can always be dropped"
    );
    assert_eq!(dropped["changed"], true);
    assert!(
        dropped["tick_bubbles"].is_null(),
        "the answer reads what the view wears"
    );
    let mut btc = window(TickSpherePane {
        tick_chart: true,
        asset_mode: true,
    });
    call_as_assistant::<Tick, _>(&mut btc, &input(json!("Crypto default"))).unwrap();
    assert_eq!(look(&btc).worn, Some(Some("Crypto default".to_owned())));
    assert_eq!(look(&btc).tuning, TickTuning::default());
    let tuned = |extra: Value| {
        let mut request = input(json!("mini index regions"));
        for (key, value) in extra.as_object().unwrap() {
            request[key] = value.clone();
        }
        request
    };
    call_as_assistant::<Tick, _>(&mut btc, &tuned(json!({"opacity": "0.6"}))).unwrap();
    assert_eq!(look(&btc).tuning, TickTuning { opacity: Some(0.6) });
    look_mut(&mut btc).worn = None;
    for refused in [
        json!({"opacity": "1.5"}),
        json!({"opacity": "0"}),
        json!({"opacity": 0.5}),
    ] {
        let error = call_as_assistant::<Tick, _>(&mut btc, &tuned(refused.clone()));
        assert!(error.is_err(), "{refused}");
    }
    // Peak spheres are gone: either value is refused by name, null is omitted.
    for removed in [true, false] {
        let call = tuned(json!({"peak_spheres": removed}));
        let error = call_as_assistant::<Tick, _>(&mut btc, &call).unwrap_err();
        let error = format!("{error:?}");
        assert!(error.contains("unknown field `peak_spheres`"), "{error}");
    }
    assert_eq!(look(&btc).worn, None);
    call_as_assistant::<Tick, _>(&mut btc, &tuned(json!({"peak_spheres": null}))).unwrap();
    look_mut(&mut btc).worn = None;
    let mut strip = input(Value::Null);
    strip["opacity"] = json!("0.6");
    assert!(call_as_assistant::<Tick, _>(&mut btc, &strip).is_err());
    assert_eq!(look(&btc).worn, None, "every refusal comes before any edit");
}

/// A view whose catalog answers one page, or refuses.
struct Shelf {
    page: Result<ListResult, OwnerFault>,
    config: quantick_orderflow::HeatmapConfig,
}

/// The shelf is the only pane its window addresses.
impl AddressedPanePort for Shelf {
    type Pane = Self;
    fn addressed_pane(&mut self, _: WireU64, _: WireU64) -> Result<&mut Self, ControlError> {
        Ok(self)
    }
}

impl BubblePane for Shelf {
    type Theme = ();
    fn tick_sphere_pane(&self) -> TickSpherePane {
        TickSpherePane::new(false, false)
    }
    fn bubble_look(&mut self) -> Option<&mut dyn BubbleLook<()>> {
        Some(self)
    }
}

impl BubbleLook<()> for Shelf {
    fn wear_preset(&mut self, _: &str, _: &()) -> Result<bool, OwnerFault> {
        unreachable!("a listing wears nothing")
    }
    fn restore_factory_look(&mut self) -> bool {
        unreachable!("a listing wears nothing")
    }
    fn presets_page(&self, input: &ListInput) -> Result<ListResult, OwnerFault> {
        self.page.clone().map(|mut page| {
            page.tab_id = input.tab_id;
            page.pane_id = input.pane_id;
            page
        })
    }
    fn wear_tick(&mut self, _: Option<&str>, _: TickTuning) -> Result<bool, OwnerFault> {
        unreachable!("a listing wears nothing")
    }
    fn look_snapshot(&self) -> crate::orderflow::BubblesStateSnapshot {
        unreachable!("a listing reads the page alone")
    }
    fn look_config(&self) -> &quantick_orderflow::HeatmapConfig {
        &self.config
    }
    fn asset_key(&self) -> Option<&str> {
        None
    }
    fn switch_asset_save(
        &mut self,
        _: bool,
    ) -> Option<quantick_stores::bubble_asset_store::SaveSwitch> {
        None
    }
}

/// The listing answers the view's page for the addressed pane, and the
/// view's refusal (a stale revision, a limit out of range) is the caller's
/// to fix.
#[test]
fn the_preset_list_answers_the_views_page_or_its_refusal() {
    let page = ListResult {
        tab_id: WireU64::new(0),
        pane_id: WireU64::new(0),
        preset: "Crypto default".to_owned(),
        names: vec!["Crypto default".to_owned()],
        total: WireU64::new(2),
        revision: "r1".to_owned(),
        next_offset: Some(WireU64::new(1)),
    };
    let mut shelf = Shelf {
        page: Ok(page),
        config: quantick_orderflow::HeatmapConfig::default(),
    };
    let query = json!({"tab_id": "1", "pane_id": "2", "offset": "0", "limit": 1, "revision": null});
    let mut unknown = query.clone();
    unknown["page"] = json!(1);
    assert!(
        call_as_assistant::<Presets, _>(&mut shelf, &unknown).is_err(),
        "an unknown field is refused while the view would answer"
    );
    let listed = call_as_assistant::<Presets, _>(&mut shelf, &query).unwrap();
    assert_eq!(
        (&listed["tab_id"], &listed["pane_id"]),
        (&json!("1"), &json!("2"))
    );
    assert_eq!(listed["names"], json!(["Crypto default"]));
    assert_eq!(listed["next_offset"], "1");
    shelf.page = Err(OwnerFault::new(
        "Preset catalog changed; restart at offset zero",
    ));
    let error = call_as_assistant::<Presets, _>(&mut shelf, &query).unwrap_err();
    assert_eq!(
        error.code.as_str(),
        quantick_control::error::codes::INVALID_REQUEST
    );
    assert!(error.message.contains("restart"), "{error:?}");
}
