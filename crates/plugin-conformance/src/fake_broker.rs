//! A [`Book`] behind a loopback socket, for `fake-exec-plugin` to trade with.
//!
//! It outlives the plugin, as a real broker does, so a plugin restart finds its
//! orders again. It speaks the protocol's own messages, one connection at a time.

use std::io::{self, BufRead as _, BufReader, Write as _};
use std::net::{Ipv4Addr, Shutdown, TcpListener, TcpStream};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use quantick_plugin_protocol::{Decimal, OrderReport};

use crate::driver::Market;
use crate::scenarios::{AccountChange, Broker, BrokerRequest, Hold};

pub mod book;

pub use book::Book;

/// The broker, serving until dropped. The drop waits for the plugin to close its end,
/// so drop the [`Session`](crate::Session) first.
#[derive(Debug)]
pub struct FakeBroker {
    port: u16,
    desk: Arc<Mutex<Desk>>,
    server: Option<JoinHandle<()>>,
}

#[derive(Debug)]
struct Desk {
    book: Book,
    peer: Option<TcpStream>,
    /// The link is down: every connection is dropped.
    offline: bool,
    closed: bool,
}

impl Desk {
    /// End the connection. Its reader ends when the peer closes too: on Windows a
    /// read that already waits is not woken from this side.
    fn hang_up(&mut self) {
        if let Some(peer) = self.peer.take() {
            let _ = peer.shutdown(Shutdown::Write);
        }
    }
}

/// Act on the desk, then send what the book said. A peer that is gone is noticed
/// by the reader, not here.
fn with<T>(desk: &Mutex<Desk>, act: impl FnOnce(&mut Desk) -> T) -> T {
    let mut desk = desk.lock().unwrap_or_else(PoisonError::into_inner);
    let done = act(&mut desk);
    for message in desk.book.drain() {
        if let (Some(peer), Ok(line)) = (&mut desk.peer, serde_json::to_string(&message)) {
            let _ = peer.write_all(format!("{line}\n").as_bytes());
        }
    }
    done
}

impl FakeBroker {
    /// Listen on an ephemeral loopback port.
    ///
    /// # Errors
    ///
    /// Returns an error when the port cannot be bound.
    pub fn start() -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let port = listener.local_addr()?.port();
        let desk = Arc::new(Mutex::new(Desk {
            book: Book::default(),
            peer: None,
            offline: false,
            closed: false,
        }));
        let served = Arc::clone(&desk);
        let server = thread::spawn(move || serve(&listener, &served));
        Ok(Self {
            port,
            desk,
            server: Some(server),
        })
    }

    #[must_use]
    pub fn port(&self) -> u16 {
        self.port
    }

    /// Every order the broker knows, with the prices it holds for each.
    #[must_use]
    pub fn orders(&self) -> Vec<OrderReport> {
        self.book(|book| book.orders().to_vec())
    }

    /// See [`Book::say_tick`].
    pub fn say_tick(&self, symbol: &str, tick: Decimal) {
        self.book(|book| book.say_tick(symbol, tick));
    }

    fn book<T>(&self, act: impl FnOnce(&mut Book) -> T) -> T {
        with(&self.desk, |desk| act(&mut desk.book))
    }
}

impl Drop for FakeBroker {
    fn drop(&mut self) {
        with(&self.desk, |desk| {
            desk.closed = true;
            desk.hang_up();
        });
        // Wakes a server that waits for a connection.
        let _ = TcpStream::connect((Ipv4Addr::LOCALHOST, self.port));
        if let Some(server) = self.server.take() {
            let _ = server.join();
        }
    }
}

impl Broker for FakeBroker {
    fn market(&self) -> Market {
        Book::market()
    }

    fn requests_received(&mut self) -> Vec<BrokerRequest> {
        self.book(|book| book.requests().to_vec())
    }

    fn fill(&mut self, id: &str, quantity: Decimal, price: Decimal) {
        self.book(|book| book.fill(id, quantity, price));
    }

    fn trigger(&mut self, id: &str) {
        self.book(|book| book.trigger(id));
    }

    fn hold(&mut self, what: Hold, held: bool) {
        self.book(|book| book.hold(what, held));
    }

    fn block_entries(&mut self) {
        self.book(Book::block_entries);
    }

    fn place_foreign(&mut self) {
        self.book(Book::place_foreign);
    }

    fn link(&mut self, up: bool) {
        with(&self.desk, |desk| {
            desk.offline = !up;
            if !up {
                desk.hang_up();
            }
        });
    }

    fn change_account(&mut self, what: AccountChange) {
        self.book(|book| book.change_account(what));
    }
}

fn serve(listener: &TcpListener, desk: &Mutex<Desk>) {
    for stream in listener.incoming() {
        let accepted = stream.and_then(|stream| {
            stream.set_nodelay(true)?;
            stream.set_write_timeout(Some(Duration::from_secs(5)))?;
            Ok((stream.try_clone()?, stream))
        });
        let (closed, reader) = with(desk, |desk| match accepted {
            Ok((reader, peer)) if !desk.closed && !desk.offline => {
                desk.peer = Some(peer);
                desk.book.greet();
                (false, Some(reader))
            }
            _ => (desk.closed, None),
        });
        if closed {
            return;
        }
        let Some(reader) = reader else { continue };
        for line in BufReader::new(reader).lines().map_while(Result::ok) {
            let Ok(message) = serde_json::from_str(&line) else {
                break;
            };
            with(desk, |desk| {
                if !desk.offline {
                    desk.book.take(message);
                }
            });
        }
        with(desk, |desk| desk.peer = None);
    }
}
