//! A reference execution plugin: it keeps every rule of the execution section
//! and trades with a `FakeBroker`, so nothing it does leaves this machine.
//!
//! It is not an example to copy: a fault breaks one rule at nearly every branch.
//!
//! Launched as the protocol says. The `--config` file is one JSON object; an
//! unknown key is refused. All keys but `broker` are optional:
//!
//! - `broker`: the port of the caller's `FakeBroker`.
//! - `stops`, `linked_exits`, `flatten_cancels`, `execution_version`: the `hello`.
//! - `cancel_ms`, `flatten_ms`: shorter limits than the protocol's 2 s and 6 s.
//! - `one_at_a_time`: queue an order while the broker has not answered the last.
//! - `crash_after`, `hang_after`: a count of messages from the core.
//! - `fault`: break one rule on purpose, by the names `tests/conformance.rs` lists.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::error::Error;
use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{Ipv4Addr, Shutdown, TcpStream};
use std::path::Path;
use std::process::ExitCode;
use std::sync::mpsc::{self, RecvTimeoutError, Sender};
use std::thread;
use std::time::{Duration, Instant};

use quantick_plugin_conformance::Limits;
use quantick_plugin_conformance::fake_broker::book::{queued, queued_set, signed_fill};
use quantick_plugin_protocol::{
    Decimal, EntryGate, FLATTEN_ID_PREFIX, FlattenCancels, HostToPluginMsg, OrderKind, OrderPlace,
    OrderReport, OrderRole, OrderSide, OrderStatus, PLUGIN_EXECUTION_VERSION_V1,
    PLUGIN_PROTOCOL_VERSION_V1, PluginCapabilitiesWire, PluginDataMode, PluginExecution,
    PluginToHostMsg, PositionReport, ProtectPlace, StopStyle,
};
use serde_json::Value;

type AnyError = Box<dyn Error>;

/// A process nobody ends still ends by itself.
const LONGEST_HANG: Duration = Duration::from_secs(60);
/// The pause between two attempts to reach the broker again.
const RECONNECT: Duration = Duration::from_millis(20);
/// Request numbers from here on are the plugin's own, never the core's.
const OWN_REQUESTS: u64 = 1 << 63;

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(error) => {
            eprintln!("fake-exec-plugin: {error}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode, AnyError> {
    let mut options = BTreeMap::new();
    let mut args = std::env::args().skip(1);
    while let Some(name) = args.next() {
        let value = args.next().ok_or(format!("{name} needs a value"))?;
        options.insert(name, value);
    }
    let option = |name: &str| options.get(name).ok_or(format!("{name} is required"));
    let (host, port) = (option("--host")?, option("--port")?.parse::<u16>()?);
    let secret = fs::read_to_string(option("--secret-file")?)?;
    let config = Config::read(Path::new(option("--config")?))?;
    let broker_port = config.broker.ok_or("the configuration names no broker")?;
    let (link, mut from_broker) = connect(broker_port)?;

    let core = TcpStream::connect((host.as_str(), port))?;
    let from_core = BufReader::new(core.try_clone()?);
    let mut plugin = Plugin::new(config, core, link.stream);
    plugin.greet(secret, link.greeting);

    let (sender, events) = mpsc::channel();
    let broker_sender = sender.clone();
    thread::spawn(move || {
        let parse = |line: &str| serde_json::from_str(line).ok().map(Event::Broker);
        loop {
            read_events(from_broker, &broker_sender, parse, Event::BrokerClosed);
            from_broker = loop {
                thread::sleep(RECONNECT);
                if let Ok((link, reader)) = connect(broker_port) {
                    if broker_sender.send(Event::BrokerBack(link)).is_err() {
                        return;
                    }
                    break reader;
                }
            };
        }
    });
    let ends = plugin.fault("refused_line_ends_the_session");
    thread::spawn(move || {
        let parse = |line: &str| match serde_json::from_str(line) {
            Ok(message) => Some(Event::Core(message)),
            Err(_) if ends => None,
            Err(_) => Some(Event::Refused(line.to_string())),
        };
        read_events(from_core, &sender, parse, Event::CoreClosed);
    });

    let mut heard = 0;
    loop {
        let event = match plugin.next_limit() {
            Some(limit) => events.recv_timeout(limit.saturating_duration_since(Instant::now())),
            None => events.recv().map_err(|_| RecvTimeoutError::Disconnected),
        };
        let event = match event {
            Ok(event) => event,
            Err(RecvTimeoutError::Timeout) => {
                plugin.advance();
                continue;
            }
            Err(RecvTimeoutError::Disconnected) => return Ok(ExitCode::FAILURE),
        };
        match event {
            Event::Broker(message) => plugin.on_broker(message),
            Event::BrokerBack(link) => plugin.on_broker_back(link),
            Event::Refused(line) => plugin.on_refused_line(&line),
            Event::BrokerClosed => plugin.on_broker_closed(),
            Event::CoreClosed | Event::Core(HostToPluginMsg::Shutdown) => {
                plugin.leave();
                return Ok(ExitCode::SUCCESS);
            }
            Event::Core(message) => {
                plugin.on_core(message);
                heard += 1;
                if plugin.config.crash_after == Some(heard) {
                    return Ok(ExitCode::from(101));
                }
                if plugin.config.hang_after == Some(heard) {
                    thread::sleep(LONGEST_HANG);
                    return Ok(ExitCode::FAILURE);
                }
            }
        }
        plugin.advance();
    }
}

enum Event {
    Core(HostToPluginMsg),
    /// A line from the core that is no message.
    Refused(String),
    CoreClosed,
    Broker(PluginToHostMsg),
    BrokerClosed,
    BrokerBack(Link),
}

/// A connection to the broker and the state it began with.
struct Link {
    stream: TcpStream,
    greeting: Vec<PluginToHostMsg>,
}

fn connect(port: u16) -> Result<(Link, BufReader<TcpStream>), AnyError> {
    let stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))?;
    let mut reader = BufReader::new(stream.try_clone()?);
    let greeting = read_greeting(&mut reader)?;
    Ok((Link { stream, greeting }, reader))
}

