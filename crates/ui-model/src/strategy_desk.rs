//! The Strategies dock tab and the strategy window before anything draws
//! them: every word, ink and button state the app paints, and the command
//! each button sends. What the desk lists and what a command changes is
//! `quantick_session::strategy_desk`'s; the window reads the desk and sends
//! each command through the handlers the `strategy.desk.*` calls share, and
//! hands this module what they read and answer.

use crate::error::ModelError;
use std::collections::BTreeMap;

use quantick_control::error::ControlError;
use quantick_drawings::DrawingId;
use quantick_engine::Side;
use quantick_indicators::script_runtime::script_stem;
use quantick_session::script_strategies::{
    OrderQuantity, ScriptPlacement, SignalAction, SignalOrder,
};
use quantick_session::strategy_desk::{
    Asset, DeskAction, DeskGroup, DeskHistory, DeskLink, DeskRow, DeskSent as Sent, DeskState,
    InstanceRef, StrategyDeskCommand as Command, StrategyDetail,
};

/// The History page's caption while the replay runs.
pub const LOADING_HISTORY: &str = "Loading history…";

/// What the tab says over its instances: arming is never saved.
const SESSION_ONLY: &str = "Armed until Quantick closes: arm again after a restart";
/// What the tab says with no instance armed, as after every restart.
const EMPTY: &str = "No strategy is armed. Arm one from a drawing's menu or the script library. \
     Arming lasts until Quantick closes: arm again after a restart.";
/// What the Code page says for a drawn instance.
pub const NO_CODE: &str = "A strategy on a drawing runs a preset; it has no script.";

/// The theme token a word wears.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ink {
    Muted,
    Buy,
    Sell,
    Violet,
    Accent,
}

/// The toggle a header or a row offers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Toggle {
    Pause,
    Resume,
}

/// One asset's header: its label, how many instances, and pause or resume
/// for all of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Header {
    pub label: String,
    pub count: String,
    pub toggle: Toggle,
    pub hover: String,
    pub send: Sent,
}

/// One instance's two lines and its buttons.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub row: DeskRow<DrawingId>,
    pub asset: String,
    /// The badge line, on hover.
    pub status: String,
    pub state: (&'static str, Ink),
    pub link: String,
    pub action: (&'static str, Ink),
    /// What the action chip edits; `None` for a drawn instance, whose preset
    /// decides.
    pub draft: Option<ActionDraft>,
    /// The action chip's words: the action, then a script order's quantity
    /// (`3 ct`, `Ticket`) and protection (`SL 100 / TP 200`, `—`).
    pub chip: String,
    /// Pause or resume; an ended instance arms again from its window.
    pub toggle: Option<(Toggle, Sent)>,
    pub remove: Sent,
}

/// One asset as the tab paints it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Group {
    pub header: Header,
    pub lines: Vec<Line>,
}

/// The line the Strategies tab opens with over `groups`.
#[must_use]
pub const fn note(groups: &[Group]) -> &'static str {
    if groups.is_empty() {
        EMPTY
    } else {
        SESSION_ONLY
    }
}

/// Every open tab's instances, as the desk lists them in `groups`, as the
/// Strategies tab paints them.
#[must_use]
pub fn rail(groups: &[DeskGroup<DrawingId>], actions: &Actions) -> Vec<Group> {
    groups.iter().map(|each| group(each, actions)).collect()
}

/// Each script's action by tab and id, as the desk reads them.
pub type Actions = BTreeMap<(u64, u64), SignalAction>;

