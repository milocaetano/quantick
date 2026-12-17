//! Cached tab identities and intent validation, what a chip paints from (its
//! face's source, its feed's mark and its corner's words) and what a strip
//! action or a tab shortcut leaves the window to do. The arrangement remains
//! authoritative.
use quantick_appearance::tab_strip::FeedMark;
use quantick_session::tab_chip::{CloseTarget, FaceCache, FaceLayout, FaceSource, Squeeze};
use quantick_session::tab_quote::{TabIcon, TabQuote};
use quantick_stores::workspaces::WorkspaceLook;
use quantick_workspace::arrangement::strip::{
    MarketShown, StripSurface, TabFeed, TabKeys, chip_parts,
};
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TabAction {
    Activate(usize),
    Close(usize),
    New,
    Home,
}
pub use TabAction as Action;

#[path = "tab_strip/scene.rs"]
pub mod scene;

/// What the window still does for a strip action once [`step`] has moved the
/// surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Select the tab at this index; the market is already back on screen.
    Select(usize),
    /// Close the tab at this index, then, when `back_home`, bring Home over
    /// whichever market is active after it.
    Close {
        index: usize,
        back_home: bool,
    },
    OpenPalette,
    /// Nothing left to do.
    Stay,
}

/// Decide a strip `action` over `len` tabs; `market` names the active one,
/// read only when Home comes up. An `Activate` past the last tab is ignored;
/// closing a chip from Home stays on Home, whichever market went.
pub fn step<'a>(
    action: TabAction,
    len: usize,
    market: impl FnOnce() -> MarketShown<'a>,
    surface: &mut StripSurface,
) -> Step {
    match action {
        TabAction::Activate(index) if index < len => {
            surface.show_market();
            Step::Select(index)
        }
        TabAction::Activate(_) => Step::Stay,
        TabAction::Close(index) => Step::Close {
            index,
            back_home: surface.is_home(),
        },
        TabAction::New => Step::OpenPalette,
        TabAction::Home => {
            surface.show_home(market());
            Step::Stay
        }
    }
}

/// Decide the tab shortcuts pressed this frame and answer the ones left for
/// the window (cycle, new tab); `market` names the active one, read only when
/// Home comes up. Home comes up first, so a cycle pressed with it only brings
/// the market back.
pub fn key_step<'a>(
    keys: TabKeys,
    market: impl FnOnce() -> MarketShown<'a>,
    surface: &mut StripSurface,
) -> TabKeys {
    if keys.home {
        surface.show_home(market());
    }
    surface.settle_keys(keys)
}

/// One tab as the strip paints it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Chip {
    pub id: u64,
    /// `SYMBOL · venue`, composed by the tab when its market last changed.
    pub label: String,
    /// The feed's mark: none while healthy and live.
    pub feed: TabFeed,
    /// The workspace, for the hover, and the venue's code (`BIN`) for its tag.
    pub workspace: String,
    pub venue_code: String,
    /// The venue tag filled in the route's colour while this tab's orders go
    /// to (or are open at) a broker account; `None` keeps the outline.
    pub tag_fill: Option<[u8; 3]>,
    /// The asset's icon, and the market's last price and day's change.
    pub icon: TabIcon,
    pub quote: TabQuote,
    /// Its workspace's colour for the theme: the ink in every tab's top-left
    /// corner, open or closed, and the open tab's symbol ink; `None` only
    /// before the book has settled one, keeping the tab's normal ink.
    pub look: Option<WorkspaceLook>,
}

impl Chip {
    /// What this tab's face is measured from at `stage`, `scale` physical
    /// pixels per point.
    #[must_use]
    pub fn face_source(&self, stage: Squeeze, scale: f32) -> FaceSource<'_> {
        FaceSource {
            symbol: chip_parts(&self.label).0,
            code: &self.venue_code,
            marked: self.feed.marked(),
            word: self.feed.word(),
            price: self.quote.price.as_deref(),
            change: self
                .quote
                .change
                .as_ref()
                .map(|change| change.text.as_str()),
            stage,
            scale,
        }
    }
}

/// A tab's icon and quote.
pub type MarketFace = (TabIcon, TabQuote);