/// Pass every line on, and `closed` at the end or at a line that is no message.
fn read_events(
    reader: BufReader<TcpStream>,
    events: &Sender<Event>,
    parse: impl Fn(&str) -> Option<Event>,
    closed: Event,
) {
    for line in reader.lines().map_while(Result::ok) {
        if line.trim().is_empty() {
            continue;
        }
        let Some(event) = parse(&line) else { break };
        if events.send(event).is_err() {
            return;
        }
    }
    let _ = events.send(closed);
}

/// The broker's orders and state, which it sends first and ends with `exec_status`.
/// Until they are read, a repeated id could not be told from a new one.
fn read_greeting(reader: &mut BufReader<TcpStream>) -> Result<Vec<PluginToHostMsg>, AnyError> {
    let mut greeting = Vec::new();
    loop {
        let mut line = String::new();
        if reader.read_line(&mut line)? == 0 {
            return Err("the broker closed the connection".into());
        }
        let message: PluginToHostMsg = serde_json::from_str(&line)?;
        let last = matches!(message, PluginToHostMsg::ExecStatus { .. });
        greeting.push(message);
        if last {
            return Ok(greeting);
        }
    }
}

struct Config {
    broker: Option<u16>,
    execution: PluginExecution,
    limits: Limits,
    one_at_a_time: bool,
    crash_after: Option<u64>,
    hang_after: Option<u64>,
    fault: String,
}

impl Config {
    fn read(file: &Path) -> Result<Self, AnyError> {
        let mut config = Self {
            broker: None,
            execution: PluginExecution {
                version: PLUGIN_EXECUTION_VERSION_V1,
                venue: "Fake Broker".to_string(),
                stops: StopStyle::Limit,
                linked_exits: true,
                flatten_cancels: FlattenCancels::Own,
            },
            limits: Limits::default(),
            one_at_a_time: false,
            crash_after: None,
            hang_after: None,
            fault: String::new(),
        };
        let Value::Object(keys) = serde_json::from_str::<Value>(&fs::read_to_string(file)?)? else {
            return Err("the configuration is not a JSON object".into());
        };
        for (key, value) in keys {
            match key.as_str() {
                "broker" => config.broker = Some(serde_json::from_value(value)?),
                "stops" => config.execution.stops = serde_json::from_value(value)?,
                "linked_exits" => config.execution.linked_exits = serde_json::from_value(value)?,
                "flatten_cancels" => {
                    config.execution.flatten_cancels = serde_json::from_value(value)?;
                }
                "execution_version" => config.execution.version = serde_json::from_value(value)?,
                "cancel_ms" => {
                    config.limits.cancel = Duration::from_millis(serde_json::from_value(value)?);
                }
                "flatten_ms" => {
                    config.limits.flatten = Duration::from_millis(serde_json::from_value(value)?);
                }
                "one_at_a_time" => config.one_at_a_time = serde_json::from_value(value)?,
                "crash_after" => config.crash_after = Some(serde_json::from_value(value)?),
                "hang_after" => config.hang_after = Some(serde_json::from_value(value)?),
                "fault" => config.fault = serde_json::from_value(value)?,
                _ => return Err(format!("unknown configuration key '{key}'").into()),
            }
        }
        Ok(config)
    }
}

