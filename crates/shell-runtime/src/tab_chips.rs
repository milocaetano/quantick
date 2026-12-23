//! The tab strip's chips, read off the open tabs.
//!
//! Contract: a chip repeats what its tab, its workspace and the config say;
//! nothing here paints or decides.
//! Owner: `quantick-shell-runtime`.

use std::borrow::Borrow;

use quantick_paper::PaperAccount;
use quantick_session::pane_live_trade::PrintPaper;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_sources::feed_event::{FeedConnectionState, FeedNotice};
use quantick_stores::config::AppConfig;
use quantick_stores::workspaces::WorkspaceLook;
use quantick_ui_model::chrome_tab_strip::{Chip, MarketFace, market_face};
use quantick_workspace::arrangement::strip::TabFeed;

use crate::workspace_runtime::WorkspaceRuntime;

/// A tab's icon and quote, as its chip paints them and the scene tells them.
#[must_use]
pub fn tab_face<S: TabShell>(tab: &Tab<S>, config: &AppConfig) -> MarketFace {
    let (state, feed) = (&tab.flow_pane.series.state, config.feed(&tab.core.feed_id));
    let last = state.trades().last();
    market_face(feed, &tab.core.symbol, last, &tab.link.quote)
}

/// One chip per tab of this strip: symbol, venue code, the feed's mark when
/// it is not healthy and live, and its workspace's colour for `theme`.
#[must_use]
pub fn chips_of<S: TabShell>(
    (runtime, config): (&WorkspaceRuntime<S>, &AppConfig),
    indices: &[usize],
    theme: &quantick_appearance::ResolvedTheme,
) -> Vec<Chip> {
    let (tabs, book) = (&runtime.tabs, runtime.workspace.files.book().book());
    let chip = |index: &usize| {
        let (tab, id) = (&tabs[*index], tabs.id_at(*index));
        let (icon, quote) = tab_face(tab, config);
        let account: &PaperAccount = tab.paper.account().borrow();
        Chip {
            id,
            label: tab.core.chip_label().to_owned(),
            workspace: book.tab_workspace(id).to_owned(),
            venue_code: config.feed_code(&tab.core.feed_id).into_owned(),
            tag_fill: account.route_tone().rgb(),
            icon,
            quote,
            look: (book.tab_colour(id)).map(|colour| WorkspaceLook::of(colour, theme)),
            feed: TabFeed::of_link(
                tab.link.replay.is_some(),
                tab.link.feed_connection == FeedConnectionState::Connected,
                tab.link.feed_connection == FeedConnectionState::Reconnecting,
                matches!(tab.link.notice, FeedNotice::Attention { .. }),
            ),
        }
    };
    indices.iter().map(chip).collect()
}
