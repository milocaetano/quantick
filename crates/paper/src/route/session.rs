//! The window's one route session: the desk, the connector that builds its
//! venue, and the sheet the panel and the toolbar paint.
//!
//! The host hands over a [`RouteHost`] once a frame. Decided here: when the
//! venue is built (list opening or broker request, only while broker routes
//! are offered), what a staged capture shows, and the words painted.

use std::path::PathBuf;

use quantick_trading::broker::HaltedAccount;
use quantick_trading::reconcile::Mismatch;
use quantick_trading::{BrokerConnector, BrokerVenue, LinkState};
use rust_decimal::Decimal;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use super::clear_hold::{self, ClearHold};
use super::desk::{AccountsPort, BrokerDesk, RoutePress, SourceFacts};
use super::kill_notice::{KillNotice, KillState};
use super::scene::Scene;
use super::sheet::{RowState, Sheet};
use super::{AccountKey, AccountRoute, Actor, Refusal, Route, RouteRequest};
use crate::PaperAccount;

mod kept_halt;
mod switch;

/// The host as the session reaches it: its tabs' accounts, and what only a
/// window reads.
pub trait RouteHost: AccountsPort {
    /// The config and the active chart, read now.
    fn source(&self) -> SourceFacts;
    /// The time, in Unix milliseconds. The session never reads a clock.
    fn now_ms(&self) -> i64;
    /// The size the active chart's ticket would send.
    fn ticket_quantity(&self) -> Option<Decimal>;
    fn toast(&mut self, text: String);
    /// What a capture staged, asked each frame until it answers; `None` while it
    /// cannot say yet. The default stages nothing.
    fn staged(&self) -> Option<Staged> {
        Some((None, None))
    }
}

/// A staged scene, and the connector its venue is built through instead of
/// the configured one.
pub type Staged = (Option<Scene>, Option<Box<dyn BrokerConnector>>);

/// The route as a named read answers it: the sheet as of now, the route
/// in force, and whether broker routes are offered at all.
#[derive(Debug, Clone)]
pub struct RouteRead {
    pub sheet: Sheet,
    pub route: Route,
    pub broker_enabled: bool,
    pub kill: KillReport,
    pub reconcile: quantick_trading::reconcile::ReconcileReport,
}

/// The kill switch as `trade.account.read` reports it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
pub struct KillReport {
    /// A trip stands: every simulator, a chart's opened later too, is held.
    pub tripped: bool,
    /// Every open chart's simulator is latched.
    pub simulators_halted: bool,
    /// The broker venue's latch and its bridge's, once a venue is built.
    pub broker: Option<quantick_trading::broker::KillBridge>,
    /// Broker routes are offered but no broker venue could be built.
    pub broker_unreached: bool,
    /// The trip could not lock the day yet (no lock or session date told).
    pub day_lock_pending: bool,
    /// What became of the last clear while the switch is still on: asked, not
    /// answered, or refused with the bridge's reason.
    #[serde(default)]
    pub clear: Option<String>,
}

/// The route, the one broker venue and what builds it.
#[derive(Default)]
pub struct BrokerSession {
    desk: BrokerDesk,
    /// The chosen venue's `allow_agent_orders` under `[broker]`.
    allow_agent_orders: bool,
    /// What the panel and the toolbar paint, as of the last change; `None`
    /// while broker routes are not offered.
    sheet: Option<Sheet>,
    /// A staged capture's scene: `None` until the host has looked.
    staged: Option<Option<Scene>>,
    /// When a reconnecting route, or the kill switch without its broker, last
    /// asked the connector.
    revived_ms: Option<i64>,
    /// The kill switch is tripped.
    killed: bool,
    /// When the broker was asked to clear it; `killed` until it confirmed.
    clearing: Option<i64>,
    /// [`KillReport::clear`], as of the last change.
    clear_words: Option<String>,
    /// The press on the row that clears it, while it is held.
    hold: ClearHold,
    /// The file the halt is kept in, by the bridge or by quantick
    /// ([`Self::kept_halt`]).
    halt_file: Option<PathBuf>,
    /// Set where quantick writes that file itself.
    kept: Option<kept_halt::Kept>,
    /// It was pressed with no venue there to take it.
    pressed: bool,
    /// The accounts the halt is for, for a venue built again.
    halted_on: Vec<HaltedAccount>,
    /// A trip whose day is not locked yet ([`TradingLock::trip_day`]).
    ///
    /// [`TradingLock::trip_day`]: crate::trading_lock::TradingLock::trip_day
    day_pending: bool,
    /// Leaving this venue for another granted one.
    switch: switch::Switch,
}