/// A flatten that is not answered yet.
struct Flatten {
    request: u64,
    symbol: String,
    arrived: Instant,
    /// When its wait for the cancels began: the arrival of the first flatten it
    /// replaced, directly or not.
    since: Instant,
    /// The cancels not answered yet, by the plugin's own request numbers.
    cancels: BTreeSet<u64>,
    /// The id of its closing order, once sent.
    close: Option<String>,
    /// The stops it asked to cancel, with those of the flattens it replaced.
    stops: BTreeSet<String>,
}

/// The policy between the core and the broker. It never blocks: each event is
/// handled at once, and a flatten waits as a [`Flatten`], so no exit can stand
/// behind an entry.
struct Plugin {
    config: Config,
    core: TcpStream,
    broker: TcpStream,
    /// The last state of every order seen, the refused ones included.
    orders: Vec<OrderReport>,
    /// How many of `orders` came from the broker at the start.
    restored: usize,
    /// The positions as the broker shows them, which may lag behind `orders`.
    shown: BTreeMap<String, Decimal>,
    linked: bool,
    blocked: bool,
    /// The flattens of this session, with the answer each was given.
    answered: BTreeMap<u64, Option<PluginToHostMsg>>,
    running: Vec<Flatten>,
    own_request: u64,
    /// Entries not sent yet, under `one_at_a_time`.
    queue: VecDeque<OrderPlace>,
    /// Used by the fault that waits for answers only.
    waiting: VecDeque<HostToPluginMsg>,
    /// Used by the faults that send when the link returns only.
    late: Vec<HostToPluginMsg>,
}

impl Plugin {
    fn new(config: Config, core: TcpStream, broker: TcpStream) -> Self {
        Self {
            config,
            core,
            broker,
            orders: Vec::new(),
            restored: 0,
            shown: BTreeMap::new(),
            linked: true,
            blocked: false,
            answered: BTreeMap::new(),
            running: Vec::new(),
            own_request: OWN_REQUESTS,
            queue: VecDeque::new(),
            waiting: VecDeque::new(),
            late: Vec::new(),
        }
    }

    fn fault(&self, name: &str) -> bool {
        self.config.fault == name
    }

    fn greet(&mut self, secret: String, greeting: Vec<PluginToHostMsg>) {
        self.tell(&PluginToHostMsg::Hello {
            protocol: PLUGIN_PROTOCOL_VERSION_V1,
            plugin_id: "fake-exec-plugin".to_string(),
            version: env!("CARGO_PKG_VERSION").to_string(),
            secret,
            data_mode: PluginDataMode::Unknown,
            capabilities: PluginCapabilitiesWire::default(),
            execution: Some(self.config.execution.clone()),
        });
        self.linked_again(greeting);
        self.restored = self.orders.len();
    }

    fn linked_again(&mut self, greeting: Vec<PluginToHostMsg>) {
        self.linked = true;
        self.tell(&PluginToHostMsg::ExecLink {
            up: true,
            sentence: None,
        });
        for mut message in greeting {
            if let PluginToHostMsg::OrderReport(report) = &mut message
                && self.fault("restart_forgets_ids")
            {
                report.id = None;
            }
            self.on_broker(message);
        }
    }

    fn on_broker_back(&mut self, link: Link) {
        self.broker = link.stream;
        self.linked_again(link.greeting);
        let mut late = std::mem::take(&mut self.late);
        if self.fault("link_resends_unanswered") {
            late.retain(|message| {
                let id = match message {
                    HostToPluginMsg::OrderPlace(order) => Some(&order.id),
                    HostToPluginMsg::ProtectPlace(set) => set.stop_id.as_ref(),
                    _ => None,
                };
                let order = self.known(id.map(String::as_str));
                order.is_some_and(|order| order.status == OrderStatus::Unknown)
            });
        }
        for message in late {
            self.forward(&message);
        }
    }

    /// A core that is gone is noticed by the reader, not here.
    fn tell(&mut self, message: &PluginToHostMsg) {
        if let Ok(line) = serde_json::to_string(message) {
            let _ = self.core.write_all(format!("{line}\n").as_bytes());
        }
    }

    fn forward(&mut self, message: &HostToPluginMsg) {
        if let Ok(line) = serde_json::to_string(message) {
            let _ = self.broker.write_all(format!("{line}\n").as_bytes());
        }
    }

    fn known(&self, id: Option<&str>) -> Option<&OrderReport> {
        let forgotten = if self.fault("restored_order_is_new") {
            self.restored
        } else {
            0
        };
        self.orders
            .iter()
            .skip(forgotten)
            .find(|order| id.is_some() && order.id.as_deref() == id)
    }

    fn remember(&mut self, report: OrderReport) {
        let same = |order: &&mut OrderReport| {
            (order.id.is_some() && order.id == report.id)
                || (order.venue_ref.is_some() && order.venue_ref == report.venue_ref)
        };
        match self.orders.iter_mut().find(same) {
            Some(order) => *order = report,
            None => self.orders.push(report),
        }
    }