fn group(group: &DeskGroup<DrawingId>, actions: &Actions) -> Group {
    let label = asset_label(&group.asset);
    let (toggle, command) = if group.paused {
        (Toggle::Resume, Command::ResumeAsset(group.asset.clone()))
    } else {
        (Toggle::Pause, Command::PauseAsset(group.asset.clone()))
    };
    let tab_id = group.rows.first().map_or(0, |row| row.tab_id);
    let header = Header {
        hover: format!("{} every strategy on {label}", verb(toggle)),
        count: group.rows.len().to_string(),
        toggle,
        send: (tab_id, command),
        label: label.clone(),
    };
    let action = |row: &DeskRow<DrawingId>| match row.id {
        InstanceRef::Script(id) => actions.get(&(row.tab_id, id)).map(|action| (id, *action)),
        InstanceRef::Drawing { .. } => None,
    };
    let lines = (group.rows.iter())
        .map(|row| line(row, &label, action(row)))
        .collect();
    Group { header, lines }
}

/// `row` as the tab paints it; `script` is a script row's id and action.
fn line(row: &DeskRow<DrawingId>, asset: &str, script: Option<(u64, SignalAction)>) -> Line {
    let action = match row.action {
        DeskAction::Alarm => ("alarm", Ink::Violet),
        DeskAction::Order => ("order", Ink::Accent),
    };
    let state = match row.state {
        DeskState::Watching => ("WATCHING", Ink::Buy),
        DeskState::WarmingUp => ("WARMING UP", Ink::Muted),
        DeskState::Paused => ("PAUSED", Ink::Muted),
        DeskState::Ended { .. } => ("ENDED", Ink::Sell),
    };
    let order = script.and_then(|(_, action)| order_words(action));
    let chip = order.map_or_else(
        || action.0.to_owned(),
        |words| format!("{} · {words}", action.0),
    );
    let toggle = match row.state {
        DeskState::Watching | DeskState::WarmingUp => Some((Toggle::Pause, Command::Pause(row.id))),
        DeskState::Paused => Some((Toggle::Resume, Command::Resume(row.id))),
        DeskState::Ended { .. } => None,
    };
    Line {
        row: row.clone(),
        asset: asset.to_owned(),
        status: row.status.clone(),
        state,
        link: link(&row.link),
        action,
        draft: script.map(|(id, action)| ActionDraft::of(row.tab_id, id, action)),
        chip,
        toggle: toggle.map(|(toggle, command)| (toggle, (row.tab_id, command))),
        remove: (row.tab_id, Command::Remove(row.id)),
    }
}

/// A script order's size and legs in the rail's words; a zero distance
/// places no leg.
fn order_words(action: SignalAction) -> Option<String> {
    let SignalAction::Order(order) = action else {
        return None;
    };
    let size = match order.quantity {
        OrderQuantity::Fixed(count) => format!("{} ct", count.normalize()),
        OrderQuantity::Ticket => "Ticket".to_owned(),
    };
    let legs: Vec<String> = [("SL", order.stop), ("TP", order.gain)]
        .into_iter()
        .filter(|(_, distance)| !distance.is_zero())
        .map(|(tag, distance)| format!("{tag} {}", distance.normalize()))
        .collect();
    let legs = if legs.is_empty() {
        "—".to_owned()
    } else {
        legs.join(" / ")
    };
    Some(format!("{size} · {legs}"))
}

/// A script's action as the rail's action chip edits it: text until sent,
/// so a half-typed number is the trader's to finish. A painter keys its
/// working copy by the draft it started from.
#[derive(Debug, Clone, Default, PartialEq, Eq, Hash)]
pub struct ActionDraft {
    tab_id: u64,
    script: u64,
    /// Place a paper order; otherwise ring.
    pub order: bool,
    /// Size with the ticket's quantity rather than `quantity`.
    pub ticket: bool,
    pub quantity: String,
    /// Distances from the entry, in price; blank or `0` places no leg.
    pub stop: String,
    pub gain: String,
}

