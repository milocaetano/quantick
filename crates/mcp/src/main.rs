//! `quantick-mcp`: the local STDIO MCP server for a running Quantick.
//!
//! Standard output carries MCP frames and nothing else; every diagnostic goes
//! to standard error. The binary never starts Quantick.

use std::{
    collections::BTreeSet,
    io::{self, BufReader, Write as _},
    path::PathBuf,
    process::ExitCode,
};

use quantick_control::id::{InstanceId, PermissionId, static_id};
use quantick_control_local::client::ConnectOptions;
use quantick_mcp::{
    link::LocalLink,
    server::McpServer,
    setup::{SetupClient, walkthrough},
};

/// The profile ceilings a client may ask for. Asking is not granting: the
/// instance intersects the request with what the trader ticked in its own
/// panel, so `--profile annotator` against a read-only grant connects as an
/// observer and every write is refused.
const AVAILABLE_PROFILES: &[&str] = &[
    quantick_control_local::client::OBSERVER_PROFILE_ID,
    quantick_control_local::client::ANALYST_PROFILE_ID,
    quantick_control_local::client::ANNOTATOR_PROFILE_ID,
    quantick_control_local::client::COCKPIT_PROFILE_ID,
];

/// The scopes an annotator connection asks for on top of the observer's:
/// answering on the chart, interrupting, and attaching a script.
const ANNOTATOR_SCOPES: &[&str] = &[
    "annotate",
    "annotate.attention",
    "annotate.chart",
    "annotate.notification",
    "annotate.sound",
    "annotate.script",
    "annotate.strategy_describe",
];

/// The scopes a cockpit connection asks for on top of the annotator's:
/// rearranging the canvas.
///
/// The layout capabilities have no named tools of their own — `quantick_invoke`
/// reaches any registered capability by name, and seven tools for one module
/// would crowd a list the contract keeps deliberately fixed. What this profile
/// buys is the *ceiling*: without it the gateway refuses every `layout.*` call
/// however the trader ticked their panel.
const COCKPIT_SCOPES: &[&str] = &["cockpit", "cockpit.layout"];
/// The texts a built-in plugin keeps, asked for with the cockpit profile of an
/// app that knows the scope.
const COCKPIT_NEWER_SCOPES: &[&str] = &["cockpit.plugin_texts"];
/// Requested only by the explicit cockpit recovery opt-in.
const COCKPIT_RECOVERY_SCOPES: &[&str] = &["cockpit.recover"];
/// Requested only by the explicit alert deletion opt-in.
const ALERT_DELETE_SCOPES: &[&str] = &["cockpit.alert.delete"];

/// The scopes an observer connection asks for. The gateway intersects them
/// with the user's grant; asking for a scope never grants it.
const OBSERVER_SCOPES: &[&str] = &[
    "observe",
    "observe.system",
    "observe.workspace",
    "observe.market",
    "observe.chart",
    "observe.indicators",
    "observe.drawings",
    "observe.orderflow",
    "observe.replay",
    "observe.health",
    "observe.attention",
    "observe.events",
];

/// The scopes an analyst connection asks for on top of the observer's: the
/// private reads.
///
/// Asked for and rarely granted — every one is off in the panel until the
/// trader ticks it — but asked for all the same, because a connection that
/// never asked is refused even after they do, which reads to a client as
/// `quantick_capture_evidence` being broken rather than withheld.
const ANALYST_SCOPES: &[&str] = &[
    "observe.paper",
    "observe.user_text",
    "observe.diagnostic_logs",
    "observe.evidence",
    "observe.screenshot",
];

const USAGE: &str = "usage:
  quantick-mcp [serve] [--profile <observer|analyst|annotator|cockpit>] [--allow-recovery] [--allow-alert-delete] [--allow-indicators] [--instance <instance_id>] [--instances-dir <path>]
  quantick-mcp setup --client <codex|claude> [--profile <observer|analyst|annotator|cockpit>] [--allow-recovery] [--allow-alert-delete] [--allow-indicators]
  quantick-mcp --help

serve (default)  run the MCP server over standard input/output; stdout carries
                 MCP frames only, diagnostics go to stderr.
  --profile      the authority ceiling to request: `observer` reads the charts,
                 `analyst` also reads private session data without writing
                 anything, `annotator` also answers on the chart, and `cockpit`
                 also manages layout and feed connections. The window grants
                 each requested scope or it does not.
  --allow-recovery
                 opt in to requesting cockpit.recover (cockpit profile only).
                 The window must grant it separately. Feed reload/source changes
                 rebuild the timeline, close paper positions and disarm strategies.
  --allow-alert-delete
                 opt in to requesting cockpit.alert.delete (cockpit profile only).
                 The window must separately grant deletion of alerts and history.
  --allow-indicators
                 request cockpit.indicators (cockpit only); the window must grant it.
                 Add, change, hide or remove saved native indicators and layout mirrors;
                 hide or remove script indicators.
  --instance     pin every call to one running instance by its instance_id.
  --instances-dir
                 read descriptors from this directory instead of the platform's
                 private runtime directory (tests and development only).
