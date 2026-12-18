//! Width-bounded presentation of the existing market arrangement.
use std::ops::Range;

/// The room the strip gives its market tabs, in points.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct StripRoom {
    /// Everything left of the strip's controls, Home included.
    pub room: f32,
    /// Home with its label, and without: the Q alone.
    pub home: (f32, f32),
    /// The space after each tab.
    pub gap: f32,
    /// The narrowest a lone tab wider than the whole strip is drawn.
    pub floor: f32,
}

/// What the strip shows of its market tabs this frame.
#[derive(Debug, Clone, PartialEq)]
pub struct TabFit {
    /// The tabs drawn, in order; the overflow menu reaches the rest.
    pub visible: Range<usize>,
    /// Each shown tab's width: its natural one, never squeezed, save a lone
    /// tab wider than the whole strip, which takes the room the bare Home
    /// leaves it.
    pub widths: Vec<f32>,
    /// Home keeps its label: every tab fits beside it whole. A lone market
    /// wider than the room costs it the label too; with no market at all
    /// nothing competes for the room.
    pub home_labelled: bool,
}

/// Fit the market tabs, `natural` points wide each and a gap after each,
/// growing them toward their `roomy` widths into the room left ([`grow_to_fill`]),
/// beside Home. A shown tab is never squeezed below its natural width: the
/// longest run that fits whole from the first tab is shown, or, when `active`
/// is past it, the longest that fits ending at `active`; the rest go to the
/// overflow menu. One tab always shows.
///
/// Asked of Home's labelled width whatever it drew last frame, so dropping the
/// label can never free the room that would bring it back on the next one;
/// and the label and the overflow come from one count, so they never show
/// together.
#[must_use]
pub fn fit_tabs((natural, roomy): (&[f32], &[f32]), strip: StripRoom, active: usize) -> TabFit {
    let room = strip.room - strip.home.0;
    let span = |run: Range<usize>| natural[run].iter().map(|w| w + strip.gap).sum::<f32>();
    let fits = |run: Range<usize>| span(run) <= room;
    let count = natural.len();
    let whole = (1..=count).take_while(|end| fits(0..*end)).last();
    let whole = whole.unwrap_or(0);
    let active = active.min(count.saturating_sub(1));
    let visible = if count == 0 || active < whole.max(1) {
        0..whole.max(1).min(count)
    } else {
        let before = (0..active).rev().take_while(|from| fits(*from..active + 1));
        before.last().unwrap_or(active)..active + 1
    };
    let lone = visible.len() == 1 && !fits(visible.clone());
    let widest = (strip.room - strip.home.1 - strip.gap).max(strip.floor);
    let width = |natural: &f32| if lone { natural.min(widest) } else { *natural };
    let mut fit = TabFit {
        widths: natural[visible.clone()].iter().map(width).collect(),
        home_labelled: whole == count,
        visible,
    };
    grow_to_fill(&mut fit, roomy, strip);
    fit
}

/// Hand the room a fit leaves beside its tabs to the shown ones, evenly, each
/// up to its `roomy` width (indexed like `natural`: the most it can use, its
/// one-line face), so a squeezed tab gets room before the strip shows empty
/// space. Nothing grows while tabs overflow: their room is the menu's.
fn grow_to_fill(fit: &mut TabFit, roomy: &[f32], strip: StripRoom) {
    if !fit.home_labelled {
        return;
    }
    let taken: f32 = fit.widths.iter().map(|w| w + strip.gap).sum();
    let mut slack = strip.room - strip.home.0 - taken;
    let caps = &roomy[fit.visible.clone()];
    while slack > 0.5 {
        let short = (fit.widths.iter().zip(caps))
            .filter(|(w, cap)| w < cap)
            .count();
        if short == 0 {
            break;
        }
        let share = slack / short as f32;
        for (width, cap) in fit.widths.iter_mut().zip(caps) {
            let add = share.min(cap - *width).max(0.0);
            *width += add;
            slack -= add;
        }
    }
}

/// A market tab's hover: `Scalp · WINZ26 · MetaTrader 5 — B3`, plus
/// ` (replay)` on a recording.
#[must_use]
pub fn tab_hover(workspace: &str, symbol: &str, venue: &str, feed: TabFeed) -> String {
    let replay = if feed == TabFeed::Replay {
        " (replay)"
    } else {
        ""
    };
    format!("{workspace} \u{b7} {symbol} \u{b7} {venue}{replay}")
}

/// What a market tab's feed is doing, as the mark beside its symbol says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabFeed {
    Live,
    /// Connected, but the venue reports a failure behind the open socket, such
    /// as a terminal closed: the canvas shows the notice, so the tab is not live.
    Attention,
    /// Playing a recording; the tab also says so in words.
    Replay,
    /// A live session was lost and has not come back.
    Disconnected,
    /// No live session yet.
    Stopped,
}

