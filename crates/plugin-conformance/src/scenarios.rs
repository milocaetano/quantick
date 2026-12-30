//! Scenarios for the rules of the execution section of `docs/plugins/EXECUTION.md`.
//!
//! A scenario judges the plugin by what reached the broker, read through
//! [`Broker`], and by what the plugin told the core. It passes only after it saw
//! everything the rule asks for; a deadline that passes is a [`Failure`].
//!
//! A [`Run::Core`] scenario sends only through its [`Driver`], but for a `ping`.

mod accounts;
mod flatten;
mod orders;
mod sessions;
mod stage;

use quantick_plugin_protocol::Decimal;

use self::accounts::*;
use self::flatten::*;
use self::orders::*;
use self::sessions::*;
use self::stage::ids_are_placed_once;
use crate::driver::{Driver, Market};
use crate::fake_core::FakeCore;
use crate::session::Failure;

/// The caller's fake broker, behind the plugin under test. A hook acts at once
/// and panics when it cannot.
pub trait Broker {
    /// The symbols the scenarios trade.
    fn market(&self) -> Market;
    /// Every request that asked the broker to change something, oldest first.
    /// A plugin whose venue has no flatten shows its cancels and closing order.
    fn requests_received(&mut self) -> Vec<BrokerRequest>;
    /// Trade `quantity` of the order the core calls `id`.
    fn fill(&mut self, id: &str, quantity: Decimal, price: Decimal);
    /// Trade through the price of the stop `id`, and fill nothing of what it becomes.
    fn trigger(&mut self, id: &str);
    /// Turn a [`Hold`] on or off; off does what waited, but a resting close stays.
    fn hold(&mut self, what: Hold, held: bool);
    /// Bring about whatever makes this plugin report `entries: "blocked"`.
    fn block_entries(&mut self);
    /// Rest an order the core did not send, far from the market.
    fn place_foreign(&mut self);
    /// Cut the plugin's link and keep it down, or let it connect again.
    fn link(&mut self, up: bool);
    /// Change the account the plugin trades on, to one with no order and nothing open.
    /// The plugin hears of it as it would from its own broker.
    fn change_account(&mut self, what: AccountChange);
}

/// What differs in the new account; the rest stays as it was.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AccountChange {
    Login,
    Server,
    TradeMode,
}

/// What a broker can be told to hold back. Everything else goes on as usual.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Hold {
    /// New orders are received and not answered, nor shown to a plugin that
    /// connects again.
    Orders,
    /// Cancels are received and not answered.
    Cancels,
    /// The first cancel is answered, and what follows is [`Hold::Cancels`].
    CancelsAfterFirst,
    /// A closing order of a flatten received now rests until [`Broker::fill`].
    Closes,
    /// The position keeps the value it had, while fills are reported.
    Position,
    /// The broker does not say what the position is, nor to a plugin that connects.
    NoPosition,
}

/// A request the broker received, naming the order's id, that of a flatten's
/// closing order included; `None` is an order the plugin did not send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrokerRequest {
    Place(Option<String>),
    Amend(Option<String>),
    Cancel(Option<String>),
    /// The venue's own flatten, when it has one.
    Flatten,
}

/// A rule and the function that checks it.
#[derive(Debug, Clone, Copy)]
pub struct Scenario {
    pub name: &'static str,
    /// What the plugin must do.
    pub rule: &'static str,
    pub run: Run,
}

/// How a scenario runs, on a plugin just launched and a broker with an empty book.
#[derive(Debug, Clone, Copy)]
pub enum Run {
    /// A correct core can produce this sequence, so any driver can take it.
    Core(fn(&mut dyn Driver, &mut dyn Broker) -> Result<(), Failure>),
    /// It repeats an id or a request, sends what a core must hold back, or needs a
    /// message no [`Driver`] call sends, so only the fake core can.
    Raw(fn(&mut FakeCore, &mut dyn Broker) -> Result<(), Failure>),
}

impl Scenario {
    /// Run it with the fake core.
    ///
    /// # Errors
    ///
    /// Returns the rule the plugin broke, or the wait that ran out.
    pub fn check(&self, core: &mut FakeCore, broker: &mut dyn Broker) -> Result<(), Failure> {
        match self.run {
            Run::Core(run) => run(core, broker),
            Run::Raw(run) => run(core, broker),
        }
    }
}

macro_rules! scenarios {
    ($($name:ident $kind:ident $rule:literal,)*) => {
        /// Every scenario. Each ends with the check that no id reached the broker twice.
        pub const ALL: &[Scenario] = &[$(Scenario {
            name: stringify!($name),
            rule: $rule,
            run: Run::$kind(|core, broker| {
                $name(core, broker)?;
                ids_are_placed_once(broker)
            }),
        }),*];
    };
}