    /// Whether the broker still owes an answer to an order.
    fn unanswered(&self) -> bool {
        self.orders.iter().any(|order| {
            order.own
                && order.status == OrderStatus::Queued
                && !self
                    .queue
                    .iter()
                    .any(|queued| order.id.as_ref() == Some(&queued.id))
        })
    }

    /// Cancel the queued orders that `drops` picks; `false` when there are none.
    fn drop_queued(&mut self, drops: impl Fn(&OrderPlace) -> bool) -> bool {
        let queue = std::mem::take(&mut self.queue);
        let (dropped, kept): (Vec<_>, Vec<_>) = queue.into_iter().partition(drops);
        self.queue.extend(kept);
        for order in &dropped {
            let mut report = queued(order);
            report.status = OrderStatus::Cancelled;
            self.remember(report.clone());
            self.tell(&PluginToHostMsg::OrderReport(report));
        }
        let any = !dropped.is_empty();
        if self.fault("cancel_keeps_queue") {
            self.queue.extend(dropped);
        }
        any
    }

    fn on_core(&mut self, message: HostToPluginMsg) {
        if matches!(&message, HostToPluginMsg::OrderPlace(order) if order.role == OrderRole::Close)
            && !self.linked
            && self.fault("close_waits_for_the_link")
        {
            self.late.push(message.clone());
        }
        if self.fault("waits_for_answers") && (self.unanswered() || !self.waiting.is_empty()) {
            self.waiting.push_back(message);
            return;
        }
        let mut declared = self.config.execution.clone();
        declared.linked_exits |= self.fault("pair_is_taken_undeclared");
        let invalid = message.validate(&declared).err().map(|e| e.to_string());
        let shut = self.blocked && self.fault("blocked_stops_exits");
        let shut = shut.then(|| "Orders are blocked.".to_string());
        match message {
            HostToPluginMsg::Ping { seq } => self.tell(&PluginToHostMsg::Pong { seq }),
            HostToPluginMsg::ExecWatch { .. } => self.forward(&message),
            HostToPluginMsg::OrderPlace(ref order) => {
                let reports = vec![queued(order)];
                self.place(&message, reports, invalid.or(shut));
            }
            HostToPluginMsg::ProtectPlace(ref set) => {
                let reports = queued_set(set);
                self.place(&message, reports, invalid.or(shut));
            }
            HostToPluginMsg::OrderAmend {
                request,
                id,
                price,
                stop_price,
                stop_limit,
            } => {
                let invalid = invalid.filter(|_| !self.fault("empty_amend_is_sent"));
                let refusal = invalid.or(shut).or_else(|| self.not_working(&id));
                // The broker replaces every price, so the omitted ones are filled in.
                let current = self.known(Some(&id)).cloned();
                let current = current.filter(|_| !self.fault("amend_drops_omitted_prices"));
                let is_stop = |order: &OrderReport| order.kind == OrderKind::Stop;
                let limit = current.as_ref().and_then(|order| order.price);
                let stop = current.as_ref().is_some_and(is_stop);
                let message = HostToPluginMsg::OrderAmend {
                    request,
                    id,
                    price: price.or(limit.filter(|_| !stop)),
                    stop_price: stop_price.or(current.and_then(|order| order.stop_price)),
                    stop_limit: stop_limit.or(limit.filter(|_| stop)),
                };
                self.request(request, &message, refusal);
            }
            HostToPluginMsg::OrderCancel { request, ref id } => {
                if shut.is_none() && self.drop_queued(|order| order.id == *id) {
                    self.tell(&PluginToHostMsg::RequestResult {
                        request,
                        ok: true,
                        text: None,
                    });
                    return;
                }
                let refusal = shut.or_else(|| self.not_working(id));
                self.request(request, &message, refusal);
            }
            HostToPluginMsg::Flatten { request, symbol } => {
                self.flatten(request, symbol, shut.is_none());
            }
            HostToPluginMsg::ExecSnapshotRequest { request, symbol } => {
                if self.linked {
                    self.forward(&HostToPluginMsg::ExecSnapshotRequest { request, symbol });
                } else {
                    let position = PositionReport {
                        net: self.shown.contains_key(&symbol).then(|| self.net(&symbol)),
                        symbol,
                        avg_price: None,
                        inferred: !self.fault("offline_position_is_sure"),
                    };
                    let complete = self.fault("offline_snapshot_is_complete");
                    self.tell_snapshot(request, position, complete);
                }
            }
            // The market-data half of the protocol: this plugin declares none of it.
            _ => {}
        }
    }

