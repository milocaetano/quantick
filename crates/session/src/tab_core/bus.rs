//! The carrying out of one session act: the act dispatched against the tab
//! as it stands, then each effect the session decided, in order.
//!
//! Contract: every entry into reaching back — the History press and cancel
//! of every surface, the drain, a hook — is one [`carry_out`]. The window
//! lends its tab as [`BusOwners`]: the headless state as disjoint borrows
//! ([`BusParts`]), the two facts only it can read, and the two effects only
//! it can carry out — a request onto the feed's channel and a loading wait.
//! The order the effects run in is decided here, once. Told the time by the
//! [`Judged`] facts it is handed.

use std::time::Instant;

use quantick_sources::config::FeedCapabilities;
use quantick_sources::history_reach::ReachBounds;
use quantick_sources::seams::TimelineSeams;
use quantick_stores::config::AppConfig;

use super::TabCore;
use crate::pane_stack::{PaneStackMut, StackPane};
use crate::{Act, Delivery, Effect, FeedRequest, Msg, Refusal, TabView, Wait, WaitChange};

/// What carrying out one session act did to the tab.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct SessionRun {
    /// One bit per pane address whose prefix changed. An installed prefix
    /// rebuilds that pane's indicators, and only that pane's: a caller may skip
    /// a second rebuild of a pane it finds here, never of the pane beside it.
    pub rebuilt_panes: u32,
    /// Whether a request reached the feed.
    pub sent: bool,
    /// Why the act changed nothing, when it did not.
    pub refused: Option<Refusal>,
}

/// What one run is judged on, fixed across its acknowledgements and resumes.
#[derive(Debug, Clone, Copy)]
pub struct Judged {
    capabilities: FeedCapabilities,
    history_page: Option<usize>,
    reach_bounds: ReachBounds,
    now: Instant,
}

impl Judged {
    /// The facts for a run on `feed_id` with `capabilities`, at `now`.
    /// Without a `config` the feed names no provider and a run reaches as
    /// far as the default bounds let it.
    #[must_use]
    pub fn new(
        config: Option<&AppConfig>,
        feed_id: &str,
        capabilities: FeedCapabilities,
        now: Instant,
    ) -> Self {
        Self {
            capabilities,
            history_page: config
                .and_then(|config| config.feed(feed_id))
                .and_then(|feed| feed.manifest().history_page_size),
            reach_bounds: config
                .map(|config| config.history.reach_bounds())
                .unwrap_or_default(),
            now,
        }
    }
}

/// The tab's headless state for one dispatch, as disjoint borrows.
pub struct BusParts<'a, P, D> {
    pub core: &'a mut TabCore<D>,
    pub stack: PaneStackMut<'a, P>,
    /// The silences the feed marked as lost, which a run begins against.
    pub seams: &'a TimelineSeams,
    /// The first slot the last frame drew on a pane; the host's, which knows
    /// what it drew.
    pub first_visible: fn(&P) -> Option<usize>,
}

/// The tab the bus carries out on: reads and effects only, no decisions.
pub trait BusOwners {
    type Pane: StackPane;
    /// The drawing key the tab's strategies ride.
    type Drawing;
    /// The headless state, lent for one dispatch or one effect.
    fn parts(&mut self) -> BusParts<'_, Self::Pane, Self::Drawing>;
    /// Whether the running feed itself says it pages history; read again on
    /// every dispatch.
    fn feed_pages(&self) -> bool;
    /// Whether a page of trade history is still owed a reply; read again on
    /// every dispatch.
    fn history_wait(&self) -> bool;
    /// Put one request the session phrased on the feed's channel, and say
    /// what the channel did.
    fn deliver(&mut self, request: FeedRequest) -> Delivery;
    /// Begin, end or clear one loading wait.
    fn wait(&mut self, wait: Wait, change: WaitChange);
}

/// Dispatch `act`, then carry out each effect in order: a feed request's
/// acknowledgement, with its own effects, before the ones behind it, and a
/// resumed act judged against the tab the effects ahead of it left.
pub fn carry_out<O: BusOwners>(owners: &mut O, judged: Judged, act: Act<'_>) -> SessionRun {
    let mut run = SessionRun::default();
    carry_out_into(owners, judged, act, &mut run);
    run
}

fn carry_out_into<O: BusOwners>(
    owners: &mut O,
    judged: Judged,
    act: Act<'_>,
    run: &mut SessionRun,
) {
    let effects = match dispatch(owners, judged, act) {
        Ok(effects) => effects,
        Err(refusal) => {
            run.refused = Some(refusal);
            return;
        }
    };
    for effect in effects {
        match effect {
            Effect::Feed(request) => {
                let delivery = owners.deliver(request);
                run.sent |= delivery == Delivery::Sent;
                carry_out_into(owners, judged, Act::FeedAck { request, delivery }, run);
            }
            Effect::Resume(resume) => carry_out_into(owners, judged, Act::Resume(resume), run),
            Effect::InstallPrefix {
                pane,
                bars,
                lead,
                covers_seam,
                seam,
            } => {
                let changed = owners
                    .parts()
                    .stack
                    .pane_at_mut(pane)
                    .is_some_and(|target| {
                        (target.core_mut()).install_venue_history(bars, lead, covers_seam, seam)
                    });
                run.rebuilt_panes |= u32::from(changed) << pane;
            }
            Effect::HoldPages(held) => {
                for pane in owners.parts().stack.panes_mut() {
                    pane.core_mut().hold_history(held);
                }
            }
            Effect::RetryRebuilds => {
                for pane in owners.parts().stack.panes_mut() {
                    pane.core_mut().retry_history();
                }
            }
            Effect::Wait(wait, change) => owners.wait(wait, change),
        }
    }
}

/// One dispatch, judged against the tab as it stands.
fn dispatch<O: BusOwners>(
    owners: &mut O,
    judged: Judged,
    act: Act<'_>,
) -> Result<Vec<Effect>, Refusal> {
    let (feed_pages, history_wait) = (owners.feed_pages(), owners.history_wait());
    let BusParts {
        core,
        stack,
        seams,
        first_visible,
    } = owners.parts();
    let TabCore {
        symbol,
        history_step,
        session,
        ..
    } = core;
    let panes = stack.read().views(first_visible);
    let tab = TabView {
        symbol,
        capabilities: judged.capabilities,
        feed_pages,
        panes: &panes,
        tape: stack.flow.core().series.state.trades(),
        history_wait,
        outages: &|| seams.outages(),
        history_page: judged.history_page,
        page_step: *history_step,
        reach_bounds: judged.reach_bounds,
    };
    session.dispatch(Msg { act, tab: &tab }, judged.now)
}

#[cfg(test)]
#[path = "bus_tests.rs"]
mod tests;
