//! The replay page's work below the window, and the call that looks a day up,
//! downloads and plays it without the page.
//!
//! Contract: the call drives the page's own panel and model; the window pumps
//! what runs, drawn or not, and owns the painting.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use quantick_control::error::{ControlError, codes};
use quantick_control_handlers::replay::wire::{DayFetchInput, DayFetchResult, MAX_LISTED_DAYS};
use quantick_control_handlers::trade::TradeDesk;
use quantick_feed::replay_desk::{DayBeforeStage, GetDataPanel, Phase, SessionLoader};
use quantick_platform::dialog::{self, DialogAnswer, DialogKind, DialogRequest, DialogSlot};
use quantick_replay::{Session, download_selection::held_days, library};
use quantick_session::{tab::Tab, tab_shell::TabShell};
use quantick_ui_model::Model as _;
use quantick_ui_model::replay_browser::{Intent, LocalEffect, Model, State};
use serde_json::json;

/// What the replay page runs: its folder dialog, its session loader and its
/// downloads.
#[derive(Default)]
pub struct ReplayIo {
    pub loader: SessionLoader,
    pub picker: DialogSlot,
    pub get_data: GetDataPanel,
    /// The look-up failure on screen has been answered to a call.
    told: bool,
    /// The recording whose end already looked its market's days up.
    ended: Option<PathBuf>,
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

/// Why a replay must not take `tab` now.
#[must_use]
pub fn held<S: TabShell>(tab: &Tab<S>) -> Option<&'static str>
where
    S::Desk: TradeDesk,
{
    let account = tab.paper.account();
    let over = (tab.link.replay.as_ref()).is_some_and(|replay| replay.status.finished);
    if account.holds_recording(over) {
        return Some("a position or order is open");
    }
    let armed = tab.core.market.strategies.any_watching();
    armed.then_some("a strategy is armed")
}

/// The Next day button: the call a press makes, or why it is off.
pub enum NextDay {
    Play(DayFetchInput),
    Off(String),
}

/// What a finished replay of `over` asks of `replay.day.fetch`: the look-up
/// of its market's days, once, and the Play of the next day with a session,
/// or why there is none to press.
pub fn day_end(
    state: &State,
    io: &mut ReplayIo,
    over: &Session,
    focused: bool,
) -> (Option<DayFetchInput>, NextDay) {
    let (panel, symbol) = (&io.get_data, over.symbol.as_str());
    let shown = panel.symbol.trim().eq_ignore_ascii_case(symbol);
    let page = shown && !panel.provider.is_empty();
    let root = Path::new(state.folder.trim());
    let folder = library::provider_folder(root, &over.path);
    let Some(provider) = folder.or_else(|| page.then(|| panel.provider.clone())) else {
        return (None, NextDay::Off("the file names no provider".to_owned()));
    };
    let ask = |day: Option<String>| DayFetchInput {
        provider: provider.clone(),
        symbol: symbol.to_owned(),
        play: day.is_some(),
        day,
    };
    let ours = shown && panel.provider == provider;
    let busy = panel.is_busy() || state.loading.is_some();
    let after = over.date.map(|date| date.label()).unwrap_or_default();
    let saved = state.library.iter().flat_map(|library| &library.sessions);
    let saved = saved
        .filter(|held| held.symbol == symbol && held.is_of(&provider))
        .filter_map(|held| held.date.map(|date| date.label()));
    let listed = if ours {
        panel.shown_days()
    } else {
        BTreeSet::new()
    };
    let later = saved.chain(listed).filter(|day| *day > after).min();
    let next = match (state.held(), later.filter(|_| over.date.is_some())) {
        (Some(why), _) => NextDay::Off(why.to_owned()),
        _ if busy => NextDay::Off(status(state, panel)),
        (_, Some(day)) => NextDay::Play(ask(Some(day))),
        _ if ours && matches!(panel.phase, Phase::Failed { .. }) => {
            NextDay::Off(format!("no later day known: {}", status(state, panel)))
        }
        _ => NextDay::Off("no later day known".to_owned()),
    };
    // One window asks, or two finished replays would ask in turns each frame;
    // noted only when asked, so a busy source is asked once it is free.
    let asks = focused && !busy;
    let first = asks && io.ended.replace(over.path.clone()).as_ref() != Some(&over.path);
    let look_up = first.then(|| ask(None));
    (look_up, next)
}

fn refused(message: impl Into<String>) -> ControlError {
    let mut refusal = ControlError::invalid_request(message.into());
    refusal.context.details = Some(json!({ "code": "replay.refused" }));
    refusal
}

fn busy() -> ControlError {
    let message = "the source or a load is still working; retry";
    let mut refusal = ControlError::known(codes::CAPABILITY_UNAVAILABLE, message, true);
    refusal.context.details = Some(json!({ "code": "replay.source_busy" }));
    refusal
}

/// A model intent with its local operation carried out.
fn apply(state: &mut State, io: &mut ReplayIo, intent: Intent) {
    if let Some(operation) = Model::update(state, intent).local {
        let receipt = io.execute(operation);
        Model::update(state, receipt);
    }
}

/// `replay.day.fetch`; `held` is what the chart in view holds and `served`
/// whether `ask.provider` downloads days.
///
/// # Errors
/// A turned-off plugin, a busy source, a Play over what the chart holds, and a
/// day neither saved nor listed.
pub fn fetch(
    state: &mut State,
    io: &mut ReplayIo,
    held: Option<&'static str>,
    served: bool,
    ask: &DayFetchInput,
) -> Result<DayFetchResult, ControlError> {
    let (provider, asked) = (ask.provider.as_str(), ask.symbol.trim());
    // Both name folders of the replay folder.
    let plain = |name: &str| !name.is_empty() && !name.contains(['/', '\\', ':']) && name != "..";
    if !plain(provider) || !plain(asked) || state.folder.trim().is_empty() {
        return Err(refused("needs a provider, a symbol and a replay folder"));
    }
    if let Err(off) = (io.get_data.lookup)(provider) {
        return Err(refused(format!("{off}. {}", off.advice())));
    }
    if !served {
        return Err(refused("the provider downloads no days"));
    }
    if let Some(why) = held.filter(|_| ask.play) {
        return Err(refused(format!("not played: {why}")));
    }
    let panel = &io.get_data;
    let same = panel.provider == provider && panel.symbol.trim().eq_ignore_ascii_case(asked);
    // The source's own spelling, once it has answered.
    let symbol = if same { panel.symbol.trim() } else { asked }.to_owned();
    if state.library.is_none() || ask.day.is_some() {
        apply(state, io, Intent::Rescan);
    }
    let library = state.library.as_ref();
    let found = (ask.day.as_deref()).and_then(|day| library?.day(provider, &symbol, day));
    let saved = found.is_some();
    let play_now = found.filter(|_| ask.play).map(|entry| entry.path.clone());
    let working = match ask.day {
        Some(_) => state.loading.is_some() || io.get_data.is_busy() && play_now.is_none(),
        None => !same && io.get_data.is_busy() && !matches!(io.get_data.phase, Phase::Probing),
    };
    if working {
        return Err(busy());
    }
    if let Some(day) = ask.day.as_deref()
        && !saved
        && !(same && io.get_data.looked_up() && io.get_data.offers(day))
    {
        return Err(refused("the day is neither saved nor listed"));
    }
    if !same {
        io.get_data
            .choose(provider, &symbol, state.library.as_ref());
    }
    if let Some(day) = ask.day.as_deref() {
        if let Some(path) = play_now {
            apply(state, io, Intent::WantPlay);
            apply(state, io, Intent::Landed(path));
        } else {
            let picked = BTreeSet::from([day.to_owned()]);
            let selection = &mut io.get_data.days.selection;
            selection.press(day, &picked, false, false);
            if ask.play {
                io.get_data.download_and_play(&state.folder);
                apply(state, io, Intent::WantPlay);
            } else {
                io.get_data.download(&state.folder);
            }
        }
    } else if !io.get_data.looked_up() && (!same || io.get_data.ask.is_none()) {
        // A failure is answered before it is asked anew, so a poll ends. A
        // question waits for the page: asking again would pick its first choice.
        let untold = same
            && matches!(io.get_data.phase, Phase::Failed { .. })
            && !std::mem::replace(&mut io.told, true);
        if !untold {
            io.told = false;
            // Does nothing while the source is busy.
            io.get_data.probe(&state.folder);
        }
    }
    Ok(known(state, &io.get_data))
}

/// What the page knows of its market now.
fn known(state: &State, panel: &GetDataPanel) -> DayFetchResult {
    let symbol = panel.symbol.trim().to_owned();
    let library = state.library.as_ref();
    let held = library.map(|library| held_days(library, &panel.provider, &symbol));
    let held = held.unwrap_or_default();
    let mut days = panel.shown_days();
    days.extend(held.iter().cloned());
    let skip = days.len().saturating_sub(MAX_LISTED_DAYS);
    let days: Vec<String> = days.into_iter().skip(skip).collect();
    DayFetchResult {
        provider: panel.provider.clone(),
        symbol,
        busy: panel.is_busy() || state.loading.is_some(),
        saved: days
            .iter()
            .filter(|day| held.contains(*day))
            .cloned()
            .collect(),
        days,
        status: status(state, panel),
    }
}

/// What the page would say now, on one line.
fn status(state: &State, panel: &GetDataPanel) -> String {
    if let Some(loading) = &state.loading {
        return format!("loading {loading}");
    }
    if let Some(note) = state.error.as_ref().filter(|_| !panel.is_busy()) {
        return note.clone();
    }
    match (&panel.phase, &panel.day_before_stage) {
        (_, Some(DayBeforeStage::Running { day, ticks })) => {
            format!("downloading {day}: {}", panel.progress_line(*ticks))
        }
        (Phase::Probing, _) => "asking".to_owned(),
        (Phase::Running { ticks }, _) => format!("downloading: {}", panel.progress_line(*ticks)),
        (Phase::Finished { .. }, Some(DayBeforeStage::Failed { day, headline })) => {
            format!("saved. No {day}: {headline}")
        }
        (Phase::Finished { .. }, _) => "saved".to_owned(),
        (Phase::Failed { headline, fix }, _) => {
            let mut line = headline.clone();
            if let Some(fix) = fix {
                line = format!("{line}. {fix}");
            }
            if let Some(ask) = &panel.ask {
                let choices: Vec<&str> = ask.choices.iter().map(|one| one.value.as_str()).collect();
                line = format!("{line} {}: {}", ask.label, choices.join(", "));
            }
            line
        }
        (Phase::Idle, _) => "ready".to_owned(),
    }
}

#[cfg(test)]
#[path = "replay_desk_tests.rs"]
mod tests;