impl ActionDraft {
    /// The draft of script `script` of tab `tab_id` doing `action`; an
    /// alarm drafts a ticket-sized order with no legs, for the trader to
    /// fill in.
    #[must_use]
    pub fn of(tab_id: u64, script: u64, action: SignalAction) -> Self {
        let SignalAction::Order(order) = action else {
            return Self {
                tab_id,
                script,
                ticket: true,
                ..Self::default()
            };
        };
        let (ticket, quantity) = match order.quantity {
            OrderQuantity::Fixed(count) => (false, count.normalize().to_string()),
            OrderQuantity::Ticket => (true, String::new()),
        };
        Self {
            tab_id,
            script,
            order: true,
            ticket,
            quantity,
            stop: order.stop.normalize().to_string(),
            gain: order.gain.normalize().to_string(),
        }
    }

    /// The chip's switches, labelled.
    pub fn switches(&mut self) -> [(&'static str, &mut bool); 2] {
        [
            ("place a paper order", &mut self.order),
            ("the ticket's quantity", &mut self.ticket),
        ]
    }

    /// The chip's fields, labelled; the quantity is read without the
    /// ticket's switch.
    pub fn fields(&mut self) -> [(&'static str, &mut String); 3] {
        [
            ("quantity", &mut self.quantity),
            ("stop", &mut self.stop),
            ("gain", &mut self.gain),
        ]
    }

    /// The command that sets the draft on its script, or why the draft
    /// cannot be sent yet.
    ///
    /// # Errors
    /// The sentence `strategy.script.action.set` would answer: no quantity,
    /// or a quantity or distance that is not a number.
    pub fn sent(&self) -> Result<Sent, ModelError> {
        let action = if self.order {
            let quantity = if self.ticket {
                Some(OrderQuantity::TICKET_WORD)
            } else {
                typed(&self.quantity)
            };
            SignalOrder::parse(quantity, typed(&self.stop), typed(&self.gain))
                .map(SignalAction::Order)
                .map_err(|refused| ModelError::invalid(refused.to_string()))?
        } else {
            SignalAction::Alarm
        };
        let id = InstanceRef::Script(self.script);
        Ok((self.tab_id, Command::SetAction { id, action }))
    }
}

/// A field's text, `None` while blank.
fn typed(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|text| !text.is_empty())
}

/// What a toggle says it does.
#[must_use]
pub const fn verb(toggle: Toggle) -> &'static str {
    match toggle {
        Toggle::Pause => "pause",
        Toggle::Resume => "resume",
    }
}

#[must_use]
pub fn asset_label(asset: &Asset) -> String {
    format!("{} · {}", asset.symbol, asset.bar_type)
}

/// What an instance rides: its drawing's name, or the chart.
#[must_use]
pub fn link(link: &DeskLink<DrawingId>) -> String {
    match link {
        DeskLink::Drawing {
            name: Some(name), ..
        } => name.clone(),
        DeskLink::Drawing { drawing, .. } => format!("drawing {}", drawing.0),
        DeskLink::Chart => "chart".to_owned(),
    }
}

/// A page of the strategy window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Summary,
    Code,
    History,
}

impl Page {
    pub const ALL: [Self; 3] = [Self::Summary, Self::Code, Self::History];

    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Summary => "Summary",
            Self::Code => "Code",
            Self::History => "History",
        }
    }

    /// The page a word names; any other word opens the summary.
    #[must_use]
    pub fn parse(word: &str) -> Self {
        let word = word.trim();
        Self::ALL
            .into_iter()
            .find(|page| page.title().eq_ignore_ascii_case(word))
            .unwrap_or(Self::Summary)
    }
}

/// The strategy window over one instance: which page shows, the name a
/// save will use, and the instance's detail as last read. Its history may
/// still be replaying off the frame; closing the window, which drops it,
/// cancels that replay.
#[derive(Debug, Clone)]
pub struct StrategyWindow {
    tab_id: u64,
    id: InstanceRef<DrawingId>,
    asset: String,
    pub page: Page,
    pub save_name: String,
    detail: Option<Result<StrategyDetail<DrawingId>, ModelError>>,
    /// The markers the last replay that landed gave: shown while a newer
    /// one runs, so a re-read never blanks the strip.
    shown: Option<Vec<usize>>,
    /// A re-read kept the running replay over a newer one: once it lands,
    /// the window reads again so the markers catch up.
    owed: bool,
}

