//! Admission, revision identity and bounded progress for one chart conversation.
pub use crate::strategy_describe_contract::*;
#[path = "strategy_describe/conversation.rs"]
pub mod conversation;
#[path = "strategy_describe/credential.rs"]
pub mod credential;
#[path = "strategy_describe/preview_scene.rs"]
pub mod preview_scene;
#[path = "strategy_describe/protocol.rs"]
pub mod protocol;
#[path = "strategy_describe/settings.rs"]
pub mod settings;
use quantick_chart_interaction::drawing_model::DrawingId;
use quantick_control_wire::held::Invariant as _;
use quantick_drawings::{Drawings, DrawingTool, alert_geometry::check_arm};
use quantick_session::script_strategies::ScriptPlacement;
use std::sync::Arc;

#[derive(Default)]
pub struct State {
    pub status: Status,
    context: Option<Arc<Context>>,
    validating: Option<(String, String)>,
    saving: Option<String>,
    saved_attempt: Option<String>,
    repairs: u8,
}

/// What the focused pane shows, as the conversation's context reads it.
pub struct ChartFacts<'a> {
    pub workspace: quantick_workspace::lifetime::WorkspaceId,
    pub tab: u64,
    pub pane: u64,
    pub market: (&'a str, &'a str),
    pub bars: String,
    pub indicators: Vec<&'a str>,
    pub drawings: &'a Drawings<DrawingTool>,
    pub closed_slots: usize,
}

/// Indicator labels are the trader's; the provider sees a bounded prefix.
const MAX_LABEL_CHARS: usize = 128;

impl Context {
    /// The selected drawing anchors the strategy only when it could be armed;
    /// `history` reads the closes for the placement chosen.
    pub fn assemble(
        facts: ChartFacts<'_>,
        history: impl FnOnce(ScriptPlacement<DrawingId>) -> Vec<HistoricalClose>,
    ) -> Self {
        let drawings = facts.drawings;
        let placement = drawings
            .selected_id()
            .filter(|id| check_arm(drawings, *id, facts.closed_slots).is_ok())
            .map_or(ScriptPlacement::Anywhere, ScriptPlacement::Region);
        let history = history(placement);
        let with_poc = history.iter().filter(|s| s.close.poc.is_some()).count();
        Self {
            workspace: facts.workspace,
            tab: facts.tab,
            pane: facts.pane,
            feed: facts.market.0.to_owned(),
            symbol: facts.market.1.to_owned(),
            bars: facts.bars,
            indicators: facts
                .indicators
                .into_iter()
                .take(MAX_CONTEXT_ITEMS)
                .map(|label| label.chars().take(MAX_LABEL_CHARS).collect())
                .collect(),
            drawings: drawings
                .items()
                .iter()
                .take(MAX_CONTEXT_ITEMS)
                .map(|d| format!("{} #{}", d.tool.name(), d.id.0))
                .collect(),
            availability: vec![format!(
                "Footprint POC on {with_poc} of {} captured closes",
                history.len()
            )],
            placement,
            history,
        }
    }

    /// Live closes and changed observations on this chart do not replace a conversation.
    pub fn matches_chart(
        &self,
        workspace: quantick_workspace::lifetime::WorkspaceId,
        tab: u64,
        pane: u64,
        market: (&str, &str),
        bars: &str,
    ) -> bool {
        (
            self.workspace,
            self.tab,
            self.pane,
            self.feed.as_str(),
            self.symbol.as_str(),
            self.bars.as_str(),
        ) == (workspace, tab, pane, market.0, market.1, bars)
    }
}
impl State {
    pub fn context(&self) -> Option<&Context> {
        self.context.as_deref()
    }
    pub fn admit(&self, command: &Command) -> Result<(), &'static str> {
        let (revision, allowed) = match command {
            Command::Open | Command::Read => return Ok(()),
            Command::Submit { revision, .. } => (
                revision,
                matches!(self.status.phase, Phase::Ready | Phase::Question),
            ),
            Command::Cancel { revision } => (revision, self.context.is_some()),
            Command::Save { revision, id } => (
                revision,
                self.status.phase == Phase::Preview
                    || self.status.saved_id.as_ref() == Some(id)
                    || self.saved_attempt.as_ref() == Some(id),
            ),
        };
        if *revision != self.status.revision {
            return Err("This conversation revision has expired");
        }
        if !allowed {
            return Err("This action is unavailable at the current conversation stage");
        }
        Ok(())
    }

    fn stop(&mut self, phase: Phase, message: String) -> Effects {
        self.status.phase = phase;
        self.status.message = message;
        self.status.draft = None;
        self.validating = None;
        self.saving = None;
        self.context = None;
        Effects::None
    }
    fn append(&mut self, turn: Turn) -> bool {
        fn size(turn: &Turn) -> usize {
            match turn {
                Turn::Assistant(s) | Turn::Trader(s) => s.len(),
            }
        }
        let size_new = size(&turn);
        if size_new == 0
            || size_new > MAX_TEXT_BYTES
            || self.status.transcript.len() >= MAX_TURNS
            || self.status.transcript.iter().map(size).sum::<usize>() + size_new
                > MAX_TRANSCRIPT_BYTES
        {
            return false;
        }
        self.status.transcript.push(turn);
        true
    }
    fn request(&mut self, repair: Option<(String, Vec<Diagnostic>)>) -> Effects {
        let Some(context) = self.context.clone() else {
            return Effects::None;
        };
        self.status.revision += 1;
        self.status.phase = Phase::Waiting;
        self.status.message = if repair.is_some() {
            format!("Correcting the script ({} of {MAX_REPAIRS})", self.repairs)
        } else {
            "Waiting for the provider".into()
        };
        Effects::Request(Request {
            revision: self.status.revision,
            context,
            transcript: self.status.transcript.clone(),
            repair,
        })
    }
    fn command(&mut self, command: Command) -> Effects {
        let phase = self.status.phase;
        let current = self.status.revision;
        match command {
            Command::Open if phase != Phase::Unavailable => Effects::Dispatch(Command::Open),
            Command::Submit { revision, text }
                if current == revision && matches!(phase, Phase::Question | Phase::Ready) =>
            {
                if text.trim().is_empty() || !self.append(Turn::Trader(text)) {
                    self.status.message =
                        "Message is blank or exceeds the conversation limit".into();
                    return Effects::None;
                }
                self.request(None)
            }
            Command::Cancel { revision } if current == revision && self.context.is_some() => {
                self.status.revision += 1;
                self.stop(Phase::Cancelled, "Conversation cancelled".into())
            }
            Command::Save { revision, id }
                if current == revision && phase == Phase::Preview && self.saving.is_none() =>
            {
                self.saving = Some(id.clone());
                Effects::Save { revision, id }
            }
            _ => Effects::None,
        }
    }
}