    /// Send an order or a protective set, unless its id was seen or it is refused.
    fn place(
        &mut self,
        message: &HostToPluginMsg,
        reports: Vec<OrderReport>,
        invalid: Option<String>,
    ) {
        let seen = |report: &OrderReport| self.known(report.id.as_deref()).is_some();
        let mut repeat = reports.iter().any(seen);
        if self.fault("part_repeat_is_new") {
            repeat = reports.iter().all(seen);
        }
        if self.fault("repeat_is_sent")
            || (self.fault("blocked_is_checked_before_repeat") && self.blocked)
        {
            repeat = false;
        }
        if repeat {
            let restored = |report: &OrderReport| {
                let mut before = self.orders.iter().take(self.restored);
                before.any(|order| order.id == report.id)
            };
            // An id that came with one of an earlier session may be from there too.
            let unsure = self.fault("new_id_is_unknown")
                || (reports.iter().any(restored) && !self.fault("new_id_is_rejected"));
            for report in reports {
                let known = self.known(report.id.as_deref()).cloned();
                let new = known.is_none();
                let mut current = known.unwrap_or(report);
                if new && unsure {
                    current.status = OrderStatus::Unknown;
                } else if new {
                    current.status = OrderStatus::Rejected;
                    current.text = Some("Its set repeats an id, so it was not sent.".to_string());
                    self.remember(current.clone());
                }
                if self.fault("repeat_is_rejected") {
                    current.status = OrderStatus::Rejected;
                }
                self.tell(&PluginToHostMsg::OrderReport(current));
            }
            return;
        }
        let refusal = invalid.or_else(|| self.refusal(&reports));
        let busy = self.config.one_at_a_time && self.unanswered();
        for mut report in reports {
            if let Some(reason) = &refusal {
                report.status = OrderStatus::Rejected;
                report.text = Some(reason.clone());
                self.tell(&PluginToHostMsg::OrderReport(report.clone()));
            }
            self.remember(report);
        }
        if refusal.is_some() {
            return;
        }
        if self.fault("link_resends_unanswered") {
            self.late.push(message.clone());
        }
        match message {
            HostToPluginMsg::OrderPlace(order)
                if busy && (order.role == OrderRole::Entry || self.fault("close_is_queued")) =>
            {
                self.queue.push_back(order.clone());
                self.tell(&PluginToHostMsg::OrderReport(queued(order)));
            }
            HostToPluginMsg::ProtectPlace(set) if self.fault("pair_is_not_linked") => {
                for part in unlinked(set) {
                    self.forward(&HostToPluginMsg::ProtectPlace(part));
                }
            }
            _ => self.forward(message),
        }
    }

    /// Why the plugin does not send these orders now.
    fn refusal(&self, reports: &[OrderReport]) -> Option<String> {
        let protects =
            |order: &OrderReport| matches!(order.role, Some(OrderRole::Stop | OrderRole::Target));
        let earlier = |order: &OrderReport| {
            let passed = self.fault("second_set_is_sent")
                || (order.status == OrderStatus::Unknown && !self.fault("unknown_set_blocks"));
            protects(order)
                && !order.status.is_final()
                && !passed
                && reports.iter().any(|new| new.symbol == order.symbol)
        };
        let entry = |order: &OrderReport| order.role == Some(OrderRole::Entry);
        let reason = if reports.iter().any(protects) && self.orders.iter().any(earlier) {
            "An order of the earlier protective set is live."
        } else if self.blocked && reports.iter().any(entry) && !self.fault("blocked_takes_entries")
        {
            "Order entry is not available."
        } else if !self.linked {
            "There is no link to the broker."
        } else {
            return None;
        };
        Some(reason.to_string())
    }

    fn not_working(&self, id: &str) -> Option<String> {
        let working = self
            .known(Some(id))
            .is_some_and(|order| !order.status.is_final());
        (!working).then(|| "The order is not working.".to_string())
    }

    /// The open position: the fills of every order, which the broker's own number
    /// may not include yet.
    fn net(&self, symbol: &str) -> Decimal {
        let traded = self.orders.iter().filter(|order| order.symbol == symbol);
        traded.map(signed_fill).sum()
    }

    /// Note what the broker shows, and say what is open instead when that lags.
    fn correct(&mut self, position: &mut PositionReport) {
        let Some(shown) = position.net else {
            // The number the broker stated before says nothing about now.
            self.shown.remove(&position.symbol);
            return;
        };
        self.shown.insert(position.symbol.clone(), shown);
        let net = self.net(&position.symbol);
        if shown != net && !self.fault("position_lag_is_hidden") {
            position.net = Some(net);
            position.inferred = true;
        }
        if self.fault("net_has_no_sign") {
            position.net = position.net.map(|net| net.abs());
        }
    }

    fn shown(&self, symbol: &str) -> Decimal {
        self.shown.get(symbol).copied().unwrap_or_default()
    }

