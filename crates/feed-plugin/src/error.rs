//! The one error every fallible plugin-host call returns, by cause.
//!
//! Display reproduces the message the operator or the plugin protocol log
//! reads, so a caller that shows it needs no translation.

use std::fmt;
use std::path::PathBuf;

/// Why a plugin-host call failed.
#[derive(Debug)]
pub enum PluginError {
    /// The operating system's random source failed.
    SecretGeneration(String),
    /// A secret directory or file operation failed; `op` names it.
    SecretFile {
        op: &'static str,
        path: PathBuf,
        source: std::io::Error,
    },
    /// A plugin socket operation failed; `op` is `read`, `write` or `flush`.
    Socket {
        op: &'static str,
        source: std::io::Error,
    },
    /// A frame is longer than the accepted limit.
    FrameTooLarge { limit: usize },
    /// A frame is not valid UTF-8.
    FrameNotUtf8(std::str::Utf8Error),
    /// A frame is not a valid plugin message.
    InvalidMessage(serde_json::Error),
    /// A host message could not be serialized.
    Encode(serde_json::Error),
    /// The manifest breaks a rule; carries the rule's wording.
    Manifest(String),
    /// The plugin sent no `hello` in time.
    HelloTimeout { plugin_id: String, secs: u64 },
    /// The plugin closed the connection before its `hello`.
    ClosedBeforeHello { plugin_id: String },
    /// The plugin speaks another protocol version.
    UnsupportedProtocol {
        plugin_id: String,
        got: u32,
        expected: u32,
    },
    /// The `hello` names another plugin.
    PluginIdMismatch { expected: String, got: String },
    /// The `hello` secret does not match.
    SecretMismatch { plugin_id: String },
    /// The first frame is not a `hello`; carries its debug form.
    UnexpectedFirstFrame { plugin_id: String, frame: String },
    /// The loopback listener could not bind.
    Bind {
        plugin_id: String,
        source: std::io::Error,
    },
    /// The bound port could not be read.
    LocalAddr {
        plugin_id: String,
        source: std::io::Error,
    },
    /// The child process could not be launched.
    Launch {
        plugin_id: String,
        program: PathBuf,
        source: std::io::Error,
    },
    /// Accepting the plugin connection failed.
    Accept {
        plugin_id: String,
        source: std::io::Error,
    },
    /// The plugin did not connect in time.
    ConnectTimeout { plugin_id: String, port: u16 },
    /// The child exited before connecting; carries the exit status text.
    ExitedBeforeConnect { plugin_id: String, status: String },
    /// The hub's control queue is full.
    ControlQueueFull { plugin_id: String },
    /// The hub session is closed.
    SessionClosed { plugin_id: String },
}

impl fmt::Display for PluginError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SecretGeneration(e) => write!(f, "failed to generate plugin secret: {e}"),
            Self::SecretFile { op, path, source } => {
                write!(f, "could not {op} '{}': {source}", path.display())
            }
            Self::Socket { op, source } => write!(f, "plugin socket {op} failed: {source}"),
            Self::FrameTooLarge { limit } => {
                write!(f, "plugin frame exceeded {limit} byte limit")
            }
            Self::FrameNotUtf8(e) => write!(f, "plugin frame is not valid UTF-8: {e}"),
            Self::InvalidMessage(e) => write!(f, "invalid plugin NDJSON message: {e}"),
            Self::Encode(e) => write!(f, "failed to encode host message: {e}"),
            Self::Manifest(reason) => f.write_str(reason),
            Self::HelloTimeout { plugin_id, secs } => write!(
                f,
                "timed out waiting for hello from plugin '{plugin_id}' after {secs}s"
            ),
            Self::ClosedBeforeHello { plugin_id } => {
                write!(
                    f,
                    "plugin '{plugin_id}' closed connection before sending hello"
                )
            }
            Self::UnsupportedProtocol {
                plugin_id,
                got,
                expected,
            } => write!(
                f,
                "plugin '{plugin_id}' reported unsupported protocol {got} (expected {expected})"
            ),
            Self::PluginIdMismatch { expected, got } => {
                write!(f, "plugin id mismatch: expected '{expected}', got '{got}'")
            }
            Self::SecretMismatch { plugin_id } => {
                write!(f, "plugin '{plugin_id}' failed secret verification")
            }
            Self::UnexpectedFirstFrame { plugin_id, frame } => write!(
                f,
                "expected hello frame from plugin '{plugin_id}', got {frame}"
            ),
            Self::Bind { plugin_id, source } => write!(
                f,
                "could not bind loopback listener for plugin '{plugin_id}': {source}"
            ),
            Self::LocalAddr { plugin_id, source } => {
                write!(
                    f,
                    "could not read bound port for plugin '{plugin_id}': {source}"
                )
            }
            Self::Launch {
                plugin_id,
                program,
                source,
            } => write!(
                f,
                "could not launch plugin '{plugin_id}' ({}): {source}",
                program.display()
            ),
            Self::Accept { plugin_id, source } => {
                write!(f, "accept failed for plugin '{plugin_id}': {source}")
            }
            Self::ConnectTimeout { plugin_id, port } => write!(
                f,
                "timed out waiting for plugin '{plugin_id}' to connect on 127.0.0.1:{port}"
            ),
            Self::ExitedBeforeConnect { plugin_id, status } => {
                write!(
                    f,
                    "plugin '{plugin_id}' exited before connecting ({status})"
                )
            }
            Self::ControlQueueFull { plugin_id } => {
                write!(f, "plugin session '{plugin_id}' control queue is full")
            }
            Self::SessionClosed { plugin_id } => {
                write!(f, "plugin session '{plugin_id}' is closed")
            }
        }
    }
}

impl std::error::Error for PluginError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::SecretFile { source, .. }
            | Self::Socket { source, .. }
            | Self::Bind { source, .. }
            | Self::LocalAddr { source, .. }
            | Self::Launch { source, .. }
            | Self::Accept { source, .. } => Some(source),
            Self::FrameNotUtf8(e) => Some(e),
            Self::InvalidMessage(e) | Self::Encode(e) => Some(e),
            _ => None,
        }
    }
}
