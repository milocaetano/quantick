//! The replay page's work below the window: its folder scans, downloads and
//! loads, and the two calls that list and fetch days without the page.
//!
//! Contract: the calls drive the page's own panel and model, so a download,
//! a Play and their refusals are the same by hand and by call. The window
//! pumps what runs, drawn or not, and owns the page's painting.

use std::collections::BTreeSet;
use std::path::PathBuf;

use quantick_control::error::{ControlError, codes};
use quantick_control::wire::WireU64;
use quantick_control_handlers::replay::wire::{
    DayDownload, DayFetchInput, DaysListInput, DownloadState, ListedDay, LookUpState,
    MAX_LISTED_DAYS, ReplayDaysResult,
};
use quantick_feed::replay_desk::{DayBeforeStage, GetDataPanel, Phase, SessionLoader};
use quantick_platform::dialog::{self, DialogAnswer, DialogKind, DialogRequest, DialogSlot};
use quantick_replay::download_selection::parse_day;
use quantick_replay::library;
use quantick_session::tab::Tab;
use quantick_session::tab_shell::TabShell;
use quantick_ui_model::Model as _;
use quantick_ui_model::replay_browser::{Intent, LocalEffect, Model, State};
use serde_json::json;

use quantick_control_handlers::trade::TradeDesk;

/// What the replay page runs: its folder dialog, its session loader and its
/// downloads.
#[derive(Default)]
pub struct ReplayIo {
    pub loader: SessionLoader,
    pub picker: DialogSlot,
    pub get_data: GetDataPanel,
}

impl ReplayIo {
    /// Carry out one local operation of the page's model; the intent back is
    /// its receipt.
    pub fn execute(&mut self, operation: LocalEffect) -> Intent {
        match operation {
            LocalEffect::Scan { folder } => {
                let root = PathBuf::from(folder.trim());
                let library = library::scan(&root);
                tracing::info!(target: "quantick::app", schema_version = 1_u8, event_code = "REPLAY_FOLDER_SCANNED", folder = %root.display(), sessions = library.sessions.len(), problems = library.problems.len(), "scanned a replay folder");
                self.get_data.folder_rescanned();
                Intent::ScanCompleted(library)
            }
            LocalEffect::PickFolder { folder } => {
                let request = DialogRequest {
                    thread: "quantick-replay-picker",
                    title: "Choose a replay folder",
                    kind: DialogKind::PickFolder,
                    filter: None,
                    start_dir: Some(PathBuf::from(folder.trim())),
                    file_name: None,
                };
                self.picker.hold((), dialog::open(request));
                Intent::PickerStarted
            }
            LocalEffect::Load { path, day_before } => {
                // Every play goes through here, and the newest one wins.
                self.get_data.forget_play();
                self.loader.start(path, day_before);
                Intent::LoadStarted
            }
            LocalEffect::LookUp {
                folder,
                provider,
                symbol,
            } => {
                self.get_data.choose(&provider, &symbol, None);
                self.get_data.probe(&folder);
                Intent::LookedUp
            }
        }
    }

    /// The folder the dialog answered with, once.
    pub fn picker_event(&mut self) -> Option<Intent> {
        let folder = match self.picker.poll()?.1 {
            DialogAnswer::Cancelled | DialogAnswer::Lost => None,
            DialogAnswer::Chosen(path) => Some(path.display().to_string()),
        };
        Some(Intent::PickerCompleted(folder))
    }
}

/// `intent` with its local operation carried out. What a call asks of the
/// model leaves nothing for the window to do.
fn apply(state: &mut State, io: &mut ReplayIo, intent: Intent) {
    if let Some(operation) = Model::update(state, intent).local {
        let receipt = io.execute(operation);
        Model::update(state, receipt);
    }
}

/// Why a replay must not take `tab` now.
#[must_use]
pub fn held<S: TabShell>(tab: &Tab<S>) -> Option<&'static str>
where
    S::Desk: TradeDesk,
{
    let account = tab.paper.account();
    if !account.is_flat() || account.leave_block().is_some() {
        return Some("a position or order is open");
    }
    let armed = tab.core.market.strategies.any_watching();
    armed.then_some("a strategy is armed")
}