/// How often a reconnecting route asks the connector to revive its link, in
/// milliseconds: a bridge that will not start is not relaunched every frame.
pub(super) const REVIVE_EVERY_MS: i64 = 2_000;

/// How often the kill switch alone does: it may stay on all night beside a
/// terminal that is closed.
const HALTED_REVIVE_EVERY_MS: i64 = 30_000;

/// How long a clear may go unanswered before the trader is told.
const CLEAR_ANSWER_MS: i64 = 5_000;

const CLEARING: &str = "Clearing…";

/// What holding the row does to the orders, the day locked by the same press
/// or not, as on a day after it.
const DAY_STAYS: &str = "Entries stay locked until tomorrow.";
const ORDERS_GO: &str = "After it, the kill switch blocks no orders.";

impl BrokerSession {
    /// A session that builds its venue through `connector` when a route
    /// first needs one.
    #[must_use]
    pub fn new(connector: Box<dyn BrokerConnector>, allow_agent_orders: bool) -> Self {
        Self {
            desk: BrokerDesk::through(connector),
            allow_agent_orders,
            ..Self::default()
        }
    }

    /// The same with the bridge's halt file: tripped from the start if an
    /// earlier run left one.
    #[must_use]
    pub fn halt_file(mut self, file: Option<PathBuf>) -> Self {
        self.killed = file.as_deref().is_some_and(std::path::Path::exists);
        self.halt_file = file;
        self
    }

    /// Trip (`on`) or clear the kill switch ([`BrokerDesk::kill`]). With a
    /// broker, a clear only asks its bridge: everything stays latched until
    /// the bridge confirmed ([`Self::frame`]), and [`KillReport::clear`] says
    /// what became of it.
    ///
    /// # Errors
    ///
    /// [`Refusal::AgentCannotClearKill`]: only the trader clears it;
    /// [`Refusal::LinkDown`]: the broker could not be asked to clear;
    /// [`Refusal::HaltFileKept`]: with no broker, its file could not go.
    pub fn kill(
        &mut self,
        host: &mut dyn RouteHost,
        on: bool,
        actor: Actor,
    ) -> Result<(), Refusal> {
        if !on && actor == Actor::Agent {
            return Err(Refusal::AgentCannotClearKill);
        }
        self.hold.end();
        if !self.killed {
            self.halted_on.clear();
        }
        self.ensure_venue(host);
        let answer = if on {
            self.desk.kill(host);
            self.keep_press(host);
            self.pressed = self.desk.venue(host).is_none();
            (self.killed, self.clearing) = (true, None);
            self.day_pending = true;
            Ok(())
        } else {
            self.clear(host)
        };
        self.hold_kill(host);
        self.refresh(host);
        answer
    }

    /// Ask the broker to clear; without one, clear.
    fn clear(&mut self, host: &mut dyn RouteHost) -> Result<(), Refusal> {
        if self.desk.venue(host).is_some() {
            // A bridge removes its own file.
            if self.kept.is_some() {
                self.clear_file(host)?;
            }
            if self.desk.clear_broker(host) {
                return Err(Refusal::LinkDown);
            }
            self.clearing = Some(host.now_ms());
            self.release_once_clear(host);
            return Ok(());
        }
        if host.source().broker_enabled {
            return (!self.killed).then_some(()).ok_or(Refusal::LinkDown);
        }
        self.clear_file(host)?;
        self.release(host);
        Ok(())
    }

    /// Take the halt off the disk, and say what another run keeps there.
    fn clear_file(&mut self, host: &mut dyn RouteHost) -> Result<(), Refusal> {
        if self.drop_halt_file()? {
            let said = "The kill switch file still holds what another run of quantick pressed.";
            host.toast(said.to_owned());
        }
        Ok(())
    }