impl StrategyWindow {
    /// The window over `row` of `asset`, on `page`.
    #[must_use]
    pub fn open(row: &DeskRow<DrawingId>, asset: String, page: Page) -> Self {
        Self {
            tab_id: row.tab_id,
            id: row.id,
            asset,
            page,
            save_name: format!("{} copy", script_stem(&row.name).unwrap_or(&row.name)),
            detail: None,
            shown: None,
            owed: false,
        }
    }

    /// The window over the first instance any tab lists in `groups`, on
    /// `page`.
    #[must_use]
    pub fn first(groups: &[DeskGroup<DrawingId>], page: Page) -> Option<Self> {
        let group = groups.iter().find(|group| !group.rows.is_empty())?;
        Some(Self::open(&group.rows[0], asset_label(&group.asset), page))
    }

    /// Read the instance in full through `detail` when the last read is
    /// gone, or when the desk's row for it in `groups` moved on: it fired,
    /// ended, or another caller paused or removed it. A replay still running
    /// is kept over the one the re-read starts, so a row that keeps moving
    /// cannot keep restarting it; one that finished is taken in.
    pub fn read(
        &mut self,
        groups: &[DeskGroup<DrawingId>],
        detail: impl FnOnce(
            u64,
            InstanceRef<DrawingId>,
        ) -> Result<StrategyDetail<DrawingId>, ControlError>,
    ) {
        self.settle();
        let mut rows = groups.iter().flat_map(|group| &group.rows);
        let listed = rows.find(|row| row.tab_id == self.tab_id && row.id == self.id);
        if self.stale(listed) || (self.owed && !self.loading()) {
            self.owed = false;
            let mut fresh = detail(self.tab_id, self.id);
            if let (Some(Ok(old)), Ok(new)) = (self.detail.take(), &mut fresh)
                && matches!(old.history, DeskHistory::Replaying(_))
                && matches!(new.history, DeskHistory::Replaying(_))
            {
                new.history = old.history;
                self.owed = true;
            }
            self.detail = Some(fresh.map_err(|error| ModelError::host(error.message)));
            self.settle();
        }
    }

    /// Take a landed replay in. The window is the replay's only holder, so
    /// the answer it takes here is never missed by another clone.
    fn settle(&mut self) {
        if let Some(Ok(detail)) = &mut self.detail {
            detail.history.settle();
            if let Some(fired) = detail.history.fired() {
                self.shown = Some(fired.to_vec());
            }
        }
    }

    /// Whether the history is still replaying: the painter asks for another
    /// frame until it lands.
    #[must_use]
    pub fn loading(&self) -> bool {
        matches!(self.detail(), Some(Ok(detail)) if matches!(detail.history, DeskHistory::Replaying(_)))
    }

    /// Whether the last read no longer matches `listed`, the desk's row for
    /// the instance now: never read, changed, gone, or back.
    fn stale(&self, listed: Option<&DeskRow<DrawingId>>) -> bool {
        let read = (self.detail.as_ref()).map(|read| read.as_ref().ok().map(|detail| &detail.row));
        read != Some(listed)
    }

    /// Drop the last read: a command may have changed the instance. The
    /// last markers stay shown until the next replay lands.
    pub fn forget(&mut self) {
        self.detail = None;
    }

    /// The instance as last read, or why it could not be.
    #[must_use]
    pub fn detail(&self) -> Option<Result<&StrategyDetail<DrawingId>, &str>> {
        (self.detail.as_ref()).map(|detail| detail.as_ref().map_err(ModelError::message))
    }

    /// Whether the last read found the instance.
    #[must_use]
    pub fn readable(&self) -> bool {
        matches!(self.detail(), Some(Ok(_)))
    }

    /// The instance's description, or why it could not be read.
    #[must_use]
    pub fn description(&self) -> &str {
        match self.detail() {
            Some(Ok(detail)) => &detail.description,
            Some(Err(refusal)) => refusal,
            None => "",
        }
    }

