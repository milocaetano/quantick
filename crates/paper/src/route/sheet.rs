//! Every word and tone the route shows: the Trading panel's title, its
//! `Account` selector and the list it opens, the toolbar's read-only notice
//! and the status line while the link is down. Decided here, painted by the
//! window, so a second operator reads the very same sentences.

use std::borrow::Cow;

use rust_decimal::Decimal;

use quantick_engine::display::display_decimal;
use quantick_trading::reconcile::{ACCOUNT_UNREAD, Mismatch, MismatchKind};
use quantick_trading::{AccountFacts, BrokerVenue, LinkState, POSITION_UNKNOWN};
use quantick_workspace::dock::DockTab;

use super::desk::{AccountsPort, BrokerDesk, RoutePress, SourceFacts};
use super::{AccountRoute, Disarm, Leave, Refusal, Route};
use crate::format::{PositionSummary, position_word};

/// The colour family a route wears. The window owns the pixels; the two
/// broker tones are fixed here because a trader learns them as meaning.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RouteTone {
    /// The simulator: the panel's ordinary ink.
    Sim,
    /// The simulator because the source cannot route: muted.
    Locked,
    Demo,
    Real,
    /// A broker account whose link is down.
    Lost,
}

impl RouteTone {
    /// The tone's own colour, `None` for the window's ordinary ink.
    #[must_use]
    pub const fn rgb(self) -> Option<[u8; 3]> {
        match self {
            Self::Sim | Self::Locked => None,
            Self::Demo => Some([0x1F, 0x5F, 0xBF]),
            Self::Real | Self::Lost => Some([0xC6, 0x28, 0x28]),
        }
    }
}

/// The link mark beside an account name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Dot {
    None,
    /// Filled: the link is up.
    Up,
    /// Hollow: the link is down.
    Hollow,
}

impl Dot {
    /// The mark as text, with the space that follows it.
    #[must_use]
    pub const fn mark(self) -> &'static str {
        match self {
            Self::None => "",
            Self::Up => "🔴 ",
            Self::Hollow => "⭕ ",
        }
    }
}

/// The toolbar's read-only notice: `orders → XP 51234567 · REAL`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteNotice {
    pub lead: &'static str,
    pub text: String,
    pub tone: RouteTone,
    pub dot: Dot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowState {
    /// The route in use.
    Selected,
    Enabled,
    /// Not available now; the sheet's footer or the row says why.
    Off,
}

/// What a press on a row does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowGesture {
    Click(Route),
    /// Press and hold [`super::HOLD_TO_ARM_MS`] to arm REAL.
    Hold,
    /// Change to the other granted broker venue.
    Switch,
    None,
}

/// One row of the account list.
#[derive(Debug, Clone, PartialEq)]
pub struct AccountRow {
    pub title: String,
    pub hint: String,
    pub subs: Vec<String>,
    pub state: RowState,
    pub tone: RouteTone,
    pub gesture: RowGesture,
    /// How far a REAL hold has come, while it is held.
    pub progress: Option<f32>,
}

impl AccountRow {
    /// What the pointer on this painted row asks this frame: a click selects a
    /// click row; the REAL row's hold starts, is reported still pressed every
    /// frame it is painted (so an unpainted hold ends rather than arming unseen),
    /// and is let go.
    #[must_use]
    pub fn press(&self, clicked: bool, held: bool) -> Option<RoutePress> {
        match self.gesture {
            RowGesture::Click(route) if clicked => Some(RoutePress::Click(route)),
            RowGesture::Switch if clicked && self.state != RowState::Off => {
                Some(RoutePress::SwitchBroker)
            }
            RowGesture::Hold if held && self.progress.is_none() => Some(RoutePress::HoldStart),
            RowGesture::Hold if held => Some(RoutePress::HoldStill),
            RowGesture::Hold if !held && self.progress.is_some() => Some(RoutePress::HoldRelease),
            _ => None,
        }
    }
}