    /// Release the simulators once the broker asked to clear is clear.
    fn release_once_clear(&mut self, host: &mut dyn RouteHost) {
        if self.clearing.is_some() && self.desk.venue(host).is_some_and(|venue| !venue.halted()) {
            self.release(host);
        }
    }

    fn release(&mut self, host: &mut dyn RouteHost) {
        (self.killed, self.pressed, self.clearing) = (false, false, None);
        for key in host.tabs() {
            if let Some(account) = host.account_mut(key) {
                account.clear_sim_halt();
            }
        }
    }

    /// While tripped, latch a chart opened since; until the trip's day is
    /// locked, try again.
    fn hold_kill(&mut self, host: &mut dyn RouteHost) {
        if self.day_pending {
            let mut tabs = host.tabs().into_iter();
            let lock = tabs.find_map(|key| host.account(key)?.host_lock().cloned());
            self.day_pending = !lock.is_some_and(|lock| lock.trip_day().is_ok());
        }
        if !self.killed {
            return;
        }
        for key in host.tabs() {
            if let Some(account) = host.account_mut(key).filter(|a| !a.sim_halted()) {
                account.halt_sim();
            }
        }
    }

    /// One frame: the staged scene if any, the desk's frame, its toast, and
    /// the sheet painted until the next change.
    pub fn frame(&mut self, host: &mut dyn RouteHost) {
        self.hold.frame();
        self.hold_kill(host);
        if self.staged.is_none()
            && let Some((scene, connector)) = host.staged()
        {
            if let Some(connector) = connector {
                self.desk.connector = connector;
            }
            self.staged = Some(scene);
        }
        let source = self.source(host);
        if self.take_connect() {
            self.ensure_venue(host);
        }
        if source.broker_enabled {
            let now_ms = host.now_ms();
            self.stage(host, source, now_ms);
            self.desk.frame(host, source, now_ms);
            if let Some(toast) = self.desk.take_toast() {
                host.toast(toast);
            }
            self.release_once_clear(host);
            self.revive(host, now_ms);
        }
        self.refresh(host);
        if self.killed {
            // The account a press waited for, once it is named.
            self.keep_halt(host);
        }
    }

    /// While the route reconnects, ask the connector to restart what the
    /// link needs, at most every [`REVIVE_EVERY_MS`]. The kill switch also
    /// starts it, less often: its bridge goes on closing, and says what is open.
    fn revive(&mut self, host: &dyn RouteHost, now_ms: i64) {
        if self.switch.asked {
            return;
        }
        let account = host.account(host.active_tab());
        let killed = self.killed && account.is_some_and(|account| !account.symbol().is_empty());
        let every = match self.desk.route().reconnecting_since() {
            Some(_) => REVIVE_EVERY_MS,
            None if killed => HALTED_REVIVE_EVERY_MS,
            None => {
                self.revived_ms = None;
                return;
            }
        };
        let link = self.desk.venue(host).map(|venue| venue.link_state());
        if link == Some(LinkState::Up) {
            // Lost after this, it is asked for at once.
            self.revived_ms = None;
            return;
        }
        if self
            .revived_ms
            .is_some_and(|at| now_ms.saturating_sub(at) < every)
        {
            return;
        }
        self.revived_ms = Some(now_ms);
        // The venue's own account, not the active chart's: the trader may
        // have switched tabs while the link was down.
        let home = self.desk.home_account(host);
        let Some(account) = home.or(account.filter(|_| killed)) else {
            return;
        };
        match link {
            Some(_) => self.desk.connector.revive(account.symbol()),
            None if killed => self.ensure_venue(host),
            None => {}
        }
    }