setup            print the command that registers this binary with a client.";

enum Command {
    Serve {
        profile: String,
        allow_recovery: bool,
        allow_alert_delete: bool,
        allow_indicators: bool,
        instance: Option<InstanceId>,
        instances_dir: Option<PathBuf>,
    },
    Setup {
        client: SetupClient,
        profile: String,
        allow_recovery: bool,
        allow_alert_delete: bool,
        allow_indicators: bool,
    },
    Help,
}

/// Why the command line was refused; Display is the line printed before the usage.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
enum UsageError {
    /// A flag or value the command line cannot carry; the sentence names it.
    #[error("{0}")]
    Refused(String),
}

impl UsageError {
    fn new(reason: impl Into<String>) -> Self {
        Self::Refused(reason.into())
    }
}

fn parse_args(args: &[String]) -> Result<Command, UsageError> {
    let mut rest = args.iter().map(String::as_str).peekable();
    let mode = match rest.peek().copied() {
        Some("setup") => {
            rest.next();
            "setup"
        }
        Some("serve") => {
            rest.next();
            "serve"
        }
        Some("--help" | "-h") => return Ok(Command::Help),
        _ => "serve",
    };
    let mut profile = "observer".to_owned();
    let mut instance = None;
    let mut instances_dir = None;
    let mut client = None;
    let mut allow_recovery = false;
    let mut allow_alert_delete = false;
    let mut allow_indicators = false;
    while let Some(flag) = rest.next() {
        let value = |rest: &mut std::iter::Peekable<_>| -> Result<String, UsageError> {
            rest.next()
                .map(str::to_owned)
                .ok_or_else(|| UsageError::new(format!("{flag} needs a value")))
        };
        match flag {
            "--profile" => profile = value(&mut rest)?,
            "--allow-recovery" => allow_recovery = true,
            "--allow-alert-delete" => allow_alert_delete = true,
            "--allow-indicators" => allow_indicators = true,
            "--instance" => {
                let raw = value(&mut rest)?;
                instance =
                    Some(InstanceId::new(raw).map_err(|_| {
                        UsageError::new("--instance is not a Quantick instance_id")
                    })?);
            }
            "--instances-dir" => instances_dir = Some(PathBuf::from(value(&mut rest)?)),
            "--client" => {
                let raw = value(&mut rest)?;
                client = Some(SetupClient::parse(&raw).ok_or_else(|| {
                    UsageError::new(format!("unknown client `{raw}`; use codex or claude"))
                })?);
            }
            "--help" | "-h" => return Ok(Command::Help),
            other => return Err(UsageError::new(format!("unknown argument `{other}`"))),
        }
    }
    // A flag of the other mode is a mistake worth naming, not ignoring.
    match mode {
        "setup" if instance.is_some() || instances_dir.is_some() => {
            return Err(UsageError::new(
                "setup takes --client, --profile, --allow-recovery, --allow-alert-delete and --allow-indicators only",
            ));
        }
        "serve" if client.is_some() => {
            return Err(UsageError::new("--client belongs to `setup`"));
        }
        _ => {}
    }
    if !AVAILABLE_PROFILES.contains(&profile.as_str()) {
        return Err(UsageError::new(format!(
            "profile `{profile}` is not available in this release; available: {}",
            AVAILABLE_PROFILES.join(", ")
        )));
    }
    if allow_recovery && profile != quantick_control_local::client::COCKPIT_PROFILE_ID {
        return Err(UsageError::new(
            "--allow-recovery requires --profile cockpit",
        ));
    }
    if allow_alert_delete && profile != quantick_control_local::client::COCKPIT_PROFILE_ID {
        return Err(UsageError::new(
            "--allow-alert-delete requires --profile cockpit",
        ));
    }
    if allow_indicators && profile != quantick_control_local::client::COCKPIT_PROFILE_ID {
        return Err(UsageError::new(
            "--allow-indicators requires --profile cockpit",
        ));
    }
    match mode {
        "setup" => Ok(Command::Setup {
            client: client.ok_or_else(|| UsageError::new("setup needs --client codex|claude"))?,
            profile,
            allow_recovery,
            allow_alert_delete,
            allow_indicators,
        }),
        _ => Ok(Command::Serve {
            profile,
            allow_recovery,
            allow_alert_delete,
            allow_indicators,
            instance,
            instances_dir,
        }),
    }
}

