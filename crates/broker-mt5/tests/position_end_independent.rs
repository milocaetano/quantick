//! An independent try at making a position end larger, reversed or left open
//! without the trader being told, over a terminal and an exchange that fail
//! as the real ones do.

#[path = "independent/desk.rs"]
mod desk;
#[path = "independent/doubt.rs"]
mod doubt;
#[path = "independent/exchange.rs"]
mod exchange;
#[path = "independent/exits.rs"]
mod exits;
#[path = "independent/garbled.rs"]
mod garbled;
#[path = "independent/half_read.rs"]
mod half_read;
#[path = "independent/halts.rs"]
mod halts;
#[path = "independent/random.rs"]
mod random;
#[path = "independent/unread.rs"]
mod unread;
#[path = "independent/waiting_exit.rs"]
mod waiting_exit;
