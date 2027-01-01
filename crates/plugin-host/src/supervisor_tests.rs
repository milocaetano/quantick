use std::fs;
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

/// Keeps what is logged.
#[derive(Clone, Default)]
struct Log(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);

impl std::io::Write for Log {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[tokio::test]
async fn a_secret_reaches_the_environment_and_never_the_arguments_or_the_log() {
    use quantick_sources::plugin::{ChildSettings, Secret};

    const CANARY: &str = "canary-9f3a-secret";
    const INHERITED: &str = "canary-inherited";
    let settings = ChildSettings {
        env: vec![("SOME_USER".to_owned(), "trader".to_owned())],
        secrets: vec![("SOME_PASSWORD".to_owned(), Secret::new(CANARY.into()))],
        inherited: vec![Secret::new(INHERITED.into()), Secret::new("ab".into())],
    };
    let mut command = std::process::Command::new("program");
    let scrub = crate::child_settings::hand_over(settings, &mut command);

    assert_eq!(command.get_args().count(), 0);
    let held = command
        .get_envs()
        .find(|(name, _)| *name == "SOME_PASSWORD");
    let held = held.and_then(|(_, value)| value).unwrap();
    assert_eq!(held.to_str(), Some(CANARY));

    // Whole, twice on a line, and straddling the read limit at each byte.
    let limit = usize::try_from(super::STDERR_LINE_BYTES).unwrap();
    let mut said = format!("login {CANARY} {INHERITED} {CANARY}\nabout\n");
    for before in limit - CANARY.len() + 1..=limit {
        said += &format!("{}{CANARY} tail\n", "x".repeat(before));
    }
    let log = Log::default();
    let writer = log.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_writer(move || writer.clone())
        .finish();
    let _held = tracing::subscriber::set_default(subscriber);
    super::relay_stderr("some".to_owned(), said.as_bytes(), scrub).await;

    let overlapping = ChildSettings {
        inherited: vec![Secret::new("abcdef".into()), Secret::new("cdefgh".into())],
        ..ChildSettings::default()
    };
    let scrub = crate::child_settings::hand_over(overlapping, &mut command);
    let mut line = b"<abcdefgh>".to_vec();
    scrub.line(&mut line, false);
    assert_eq!(line, b"<***>");

    let logged = String::from_utf8(log.0.lock().unwrap().clone()).unwrap();
    assert!(logged.contains("login *** *** ***"), "{logged}");
    assert!(logged.contains("about"), "a two-letter one blanks nothing");
    assert!(!logged.contains("canar"), "{logged}");
}

#[test]
fn a_secret_goes_to_no_program_outside_the_plugins_folder() {
    let program = std::env::current_exe().unwrap();
    let folder = program.parent().unwrap();
    assert!(super::is_inside(&program, folder));
    let name = std::path::Path::new(program.file_name().unwrap());
    for (case, program, folder) in [
        ("left to PATH", name, folder),
        ("another folder", &program, &*folder.join("other")),
        ("out through ..", &*folder.join("..").join(name), folder),
    ] {
        assert!(!super::is_inside(program, folder), "{case}");
    }
    // Beside the test program, in the build's own folder.
    let scratch = folder.join(format!("link-out-{}", std::process::id()));
    let [plugin, outside] = ["plugin", "outside"].map(|name| scratch.join(name));
    fs::create_dir_all(&plugin).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("program.exe"), b"").unwrap();
    let link = plugin.join("link");
    link_folder(&outside, &link);
    let through = link.join("program.exe");
    assert!(through.is_file(), "the link leads there");
    let inside = super::is_inside(&through, &plugin);
    // The link first, so that removing the rest follows nothing.
    fs::remove_dir(&link)
        .or_else(|_| fs::remove_file(&link))
        .unwrap();
    fs::remove_dir_all(&scratch).unwrap();
    assert!(!inside, "out through a link");
}

/// A link that needs no rights: a junction on Windows.
fn link_folder(target: &std::path::Path, link: &std::path::Path) {
    #[cfg(windows)]
    let made = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .args([link, target])
        .output()
        .unwrap()
        .status
        .success();
    #[cfg(not(windows))]
    let made = std::os::unix::fs::symlink(target, link).is_ok();
    assert!(made, "the link was not made");
}