    /// Carry out a press on the route block or the toolbar notice. Opening the
    /// list first builds the venue, whose rows are the terminal's account facts.
    pub fn press(&mut self, host: &mut dyn RouteHost, press: RoutePress) {
        if let RoutePress::HoldToClear { fresh } = press {
            return self.hold_to_clear(host, fresh);
        }
        if press == RoutePress::SwitchBroker {
            // A venue never asked for is not known flat.
            if !self.desk.has_venue() {
                self.ensure_venue(host);
            }
            if let Err(why) = self.switch(host) {
                host.toast(switch::cannot_change(why));
            }
            return self.refresh(host);
        }
        // Only a press that opens the list asks for the link again.
        match press {
            RoutePress::ToggleList if self.desk.sheet_open => self.ensure_venue(host),
            RoutePress::OpenList | RoutePress::ToggleList => self.ask_venue(host),
            _ => {}
        }
        let (source, now_ms) = (self.source(host), host.now_ms());
        self.desk.press(host, source, press, now_ms);
        self.refresh(host);
    }

    /// The kill switch's row has the button down on it. Judged at every report,
    /// the last one too, by the row a window would paint now.
    fn hold_to_clear(&mut self, host: &mut dyn RouteHost, fresh: bool) {
        let tabs = host.tabs();
        let charts: Vec<_> = tabs.iter().filter_map(|key| host.account(*key)).collect();
        let notice =
            (host.account(host.active_tab())).and_then(|view| self.kill_notice(view, &charts));
        let row = notice.and_then(|notice| notice.row);
        if row.is_none_or(|row| row.state == RowState::Off) {
            return self.hold.end();
        }
        let account = self.desk.venue(host).and_then(BrokerVenue::account);
        let account = account.map(AccountKey::of);
        if self.hold.report(fresh, account, host.now_ms())
            && let Err(refusal) = self.kill(host, false, Actor::Trader)
        {
            host.toast(refusal.sentence().to_owned());
        }
    }

    /// One turn of the app's exit, asked again until it answers true: the
    /// connector ends what it started, and the venue is polled and told the
    /// time meanwhile, so that an exit which waits in it still goes out.
    pub fn wind_down(&mut self, host: &mut dyn RouteHost) -> bool {
        self.desk.connector.begin_end();
        // Asked first, so that the venue hears the last words before the answer.
        let ended = self.desk.connector.has_ended();
        self.frame(host);
        ended
    }

    /// Whether the venue lists an exit that was not carried out, unacknowledged.
    #[must_use]
    pub fn exit_unsent(&self, port: &dyn AccountsPort) -> bool {
        let venue = self.desk.venue(port);
        venue.is_some_and(|venue| venue.reconcile().unacked().any(Mismatch::is_unsent))
    }

    /// See [`quantick_trading::BrokerVenue::pair_is_apart`].
    #[must_use]
    pub fn pair_is_apart(&self, port: &dyn AccountsPort) -> bool {
        self.desk
            .venue(port)
            .is_some_and(|venue| venue.pair_is_apart())
    }

    /// A named request for a route, judged by the route.
    ///
    /// # Errors
    ///
    /// The route's refusal.
    pub fn request(
        &mut self,
        host: &mut dyn RouteHost,
        request: RouteRequest,
    ) -> Result<(), Refusal> {
        // Asking for a broker route needs the venue's account; going back to
        // the simulator starts nothing, nor does an agent, who never arms.
        if request.route.is_broker() && request.actor == Actor::Trader {
            self.ask_venue(host);
        }
        let (actor, leave) = (request.actor, request.leave);
        if let Some(refusal) = AccountRoute::leave_block(actor, leave, self.allow_agent_orders) {
            return Err(refusal);
        }
        let source = self.source(host);
        let answer = self.desk.request(host, source, request);
        self.refresh(host);
        answer
    }

    /// `actor` asks the broker venue to set the wanted stop and target again.
    /// Answers the venue's refusal, if it refused; the account says it too.
    ///
    /// # Errors
    ///
    /// The route's refusal of an order from `actor`, or no account holds the venue.
    pub fn protect_again(
        &mut self,
        host: &mut dyn RouteHost,
        actor: Actor,
    ) -> Result<Option<String>, Refusal> {
        if let Some(refusal) = self.write_block(host, actor) {
            return Err(refusal);
        }
        // Off a broker route the venue is parked, and answers the trader only.
        if actor == Actor::Agent && !self.desk.route().route().is_broker() {
            return Err(Refusal::ParkedAtBroker);
        }
        let home = self.desk.home_tab().and_then(|key| host.account_mut(key));
        let refused = home.ok_or(Refusal::NoAccount)?.protect_again();
        self.refresh(host);
        Ok(refused)
    }