/// The Trading panel's route block and everything around it.
#[derive(Debug, Clone, PartialEq)]
pub struct Sheet {
    /// The panel title: `PAPER TRADING · SIM`, `TRADING · REAL`.
    pub title: String,
    pub tone: RouteTone,
    pub selector_label: &'static str,
    /// The selector's face: the same words as the notice.
    pub selector: String,
    /// The source cannot route: the selector stays on the simulator.
    pub locked: bool,
    pub notice: RouteNotice,
    pub rows: Vec<AccountRow>,
    /// Why the broker rows are off, under the list.
    pub footer: Option<String>,
    /// A leave with exposure waits for the trader's choice.
    pub leave_prompt: bool,
    pub open: bool,
    /// The status line's words while a broker account is shown without a
    /// link: `no link with the broker for 14 s · disarmed`.
    pub status: Option<String>,
    /// Why the broker cannot be reached, what is wrong with the stop, unacked
    /// mismatches with the revision an ack names, the account unread, or the
    /// exit that waits.
    pub reconcile: Option<(String, Option<u64>)>,
    /// Something is wrong with the stop: a press asks to set it again.
    pub protect_again: bool,
}

/// What the REAL row says about the next order: the instrument, what one
/// point of it is worth (`0.20 BRL/pt`) and the size the ticket holds.
#[derive(Debug, Clone, Default)]
struct TicketFacts {
    symbol: String,
    point_value: Option<String>,
    quantity: Option<Decimal>,
}

pub const SIM_TITLE: &str = DockTab::Trading.title();

/// The strip's hover of `tab`: the Trading one also names an open position.
#[must_use]
pub fn strip_hover(tab: DockTab, position: Option<&PositionSummary>) -> Cow<'static, str> {
    match (tab, position) {
        (DockTab::Trading, Some(summary)) => Cow::Owned(format!(
            "{} — {} {} open",
            tab.hover_text(),
            position_word(summary.side),
            display_decimal(summary.quantity),
        )),
        _ => Cow::Borrowed(tab.hover_text()),
    }
}

/// The title a dock tab goes by while `sheet` is the route block shown
/// (`None` while broker routes are not offered), shared by the panel and the scene.
#[must_use]
pub fn dock_title(tab: DockTab, sheet: Option<&Sheet>) -> &str {
    match (tab, sheet) {
        (DockTab::Trading, Some(sheet)) => &sheet.title,
        _ => tab.title(),
    }
}

/// What the panel asks when a broker route with exposure is left.
pub const LEAVE_PROMPT: &str = "Orders are open at the broker. Leave how?";

/// The answers to [`LEAVE_PROMPT`], in offered order; `None` stays on the broker route.
pub const LEAVE_CHOICES: [(&str, Option<Leave>); 3] = [
    ("Flatten first", Some(Leave::FlattenFirst)),
    ("Leave at broker", Some(Leave::LeaveAtBroker)),
    ("Stay", None),
];

pub const NOTICE_LEAD: &str = "orders →";
/// The same notice while an exit waits: nothing opens until it is done.
const EXIT_LEAD: &str = "exit waits for";
const EXIT_WAITS_FOR: &str = "an order still on its way";
const SIMULATED: &str = "Simulated";

/// The toast a disarm leaves: `REAL: no link with the broker - disarmed,
/// orders now go to Simulated`.
/// `route_block` words a chart the venue stopped taking orders from.
pub(super) fn disarm_toast(
    disarmed: Route,
    reason: Disarm,
    route_block: Option<&'static str>,
) -> String {
    let why = match (reason, route_block) {
        (Disarm::SourceCannotRoute, Some(sentence)) => format!("{sentence} - disarmed"),
        _ => reason.sentence().to_owned(),
    };
    format!("{}: {why}, orders now go to {SIMULATED}", disarmed.word())
}

/// The word the notice and the ticket's selector wear while an armed route
/// waits for its link.
pub(super) const RECONNECTING: &str = "RECONNECTING";

