//! The smallest [`Driver`]: it sends what it is told, and decides nothing.

use quantick_plugin_protocol::{HostToPluginMsg, OrderKind, OrderPlace, OrderRole, OrderSide};

use crate::driver::{Driver, ENTRY_SIZE};
use crate::scenarios::Market;
use crate::session::{Failure, Goodbye, PluginCommand, Session, now_ms};

/// Also the only driver that sends what a correct core never does, through
/// [`Session::send`].
#[derive(Debug)]
pub struct FakeCore {
    session: Session,
    market: Market,
    /// The symbol this session watches.
    watched: Option<String>,
    entries: u64,
    last_request: u64,
}

impl FakeCore {
    /// Launch the plugin and accept its execution session.
    ///
    /// # Errors
    ///
    /// Returns what [`Session::launch`] returns.
    pub fn launch(plugin: &PluginCommand, market: Market) -> Result<Self, Failure> {
        Ok(Self {
            session: Session::launch(plugin)?,
            market,
            watched: None,
            entries: 0,
            last_request: now_ms(),
        })
    }

    /// The next `request` number, above every number of an earlier session.
    pub fn request(&mut self) -> u64 {
        self.last_request += 1;
        self.last_request
    }

    fn send_flatten(&mut self) -> Result<u64, Failure> {
        let request = self.request();
        let symbol = self.market.symbol.clone();
        self.session
            .send(&HostToPluginMsg::Flatten { request, symbol })?;
        Ok(request)
    }
}

impl Driver for FakeCore {
    fn session(&self) -> &Session {
        &self.session
    }

    fn session_mut(&mut self) -> &mut Session {
        &mut self.session
    }

    fn watch(&mut self, symbol: &str) -> Result<u64, Failure> {
        self.market.symbol = symbol.to_string();
        if self.watched.as_deref() != Some(symbol) {
            self.watched = Some(symbol.to_string());
            let symbol = symbol.to_string();
            self.session.send(&HostToPluginMsg::ExecWatch { symbol })?;
        }
        let request = self.request();
        let symbol = symbol.to_string();
        self.session
            .send(&HostToPluginMsg::ExecSnapshotRequest { request, symbol })?;
        Ok(request)
    }

    fn enter(&mut self, side: OrderSide, ticks: i64) -> Result<String, Failure> {
        self.entries += 1;
        let id = format!("e{}", self.entries);
        let entry = limit_order(&self.market, &id, OrderRole::Entry, side, ticks);
        self.session.send(&entry)?;
        Ok(id)
    }

    fn cancel(&mut self, id: &str) -> Result<u64, Failure> {
        let request = self.request();
        let id = id.to_string();
        self.session
            .send(&HostToPluginMsg::OrderCancel { request, id })?;
        Ok(request)
    }

    fn flatten(&mut self) -> Result<u64, Failure> {
        self.send_flatten()
    }

    fn halt(&mut self) -> Result<u64, Failure> {
        self.send_flatten()
    }

    fn pump(&mut self, _now_ms: u64) -> Result<(), Failure> {
        Ok(())
    }

    fn end(&mut self, goodbye: Goodbye) -> Result<(), Failure> {
        self.session.leave(goodbye)
    }

    fn restart(&mut self) -> Result<(), Failure> {
        self.watched = None;
        self.session.restart()
    }
}

/// A limit order for [`ENTRY_SIZE`], `ticks` from the last price.
pub(crate) fn limit_order(
    market: &Market,
    id: &str,
    role: OrderRole,
    side: OrderSide,
    ticks: i64,
) -> HostToPluginMsg {
    HostToPluginMsg::OrderPlace(OrderPlace {
        id: id.to_string(),
        symbol: market.symbol.clone(),
        side,
        kind: OrderKind::Limit,
        role,
        quantity: ENTRY_SIZE,
        price: Some(market.price(ticks)),
        stop_price: None,
        stop_limit: None,
    })
}
