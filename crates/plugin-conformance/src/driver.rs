//! What decides what the plugin is sent, in the scenarios a correct core can produce.

use quantick_plugin_protocol::{Decimal, OrderSide};

use crate::session::{Failure, Goodbye, Session};

/// The quantity of every entry.
pub const ENTRY_SIZE: Decimal = Decimal::TWO;

/// Two tradable symbols and prices near their market. An order a few ticks away
/// from `last` must rest until [`Broker::fill`](crate::Broker::fill).
#[derive(Debug, Clone)]
pub struct Market {
    pub symbol: String,
    pub other: String,
    pub last: Decimal,
    pub tick: Decimal,
}

impl Market {
    /// The price `ticks` from the last one.
    #[must_use]
    pub fn price(&self, ticks: i64) -> Decimal {
        self.last + self.tick * Decimal::from(ticks)
    }
}

/// A core, or what stands in for one: [`FakeCore`](crate::FakeCore) here, the
/// application's own venue in its tests. It is built with the
/// [`Market`] of the fake broker, chooses every id and request number,
/// and returns them; a scenario never invents one.
///
/// The scenario reads the plugin's messages into [`Session::messages`]; a driver
/// that acts on them takes the new ones from there in [`Driver::pump`], and only
/// there: until the next one, each call names the account that the last one read. The
/// scenarios change the account between the two.
///
/// # Errors
///
/// Every method returns an error when the plugin is gone or the driver cannot do
/// what it is asked.
pub trait Driver {
    fn session(&self) -> &Session;
    fn session_mut(&mut self) -> &mut Session;
    /// Watch `symbol`, unless it is watched already, and trade it from here on. Every
    /// call asks for a new snapshot of it, and returns that request's number.
    fn watch(&mut self, symbol: &str) -> Result<u64, Failure>;
    /// Send a limit entry `ticks` from the market's last price, and return its id.
    fn enter(&mut self, side: OrderSide, ticks: i64) -> Result<String, Failure>;
    /// Cancel an order and return the request number.
    fn cancel(&mut self, id: &str) -> Result<u64, Failure>;
    /// Flatten the watched symbol and return the request number. The scenarios call it
    /// only when no exit of that symbol is running, so it goes at once.
    fn flatten(&mut self) -> Result<u64, Failure>;
    /// The same with an earlier flatten still running: each call sends a new one at once.
    fn halt(&mut self) -> Result<u64, Failure>;
    /// Called while a scenario waits, and before each call above.
    fn pump(&mut self, now_ms: u64) -> Result<(), Failure>;
    fn end(&mut self, goodbye: Goodbye) -> Result<(), Failure>;
    /// End the session by end of file and start a new process and a new [`Session`].
    fn restart(&mut self) -> Result<(), Failure>;
}