/// The face's word while the route is armed on another chart than the active one.
const ARMED_ELSEWHERE: &str = "armed on another chart - orders refused here";

/// The toast as an armed route loses its link or gets it back:
/// `REAL: no link with the broker - reconnecting, orders refused for up to
/// 30 s` and `REAL: reconnected to the broker, orders go there again`. With
/// the link up, it is the terminal that is logged out.
pub(super) fn reconnect_toast(route: Route, reconnecting: bool, link_up: bool) -> String {
    if reconnecting {
        format!(
            "{}: {} - reconnecting, orders refused for up to {} s",
            route.word(),
            no_broker(link_up),
            super::RECONNECT_GRACE_MS / 1_000
        )
    } else {
        format!(
            "{}: reconnected to the broker, orders go there again",
            route.word()
        )
    }
}

/// The broker row's hint while the venue waits for the broker's account.
const CONNECTING: &str = "connecting…";
/// The face while a position is shown and the broker names no account.
const NOT_READABLE: &str = "account not readable · shown as last read";
/// The broker row while no venue could be built (the port was taken).
const NOT_CONNECTED: &str = "not connected";

impl BrokerDesk {
    /// The words and tones for this frame. `quantity` is the size the
    /// ticket would send; the instrument is the active chart's.
    #[must_use]
    pub fn sheet(
        &self,
        port: &dyn AccountsPort,
        source: SourceFacts,
        quantity: Option<Decimal>,
        now_ms: i64,
    ) -> Sheet {
        let active = port.account(port.active_tab());
        let ticket = TicketFacts {
            symbol: active
                .map(|account| account.symbol().to_owned())
                .unwrap_or_default(),
            point_value: active
                .and_then(crate::PaperAccount::symbol_money)
                .map(|money| {
                    format!(
                        "{} {}/pt",
                        money_text(money.point_value),
                        money.currency.code()
                    )
                }),
            quantity,
        };
        let route = self.route();
        let facts = self.facts(port, source);
        let venue = self.venue(port);
        let account = venue.and_then(BrokerVenue::account);
        // A parked venue with exposure is still what the chart shows.
        let shown = port
            .account(port.active_tab())
            .is_some_and(crate::PaperAccount::broker_shown);
        let link_up = facts.link_up;
        let locked = source.broker_enabled && !facts.source_routes;
        let reconnecting = route.reconnecting_since();
        let (tone, face, dot) = match (route.route(), account) {
            (Route::Demo | Route::Real, account) if reconnecting.is_some() => (
                RouteTone::Lost,
                account.map_or_else(
                    || format!("{} · {RECONNECTING}", route.route().word()),
                    |account| {
                        format!(
                            "{} · {} · {RECONNECTING}",
                            account.short_name(),
                            route.route().word()
                        )
                    },
                ),
                Dot::Hollow,
            ),
            // Armed on another chart; this one cannot route, so its entries stand by.
            (Route::Demo | Route::Real, Some(account)) if route.away() => (
                tone_of(route.route()),
                format!(
                    "{} · {} · {ARMED_ELSEWHERE}",
                    account.short_name(),
                    route.route().word()
                ),
                Dot::Hollow,
            ),
            (Route::Demo | Route::Real, Some(account)) => (
                if route.route() == Route::Real {
                    RouteTone::Real
                } else {
                    RouteTone::Demo
                },
                format!("{} · {}", account.short_name(), route.route().word()),
                Dot::Up,
            ),
            (Route::Sim, Some(account)) if shown => {
                if link_up {
                    let kind = crate::route::of_mode(account.trade_mode);
                    (
                        tone_of(kind),
                        format!(
                            "{} · {} · open at broker",
                            account.short_name(),
                            kind.word()
                        ),
                        Dot::Up,
                    )
                } else {
                    (
                        RouteTone::Lost,
                        format!("{} · no link", account.short_name()),
                        Dot::Hollow,
                    )
                }
            }
            // Its position stays in view as it was read last.
            (Route::Sim, None) if shown => (RouteTone::Lost, NOT_READABLE.to_owned(), Dot::Hollow),
            _ if locked && source.replay => (
                RouteTone::Locked,
                format!("{SIMULATED} · replay"),
                Dot::None,
            ),
            _ if locked => (RouteTone::Locked, SIMULATED.to_owned(), Dot::None),
            _ => (RouteTone::Sim, SIMULATED.to_owned(), Dot::None),
        };
        let title = match tone {
            RouteTone::Sim | RouteTone::Locked => SIM_TITLE.to_owned(),
            _ if route.route().is_broker() => format!("TRADING · {}", route.route().word()),
            _ => format!(
                "TRADING · {}",
                active
                    .map_or(Route::Real, crate::PaperAccount::route_kind)
                    .word()
            ),
        };
        let exit_waits = venue.is_some_and(BrokerVenue::exit_waits);
        let report = venue.map(BrokerVenue::reconcile);
        let exits: Vec<_> = (report.iter())
            .flat_map(|report| report.unacked().filter(|m| m.is_unsent()).cloned())
            .collect();
        let unknown = venue.is_some_and(|venue| venue.position_unknown());
        let halt = venue.and_then(|venue| venue.kill_bridge().note);
        let stops = venue.is_none_or(BrokerVenue::stops_rest_at_broker);
        let trouble = self.connector.trouble().filter(|_| source.broker_enabled);
        let stop_trouble = venue.and_then(BrokerVenue::stop_trouble_in_full);
        let protect_again =
            stop_trouble.is_some() && venue.is_none_or(BrokerVenue::has_stop_to_set_again);
        let standing: Vec<String> = trouble.into_iter().chain(stop_trouble).collect();
        let status = match reconnecting {
            Some(since) => Some(reconnecting_status(since, facts.link_up, now_ms, stops)),
            None if exit_waits => Some(format!("{EXIT_LEAD} {EXIT_WAITS_FOR}")),
            None => (tone == RouteTone::Lost)
                .then(|| route.last_disarm())
                .flatten()
                .map(|(reason, at)| lost_status(reason, at, now_ms, stops)),
        };
        let label = self.connector.label();
        let (mut rows, refusal) = rows(route, &facts, source, (venue, label), &ticket, now_ms);
        // The broker's row, the one after the simulator's.
        if let Some(row) = rows.get_mut(1) {
            row.subs.extend(standing.iter().cloned());
        }
        let footer = refusal.map(|refusal| footer(self.in_venue_words(port, source, refusal)));
        Sheet {
            title,
            tone,
            selector_label: "Account",
            selector: face.clone(),
            locked,
            notice: RouteNotice {
                lead: if exit_waits { EXIT_LEAD } else { NOTICE_LEAD },
                text: if exit_waits {
                    EXIT_WAITS_FOR.to_owned()
                } else {
                    face
                },
                tone,
                dot,
            },
            rows,
            footer,
            leave_prompt: route.leaving(),
            open: self.sheet_open || route.leaving(),
            status,
            reconcile: {
                let r = report.unwrap_or_default();
                let open: Vec<_> = r.unacked().collect();
                let ack = open.first().map(|_| r.revision);
                let (doubts, rest): (Vec<&Mismatch>, Vec<_>) = (open.iter().copied())
                    .filter(|m| !m.is_unsent())
                    .partition(|m| m.is_doubt());
                let n = rest.len();
                let line = |m| format!("broker and book disagree ({n}): {m}");
                // One press acknowledges them all, so every order is named.
                let mut lines: Vec<_> = doubts.iter().map(ToString::to_string).collect();
                lines.extend(rest.first().map(line));
                let open = (!lines.is_empty()).then(|| lines.join("; "));
                let unread = r.account_unread.then(|| ACCOUNT_UNREAD.to_owned());
                let own = |m: &&Mismatch| matches!(m.kind, MismatchKind::ExposureElsewhere(_));
                let elsewhere = r.mismatches.iter().find(own).map(ToString::to_string);
                let exit = exit_waits.then(|| format!("{EXIT_LEAD} {EXIT_WAITS_FOR}"));
                let first = open.or(unread);
                let rest = first.or(exit).or(elsewhere);
                let unknown = unknown.then(|| POSITION_UNKNOWN.to_owned());
                let lines: Vec<_> = (standing.into_iter())
                    .chain(halt)
                    .chain(unknown)
                    .chain(exits.iter().map(ToString::to_string))
                    .chain(rest)
                    .collect();
                (!lines.is_empty()).then(|| (lines.join("; "), ack))
            },
            protect_again,
        }
    }
}