fn main() -> ExitCode {
    // `args()` panics on a non-Unicode argument; a bad path is a usage error.
    let args: Result<Vec<String>, _> = std::env::args_os()
        .skip(1)
        .map(std::ffi::OsString::into_string)
        .collect();
    let Ok(args) = args else {
        eprintln!("quantick-mcp: an argument is not valid Unicode\n{USAGE}");
        return ExitCode::from(2);
    };
    let command = match parse_args(&args) {
        Ok(command) => command,
        Err(message) => {
            eprintln!("quantick-mcp: {message}\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match command {
        Command::Help => {
            // Help is the one thing that belongs on stdout outside a session.
            println!("{USAGE}");
            ExitCode::SUCCESS
        }
        Command::Setup {
            client,
            profile,
            allow_recovery,
            allow_alert_delete,
            allow_indicators,
        } => {
            let executable =
                std::env::current_exe().unwrap_or_else(|_| PathBuf::from("quantick-mcp"));
            print!(
                "{}",
                walkthrough(
                    client,
                    &executable,
                    &profile,
                    allow_recovery,
                    allow_alert_delete,
                    allow_indicators
                )
            );
            ExitCode::SUCCESS
        }
        Command::Serve {
            profile,
            allow_recovery,
            allow_alert_delete,
            allow_indicators,
            instance,
            instances_dir,
        } => serve(
            &profile,
            allow_recovery,
            allow_alert_delete,
            allow_indicators,
            instance,
            instances_dir,
        ),
    }
}

fn connect_options(
    profile: &str,
    allow_recovery: bool,
    allow_alert_delete: bool,
    allow_indicators: bool,
) -> ConnectOptions {
    // The profiles are a chain, so each ceiling asks for the scopes of the one
    // below it as well. Asking is not granting: the instance intersects this
    // with what the trader ticked, so a client that asks for everything and
    // meets a read-only grant connects as an observer.
    let cockpit = profile == quantick_control_local::client::COCKPIT_PROFILE_ID;
    let annotator = cockpit || profile == quantick_control_local::client::ANNOTATOR_PROFILE_ID;
    let analyst = annotator || profile == quantick_control_local::client::ANALYST_PROFILE_ID;
    let scopes: BTreeSet<PermissionId> = OBSERVER_SCOPES
        .iter()
        .chain(if analyst { ANALYST_SCOPES } else { &[] })
        .chain(if annotator { ANNOTATOR_SCOPES } else { &[] })
        .chain(if cockpit { COCKPIT_SCOPES } else { &[] })
        .chain(if cockpit && allow_recovery {
            COCKPIT_RECOVERY_SCOPES
        } else {
            &[]
        })
        .chain(if cockpit && allow_alert_delete {
            ALERT_DELETE_SCOPES
        } else {
            &[]
        })
        .chain(if cockpit && allow_indicators {
            &["cockpit.indicators"][..]
        } else {
            &[]
        })
        // The scope IDs are static strings that a unit test validates.
        .map(|id| static_id(PermissionId::new(*id)))
        .collect();
    let mut options = ConnectOptions::for_profile(
        profile,
        format!("quantick-mcp {}", env!("CARGO_PKG_VERSION")),
        env!("CARGO_PKG_VERSION"),
        scopes,
    );
    if cockpit {
        let newer = COCKPIT_NEWER_SCOPES.iter();
        options.newer_scopes = newer.map(|id| static_id(PermissionId::new(*id))).collect();
    }
    options
}

fn serve(
    profile: &str,
    allow_recovery: bool,
    allow_alert_delete: bool,
    allow_indicators: bool,
    instance: Option<InstanceId>,
    instances_dir: Option<PathBuf>,
) -> ExitCode {
    let options = connect_options(
        profile,
        allow_recovery,
        allow_alert_delete,
        allow_indicators,
    );
    let link = LocalLink::new(options, instances_dir, instance);
    let mut server = McpServer::new_with_opt_ins(
        Box::new(link),
        profile,
        allow_recovery,
        allow_alert_delete,
        allow_indicators,
    );
    eprintln!(
        "quantick-mcp {} serving over stdio (profile {profile}); it never starts Quantick",
        env!("CARGO_PKG_VERSION")
    );
    let stdin = io::stdin();
    let stdout = io::stdout();
    let result = server.serve(BufReader::new(stdin.lock()), stdout.lock());
    let _ = io::stderr().flush();
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("quantick-mcp: stdio transport ended with an error: {error}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
#[path = "authority_tests.rs"]
mod authority_tests;

#[cfg(test)]
mod main_tests;