    /// Why an order from `actor` on the active chart is refused now, if it
    /// is. See [`BrokerDesk::write_block`].
    #[must_use]
    pub fn write_block(&self, port: &dyn AccountsPort, actor: Actor) -> Option<Refusal> {
        self.desk.write_block(port, actor, self.allow_agent_orders)
    }

    /// The route block's words, while broker routes are offered.
    #[must_use]
    pub fn sheet(&self) -> Option<&Sheet> {
        self.sheet.as_ref()
    }

    /// What the window says while the kill switch is on, on the chart of `view`
    /// among all of `charts`, and for the rest of the day it tripped on.
    #[must_use]
    pub fn kill_notice(&self, view: &PaperAccount, charts: &[&PaperAccount]) -> Option<KillNotice> {
        let attached = || charts.iter().find_map(|chart| chart.broker());
        let venue = self.desk.loose_venue().or_else(attached);
        // The sheet stands exactly while broker routes are offered.
        let (offered, restored) = (self.sheet.is_some(), self.restored());
        let on = KillNotice::read(self.killed, offered, venue, view, charts, restored);
        let today = view.host_lock().is_some_and(|lock| lock.tripped_today());
        let Some(mut on) = on else {
            // A recording's simulator is free again: its day is another one.
            let here = view.trading_lock().is_some_and(|lock| lock.tripped_today());
            return here.then(KillNotice::today);
        };
        let mut stuck = on.state == KillState::OtherAccount;
        if let Some(row) = on.row.as_mut().filter(|row| row.state != RowState::Off) {
            stuck = self.refused_beside_another(venue);
            match self.clear_words.as_deref() {
                Some(CLEARING) => *row = clear_hold::row(Some(CLEARING)),
                Some(refused) => row.subs.push(refused.to_owned()),
                None if today || self.day_pending => row.subs.push(DAY_STAYS.to_owned()),
                None => row.subs.push(ORDERS_GO.to_owned()),
            }
            row.progress = self.hold.progress();
        }
        for words in self.kept_words() {
            on.sentence = format!("{} {words}", on.sentence);
        }
        let file = self.halt_file.as_deref().filter(|_| stuck);
        if let Some((row, file)) = on.row.as_mut().zip(file) {
            row.subs.push(clear_hold::way_out(file));
        }
        let up = venue.is_some_and(|venue| venue.link_state() == LinkState::Up);
        let file = self.halt_file.as_deref().filter(|_| restored && !up);
        if let Some((row, file)) = on.row.as_mut().zip(file) {
            row.subs.push(clear_hold::never_started(file));
        }
        Some(on)
    }

    /// Whether the bridge refused the last clear of a halt that is for an
    /// account not logged in too.
    fn refused_beside_another(&self, venue: Option<&dyn BrokerVenue>) -> bool {
        let kill = venue.map(BrokerVenue::kill_bridge).unwrap_or_default();
        let here = venue.and_then(BrokerVenue::account);
        let here = here.map(HaltedAccount::of);
        let elsewhere = |one: &HaltedAccount| !here.as_ref().is_some_and(|here| one.matches(here));
        self.clear_words.is_some() && kill.kept.is_some() && kill.accounts.iter().any(elsewhere)
    }

    /// The status bar's P&L cell while a broker account is shown without its
    /// link: the sheet's status, ranked below a profit so it reads as one.
    #[must_use]
    pub fn status_cell(&self) -> Option<(String, std::cmp::Ordering)> {
        let status = self.sheet.as_ref()?.status.clone()?;
        Some((status, std::cmp::Ordering::Less))
    }

