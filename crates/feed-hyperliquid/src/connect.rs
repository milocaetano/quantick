//! One websocket connection attempt, bounded: a server that takes the TCP
//! connection and never answers the upgrade fails it like any other error.

use quantick_sources::reconnect::CONNECT_TIMEOUT;
use tokio::net::TcpStream;
use tokio_tungstenite::{MaybeTlsStream, WebSocketStream};

pub(crate) async fn connect(
    url: &str,
) -> Result<WebSocketStream<MaybeTlsStream<TcpStream>>, String> {
    match tokio::time::timeout(CONNECT_TIMEOUT, tokio_tungstenite::connect_async(url)).await {
        Ok(Ok((socket, _response))) => Ok(socket),
        Ok(Err(error)) => Err(error.to_string()),
        Err(_) => Err(format!(
            "no connection after {} s",
            CONNECT_TIMEOUT.as_secs()
        )),
    }
}