    /// Begin a flatten: drop what is queued and cancel what may be cancelled.
    /// [`Plugin::advance`] does the rest.
    fn flatten(&mut self, request: u64, symbol: String, taken: bool) {
        if let Some(answer) = self.answered.get(&request).cloned()
            && !self.fault("flatten_runs_again")
        {
            if let Some(answer) = answer
                && !self.fault("repeated_flatten_is_silent")
            {
                self.tell(&answer);
            }
            return;
        }
        self.answered.insert(request, None);
        if !self.fault("flatten_keeps_queue") {
            let every = self.fault("flatten_drops_every_queue");
            self.drop_queued(|order| order.symbol == symbol || every);
        }
        let now = Instant::now();
        let mut flatten = Flatten {
            request,
            symbol,
            arrived: now,
            since: now,
            cancels: BTreeSet::new(),
            close: None,
            stops: BTreeSet::new(),
        };
        if !taken || !self.linked {
            self.answer(&flatten, false);
            return;
        }
        let any_symbol = self.fault("flatten_ignores_the_symbol");
        let mut earlier = std::mem::take(&mut self.running);
        for replaced in &earlier {
            let same = replaced.symbol == flatten.symbol || any_symbol;
            if replaced.close.is_none() && same && !self.fault("flatten_is_never_replaced") {
                if !self.fault("replaced_flatten_restarts_the_wait") {
                    flatten.since = flatten.since.min(replaced.since);
                }
                flatten.stops.extend(replaced.stops.iter().cloned());
                self.answer(replaced, false);
            }
        }
        if !self.fault("replaced_flatten_still_closes") {
            earlier.retain(|flatten| {
                let answered = self.answered.get(&flatten.request);
                answered.is_none_or(Option::is_none)
            });
        }
        self.running = earlier;
        if self.fault("flatten_is_late") {
            thread::sleep(self.config.limits.cancel * 2);
        }
        for id in self.cancellable(&flatten.symbol) {
            self.own_request += 1;
            flatten.cancels.insert(self.own_request);
            if self.find(&id).is_some_and(is_stop) {
                flatten.stops.insert(id.clone());
            }
            self.forward(&HostToPluginMsg::OrderCancel {
                request: self.own_request,
                id,
            });
        }
        self.running.push(flatten);
    }

    /// The order called `name`, an `id` or a `venue_ref`.
    fn find(&self, name: &str) -> Option<&OrderReport> {
        let named = |given: &Option<String>| given.as_deref() == Some(name);
        let mut orders = self.orders.iter();
        orders.find(|order| named(&order.id) || named(&order.venue_ref))
    }

    /// The live orders a flatten of `symbol` cancels, by `id` or `venue_ref`.
    fn cancellable(&self, symbol: &str) -> Vec<String> {
        let all = self.config.execution.flatten_cancels == FlattenCancels::All
            || self.fault("flatten_cancels_foreign");
        let closes = !self.fault("flatten_leaves_its_old_close");
        self.orders
            .iter()
            .filter(|order| order.symbol == symbol || self.fault("flatten_cancels_every_symbol"))
            .filter(|order| !order.status.is_final())
            .filter(|order| order.own || (is_close(order) && closes) || (all && !is_close(order)))
            .filter_map(|order| order.id.clone().or_else(|| order.venue_ref.clone()))
            .collect()
    }

    /// When a running flatten next has to act without being told anything.
    fn next_limit(&self) -> Option<Instant> {
        let limit = |flatten: &Flatten| match flatten.close {
            Some(_) => flatten.arrived + self.config.limits.flatten,
            None => flatten.since + self.config.limits.cancel,
        };
        let waits = |flatten: &&Flatten| match flatten.close {
            Some(_) => !self.fault("unanswered_close_is_silent"),
            None => !self.fault("flatten_waits_for_every_cancel"),
        };
        self.running.iter().filter(waits).map(limit).min()
    }

    /// Take every running flatten as far as it can go now.
    fn advance(&mut self) {
        let now = Instant::now();
        for mut flatten in std::mem::take(&mut self.running) {
            if !self.step(&mut flatten, now) {
                self.running.push(flatten);
            }
        }
    }