    /// The route as a named read answers it, offered or not.
    #[must_use]
    pub fn read(&self, host: &dyn RouteHost) -> RouteRead {
        let source = self.source(host);
        let mut sheet = self
            .desk
            .sheet(host, source, host.ticket_quantity(), host.now_ms());
        if source.broker_enabled {
            sheet.rows.extend(self.switch_row(host));
        }
        let reconcile = self.desk.venue(host).map(BrokerVenue::reconcile);
        let mut broker = self.desk.venue(host).map(BrokerVenue::kill_bridge);
        if let (Some(broker), Some(durable)) = (&mut broker, self.durable()) {
            broker.durable = broker.halted.then_some(durable);
        }
        RouteRead {
            sheet,
            route: self.desk.route().route(),
            broker_enabled: source.broker_enabled,
            kill: KillReport {
                tripped: self.killed,
                simulators_halted: (host.tabs().into_iter())
                    .filter_map(|key| host.account(key))
                    .all(PaperAccount::sim_halted),
                broker,
                broker_unreached: source.broker_enabled && !self.desk.has_venue(),
                day_lock_pending: self.day_pending,
                clear: self.clear_words.clone(),
            },
            reconcile: reconcile.unwrap_or_default(),
        }
    }

    /// Whether a broker venue has been built this run.
    #[must_use]
    pub fn has_venue(&self) -> bool {
        self.desk.has_venue()
    }

    /// The host's facts, with a staged scene's stand-in: the chart's tape
    /// playing a live routing one. Once armed, only the armed chart stands
    /// in, so another tab keeps its own source and can be seen standing by.
    fn source(&self, host: &dyn RouteHost) -> SourceFacts {
        let mut source = host.source();
        if let Some(Some(scene)) = self.staged
            && scene.stands_in_live()
            && self
                .desk
                .home_tab()
                .is_none_or(|home| home == host.active_tab())
        {
            (source.source_routes, source.replay) = (true, false);
        }
        source
    }

    fn stage(&mut self, host: &mut dyn RouteHost, source: SourceFacts, now_ms: i64) {
        let Some(Some(scene)) = self.staged else {
            return;
        };
        if scene.needs_broker() {
            self.ensure_venue(host);
        }
        if self.desk.stage(host, source, &scene, now_ms) {
            self.desk.connector.sever();
        }
    }

    /// Build the venue for the active chart's symbol, once, only while broker
    /// routes are offered; asked again while the link is down, the connector
    /// restarts what that link needs.
    fn ensure_venue(&mut self, host: &dyn RouteHost) {
        if !host.source().broker_enabled || self.switch.asked {
            return;
        }
        let Some(account) = host.account(host.active_tab()) else {
            return;
        };
        if self.desk.has_venue() {
            let down = self
                .desk
                .venue(host)
                .is_some_and(|venue| venue.link_state() != LinkState::Up);
            if down {
                self.desk.connector.revive(account.symbol());
            }
            return;
        }
        if let Some(mut venue) = self.desk.connector.connect(account.symbol()) {
            if self.killed {
                let _ = venue.hold_halt(&self.halted_on);
            }
            if std::mem::take(&mut self.pressed) {
                let _ = venue.halt();
            }
            self.desk.install(venue);
            self.switch.asked_ms = Some(host.now_ms());
        }
    }

    /// The trader's own press asks for the link: a venue waiting for the
    /// trader starts again, one that reads up too.
    fn ask_venue(&mut self, host: &dyn RouteHost) {
        let built = self.desk.has_venue();
        self.ensure_venue(host);
        if !built || !host.source().broker_enabled || self.switch.asked {
            return;
        }
        let Some(account) = host.account(host.active_tab()) else {
            return;
        };
        let up = (self.desk.venue(host)).is_some_and(|venue| venue.link_state() == LinkState::Up);
        // A link that is down was revived just now; a healthy one needs nothing.
        if up && self.desk.connector.trouble().is_some() {
            self.desk.connector.revive(account.symbol());
        }
        self.desk.connector.revive_by_hand(account.symbol());
    }