    /// The script's source; a drawn instance has none.
    #[must_use]
    pub fn code(&self) -> Option<&str> {
        match self.detail() {
            Some(Ok(detail)) => detail.code.as_deref(),
            _ => None,
        }
    }

    #[must_use]
    pub fn title(&self) -> &str {
        match self.detail() {
            Some(Ok(detail)) => &detail.row.name,
            _ => "Strategy",
        }
    }

    /// The Summary page's rows: where, what a firing does, each declared
    /// input, the asset and the fires today.
    #[must_use]
    pub fn summary(&self) -> Vec<(String, String)> {
        let Some(Ok(detail)) = self.detail() else {
            return Vec::new();
        };
        let place = match detail.placement {
            ScriptPlacement::Region(_) => link(&detail.row.link),
            ScriptPlacement::Range { a, b } => format!("range {a}–{b}"),
            ScriptPlacement::Line { level, rising } => {
                format!("cross {level} {}", if rising { "↑" } else { "↓" })
            }
            ScriptPlacement::Anywhere => "whole chart".to_owned(),
        };
        let action = match detail.row.action {
            DeskAction::Alarm => "alarm",
            DeskAction::Order => "paper order",
        };
        let side = match detail.side {
            Side::Buy => "buy",
            Side::Sell => "sell",
        };
        let mut rows = vec![
            ("Where".to_owned(), place),
            ("Action".to_owned(), format!("{action} · {side}")),
        ];
        rows.extend(detail.inputs.iter().cloned());
        rows.push(("Asset and bar".to_owned(), self.asset.clone()));
        rows.push(("Fires today".to_owned(), detail.fires_today.to_string()));
        rows
    }

    /// The History page: its caption, and each fire as a fraction of the way
    /// from the first loaded bar to the last fire. The detail carries no bar
    /// count, so the caption says where the strip ends rather than imply the
    /// right edge is the latest bar. While the first replay runs it says
    /// so, and marks nothing; while a later one runs the last markers stay.
    #[must_use]
    pub fn history(&self) -> (String, Vec<f32>) {
        let Some(Ok(detail)) = self.detail() else {
            return (String::new(), Vec::new());
        };
        let fired = match (&detail.history, &self.shown) {
            (DeskHistory::Fired(fired), _) | (DeskHistory::Replaying(_), Some(fired)) => fired,
            (DeskHistory::Replaying(_), None) => return (LOADING_HISTORY.to_owned(), Vec::new()),
            (DeskHistory::Failed(why), _) => return (format!("no history: {why}"), Vec::new()),
        };
        let caption = format!(
            "{} fires on the loaded bars; the strip ends at the last fire",
            fired.len()
        );
        let last = fired.last().copied().unwrap_or(0).max(1) as f32;
        (
            caption,
            fired.iter().map(|slot| *slot as f32 / last).collect(),
        )
    }

    /// Only an ended instance arms again.
    #[must_use]
    pub fn arms(&self) -> bool {
        matches!(self.detail(), Some(Ok(detail)) if matches!(detail.row.state, DeskState::Ended { .. }))
    }

    /// Only a script instance has source to save.
    #[must_use]
    pub fn saves(&self) -> bool {
        matches!(self.detail(), Some(Ok(detail)) if detail.code.is_some())
    }

    #[must_use]
    pub fn arm(&self) -> Sent {
        (self.tab_id, Command::Arm(self.id))
    }

    #[must_use]
    pub fn duplicate(&self) -> Sent {
        (self.tab_id, Command::Duplicate(self.id))
    }

    #[must_use]
    pub fn save_as(&self) -> Sent {
        let name = self.save_name.clone();
        let instance = self.id;
        (self.tab_id, Command::SaveAs { instance, name })
    }
}

#[cfg(test)]
#[path = "strategy_desk_tests.rs"]
mod tests;
