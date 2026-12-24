//! Markets kept under dated contracts, opened by a config whose feed now
//! declares their family: on real file text, original entries kept.
use super::*;
use crate::config::{AppConfig, FeedConfig, ProviderKind};
use crate::scratch::ScratchDir;
use quantick_workspace::market_settings::{DrawingScope, MarketKey, PaneRole};

/// Two dated contracts and another asset, as a build without families wrote
/// them: a flow set each, a context set, one market's preferences.
const DATED: &str = r#"version = 2

[[drawings]]
venue = "b3"
asset = "WING27"
role = "flow"

[[drawings.items]]
id = 1
name = "line-1"
tool = "horizontal-line"
band = { axis = "price" }
color = [255, 200, 0, 255]
width_px = 1.5
fill_alpha = 0
points = [{ time_ms = 2000, price = 151000.0, bar = 3.0 }]

[[drawings]]
venue = "b3"
asset = "WINZ26"
role = "context:time:5m"

[[drawings.items]]
id = 2
name = "line-2"
tool = "horizontal-line"
band = { axis = "price" }
color = [255, 200, 0, 255]
width_px = 1.5
fill_alpha = 0
points = [{ time_ms = 1500, price = 149500.0, bar = 2.0 }]

[[drawings]]
venue = "b3"
asset = "WINZ26"
role = "flow"
scope = { workspace = 7, layout = 1 }

[[drawings.items]]
id = 1
name = "line-1"
tool = "horizontal-line"
band = { axis = "price" }
color = [255, 200, 0, 255]
width_px = 1.5
fill_alpha = 0
points = [{ time_ms = 1000, price = 149000.0, bar = 1.0 }]

[[drawings]]
venue = "crypto"
asset = "WINUSDT"
role = "flow"

[[drawings.items]]
id = 1
name = "line-1"
tool = "horizontal-line"
band = { axis = "price" }
color = [255, 200, 0, 255]
width_px = 1.5
fill_alpha = 0
points = [{ time_ms = 1000, price = 2.0, bar = 1.0 }]

[[bar_progress_off]]
venue = "b3"
asset = "WINZ26"

[[name_floors]]
venue = "b3"
asset = "WINZ26"
floors = { line = 9 }

[[drawing_autosave_off]]
market = { venue = "b3", asset = "WINZ26" }
scope = { workspace = 7, layout = 1 }
"#;

/// `WINZ26` is not offered any more: only the file still names it.
fn config(families: &[&str]) -> AppConfig {
    let mut b3 = FeedConfig::new("b3", "B3", ProviderKind::MetaTrader, &["WING27"]);
    b3.asset_families = families.iter().map(ToString::to_string).collect();
    let crypto = FeedConfig::new("crypto", "Crypto", ProviderKind::Binance, &["WINUSDT"]);
    AppConfig::with_feeds("b3", "WING27", vec![b3, crypto])
}

struct Home(ScratchDir);

impl Home {
    fn new(name: &str, market: &str) -> Self {
        let dir = ScratchDir::new(name);
        std::fs::write(dir.join(MARKET_SETTINGS_FILE), market).unwrap();
        Self(dir)
    }

    fn open(&self, families: &[&str]) -> LayoutStore {
        let path = |name: &str| self.0.join(name);
        open_cockpit(
            config(families),
            path(layouts::LAYOUTS_FILE),
            path("indicators.toml"),
            path(MARKET_SETTINGS_FILE),
        )
    }

    fn text(&self) -> String {
        std::fs::read_to_string(self.0.join(MARKET_SETTINGS_FILE)).unwrap()
    }
}

fn b3(asset: &str) -> MarketKey {
    MarketKey {
        venue: "b3".to_owned(),
        asset: asset.to_owned(),
    }
}

fn key(asset: &str, role: PaneRole, scope: Option<DrawingScope>) -> DrawingKey {
    DrawingKey {
        market: b3(asset),
        role,
        scope,
    }
}

fn prices(settings: &MarketSettings, key: &DrawingKey) -> Vec<f64> {
    let items = settings.drawings(key).iter();
    items.map(|item| item.points[0].price).collect()
}

const SCOPE: DrawingScope = DrawingScope {
    workspace: 7,
    layout: quantick_workspace::layout_document::LayoutId(1),
};

#[test]
fn both_contracts_show_under_the_family_and_the_originals_remain() {
    let home = Home::new("market-family-first", DATED);
    let before = parse_settings(DATED).unwrap();
    let store = home.open(&["WIN*"]);
    let settings = store.market().settings();
    let context = PaneRole::Context {
        bars: "time:5m".to_owned(),
    };
    let flow = || PaneRole::Flow;
    for (asset, role, scope, expected) in [
        ("WIN*", flow(), None, 151_000.0),
        ("WIN*", context.clone(), None, 149_500.0),
        ("WIN*", flow(), Some(SCOPE), 149_000.0),
    ] {
        let found = prices(settings, &key(asset, role.clone(), scope));
        assert_eq!(found, [expected], "{role:?} {scope:?}");
    }
    for held in before.keys() {
        assert_eq!(settings.drawings(&held), before.drawings(&held), "{held:?}");
    }
    assert_eq!(settings.drawing_count(), before.drawing_count() + 3);
    assert!(!settings.bar_progress_on(&b3("WIN*")));
    assert!(!settings.drawing_autosave(&key("WIN*", flow(), Some(SCOPE))));
    assert_eq!(settings.name_floors(&b3("WIN*")).get("line"), Some(&9));
    assert_eq!(&parse_settings(&home.text()).unwrap(), settings, "on disk");
}

#[test]
fn a_second_open_adds_nothing_and_a_deleted_drawing_stays_deleted() {
    let home = Home::new("market-family-second", DATED);
    drop(home.open(&["WIN*"]));
    let first = home.text();
    let mut store = home.open(&["WIN*"]);
    assert_eq!(home.text(), first);

    let flow = key("WIN*", PaneRole::Flow, None);
    let now = Instant::now();
    store
        .market_mut()
        .settings_mut()
        .replace(&flow, vec![], |_| true);
    store
        .market_mut()
        .set_bar_progress("b3", "WING27", true, now);
    commit_all(store.market_mut()).unwrap();
    let again = home.open(&["WIN*"]);
    let settings = again.market().settings();
    assert!(settings.drawings(&flow).is_empty());
    assert!(settings.bar_progress_on(&b3("WIN*")), "nor its preference");
    let dated = key("WING27", PaneRole::Flow, None);
    assert_eq!(prices(settings, &dated), [151_000.0], "the original");
}

#[test]
fn a_family_that_holds_something_keeps_its_own_preferences() {
    let own = DATED.replace("asset = \"WING27\"", "asset = \"WIN*\"");
    let store = Home::new("market-family-own", &own).open(&["WIN*"]);
    let settings = store.market().settings();
    assert!(settings.bar_progress_on(&b3("WIN*")));
    let scoped = key("WIN*", PaneRole::Flow, Some(SCOPE));
    assert!(settings.drawing_autosave(&scoped));
    assert_eq!(prices(settings, &scoped), [149_000.0], "its drawings came");
}

#[test]
fn a_config_with_no_families_changes_no_byte() {
    let home = Home::new("market-family-none", DATED);
    drop(home.open(&[]));
    assert_eq!(home.text(), DATED);
}