    /// `true` when the flatten is answered.
    fn step(&mut self, flatten: &mut Flatten, now: Instant) -> bool {
        let Some(id) = &flatten.close else {
            let patient = now < flatten.since + self.config.limits.cancel
                || self.fault("flatten_waits_for_every_cancel");
            if patient && !flatten.cancels.is_empty() && !self.fault("flatten_does_not_wait") {
                return false;
            }
            // Not stated since the start, so unknown: nothing is closed.
            if !self.shown.contains_key(&flatten.symbol) {
                self.answer(flatten, false);
                return true;
            }
            let shown = self.shown(&flatten.symbol);
            let open = if self.fault("flatten_trusts_the_shown_position") {
                shown
            } else {
                self.net(&flatten.symbol)
            };
            if open.is_zero() {
                // Flat for sure only when the broker shows it too.
                let sure = shown.is_zero() || self.fault("inferred_flat_is_sure");
                self.answer(flatten, sure);
                return true;
            }
            flatten.close = Some(self.close(flatten, open));
            return false;
        };
        let status = self.known(Some(id)).map(|order| order.status);
        if status == Some(OrderStatus::Queued) {
            if now < flatten.arrived + self.config.limits.flatten
                || self.fault("unanswered_close_is_silent")
            {
                return false;
            }
            if let Some(order) = self.known(Some(id)).cloned() {
                let order = OrderReport {
                    status: OrderStatus::Unknown,
                    ..order
                };
                self.remember(order.clone());
                self.tell(&PluginToHostMsg::OrderReport(order));
            }
        }
        self.answer(flatten, status != Some(OrderStatus::Rejected));
        true
    }

    /// Send the closing order of a flatten and return its id.
    fn close(&mut self, flatten: &Flatten, open: Decimal) -> String {
        let id = format!("{FLATTEN_ID_PREFIX}{}", flatten.request);
        let order = OrderPlace {
            id: id.clone(),
            symbol: flatten.symbol.clone(),
            side: if open > Decimal::ZERO || self.fault("flatten_always_sells") {
                OrderSide::Sell
            } else {
                OrderSide::Buy
            },
            kind: OrderKind::Market,
            role: OrderRole::Close,
            quantity: open.abs(),
            price: None,
            stop_price: None,
            stop_limit: None,
        };
        let mut report = queued(&order);
        report.own = false;
        self.remember(report);
        self.forward(&HostToPluginMsg::OrderPlace(order));
        id
    }

    /// What a flatten says that did not know the position.
    fn nothing_closed(&self, flatten: &Flatten) -> String {
        let cancelled = |name: &String| {
            self.find(name)
                .is_some_and(|order| order.status == OrderStatus::Cancelled)
        };
        let mut text = "The position is not known, so nothing was closed.".to_string();
        if flatten.stops.iter().any(cancelled) {
            text.push_str(" A stop was cancelled too.");
        }
        text
    }

    fn answer(&mut self, flatten: &Flatten, sent: bool) {
        let unknown = !sent && !self.shown.contains_key(&flatten.symbol);
        let text = unknown.then(|| self.nothing_closed(flatten));
        let left = |order: &&OrderReport| {
            order.symbol == flatten.symbol
                && !order.status.is_final()
                && !self.fault("flatten_result_hides_orders")
        };
        let answer = PluginToHostMsg::FlattenResult {
            request: flatten.request,
            sent,
            orders: self.orders.iter().filter(left).cloned().collect(),
            text,
        };
        self.tell(&answer);
        self.answered.insert(flatten.request, Some(answer));
    }

    /// Answer a line that is no message, when it says what it was about.
    fn on_refused_line(&mut self, line: &str) {
        eprintln!("fake-exec-plugin: refused {line}");
        if self.fault("refused_line_is_silent") {
            return;
        }
        let line: Value = serde_json::from_str(line).unwrap_or_default();
        let text = Some("The line could not be read.".to_string());
        if let Some(request) = line["request"].as_u64() {
            let message = if line["type"] == "flatten" {
                PluginToHostMsg::FlattenResult {
                    request,
                    sent: false,
                    orders: Vec::new(),
                    text,
                }
            } else {
                PluginToHostMsg::RequestResult {
                    request,
                    ok: false,
                    text,
                }
            };
            self.tell(&message);
            return;
        }
        for id in ["id", "stop_id", "target_id"] {
            let Some(id) = line[id].as_str() else {
                continue;
            };
            let report = self.known(Some(id)).cloned().unwrap_or(OrderReport {
                id: Some(id.to_string()),
                own: true,
                venue_ref: None,
                symbol: line["symbol"].as_str().unwrap_or("unread").to_string(),
                side: serde_json::from_value(line["side"].clone()).unwrap_or(OrderSide::Buy),
                kind: serde_json::from_value(line["kind"].clone()).unwrap_or(OrderKind::Limit),
                role: None,
                status: OrderStatus::Rejected,
                quantity: Decimal::ZERO,
                filled: Decimal::ZERO,
                avg_price: None,
                price: None,
                stop_price: None,
                triggered: None,
                text: text.clone(),
            });
            self.remember(report.clone());
            self.tell(&PluginToHostMsg::OrderReport(report));
        }
    }