impl TabFeed {
    /// The mark of a tab's link (§11: honesty at a glance). A recording wins:
    /// it has no transport to lose. A feed needs attention when it had a
    /// connection and lost it (`reconnecting`) or its venue asks the user to
    /// fix something (`notice_attention`); still connecting is not trouble.
    /// A connected feed that needs attention is neither live nor lost: its
    /// socket is open while its venue reports a failure. Only a feed that is
    /// not connected and needs attention reads as lost.
    #[must_use]
    pub const fn of_link(
        replaying: bool,
        connected: bool,
        reconnecting: bool,
        notice_attention: bool,
    ) -> Self {
        match (replaying, connected, reconnecting || notice_attention) {
            (true, _, _) => Self::Replay,
            (false, true, false) => Self::Live,
            (false, true, true) => Self::Attention,
            (false, false, true) => Self::Disconnected,
            (false, false, false) => Self::Stopped,
        }
    }

    /// Whether the tab wears a mark at all: a healthy live feed shows nothing,
    /// so only a recording, a lost or stopped feed, or a venue notice does.
    #[must_use]
    pub const fn marked(self) -> bool {
        !matches!(self, Self::Live)
    }

    /// The word printed after the symbol: a recording is never passed off as live.
    #[must_use]
    pub const fn word(self) -> Option<&'static str> {
        match self {
            Self::Replay => Some("Replay"),
            _ => None,
        }
    }
}

/// A chip label's market and its muted suffix: `SYMBOL · venue`.
#[must_use]
pub fn chip_parts(label: &str) -> (&str, &str) {
    label.split_once(" · ").unwrap_or((label, ""))
}

/// The tab shortcuts pressed this frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TabKeys {
    pub home: bool,
    pub new_tab: bool,
    pub close_tab: bool,
    pub next: bool,
    pub previous: bool,
}

/// What the active market tab holds this frame. Borrowed, so comparing it on
/// every frame Home is up costs no allocation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MarketShown<'a> {
    pub tab_id: u64,
    pub label: &'a str,
    pub replaying: bool,
}

/// The market Home was brought over, kept to compare later frames against.
#[derive(Clone, Debug, PartialEq, Eq)]
struct MarketHeld {
    tab_id: u64,
    label: String,
    replaying: bool,
}

impl MarketHeld {
    fn holds(&self, market: &MarketShown<'_>) -> bool {
        self.tab_id == market.tab_id
            && self.label == market.label
            && self.replaying == market.replaying
    }
}

/// Which surface the central canvas shows: Home, or the active market.
///
/// Presentation only. The arrangement keeps its active market underneath, so no
/// market tab is removed, reordered or stopped while Home is up, and nothing
/// here is saved: every launch opens on a market.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StripSurface {
    /// The market Home was brought over; `None` while a market is on screen.
    home_over: Option<MarketHeld>,
}

impl StripSurface {
    #[must_use]
    pub const fn is_home(&self) -> bool {
        self.home_over.is_some()
    }

    /// Bring Home forward over `market`. Showing it twice is the same state.
    pub fn show_home(&mut self, market: MarketShown<'_>) {
        self.home_over = Some(MarketHeld {
            tab_id: market.tab_id,
            label: market.label.to_owned(),
            replaying: market.replaying,
        });
    }

    /// Put the active market back on screen.
    pub fn show_market(&mut self) {
        self.home_over = None;
    }

    /// Leave Home when the active tab now holds anything else, whichever route
    /// got it there: a new tab, a restored workspace, a replay, a source change.
    pub fn observe(&mut self, market: &MarketShown<'_>) {
        if self
            .home_over
            .as_ref()
            .is_some_and(|over| !over.holds(market))
        {
            self.home_over = None;
        }
    }

    /// What the tab shortcuts still mean on this surface. On Home nothing is
    /// open to close, and cycling lands back on the market it left.
    #[must_use]
    pub fn settle_keys(&mut self, keys: TabKeys) -> TabKeys {
        if !self.is_home() {
            return keys;
        }
        if keys.next || keys.previous {
            self.show_market();
        }
        TabKeys {
            new_tab: keys.new_tab,
            ..TabKeys::default()
        }
    }

    /// The market that looks active, by whichever handle the caller holds on
    /// it, `None` while Home does.
    #[must_use]
    pub fn active_chip<T>(&self, active: T) -> Option<T> {
        if self.is_home() { None } else { Some(active) }
    }
}

#[cfg(test)]
#[path = "strip_tests.rs"]
mod strip_tests;
