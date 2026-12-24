//! A reference execution plugin: it keeps every rule of the execution section
//! and trades with a [`FakeBroker`], so nothing it does leaves this machine.
//!
//! Launched as the protocol says. The optional `--config` file is one JSON
//! object; an unknown key is refused. All keys are optional:
//!
//! - `answer`: `"fill"`, `"hold"` (default) or `"reject"`; `entries`: `"allowed"`
//!   or `"blocked"`. They set up the broker this process starts for itself.
//! - `broker`: the port of a [`FakeBroker`] the caller owns, used instead.
//! - `stops`, `linked_exits`, `flatten_cancels`, `execution_version`: the `hello`.
//! - `one_at_a_time`: queue an order while the broker has not answered the last.
//! - `crash_after`, `hang_after`: a count of messages from the core.
//! - `fault`: break one rule on purpose, by the names `tests/conformance.rs` lists.

use std::collections::{BTreeMap, VecDeque};
use std::error::Error;
use std::fs;
use std::io::{BufRead as _, BufReader, Write as _};
use std::net::{Ipv4Addr, TcpStream};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::mpsc::{self, Sender};
use std::thread;
use std::time::Duration;

use quantick_plugin_conformance::fake_broker::{queued, queued_set};
use quantick_plugin_conformance::{Answer, BrokerSetup, FakeBroker};
use quantick_plugin_protocol::{
    Decimal, EntryGate, FlattenCancels, HostToPluginMsg, OrderKind, OrderPlace, OrderReport,
    OrderRole, OrderStatus, PLUGIN_EXECUTION_VERSION_V1, PLUGIN_PROTOCOL_VERSION_V1,
    PluginCapabilitiesWire, PluginDataMode, PluginExecution, PluginToHostMsg, PositionReport,
    ProtectPlace, StopStyle,
};
use serde_json::Value;

type AnyError = Box<dyn Error>;

/// A process nobody ends still ends by itself.
const LONGEST_HANG: Duration = Duration::from_secs(60);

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
    let config_file = options.get("--config").map(PathBuf::from);
    let config = Config::read(config_file.as_ref())?;

    let mut own_broker = None;
    let broker_port = match config.broker {
        Some(port) => port,
        None => own_broker.insert(FakeBroker::start(config.setup)?).port(),
    };
    let broker = TcpStream::connect((Ipv4Addr::LOCALHOST, broker_port))?;
    let mut from_broker = BufReader::new(broker.try_clone()?);
    let greeting = read_greeting(&mut from_broker)?;

    let core = TcpStream::connect((host.as_str(), port))?;
    let from_core = BufReader::new(core.try_clone()?);
    let mut plugin = Plugin::new(config, core, broker, config_file);
    plugin.greet(secret, greeting);

    let (sender, events) = mpsc::channel();
    let broker_sender = sender.clone();
    thread::spawn(move || {
        let parse = |line: &str| serde_json::from_str(line).ok().map(Event::Broker);
        read_events(from_broker, &broker_sender, parse, Event::BrokerClosed);
    });
    thread::spawn(move || {
        let parse = |line: &str| serde_json::from_str(line).ok().map(Event::Core);
        read_events(from_core, &sender, parse, Event::CoreClosed);
    });

    let mut heard = 0;
    for event in events {
        match event {
            Event::Broker(message) => plugin.on_broker(message),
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
    }
    Ok(ExitCode::FAILURE)
}

enum Event {
    Core(HostToPluginMsg),
    CoreClosed,
    Broker(PluginToHostMsg),
    BrokerClosed,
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
    setup: BrokerSetup,
    execution: PluginExecution,
    one_at_a_time: bool,
    crash_after: Option<u64>,
    hang_after: Option<u64>,
    fault: String,
}