    /// What became of the last clear, while the switch is still on.
    fn clear_words(&self, host: &dyn RouteHost) -> Option<String> {
        let asked = self.clearing?;
        let kept = self
            .desk
            .venue(host)
            .and_then(|venue| venue.kill_bridge().kept);
        Some(match kept {
            Some(why) => format!("Still on: at the last try the bridge could not clear it: {why}."),
            None if host.now_ms().saturating_sub(asked) < CLEAR_ANSWER_MS => CLEARING.to_owned(),
            None => "Still on: no answer from the bridge.".to_owned(),
        })
    }

    fn refresh(&mut self, host: &dyn RouteHost) {
        self.clear_words = self.clear_words(host);
        self.note_open(host);
        let read = self.read(host);
        if let Some(broker) = &read.kill.broker {
            self.halted_on.clone_from(&broker.accounts);
        }
        self.sheet = read.broker_enabled.then_some(read.sheet);
    }
}

/// The session and the host's tabs, joined for one named call.
pub struct RouteCall<'a> {
    session: &'a mut BrokerSession,
    host: Box<dyn RouteHost + 'a>,
}

impl<'a> RouteCall<'a> {
    #[must_use]
    pub fn new(session: &'a mut BrokerSession, host: Box<dyn RouteHost + 'a>) -> Self {
        Self { session, host }
    }

    /// See [`BrokerSession::wind_down`].
    pub fn wind_down(&mut self) -> bool {
        self.session.wind_down(&mut *self.host)
    }

    /// See [`BrokerSession::exit_unsent`].
    #[must_use]
    pub fn exit_unsent(&self) -> bool {
        self.session.exit_unsent(&*self.host)
    }

    /// See [`BrokerSession::pair_is_apart`].
    #[must_use]
    pub fn pair_is_apart(&self) -> bool {
        self.session.pair_is_apart(&*self.host)
    }

    /// One frame. See [`BrokerSession::frame`].
    pub fn frame(&mut self) {
        self.session.frame(&mut *self.host);
    }

    /// A press on the route block or the notice. See [`BrokerSession::press`].
    pub fn press(&mut self, press: RoutePress) {
        self.session.press(&mut *self.host, press);
    }

    /// The route as a named read answers it. See [`BrokerSession::read`].
    #[must_use]
    pub fn read(&self) -> RouteRead {
        self.session.read(&*self.host)
    }

    /// A named request for a route. See [`BrokerSession::request`].
    ///
    /// # Errors
    ///
    /// The route's refusal.
    pub fn request(&mut self, request: RouteRequest) -> Result<(), Refusal> {
        self.session.request(&mut *self.host, request)
    }

    /// Why an order from `actor` on the active chart is refused now, if it is.
    #[must_use]
    pub fn write_block(&self, actor: Actor) -> Option<Refusal> {
        self.session.write_block(&*self.host, actor)
    }

    /// See [`BrokerSession::kill`].
    ///
    /// # Errors
    ///
    /// An agent's clear.
    pub fn kill(&mut self, on: bool, actor: Actor) -> Result<(), Refusal> {
        self.session.kill(&mut *self.host, on, actor)
    }

    /// The trader's ack of the broker's mismatches `revision` showed.
    pub fn ack_reconcile(&mut self, actor: Actor, revision: u64) -> Result<(), Refusal> {
        let now_ms = self.host.now_ms();
        let acked = (self.session.desk).ack(&mut *self.host, actor, revision, now_ms);
        self.session.refresh(&*self.host);
        acked
    }

    /// The trader's press for the stop and target. See [`BrokerSession::protect_again`].
    ///
    /// # Errors
    ///
    /// The route's refusal.
    pub fn protect_again(&mut self, actor: Actor) -> Result<Option<String>, Refusal> {
        self.session.protect_again(&mut *self.host, actor)
    }

    /// What is wrong with the stop at the broker, while the venue knows of something.
    #[must_use]
    pub fn stop_trouble(&self) -> Option<String> {
        let venue = self.session.desk.venue(&*self.host);
        venue.and_then(BrokerVenue::stop_trouble_in_full)
    }

    /// The broker against the book, without the sheet.
    pub fn reconcile(&self) -> quantick_trading::reconcile::ReconcileReport {
        let venue = self.session.desk.venue(&*self.host);
        venue.map(BrokerVenue::reconcile).unwrap_or_default()
    }
}