scenarios! {
    repeated_order_is_sent_once Raw "rule 1: an id reaches the broker at most once",
    unanswered_order_is_never_rejected Raw "rule 1: a repeat is not rejected while the first send may be live",
    repeated_set_is_a_repeat_as_a_whole Raw "rule 1: a protective set that repeats either id sends nothing, and says what became of the new id",
    second_set_waits_for_a_live_one Raw "rules 1, 8 and 9: a new set is refused while an earlier one is live, not while it is unknown, and a link that returns sends nothing again",
    cancel_passes_waiting_entries Core "rules 3 and 10: a cancel is never queued behind an entry, and drops a queued one",
    flatten_passes_waiting_entries Core "rules 3 and 11: a flatten is never queued behind an entry, and drops queued ones",
    closes_are_never_queued Raw "rule 10: a close and a flatten are sent at once or refused, and never sent later",
    blocked_entries_keep_exits Raw "rules 1, 4 and 8: blocked entries still cancel, amend, protect, close and flatten",
    end_of_file_sends_nothing Core "rule 5: at end of file, send nothing more and exit",
    shutdown_sends_nothing Core "rule 5: at shutdown, send nothing more and exit",
    restart_keeps_ids Raw "rules 1, 2 and 5: a restarted plugin still knows the core's orders, and leaving keeps a protective set",
    snapshot_lists_final_orders Raw "a snapshot lists the final orders of the session, refused ones included, and its position, like a flatten, the fill of a close",
    foreign_order_is_left_alone Core "rules 6 and 12: a foreign order is own: false; a flatten cancels it when declared, or names it",
    flatten_runs_once_per_request Raw "rule 11: each new request is carried out, and a repeated one only answered again",
    flatten_is_per_symbol Core "rule 11: a flatten of one symbol does not touch that of another",
    flatten_leaves_the_orders_of_another_symbol Core "rule 11: a flatten cancels and drops the orders of its own symbol only",
    flatten_buys_back_a_short Core "a short position has a negative net, and a flatten buys it back",
    flatten_closes_what_is_open_after_its_cancels Core "rule 11: a flatten waits for its cancels and counts the fills seen by then",
    flatten_counts_the_fills_of_a_stop Raw "rule 11: a flatten also waits for the cancels of a protective set, and counts its fills",
    flatten_names_a_stop_still_live Raw "rules 11 and 12: a flatten closes without the answer to the cancel of a stop, and names the stop",
    flatten_waits_two_seconds_for_its_cancels Core "rule 11: a flatten closes 2 s after the first one it replaced, and the replaced one closes nothing",
    flatten_cancels_a_resting_close Core "rules 6 and 11: a later flatten cancels the closing order of an earlier one",
    flatten_order_keeps_its_id Core "rules 2 and 12: the closing order is own: false, role close, flatten-<request>, after a restart too",
    unanswered_close_is_unknown Core "rule 12: an unanswered closing order is reported unknown, and the flatten answered, within 6 s",
    lagging_position_is_said Core "a position includes every fill reported, or is inferred; flat by inference is not sent: true",
    flatten_leaves_the_part_an_earlier_close_covers Core "rule 11: a flatten beside a close whose end is not known closes only the rest, says so, and the next one closes what that close left",
    flatten_closes_what_an_old_close_left Core "rule 11: 12 s after a close was sent, a flatten closes what is open though the end of that close is still unknown",
    unknown_position_is_said Core "a position the plugin cannot know has no net, whatever fills follow, and a flatten closes nothing and says so",
    lost_link_ends_a_position Core "after a lost link the last stated position no longer counts: net is right again or left out",
    account_change_refuses_requests Core "rules 13 and 15: once a plugin hears of another server or trade_mode under the same login, open orders are unknown, and what names the old account, a queued order included, is refused for that and never sent",
    account_change_stops_a_flatten Core "rules 14 and 15: after another login or trade_mode a flatten sends nothing more, and names what it cancelled and what is open, unless its venue does it all",
    amend_keeps_omitted_prices Raw "an amend changes the prices it carries, and carries at least one",
    linked_exits_match_the_declaration Raw "a pair is linked, or refused without linked_exits",
    amend_moves_a_protective_stop Raw "rule 4: the stop of a set moves alone, keeps its size, and stays linked to its target",
    part_of_a_pair_keeps_the_other_order Raw "a part of one order of a pair that fills cancels nothing: the other stays, for the rest of the position or more, until the first is filled",
    triggered_stop_is_said Raw "a stop that became a limit order and rests is reported triggered, in a snapshot too",
    lost_link_is_said Raw "rules 1 and 7: without a link, unknown is said and nothing is guessed, and a link that returns sends nothing again",
    refused_line_is_answered Raw "a line that cannot be read is answered when it names an id or a request, and the session goes on",
}
