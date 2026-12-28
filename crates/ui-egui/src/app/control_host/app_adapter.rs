//! `QuantickApp`'s adapter onto the control-plane port families.

use super::{ChromeDrawn, ChromePort, ChromeReads, GatewayPort, TabReads, TabsPort};
use crate::app::QuantickApp;
use crate::surfaces::replay_browser::ReplayBrowserExt as _;

impl TabsPort for QuantickApp {
    fn tab_reads(&self) -> TabReads<'_> {
        let runtime = self.runtime.bound(&self.presentation.binding);
        TabReads::new(&runtime.tabs, &self.config)
    }
}

impl ChromePort for QuantickApp {
    fn chrome_reads(&self) -> ChromeReads<'_> {
        let drawn = ChromeDrawn {
            feed_drawn: self.chrome.feed_drawn,
            feed_popup_tab: self.surfaces.feed_notice.model_state.open(),
            replay_day_before: self.surfaces.replay_browser.day_before(),
        };
        let mut reads = ChromeReads::new(
            &self.runtime.tabs,
            &self.runtime.style,
            &self.surfaces.toolrail,
            &self.surfaces.dock.model_state,
            self.runtime.tz,
            &self.surfaces.drawing_chrome,
            drawn,
        );
        reads.alerts_open = self.surfaces.alerts.is_open();
        reads.title_bar = Some(&self.chrome.title_bar);
        reads.window_menu = Some(&self.chrome.window_menu);
        reads.settings = self.surfaces.settings_shown();
        reads.toolbar = &self.chrome.toolbar_controls;
        reads.route = self.runtime.broker.sheet();
        reads
    }
}