fn refuse(code: &str, message: impl Into<String>) -> ControlError {
    let mut refusal = ControlError::invalid_request(message.into());
    refusal.context.details = Some(json!({ "code": code }));
    refusal
}

fn busy() -> ControlError {
    let mut refusal = ControlError::known(
        codes::CAPABILITY_UNAVAILABLE,
        "the source is still working; read replay.days.list and retry",
        true,
    );
    refusal.context.details = Some(json!({ "code": "replay.source_busy" }));
    refusal
}

/// Refuse what names no provider to ask: a plugin turned off, or a name that
/// would leave its folder. Answers whether the page already shows the market.
fn market(panel: &GetDataPanel, provider: &str, symbol: &str) -> Result<bool, ControlError> {
    for (field, name) in [("provider", provider), ("symbol", symbol)] {
        if name.trim().is_empty() || name.contains(['/', '\\']) || name.contains("..") {
            return Err(refuse("replay.refused", format!("`{field}` is not a name")));
        }
    }
    if let Err(off) = (panel.lookup)(provider) {
        return Err(refuse("replay.refused", format!("{off}. {}", off.advice())));
    }
    Ok(panel.provider == provider && panel.symbol.trim().eq_ignore_ascii_case(symbol.trim()))
}

/// `replay.days.list`.
///
/// # Errors
/// A provider turned off, or the source busy with another request.
pub fn days(
    state: &mut State,
    io: &mut ReplayIo,
    ask: &DaysListInput,
) -> Result<ReplayDaysResult, ControlError> {
    let same = market(&io.get_data, &ask.provider, &ask.symbol)?;
    let anew = ask.again || ask.answer.is_some();
    if io.get_data.is_busy() && (!same || anew) && !matches!(io.get_data.phase, Phase::Probing) {
        return Err(busy());
    }
    if state.library.is_none() || ask.again {
        apply(state, io, Intent::Rescan);
    }
    let panel = &mut io.get_data;
    if !same {
        panel.choose(&ask.provider, ask.symbol.trim(), state.library.as_ref());
    }
    if ask.answer.is_some() {
        panel.answer.clone_from(&ask.answer);
    }
    // A failed look-up is reported until it is asked anew.
    let failed = matches!(panel.phase, Phase::Failed { .. })
        && (panel.in_flight.as_ref()).is_some_and(|asked| asked.day.is_none());
    if !same || anew || !(panel.looked_up() || failed) {
        // Does nothing while the source is busy.
        panel.probe(&state.folder);
    }
    Ok(known(state, panel))
}

/// `replay.day.fetch`; `held` is what the chart in view holds.
///
/// # Errors
/// As [`days`], a Play over what the chart holds, and a day neither saved nor
/// listed.
pub fn fetch(
    state: &mut State,
    io: &mut ReplayIo,
    held: Option<&'static str>,
    ask: &DayFetchInput,
) -> Result<ReplayDaysResult, ControlError> {
    let same = market(&io.get_data, &ask.provider, &ask.symbol)?;
    let day = ask.day.as_str();
    if parse_day(day).is_none() {
        return Err(refuse("replay.refused", "`day` is not YYYY-MM-DD"));
    }
    if let Some(why) = held.filter(|_| ask.play) {
        return Err(refuse("replay.held", format!("not played: {why}")));
    }
    if state.folder.trim().is_empty() {
        return Err(refuse("replay.refused", "no replay folder set"));
    }
    apply(state, io, Intent::Rescan);
    let panel = &mut io.get_data;
    let symbol = if same {
        panel.symbol.trim().to_owned()
    } else {
        ask.symbol.trim().to_owned()
    };
    let library = state.library.as_ref();
    let saved = library.and_then(|library| library.day(&ask.provider, &symbol, day));
    let saved = saved.map(|entry| entry.path.clone());
    let play_saved = ask.play && saved.is_some();
    if state.loading.is_some() || panel.is_busy() && !play_saved {
        return Err(busy());
    }
    if saved.is_none() && !(same && panel.looked_up() && panel.offers(day)) {
        return Err(refuse(
            "replay.refused",
            "the day is neither saved nor listed; call replay.days.list first",
        ));
    }
    if !same {
        panel.choose(&ask.provider, &symbol, state.library.as_ref());
    }
    let picked = BTreeSet::from([day.to_owned()]);
    let library = state.library.as_ref();
    panel.days.held.refresh(library, &ask.provider, &symbol);
    panel.days.selection.press(day, &picked, false, false);
    state.error = None;
    let folder = state.folder.clone();
    match saved {
        Some(path) if ask.play => {
            apply(state, io, Intent::WantPlay);
            apply(state, io, Intent::Landed(path));
        }
        _ if ask.play => {
            panel.download_and_play(&folder);
            panel.keep_play();
            apply(state, io, Intent::WantPlay);
        }
        _ => panel.download(&folder),
    }
    Ok(known(state, &io.get_data))
}

