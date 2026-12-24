//! `feed.history.load` and `feed.history.cancel`: the History button's press
//! and its cancel, as the tab session's own acts. The toolbar and Esc invoke
//! these calls as the trader's hand. Each call picks the [`HistoryAct`] and
//! judges its outcome; the act runs on the tab through [`run_history`].
//! `feed.candles.load_older` is the same menu's older venue candles.

use crate::JournalAccess;
use crate::call::{Call, CallCx, CallSpec, dock_call};
use quantick_control::{error::ControlError, registry::RegistryError, wire::WireU64};
use quantick_control_wire::history::{
    CANCEL, HistoryCancelInput, HistoryCancelResult, HistoryLoadInput, HistoryLoadResult,
    HistoryLoadSnapshot, LOAD, OLDER_CANDLES, OlderCandlesInput, OlderCandlesResult,
};
use quantick_operability::{Mapping, Source, UiBehaviour};
use quantick_session::{HistoryAct, HistoryOutcome, HistoryReply};
use quantick_sources::history_reach::{HistoryReach, MAX_REACH_HOURS, MAX_REACH_SESSIONS};
use quantick_sources::history_run::{Cancelled, Press, RunStatus};
use serde_json::json;

use crate::market_tab::{MarketTab as _, MarketTabHost, run_history};
use crate::tabs::{tab_closed, tab_index};
use quantick_control_host::actions::ActionRegistry;

/// The History act on the tab at `index`, and its session as it then stands;
/// `None` when the tab is gone.
fn dispatch<H: MarketTabHost + ?Sized>(
    app: &mut H,
    index: usize,
    act: HistoryAct,
) -> Option<HistoryReply> {
    let outcome = run_history(app.market_tab_mut(index)?, act);
    Some((outcome, app.open_tab(index)?.session()))
}

/// Dock the press, its cancel and the older venue candles.
pub fn register<H, A>(registry: &mut ActionRegistry<H, A>) -> Result<(), RegistryError>
where
    H: MarketTabHost + ?Sized,
    A: JournalAccess,
{
    dock_call::<Load, H, A>(registry)?;
    dock_call::<Cancel, H, A>(registry)?;
    dock_call::<OlderCandlesInput, H, A>(registry)
}

/// A refusal that names the field, what was sent and what is accepted.
fn refused(message: String, sent: &str, next_step: &str) -> ControlError {
    let mut error = ControlError::invalid_request(message);
    error.context.details = Some(json!({
        "field": "reach",
        "sent": sent,
        "accepted": [format!("hours:1..={MAX_REACH_HOURS}"), format!("sessions:1..={MAX_REACH_SESSIONS}")],
    }));
    error.context.next_steps = vec![next_step.to_owned()];
    error
}

/// `feed.history.load`, over [`HistoryLoadInput`].
pub struct Load;

impl<H: MarketTabHost + ?Sized> Call<H> for Load {
    type Input = HistoryLoadInput;
    type Answer = HistoryLoadResult;

    const SPEC: CallSpec = CallSpec::traced(LOAD);

    fn run<A: JournalAccess>(
        input: HistoryLoadInput,
        host: &mut H,
        cx: &mut CallCx<'_, A>,
    ) -> Result<HistoryLoadResult, ControlError> {
        let reach = HistoryReach::parse(&input.reach).map_err(|error| {
            refused(
                error.to_string(),
                &input.reach,
                "send reach as hours:N or sessions:N",
            )
        })?;
        let index = tab_index(host, input.tab_id)?;
        let tab_id = host.tab_id_at(index);
        let tab = host.open_tab(index).ok_or_else(tab_closed)?;
        // The trader's own press reaches the tab whatever its feed pages: the
        // run says on the tab how it ended.
        if !cx.by_hand() && !tab.pages_history(host.config()) {
            return Err(refused(
                "this tab's feed cannot page older trades".to_owned(),
                &input.reach,
                "read feed.status capabilities.history_paging and history_boundary (venue_retention: the venue keeps nothing older); venue candles load with the History menu's + older candles",
            ));
        }
        let (outcome, session) =
            dispatch(host, index, HistoryAct::Press(reach)).ok_or_else(tab_closed)?;
        let press = match outcome {
            HistoryOutcome::Pressed(Press::Start) if matches!(session.run, RunStatus::Idle) => {
                "finished"
            }
            HistoryOutcome::Pressed(Press::Start) => "started",
            HistoryOutcome::Pressed(Press::Queued) => "queued",
            // A press is answered with a press; any other answer took nothing.
            HistoryOutcome::Pressed(Press::AlreadyRunning) | HistoryOutcome::Cancelled(_) => {
                "already_running"
            }
        };
        let result = HistoryLoadResult {
            tab_id: WireU64::new(tab_id),
            reach: reach.token(),
            press: press.to_owned(),
            status: snapshot(session.run, session.main_reach),
        };
        Ok(result)
    }
}