fn tone_of(route: Route) -> RouteTone {
    match route {
        Route::Sim => RouteTone::Sim,
        Route::Demo => RouteTone::Demo,
        Route::Real => RouteTone::Real,
    }
}

/// What a lost link's status adds while the stop and target rest at the broker.
const STOPS_STAY: &str = " · stop and target stay at the broker";

/// Why orders cannot reach the broker's account.
const fn no_broker(link_up: bool) -> &'static str {
    if link_up {
        "the terminal is logged out"
    } else {
        "no link with the broker"
    }
}

fn reconnecting_status(since_ms: i64, link_up: bool, now_ms: i64, stops: bool) -> String {
    let what = no_broker(link_up);
    let seconds = now_ms.saturating_sub(since_ms).max(0) / 1_000;
    let stay = if stops { STOPS_STAY } else { "" };
    format!("{what} for {seconds} s · {RECONNECTING} · orders refused{stay}")
}

fn lost_status(reason: Disarm, at_ms: i64, now_ms: i64, stops: bool) -> String {
    let seconds = now_ms.saturating_sub(at_ms).max(0) / 1_000;
    let stay = if stops { STOPS_STAY } else { "" };
    match reason {
        Disarm::LinkLost | Disarm::LoggedOut => {
            let what = no_broker(reason == Disarm::LoggedOut);
            format!("{what} for {seconds} s · disarmed{stay}")
        }
        other => other.sentence().to_owned(),
    }
}