/// A tab's icon and quote: `symbol`'s icon on its `feed`, and its newest
/// print `last` priced in the decimals
/// [`price_decimals`](quantick_session::tab_quote::price_decimals) picks and
/// read against the `venue`'s day reference whose window covers it. The chip
/// and the scene both read a tab through this.
#[must_use]
pub fn market_face(
    feed: Option<&quantick_stores::config::FeedConfig>,
    symbol: &str,
    last: Option<&quantick_engine::Trade>,
    venue: &quantick_sources::day_reference::VenueQuote,
) -> MarketFace {
    use quantick_session::tab_quote::{price_decimals, quote};
    let tick = feed.and_then(|feed| feed.widget_tick(symbol));
    let icon = TabIcon::of(symbol, feed.and_then(|feed| feed.asset_icon(symbol)));
    // A tab whose prints all came as history has folded none of them.
    let seen = last.map_or(venue.tape_decimals, |last| {
        venue.tape_decimals_with(last.price)
    });
    let decimals = price_decimals(tick, venue.decimals, seen);
    let day = last.and_then(|last| venue.day_at(last.timestamp_ms));
    (icon, quote(last, day, decimals))
}

/// How far the strip squeezes, each chip's face and close target at that
/// stage, the open chip (`open`) on one line, and each chip's width on one
/// line, the most room it can use. The loosest stage whose faces, each taking
/// its target's reserve and `gap` beside its own width, fit `tabs_room`
/// ([`Squeeze::fitting`] from [`Squeeze::OneLine`]): the room beside the
/// labelled Home tab, which the strip's fit measures against. Measured, never
/// guessed from the count, so short symbols keep one line on a wide strip.
/// `width` measures a text at a size, at `scale` pixels per point.
pub fn squeezed_faces(
    chips: &[Chip],
    open: Option<usize>,
    (tabs_room, gap): (f32, f32),
    scale: f32,
    cache: &mut FaceCache,
    width: impl Fn(&str, f32) -> f32,
) -> (Squeeze, Vec<(FaceLayout, CloseTarget)>, Vec<f32>) {
    cache.keep(chips.iter().map(|chip| chip.id));
    let mut faces_at = |stage: Squeeze| -> Vec<(FaceLayout, CloseTarget)> {
        let face = |(i, chip): (usize, &Chip)| {
            let worn = stage.for_tab(open == Some(i));
            let source = chip.face_source(worn, scale);
            let target = CloseTarget::of(open == Some(i), worn);
            (cache.layout(chip.id, &source, &width), target)
        };
        chips.iter().enumerate().map(face).collect()
    };
    let tab = |(face, target): &(FaceLayout, CloseTarget)| face.width + target.reserve();
    let taken = |faces: &[(FaceLayout, CloseTarget)]| faces.iter().map(|f| tab(f) + gap).sum();
    let stage = Squeeze::OneLine.fitting(tabs_room, |stage| taken(&faces_at(stage)));
    let roomy = faces_at(Squeeze::OneLine).iter().map(tab).collect();
    (stage, faces_at(stage), roomy)
}

/// The workspace's feed state as the theme's mark.
#[must_use]
pub const fn feed_mark(feed: TabFeed) -> FeedMark {
    match feed {
        TabFeed::Live => FeedMark::Live,
        TabFeed::Attention => FeedMark::Attention,
        TabFeed::Replay => FeedMark::Replay,
        TabFeed::Disconnected => FeedMark::Lost,
        TabFeed::Stopped => FeedMark::Stopped,
    }
}

/// The scene's words for the colour a tab painted in its corner.
#[must_use]
pub fn corner_description(rgb: [u8; 3]) -> String {
    format!("Workspace corner {}", quantick_stores::workspaces::hex(rgb))
}

/// A drawn tab's scene words as it reads, left to right: the colour in its
/// `corner`, then its `quote`'s words.
#[must_use]
pub fn tab_words(corner: Option<[u8; 3]>, quote: String) -> String {
    match corner {
        Some(rgb) => format!("{}; {quote}", corner_description(rgb)),
        None => quote,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot {
    pub chips: Vec<Chip>,
    pub active: usize,
    pub surface: StripSurface,
    pub allow_close_last: bool,
}
#[derive(Default)]
pub struct State {
    pub snapshot: Option<Snapshot>,
}
pub enum Intent {
    Refresh(Snapshot),
    Action(Action),
}
#[derive(Debug, Default, PartialEq)]
pub struct Effects(pub Option<Action>);
pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Effects;
    fn update(state: &mut State, intent: Intent) -> Effects {
        match intent {
            Intent::Refresh(snapshot) => {
                if state.snapshot.as_ref() != Some(&snapshot) {
                    state.snapshot = Some(snapshot);
                }
                Effects::default()
            }
            Intent::Action(action) => Effects(
                state
                    .snapshot
                    .as_ref()
                    .filter(|s| match action {
                        Action::Activate(index) => index < s.chips.len(),
                        Action::Close(index) => {
                            index < s.chips.len() && (s.chips.len() > 1 || s.allow_close_last)
                        }
                        Action::Home | Action::New => true,
                    })
                    .map(|_| action),
            ),
        }
    }
}

#[cfg(test)]
#[path = "tab_strip_tests.rs"]
mod tab_strip_tests;