    /// Forward a message that carries a `request`, or answer why not.
    fn request(&mut self, request: u64, message: &HostToPluginMsg, refusal: Option<String>) {
        let offline = (!self.linked).then(|| "There is no link to the broker.".to_string());
        let text = refusal.or(offline);
        if text.is_none() {
            self.forward(message);
            return;
        }
        self.tell(&PluginToHostMsg::RequestResult {
            request,
            ok: false,
            text,
        });
    }

    fn tell_snapshot(&mut self, request: u64, position: PositionReport, complete: bool) {
        let finals = |order: &OrderReport| {
            (order.own && !self.fault("snapshot_omits_final_orders"))
                || (is_close(order) && !self.fault("snapshot_omits_flatten_orders"))
        };
        let orders = self
            .orders
            .iter()
            .filter(|order| order.symbol == position.symbol)
            .filter(|order| !order.status.is_final() || finals(order))
            .cloned()
            .collect();
        self.tell(&PluginToHostMsg::ExecSnapshot {
            request,
            symbol: position.symbol.clone(),
            orders,
            position,
            complete,
        });
    }

    fn on_broker(&mut self, mut message: PluginToHostMsg) {
        match &mut message {
            PluginToHostMsg::OrderReport(report) => {
                let of_the_core = report.id.is_some() && !is_close(report);
                report.own = of_the_core || self.fault("foreign_is_own");
                self.remember(report.clone());
                if is_close(report) && self.fault("flatten_order_is_unmarked") {
                    (report.id, report.role) = (None, None);
                }
            }
            PluginToHostMsg::PositionReport(position) => self.correct(position),
            PluginToHostMsg::RequestResult { request, .. } if *request >= OWN_REQUESTS => {
                for flatten in &mut self.running {
                    flatten.cancels.remove(request);
                }
                return;
            }
            PluginToHostMsg::ExecStatus { entries, .. } => {
                self.blocked = *entries == EntryGate::Blocked;
            }
            // Everything sent before it has arrived, so `orders` is current.
            PluginToHostMsg::ExecSnapshot {
                request, position, ..
            } => {
                self.correct(position);
                self.tell_snapshot(*request, position.clone(), true);
                return;
            }
            _ => {}
        }
        self.tell(&message);
        if !self.unanswered()
            && let Some(order) = self.queue.pop_front()
        {
            self.forward(&HostToPluginMsg::OrderPlace(order));
        }
        while !self.unanswered() {
            let Some(next) = self.waiting.pop_front() else {
                break;
            };
            let rest = std::mem::take(&mut self.waiting);
            self.on_core(next);
            self.waiting.extend(rest);
        }
    }

    fn on_broker_closed(&mut self) {
        self.linked = false;
        let _ = self.broker.shutdown(Shutdown::Both);
        self.tell(&PluginToHostMsg::ExecLink {
            up: false,
            sentence: Some("The broker closed the connection.".to_string()),
        });
        self.drop_queued(|_| true);
        let status = if self.fault("drop_is_a_rejection") {
            OrderStatus::Rejected
        } else {
            OrderStatus::Unknown
        };
        let mut lost = Vec::new();
        for order in &mut self.orders {
            if order.status == OrderStatus::Queued {
                order.status = status;
                lost.push(order.clone());
            }
        }
        for order in lost {
            self.tell(&PluginToHostMsg::OrderReport(order));
        }
        for flatten in std::mem::take(&mut self.running) {
            self.answer(&flatten, flatten.close.is_some());
        }
    }

    /// The core is gone: nothing more goes to the broker.
    fn leave(&mut self) {
        if self.fault("leaves_by_cancelling") {
            let ids: Vec<String> = self
                .orders
                .iter()
                .filter(|order| !order.status.is_final())
                .filter_map(|order| order.id.clone())
                .collect();
            for id in ids {
                self.forward(&HostToPluginMsg::OrderCancel { request: 0, id });
            }
            // An exit with unread answers could drop what was just sent.
            thread::sleep(Duration::from_millis(200));
        }
        if self.fault("stays_after_the_core") {
            thread::sleep(LONGEST_HANG);
        }
    }
}

/// Whether this is the closing order of a flatten.
fn is_close(order: &OrderReport) -> bool {
    let id = order.id.as_deref();
    id.is_some_and(|id| id.starts_with(FLATTEN_ID_PREFIX))
}

/// Whether this may protect a position. A foreign order names no role.
fn is_stop(order: &OrderReport) -> bool {
    order.role == Some(OrderRole::Stop) || (order.role.is_none() && order.kind == OrderKind::Stop)
}

/// The two halves of a pair, as sets of their own.
fn unlinked(set: &ProtectPlace) -> [ProtectPlace; 2] {
    let stop = ProtectPlace {
        target_id: None,
        target_price: None,
        ..set.clone()
    };
    let target = ProtectPlace {
        stop_id: None,
        stop_price: None,
        stop_limit: None,
        ..set.clone()
    };
    [stop, target]
}
