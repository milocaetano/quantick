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

use quantick_control::id::{InstanceId, PermissionId};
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
#[derive(Debug, Clone, PartialEq, Eq)]
enum UsageError {
    /// A flag or value the command line cannot carry; the sentence names it.
    Refused(String),
}

impl UsageError {
    fn new(reason: impl Into<String>) -> Self {
        Self::Refused(reason.into())
    }
}

impl std::fmt::Display for UsageError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(reason) => f.write_str(reason),
        }
    }
}

impl std::error::Error for UsageError {}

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
        .map(|id| PermissionId::new(*id).expect("static scope IDs are valid"))
        .collect();
    ConnectOptions::for_profile(
        profile,
        format!("quantick-mcp {}", env!("CARGO_PKG_VERSION")),
        env!("CARGO_PKG_VERSION"),
        scopes,
    )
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
mod tests {
    use super::{ANALYST_SCOPES, AVAILABLE_PROFILES, OBSERVER_SCOPES};

    /// The committed capability catalog, as the application publishes it.
    pub(super) const CATALOG: &str =
        include_str!("../../../schemas/control/observer-capability-catalog-v1.json");

    /// The ceilings this adapter offers are the ceilings the instance
    /// registers, and every one a grant can reach is offered.
    ///
    /// `analyst` is spelled three times across the workspace — in the
    /// registry, in the client and here — because the adapter depends on
    /// `control-local` and not on the host. Three spellings with nothing
    /// pinning them means a tier renamed in the registry leaves the adapter
    /// offering a ceiling the handshake answers "unknown profile" to, which
    /// reads to a client as the window being broken. The committed catalog is
    /// what both sides publish, so it is what they are held against.
    #[test]
    fn the_adapter_offers_exactly_the_ceilings_a_grant_can_reach() {
        let catalog: serde_json::Value = serde_json::from_str(CATALOG).expect("the catalog parses");
        let registered: std::collections::BTreeSet<&str> = catalog["profiles"]
            .as_array()
            .expect("the catalog lists profiles")
            .iter()
            .filter_map(|profile| profile["id"].as_str())
            .collect();
        for profile in AVAILABLE_PROFILES {
            assert!(
                registered.contains(profile),
                "the adapter offers `{profile}`, which the instance does not register"
            );
        }
        // The other direction: a tier the trader can grant and the adapter
        // cannot ask for is a tier no client can use. "Can be granted" is
        // read from the catalog rather than imported — a profile that
        // ceilings a permission nothing hands out (`trade`, `denied`) is the
        // carve-out no grant reaches; every other registered profile is one
        // this adapter must offer.
        let ungrantable: std::collections::BTreeSet<&str> = catalog["permissions"]
            .as_array()
            .expect("the catalog lists permissions")
            .iter()
            .filter(|permission| permission["default_grant"] == "denied")
            .filter_map(|permission| permission["profile_ceilings"].as_array())
            .flatten()
            .filter_map(serde_json::Value::as_str)
            .collect();
        assert!(
            !ungrantable.is_empty(),
            "the catalog still carves out a tier nothing grants, or this half proves nothing"
        );
        for profile in registered.difference(&ungrantable) {
            assert!(
                AVAILABLE_PROFILES.contains(profile),
                "the trader can grant `{profile}` and the adapter cannot ask for it"
            );
        }
    }

    /// Every read this adapter can reach is a read it asked the scopes for.
    ///
    /// The gateway intersects the requested scopes with the trader's grant, so
    /// a scope this list forgets is refused *even after the trader ticks it* —
    /// which reads to a client as a broken tool rather than a withheld one.
    /// That is exactly how `quantick_capture_evidence` shipped in the first
    /// draft of this branch: registered, advertised, and permanently answering
    /// `control.scope_denied`.
    ///
    /// So the lists are held against the registry rather than against memory,
    /// per read-only ceiling: a module that registers a capability inside one
    /// of them and forgets to widen the matching list fails here, and is told
    /// which capability needs which scope.
    #[test]
    fn the_adapter_asks_for_every_scope_a_read_only_capability_needs() {
        let catalog: serde_json::Value = serde_json::from_str(CATALOG).expect("the catalog parses");
        // The analyst inherits the observer, so the scopes it asks for are
        // both lists — exactly as `serve` chains them.
        let analyst_scopes: Vec<&str> = OBSERVER_SCOPES
            .iter()
            .chain(ANALYST_SCOPES.iter())
            .copied()
            .collect();
        for (profile, asked) in [
            ("observer", OBSERVER_SCOPES.to_vec()),
            ("analyst", analyst_scopes),
        ] {
            let ceiling = ceiling_of(&catalog, profile);
            let mut missing = std::collections::BTreeSet::new();
            for capability in catalog["capabilities"]
                .as_array()
                .expect("the catalog lists capabilities")
            {
                let required = capability["required_permissions"]
                    .as_array()
                    .expect("a capability declares its permissions")
                    .iter()
                    .filter_map(serde_json::Value::as_str)
                    .collect::<Vec<_>>();
                // Only the reads this ceiling could ever reach: an annotate
                // action is outside both of these profiles by design.
                if !required.iter().all(|id| ceiling.contains(id)) {
                    continue;
                }
                for id in required {
                    if !asked.contains(&id) {
                        missing.insert(format!("{id} (needed by {})", capability["id"]));
                    }
                }
            }
            assert!(
                missing.is_empty(),
                "the `{profile}` connection never asks for these, so the gateway refuses them                  whatever the trader grants: {missing:?}"
            );
        }
    }

    /// Every permission a profile reaches, as the catalog publishes it: the
    /// ones ceilinged there, plus everything the tiers below it hold, because
    /// a profile inherits its ancestors' ceilings.
    fn ceiling_of<'a>(
        catalog: &'a serde_json::Value,
        profile: &str,
    ) -> std::collections::BTreeSet<&'a str> {
        let profiles = catalog["profiles"]
            .as_array()
            .expect("the catalog lists profiles");
        let mut wanted = std::collections::BTreeSet::from([profile.to_owned()]);
        // The chain is shallow and the catalog lists it in full, so one pass
        // per profile is enough to close over `inherits`.
        for _ in 0..profiles.len() {
            for descriptor in profiles {
                let id = descriptor["id"].as_str().expect("a profile has an ID");
                if !wanted.contains(id) {
                    continue;
                }
                for parent in descriptor["inherits"]
                    .as_array()
                    .expect("a profile lists what it inherits")
                {
                    if let Some(parent) = parent.as_str() {
                        wanted.insert(parent.to_owned());
                    }
                }
            }
        }
        catalog["permissions"]
            .as_array()
            .expect("the catalog lists permissions")
            .iter()
            .filter(|permission| {
                permission["profile_ceilings"]
                    .as_array()
                    .is_some_and(|ceilings| {
                        ceilings
                            .iter()
                            .filter_map(serde_json::Value::as_str)
                            .any(|id| wanted.contains(id))
                    })
            })
            .filter_map(|permission| permission["id"].as_str())
            .collect()
    }
}