/// What the page knows of its market now.
fn known(state: &State, panel: &GetDataPanel) -> ReplayDaysResult {
    let symbol = panel.symbol.trim().to_owned();
    let library = state.library.as_ref();
    let mut held = panel.days.held.clone();
    held.refresh(library, &panel.provider, &symbol);
    let mut shown = panel.shown_days();
    shown.extend(held.tapes().iter().cloned());
    let (look_up, message) = match &panel.phase {
        Phase::Probing => (LookUpState::Asking, None),
        _ if panel.looked_up() => (LookUpState::Ready, None),
        Phase::Failed { headline, fix } => (LookUpState::Failed, Some(said(headline, fix))),
        _ => (LookUpState::Failed, None),
    };
    let skip = shown.len().saturating_sub(MAX_LISTED_DAYS);
    ReplayDaysResult {
        provider: panel.provider.clone(),
        symbol,
        state: look_up,
        message,
        question: panel
            .ask
            .as_ref()
            .and_then(|ask| serde_json::to_value(ask).ok()),
        day_count: WireU64::new(shown.len() as u64),
        days: (shown.into_iter().skip(skip))
            .map(|day| ListedDay {
                saved: held.contains(&day),
                day,
            })
            .collect(),
        download: download(panel),
        loading: state.loading.clone(),
        note: state.error.clone(),
    }
}

fn said(headline: &str, fix: &Option<String>) -> String {
    fix.as_ref()
        .map_or_else(|| headline.to_owned(), |fix| format!("{headline}. {fix}"))
}

fn download(panel: &GetDataPanel) -> Option<DayDownload> {
    let asked = panel.in_flight.as_ref()?;
    let batch = panel.days.batch().is_some();
    if asked.day.is_none() && !batch {
        return None;
    }
    let (state, detail) = match (&panel.phase, &panel.day_before_stage) {
        (_, Some(DayBeforeStage::Running { day, ticks })) => (
            DownloadState::Downloading,
            format!("{day}: {}", panel.progress_line(*ticks)),
        ),
        _ if batch && panel.is_busy() => (DownloadState::Downloading, "several days".to_owned()),
        (Phase::Running { ticks }, _) => (DownloadState::Downloading, panel.progress_line(*ticks)),
        (Phase::Finished { .. }, Some(DayBeforeStage::Failed { day, headline })) => {
            (DownloadState::Saved, format!("No {day}: {headline}"))
        }
        (Phase::Finished { ticks, .. }, _) => (DownloadState::Saved, panel.progress_line(*ticks)),
        (Phase::Failed { headline, fix }, _) => (DownloadState::Failed, said(headline, fix)),
        _ => return None,
    };
    Some(DayDownload {
        symbol: asked.symbol.clone(),
        day: asked.day.clone(),
        state,
        detail,
    })
}

#[cfg(test)]
#[path = "replay_desk_tests.rs"]
mod tests;