impl Config {
    fn read(file: Option<&PathBuf>) -> Result<Self, AnyError> {
        let mut config = Self {
            broker: None,
            setup: BrokerSetup::default(),
            execution: PluginExecution {
                version: PLUGIN_EXECUTION_VERSION_V1,
                venue: "Fake Broker".to_string(),
                stops: StopStyle::Limit,
                linked_exits: true,
                flatten_cancels: FlattenCancels::Own,
            },
            one_at_a_time: false,
            crash_after: None,
            hang_after: None,
            fault: String::new(),
        };
        let Some(file) = file else {
            return Ok(config);
        };
        let Value::Object(keys) = serde_json::from_str::<Value>(&fs::read_to_string(file)?)? else {
            return Err("the configuration is not a JSON object".into());
        };
        for (key, value) in keys {
            match key.as_str() {
                "broker" => config.broker = Some(serde_json::from_value(value)?),
                "answer" => {
                    config.setup.answer = match value.as_str() {
                        Some("fill") => Answer::Fill,
                        Some("hold") => Answer::Hold,
                        Some("reject") => Answer::Reject,
                        _ => return Err(format!("unknown answer {value}").into()),
                    }
                }
                "entries" => config.setup.entries = serde_json::from_value(value)?,
                "stops" => config.execution.stops = serde_json::from_value(value)?,
                "linked_exits" => config.execution.linked_exits = serde_json::from_value(value)?,
                "flatten_cancels" => {
                    config.execution.flatten_cancels = serde_json::from_value(value)?;
                    config.setup.flatten_cancels = config.execution.flatten_cancels;
                }
                "execution_version" => config.execution.version = serde_json::from_value(value)?,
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

/// The policy between the core and the broker. It never waits: each event is
/// handled at once, which is why no exit can stand behind an entry.
struct Plugin {
    config: Config,
    core: TcpStream,
    broker: TcpStream,
    /// The last state of every order seen, the refused ones included.
    orders: Vec<OrderReport>,
    /// How many of `orders` came from the broker at the start.
    restored: usize,
    net: BTreeMap<String, Decimal>,
    linked: bool,
    blocked: bool,
    /// The flattens of this session, with the result each was given.
    flattens: BTreeMap<u64, Option<PluginToHostMsg>>,
    /// Orders not sent yet, under `one_at_a_time`.
    queue: VecDeque<OrderPlace>,
    /// Used by the fault that waits for answers only.
    waiting: VecDeque<HostToPluginMsg>,
    /// Used by the fault that keeps request numbers across sessions only.
    request_file: Option<PathBuf>,
}

impl Plugin {
    fn new(
        config: Config,
        core: TcpStream,
        broker: TcpStream,
        config_file: Option<PathBuf>,
    ) -> Self {
        let request_file = config_file
            .filter(|_| config.fault == "requests_outlive_the_session")
            .map(|file| file.with_extension("requests"));
        let flattened = request_file
            .as_ref()
            .and_then(|file| fs::read_to_string(file).ok()?.parse::<u64>().ok());
        Self {
            config,
            core,
            broker,
            orders: Vec::new(),
            restored: 0,
            net: BTreeMap::new(),
            linked: true,
            blocked: false,
            flattens: flattened
                .map(|request| (request, None))
                .into_iter()
                .collect(),
            queue: VecDeque::new(),
            waiting: VecDeque::new(),
            request_file,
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
        self.restored = self.orders.len();
    }

    /// A core that is gone is noticed by the reader, not here.
    fn tell(&mut self, message: &PluginToHostMsg) {
        if let PluginToHostMsg::RequestResult { request, .. } = message
            && let Some(result) = self.flattens.get_mut(request)
        {
            *result = Some(message.clone());
        }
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
            HostToPluginMsg::Flatten {
                request,
                ref symbol,
            } => {
                let seen = self.flattens.get(&request).cloned();
                if let Some(result) = seen.filter(|_| !self.fault("flatten_runs_again")) {
                    if let Some(result) = result
                        && !self.fault("repeated_flatten_is_silent")
                    {
                        self.tell(&result);
                    }
                    return;
                }
                self.flattens.insert(request, None);
                if !self.fault("flatten_keeps_queue") {
                    self.drop_queued(|order| order.symbol == *symbol);
                }
                if let Some(file) = &self.request_file {
                    let _ = fs::write(file, request.to_string());
                }
                self.request(request, &message, shut);
            }
            HostToPluginMsg::ExecSnapshotRequest { request, symbol } => {
                if self.linked {
                    self.forward(&HostToPluginMsg::ExecSnapshotRequest { request, symbol });
                } else {
                    let net = self.net.get(&symbol).copied().unwrap_or_default();
                    let position = PositionReport {
                        symbol,
                        net,
                        avg_price: None,
                        inferred: true,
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
        match message {
            HostToPluginMsg::OrderPlace(order) if busy => {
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
                || (self.fault("second_set_passes_unanswered")
                    && order.status == OrderStatus::Queued);
            protects(order)
                && !order.status.is_final()
                && !passed
                && reports.iter().any(|new| new.symbol == order.symbol)
        };
        let entry = |order: &OrderReport| order.role == Some(OrderRole::Entry);
        let reason = if reports.iter().any(protects) && self.orders.iter().any(earlier) {
            "The earlier protective set is not final."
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
        let finals = !self.fault("snapshot_omits_final_orders");
        let orders = self
            .orders
            .iter()
            .filter(|order| order.symbol == position.symbol)
            .filter(|order| !order.status.is_final() || (order.own && finals))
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
                report.own = report.id.is_some() || self.fault("foreign_is_own");
                if !report.own && self.fault("flatten_order_is_unmarked") {
                    report.role = None;
                }
                self.remember(report.clone());
            }
            PluginToHostMsg::PositionReport(position) => {
                self.net.insert(position.symbol.clone(), position.net);
            }
            PluginToHostMsg::ExecStatus { entries, .. } => {
                self.blocked = *entries == EntryGate::Blocked;
            }
            // Everything sent before it has arrived, so `orders` is current.
            PluginToHostMsg::ExecSnapshot {
                request, position, ..
            } => {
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
        self.tell(&PluginToHostMsg::ExecLink {
            up: false,
            sentence: Some("The broker closed the connection.".to_string()),
        });
        self.drop_queued(|_| true);
        let status = if self.fault("drop_is_a_rejection") {
            OrderStatus::Rejected
        } else if self.fault("drop_is_a_guess") {
            OrderStatus::Working
        } else {
            OrderStatus::Unknown
        };
        let mut lost = Vec::new();
        for order in &mut self.orders {
            if order.own && order.status == OrderStatus::Queued {
                order.status = status;
                lost.push(order.clone());
            }
        }
        for order in lost {
            self.tell(&PluginToHostMsg::OrderReport(order));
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