/// The account rows, and why the broker's is off, if it is.
fn rows(
    route: &AccountRoute,
    facts: &super::RouteFacts,
    source: SourceFacts,
    (venue, label): (Option<&dyn BrokerVenue>, &str),
    ticket: &TicketFacts,
    now_ms: i64,
) -> (Vec<AccountRow>, Option<Refusal>) {
    let on_sim = route.route() == Route::Sim;
    let mut rows = vec![AccountRow {
        title: SIMULATED.to_owned(),
        hint: if on_sim { "in use" } else { "one click" }.to_owned(),
        subs: vec![if source.replay && !ticket.symbol.is_empty() {
            format!("Replay of {}.", ticket.symbol)
        } else {
            "Fills from the tape. No broker.".to_owned()
        }],
        state: if on_sim {
            RowState::Selected
        } else {
            RowState::Enabled
        },
        tone: RouteTone::Sim,
        gesture: RowGesture::Click(Route::Sim),
        progress: None,
    }];
    if !source.broker_enabled {
        return (rows, None);
    }
    let Some(account) = venue.and_then(BrokerVenue::account) else {
        // Until the broker has said which account it holds, the row is connecting.
        let (hint, waiting) = match venue.map(BrokerVenue::link_state) {
            None => ("", NOT_CONNECTED),
            Some(LinkState::Lost) => ("", "no link with the broker"),
            Some(_) => (CONNECTING, "connecting to the broker"),
        };
        rows.push(AccountRow {
            title: label.to_owned(),
            hint: hint.to_owned(),
            subs: vec![waiting.to_owned()],
            state: RowState::Off,
            tone: RouteTone::Locked,
            gesture: RowGesture::None,
            progress: None,
        });
        return (rows, AccountRoute::availability(facts, Route::Real).err());
    };
    let kind = crate::route::of_mode(account.trade_mode);
    let available = AccountRoute::availability(facts, kind);
    let progress = route.hold_progress(now_ms);
    let selected = route.route() == kind;
    let state = match (selected, available.is_ok()) {
        (true, _) => RowState::Selected,
        (false, true) => RowState::Enabled,
        (false, false) => RowState::Off,
    };
    let hint = match (kind, selected, progress.is_some(), state) {
        (_, true, ..) => "in use",
        (_, _, _, RowState::Off) => "",
        (Route::Real, _, true, _) => "holding…",
        (Route::Real, ..) => "hold",
        _ => "one click",
    };
    let mut subs = vec![balance_line(account, kind)];
    if kind == Route::Real && (selected || progress.is_some()) {
        subs.extend(real_facts(venue, ticket));
    }
    rows.push(AccountRow {
        title: format!(
            "{} · {} · {}",
            account.company.split_whitespace().next().unwrap_or(label),
            account.login,
            kind.word()
        ),
        hint: hint.to_owned(),
        subs,
        state,
        tone: tone_of(kind),
        gesture: match (kind, state) {
            (_, RowState::Off) => RowGesture::None,
            (Route::Real, _) => RowGesture::Hold,
            _ => RowGesture::Click(kind),
        },
        progress,
    });
    (rows, available.err())
}

