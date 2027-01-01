//! The retry rules, with the real listener and a fake bridge script that
//! counts its starts. Needs `python`.

use std::path::PathBuf;
use std::time::Duration;

use quantick_feed_mt5::ServerConfig;
use quantick_plugin_protocol::PluginToHostMsg;
use tokio::sync::{mpsc, watch};
use tokio::time::{sleep, timeout};

use super::{Link, supervise};
use crate::Settings;

/// Says why it stops and stops; or says hello, stays `STAYS` and stops.
const FAKE: &str = r#"
import json, os, socket, sys, time
folder = os.path.dirname(__file__)
with open(os.path.join(folder, "starts"), "a") as starts:
    starts.write("x")
port = int(sys.argv[sys.argv.index("--port") + 1])
if STAYS is None:
    print(json.dumps({"event_code": "BRIDGE_SYMBOL_NOT_FOUND", "symbol": "WIN$N"}), file=sys.stderr)
else:
    feed = socket.create_connection(("127.0.0.1", port))
    feed.sendall(b'{"type":"hello","schema":1,"bridge":"fake","bridge_version":"0","symbol":"WIN$N","broker_symbol":"WINQ26","digits":0,"server_utc_offset_s":0}\n')
    time.sleep(STAYS)
"#;

struct Run {
    folder: PathBuf,
    notices: mpsc::Receiver<PluginToHostMsg>,
}

impl Run {
    fn start(name: &str, stays: &str, stable: Duration) -> Self {
        let folder = std::env::temp_dir().join(format!("qmt5-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("folder");
        let fake = format!("STAYS = {stays}\n{FAKE}");
        std::fs::write(folder.join("quantick_plugin_bridge.py"), fake).expect("fake");
        let settings = Settings {
            bridge_dir: folder.clone(),
            grace: Duration::from_millis(20),
            retry: Duration::from_millis(500),
            stable,
            ..Settings::default()
        };
        let (link, linked) = watch::channel(Link::default());
        let (heard, mut listened) = mpsc::channel(8);
        tokio::spawn(async move { while listened.recv().await.is_some() {} });
        let mut config = ServerConfig::new("WIN$N");
        config.listen_addr = "127.0.0.1:0".to_owned();
        tokio::spawn(crate::listen(config, "WIN$N".to_owned(), 1, heard, link));
        let (out, notices) = mpsc::channel(64);
        tokio::spawn(supervise("WIN$N".to_owned(), settings, linked, out));
        Self { folder, notices }
    }

    fn starts(&self) -> usize {
        std::fs::read(self.folder.join("starts")).map_or(0, |bytes| bytes.len())
    }

    async fn started(&self, times: usize) {
        timeout(Duration::from_secs(30), async {
            while self.starts() < times {
                sleep(Duration::from_millis(10)).await;
            }
        })
        .await
        .expect("started again");
    }

    /// The notice that says it now tries once a minute.
    async fn gave_up(&mut self) -> PluginToHostMsg {
        timeout(Duration::from_secs(30), async {
            loop {
                let notice = self.notices.recv().await.expect("supervising");
                if matches!(&notice, PluginToHostMsg::Notice { next_step: Some(step), .. }
                    if step.contains("once a minute"))
                {
                    return notice;
                }
            }
        })
        .await
        .expect("a give-up notice")
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

#[tokio::test]
async fn a_bridge_that_exits_at_once_is_said_once_with_its_reason_and_still_tried() {
    let mut run = Run::start("exits", "None", Duration::from_secs(60));
    let notice = run.gave_up().await;
    assert_eq!(run.starts(), 5);
    assert!(
        matches!(&notice, PluginToHostMsg::Notice { headline: Some(headline), unlisted: Some(unlisted), .. }
            if headline == "MetaTrader does not list WIN$N" && unlisted == "WIN$N"),
        "{notice:?}"
    );
    run.started(7).await;
    assert!(run.notices.try_recv().is_err(), "said again");
}

#[tokio::test]
async fn a_bridge_that_says_hello_and_dies_is_not_restarted_fast_for_ever() {
    let mut run = Run::start("hello", "0", Duration::from_secs(60));
    run.gave_up().await;
    assert_eq!(run.starts(), 5);
}

#[tokio::test]
async fn a_bridge_that_stayed_connected_starts_the_count_again() {
    let mut run = Run::start("stays", "0.3", Duration::from_millis(100));
    run.started(8).await;
    while let Ok(notice) = run.notices.try_recv() {
        assert!(
            !format!("{notice:?}").contains("once a minute"),
            "{notice:?}"
        );
    }
}
