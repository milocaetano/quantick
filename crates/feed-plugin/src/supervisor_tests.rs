use std::time::Duration;

use tokio::io::AsyncWriteExt as _;
use tokio::net::{TcpListener, TcpStream};
use tokio::time::timeout;

use super::SessionTransport;
use crate::PluginToHostMsg;

#[tokio::test]
async fn a_frame_cut_by_a_cancelled_read_arrives_whole_on_the_next() {
    let listener = TcpListener::bind(("127.0.0.1", 0))
        .await
        .expect("bind loopback");
    let port = listener.local_addr().expect("local addr").port();
    let mut plugin = TcpStream::connect(("127.0.0.1", port))
        .await
        .expect("connect");
    let (stream, _) = listener.accept().await.expect("accept");
    let mut host = SessionTransport::from_stream(stream);

    let frame = b"{\"type\":\"pong\",\"seq\":7}\n";
    let (head, tail) = frame.split_at(10);
    plugin.write_all(head).await.expect("write head");
    plugin.flush().await.expect("flush head");
    // The hub's `select!` drops the read when another branch fires first.
    assert!(
        timeout(Duration::from_millis(100), host.recv())
            .await
            .is_err(),
        "half a frame is not a message"
    );

    plugin.write_all(tail).await.expect("write tail");
    plugin
        .write_all(b"{\"type\":\"pong\",\"seq\":8}\n")
        .await
        .expect("write next");
    plugin.flush().await.expect("flush tail");
    for seq in [7, 8] {
        let msg = timeout(Duration::from_secs(2), host.recv())
            .await
            .expect("frame arrives")
            .expect("frame parses");
        assert_eq!(msg, Some(PluginToHostMsg::Pong { seq }), "frame {seq}");
    }
}

#[test]
fn an_installed_plugin_gets_a_data_folder_outside_its_own() {
    let shelf = std::path::Path::new("shelf");
    let installed = shelf.join("plugins").join("some-folder");
    let elsewhere = shelf.join("staging").join("example");
    let found = super::data_folder_path("example", &installed, None);
    assert_eq!(found, Some(shelf.join("plugin-data").join("example")));
    assert_eq!(
        super::data_folder_path("example", &elsewhere, Some(shelf)),
        None
    );
    let shipped = std::path::Path::new("app").join("plugins").join("example");
    let found = super::data_folder_path("example", &shipped, Some(shelf));
    assert_eq!(found, Some(shelf.join("plugin-data").join("example")));
}