fn balance_line(account: &AccountFacts, kind: Route) -> String {
    let balance = account.balance.map_or_else(
        || "balance unknown".to_owned(),
        |balance| format!("balance {} {}", money_text(balance), account.currency),
    );
    if kind == Route::Real {
        format!("real money · {balance}")
    } else {
        balance
    }
}

/// What the REAL row adds while held or in use: the next order's instrument and
/// size, who else holds the symbol, and where the protection lives.
fn real_facts(venue: Option<&dyn BrokerVenue>, ticket: &TicketFacts) -> Vec<String> {
    let mut instrument = ticket.symbol.clone();
    if let Some(value) = &ticket.point_value {
        instrument.push_str(&format!(" · {value}"));
    }
    if let Some(quantity) = ticket.quantity {
        instrument.push_str(&format!(" · qty {}", display_decimal(quantity)));
    }
    let unknown = venue.is_some_and(|venue| venue.position_unknown());
    let own = venue.and_then(|venue| venue.position()).map_or_else(
        || if unknown { "unknown" } else { "flat" }.to_owned(),
        |position| {
            format!(
                "{} {}",
                position_word(position.side),
                display_decimal(position.quantity)
            )
        },
    );
    let (positions, orders) = venue.map_or((0, 0), BrokerVenue::foreign_counts);
    let others = match (positions, orders) {
        (0, 0) => "none".to_owned(),
        (positions, 0) => plural(positions, "position"),
        (0, orders) => plural(orders, "order"),
        (positions, orders) => format!(
            "{}, {}",
            plural(positions, "position"),
            plural(orders, "order")
        ),
    };
    vec![instrument, format!("you: {own} · other robots: {others}")]
        .into_iter()
        .chain(
            (venue.is_none_or(BrokerVenue::stops_rest_at_broker))
                .then(|| "Stop and target rest on the server.".to_owned()),
        )
        .collect()
}

/// Money as a broker statement writes it: two places, `12340.00`.
fn money_text(amount: Decimal) -> String {
    format!("{:.2}", amount.round_dp(2))
}

fn plural(count: usize, word: &str) -> String {
    if count == 1 {
        format!("1 {word}")
    } else {
        format!("{count} {word}s")
    }
}

/// Why the broker row is off, said once under the list; a venue's own
/// sentence as it wrote it.
fn footer(refusal: Refusal) -> String {
    let text = refusal.sentence();
    if matches!(refusal, Refusal::VenueCannotRoute(_)) {
        return text.to_owned();
    }
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| {
        format!("{}{}.", first.to_uppercase(), chars.as_str())
    })
}