pub struct Model;
impl crate::Model for Model {
    type State = State;
    type Intent = Intent;
    type Effects = Effects;
    fn update(state: &mut State, intent: Intent) -> Effects {
        update(state, intent)
    }
}

pub fn update(state: &mut State, intent: Intent) -> Effects {
    let current = state.status.revision;
    match intent {
        Intent::Command(command) => state.command(command),
        Intent::Send(command) => Effects::Dispatch(command),
        Intent::Opened(context) => {
            *state = State {
                status: Status {
                    revision: current + 1,
                    phase: Phase::Ready,
                    message: "Send the description and this chart's captured context to your configured provider.".into(),
                    ..Status::default()
                },
                context: Some(context),
                ..State::default()
            };
            Effects::None
        }
        Intent::TargetChanged if state.context.is_some() => {
            state.status.revision += 1;
            state.stop(
                Phase::Cancelled,
                "Chart changed. Open a new conversation on this chart.".into(),
            )
        }
        Intent::Replied { revision, reply }
            if revision == current
                && state.status.phase == Phase::Waiting
                && state.validating.is_none() =>
        {
            match reply {
                Ok(Reply::Question(question)) if !question.trim().is_empty() => {
                    if !state.append(Turn::Assistant(question)) {
                        return state.stop(Phase::Failed, "Conversation limit reached".into());
                    }
                    state.status.phase = Phase::Question;
                    state.status.message = "Answer the clarification to continue".into();
                    Effects::None
                }
                Ok(Reply::Candidate { source, summary })
                    if !source.trim().is_empty()
                        && source.len() <= MAX_SOURCE_BYTES
                        && !summary.trim().is_empty()
                        && summary.len() <= MAX_TEXT_BYTES =>
                {
                    let Some(context) = state.context.clone() else {
                        return Effects::None;
                    };
                    state.validating = Some((source.clone(), summary.clone()));
                    Effects::Preview {
                        revision,
                        context,
                        source,
                        summary,
                    }
                }
                Err(message) => state.stop(Phase::Failed, message.message().chars().take(1024).collect()),
                _ => state.stop(
                    Phase::Failed,
                    "Provider returned an empty or oversized reply".into(),
                ),
            }
        }
        Intent::Previewed { revision, result }
            if revision == current && state.status.phase == Phase::Waiting =>
        {
            let Some((source, summary)) = state.validating.take() else {
                return Effects::None;
            };
            match result {
                Ok(mut draft) if draft.source == source && draft.summary == summary => {
                    let history = &state
                        .context
                        .as_ref()
                        .invariant("validation has a pinned chart")
                        .history;
                    let range = history.first().zip(history.last()).map_or_else(
                        || "No loaded closed bars".into(),
                        |(first, last)| {
                            format!(
                                "Captured slots {}–{} ({} closed bars)",
                                first.close.slot,
                                last.close.slot,
                                history.len()
                            )
                        },
                    );
                    let total = draft.markers.len();
                    draft.markers.truncate(MAX_MARKERS);
                    state.status.message = format!(
                        "{range} · showing {} of {total} signals",
                        draft.markers.len()
                    );
                    state.status.draft = Some(draft);
                    state.status.phase = Phase::Preview;
                    Effects::None
                }
                Err(errors) if !errors.is_empty() && state.repairs < MAX_REPAIRS => {
                    state.repairs += 1;
                    state.request(Some((source, errors)))
                }
                Err(errors) => {
                    let message = errors.first().map_or_else(
                        || "Validation failed".into(),
                        |d| {
                            format!(
                                "{} {} {}",
                                d.line.map_or_else(String::new, |n| format!("Line {n}")),
                                d.code,
                                d.message
                            )
                        },
                    );
                    state.stop(Phase::Failed, format!("Repair limit reached. {message}"))
                }
                _ => state.stop(Phase::Failed, "Preview does not match the candidate".into()),
            }
        }
        Intent::Saved { revision, result } if revision == current && state.saving.is_some() => {
            let expected = state.saving.take();
            state.saved_attempt.clone_from(&expected);
            match result {
                Ok(id) if expected.as_ref() == Some(&id) => {
                    state.status.saved_id = Some(id.clone());
                    state.stop(Phase::Saved, format!("Saved {id} and armed its alarms"))
                }
                Err(message) => state.stop(Phase::Failed, message.to_string()),
                _ => state.stop(Phase::Failed, "Save returned an unexpected identity".into()),
            }
        }
        _ => Effects::None,
    }
}
#[cfg(test)]
#[path = "strategy_describe/tests.rs"]
mod tests;
