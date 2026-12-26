use super::*;

/// A window that lends its strip; tab 5 is on screen.
struct Window {
    surface: StripSurface,
    label: String,
}

impl Lend<Home> for Window {
    fn lend(&mut self) -> HomeTab<'_> {
        HomeTab::new(&mut self.surface, shown(5, &self.label))
    }
}

fn shown(tab_id: u64, label: &str) -> MarketShown<'_> {
    MarketShown {
        tab_id,
        label,
        replaying: false,
    }
}

#[test]
fn home_holds_the_market_it_came_over_and_leaving_puts_it_back() {
    let mut window = Window {
        surface: StripSurface::default(),
        label: "BTCUSDT".to_owned(),
    };
    show_home(&mut window);
    assert!(window.surface.is_home());
    window.surface.observe(&shown(5, "BTCUSDT"));
    assert!(window.surface.is_home(), "the market Home hides is held");
    leave_home(&mut window);
    assert!(!window.surface.is_home());
    show_home(&mut window);
    window.surface.observe(&shown(6, "ETHUSDT"));
    assert!(!window.surface.is_home(), "another market leaves Home");
}
