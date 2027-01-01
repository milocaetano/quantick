//! The one error every fallible plugin-host call returns, by cause.
//!
//! Display reproduces the message the operator or the plugin protocol log
//! reads, so a caller that shows it needs no translation.

use std::path::PathBuf;

/// Why a plugin-host call failed.
#[derive(Debug, thiserror::Error)]
pub enum PluginError {
    /// The operating system's random source failed.
    #[error("failed to generate plugin secret: {0}")]
    SecretGeneration(String),
    /// A secret directory or file operation failed; `op` names it.
    #[error("could not {op} '{}': {source}", .path.display())]
    SecretFile {
        op: &'static str,
        path: PathBuf,
        source: std::io::Error,
    },
    /// A plugin socket operation failed; `op` is `read`, `write` or `flush`.
    #[error("plugin socket {op} failed: {source}")]
    Socket {
        op: &'static str,
        source: std::io::Error,
    },
    /// A frame is longer than the accepted limit.
    #[error("plugin frame exceeded {limit} byte limit")]
    FrameTooLarge { limit: usize },
    /// A frame is not valid UTF-8.
    #[error("plugin frame is not valid UTF-8: {0}")]
    FrameNotUtf8(#[source] std::str::Utf8Error),
    /// A frame is not a valid plugin message.
    #[error("invalid plugin NDJSON message: {0}")]
    InvalidMessage(#[source] serde_json::Error),
    /// A host message could not be serialized.
    #[error("failed to encode host message: {0}")]
    Encode(#[source] serde_json::Error),
    /// The manifest breaks a rule; carries the rule's wording.
    #[error("{0}")]
    Manifest(String),
    /// The plugin sent no `hello` in time.
    #[error("timed out waiting for hello from plugin '{plugin_id}' after {secs}s")]
    HelloTimeout { plugin_id: String, secs: u64 },
    /// The plugin closed the connection before its `hello`.
    #[error("plugin '{plugin_id}' closed connection before sending hello")]
    ClosedBeforeHello { plugin_id: String },
    /// The plugin speaks another protocol version.
    #[error("plugin '{plugin_id}' reported unsupported protocol {got} (expected {expected})")]
    UnsupportedProtocol {
        plugin_id: String,
        got: u32,
        expected: u32,
    },
    /// The `hello` names another plugin.
    #[error("plugin id mismatch: expected '{expected}', got '{got}'")]
    PluginIdMismatch { expected: String, got: String },
    /// The `hello` secret does not match.
    #[error("plugin '{plugin_id}' failed secret verification")]
    SecretMismatch { plugin_id: String },
    /// The first frame is not a `hello`; carries its debug form.
    #[error("expected hello frame from plugin '{plugin_id}', got {frame}")]
    UnexpectedFirstFrame { plugin_id: String, frame: String },
    /// A program that is not the plugin folder's own, where only that one will do.
    #[error(
        "plugin '{plugin_id}' runs a program outside its own folder, which is not started here; \
         put the program there"
    )]
    ProgramOutsideFolder { plugin_id: String },
    /// The loopback listener could not bind.
    #[error("could not bind loopback listener for plugin '{plugin_id}': {source}")]
    Bind {
        plugin_id: String,
        source: std::io::Error,
    },
    /// The bound port could not be read.
    #[error("could not read bound port for plugin '{plugin_id}': {source}")]
    LocalAddr {
        plugin_id: String,
        source: std::io::Error,
    },
    /// The executable is not the one the caller expects, so it was not started.
    #[error("the program of plugin '{plugin_id}' does not have the expected SHA-256")]
    ProgramHash { plugin_id: String },
    /// What would start may be another file than the one that can be read.
    #[error(
        "the program of plugin '{plugin_id}' is not a program in its folder, so it cannot be checked"
    )]
    ProgramUncheckable { plugin_id: String },
    /// The executable to check could not be read.
    #[error("could not read the program of plugin '{plugin_id}': {source}")]
    ProgramUnreadable {
        plugin_id: String,
        source: std::io::Error,
    },
    /// The plugin declares no execution; `place` is `manifest` or `hello`.
    #[error("plugin '{plugin_id}' declares no execution in its {place}")]
    NoExecution {
        plugin_id: String,
        place: &'static str,
    },
    /// The `execution` of the `hello` breaks a rule; carries the rule's wording.
    #[error("plugin '{plugin_id}': {rule}")]
    Execution { plugin_id: String, rule: String },
    /// The child process could not be launched.
    #[error("could not launch plugin '{plugin_id}' ({}): {source}", .program.display())]
    Launch {
        plugin_id: String,
        program: PathBuf,
        source: std::io::Error,
    },
    /// Accepting the plugin connection failed.
    #[error("accept failed for plugin '{plugin_id}': {source}")]
    Accept {
        plugin_id: String,
        source: std::io::Error,
    },
    /// The plugin did not connect in time.
    #[error("timed out waiting for plugin '{plugin_id}' to connect on 127.0.0.1:{port}")]
    ConnectTimeout { plugin_id: String, port: u16 },
    /// The child exited before connecting; carries the exit status text.
    #[error("plugin '{plugin_id}' exited before connecting ({status})")]
    ExitedBeforeConnect { plugin_id: String, status: String },
    /// The start failed, and its process outlived the kill.
    #[error("{0}; its process was stopped but may still be running")]
    StartOutlived(#[source] Box<PluginError>),
    /// Two processes of one plugin could both act on its account.
    #[error("an earlier process of plugin '{plugin_id}' may still be running, so none is started")]
    EarlierProcess { plugin_id: String },
    /// The hub's control queue is full.
    #[error("plugin session '{plugin_id}' control queue is full")]
    ControlQueueFull { plugin_id: String },
    /// The hub session is closed.
    #[error("plugin session '{plugin_id}' is closed")]
    SessionClosed { plugin_id: String },
}