/// `feed.history.cancel`, over [`HistoryCancelInput`].
pub struct Cancel;

impl<H: MarketTabHost + ?Sized> Call<H> for Cancel {
    type Input = HistoryCancelInput;
    type Answer = HistoryCancelResult;

    const SPEC: CallSpec = CallSpec::traced(CANCEL);

    fn run<A: JournalAccess>(
        input: HistoryCancelInput,
        host: &mut H,
        _cx: &mut CallCx<'_, A>,
    ) -> Result<HistoryCancelResult, ControlError> {
        let index = tab_index(host, input.tab_id)?;
        let tab_id = host.tab_id_at(index);
        let (outcome, session) =
            dispatch(host, index, HistoryAct::Cancel).ok_or_else(tab_closed)?;
        let cancelled = match outcome {
            HistoryOutcome::Cancelled(Cancelled::Run(_)) => "run",
            HistoryOutcome::Cancelled(Cancelled::Queued(_)) => "queued",
            // A cancel is answered with a cancel; any other answer stopped nothing.
            HistoryOutcome::Cancelled(Cancelled::Nothing) | HistoryOutcome::Pressed(_) => "nothing",
        };
        let result = HistoryCancelResult {
            tab_id: WireU64::new(tab_id),
            cancelled: cancelled.to_owned(),
            status: snapshot(session.run, session.main_reach),
        };
        Ok(result)
    }
}

/// One tab's run as the control plane reads it, in `feed.status` too.
#[must_use]
pub fn snapshot(status: RunStatus, main: HistoryReach) -> HistoryLoadSnapshot {
    let (reach, progress) = match status {
        RunStatus::Idle => (None, None),
        RunStatus::Queued(reach) => (Some(reach), None),
        RunStatus::Loading(progress) | RunStatus::Paused(progress) => {
            (Some(progress.reach), Some(progress))
        }
    };
    HistoryLoadSnapshot {
        state: status.token().to_owned(),
        reach: reach.map(HistoryReach::token),
        main_reach: main.token(),
        back_to_unix_ms: progress.map(|progress| progress.oldest_ms),
        sessions_reached: progress
            .filter(|progress| matches!(progress.reach, HistoryReach::Sessions(_)))
            .map(|progress| progress.sessions_reached),
        traded_ms: progress.map(|progress| progress.traded_ms),
        prints_pulled: progress.map(|progress| {
            WireU64::new(u64::try_from(progress.prints_pulled).unwrap_or(u64::MAX))
        }),
        pages: progress.map(|progress| progress.pages),
    }
}

/// `feed.candles.load_older`: the toolbar's press, which a replay's trace never
/// held.
impl<H: MarketTabHost + ?Sized> Call<H> for OlderCandlesInput {
    type Input = Self;
    type Answer = OlderCandlesResult;

    const SPEC: CallSpec = CallSpec::traced(OLDER_CANDLES).untraced_by_hand();

    fn run<A: JournalAccess>(
        input: Self,
        host: &mut H,
        _: &mut CallCx<'_, A>,
    ) -> Result<OlderCandlesResult, ControlError> {
        let index = tab_index(host, input.tab_id)?;
        let tab_id = host.tab_id_at(index);
        let lent = host.market_tab_mut(index).ok_or_else(tab_closed)?;
        let (sent, state) = lent.tab.load_older_candles(lent.config, tab_id);
        Ok(OlderCandlesResult {
            tab_id: WireU64::new(tab_id),
            sent,
            state: state.word().to_owned(),
        })
    }
}

/// UI behaviours this module performs; joined into the matrix by the manifest's `ui: BEHAVIOURS`.
pub const BEHAVIOURS: &[UiBehaviour] = &[
    UiBehaviour {
        id: "history.candles.load_older",
        title: "Fetch another span of older venue candles",
        reach: "toolbar history caret",
        keys: &[(Source::ToolbarAction, "LoadOlderCandles")],
        mapping: Mapping::Capabilities(&["feed.candles.load_older"]),
    },
    UiBehaviour {
        id: "history.trades.cancel",
        title: "Stop loading history and keep what arrived",
        reach: "the loading History button, its menu's Cancel loading, or an Esc no draft, selection or armed tool wants",
        keys: &[(Source::ToolbarAction, "CancelHistory")],
        mapping: Mapping::Capabilities(&["feed.history.cancel"]),
    },
    UiBehaviour {
        id: "history.trades.load",
        title: "Load the chart back by hours of trading or to a previous session's open",
        reach: "toolbar History button (repeats the last target) and its menu's targets",
        keys: &[(Source::ToolbarAction, "LoadHistory")],
        mapping: Mapping::Capabilities(&["feed.history.load"]),
    },
];

#[cfg(test)]
#[path = "history_tests.rs"]
mod history_tests;

#[cfg(test)]
#[path = "history_session_tests.rs"]
mod history_session_tests;
