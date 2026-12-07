//! The registration assistant for Codex and Claude Code (contract §13).
//!
//! It prints the exact command that registers this binary as a local STDIO
//! MCP server, using the binary's own absolute path. It never writes a client
//! configuration file itself, and it never embeds a token, a user name or an
//! application launch: the adapter connects to an instance the user has
//! already opened.

use std::path::Path;

/// The clients the assistant knows how to register with.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum SetupClient {
    Codex,
    Claude,
}

impl SetupClient {
    pub fn parse(name: &str) -> Option<Self> {
        match name {
            "codex" => Some(Self::Codex),
            "claude" | "claude-code" => Some(Self::Claude),
            _ => None,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex",
            Self::Claude => "Claude Code",
        }
    }
}

/// The one-line registration command for a client.
pub fn registration_command(
    client: SetupClient,
    executable: &Path,
    profile: &str,
    allow_recovery: bool,
    allow_alert_delete: bool,
    allow_indicators: bool,
) -> String {
    let executable = executable.display();
    let recovery = if allow_recovery {
        " --allow-recovery"
    } else {
        ""
    };
    let deletion = if allow_alert_delete {
        " --allow-alert-delete"
    } else {
        ""
    };
    let indicators = if allow_indicators {
        " --allow-indicators"
    } else {
        ""
    };
    match client {
        SetupClient::Codex => {
            format!(
                "codex mcp add quantick -- \"{executable}\" --profile {profile}{recovery}{deletion}{indicators}"
            )
        }
        SetupClient::Claude => format!(
            "claude mcp add --transport stdio --scope local quantick -- \"{executable}\" --profile {profile}{recovery}{deletion}{indicators}"
        ),
    }
}

/// The full walkthrough the contract documents, with the command filled in.
pub fn walkthrough(
    client: SetupClient,
    executable: &Path,
    profile: &str,
    allow_recovery: bool,
    allow_alert_delete: bool,
    allow_indicators: bool,
) -> String {
    let command = registration_command(
        client,
        executable,
        profile,
        allow_recovery,
        allow_alert_delete,
        allow_indicators,
    );
    let recovery = if allow_recovery {
        "Recovery was requested explicitly. In Local agent access, grant cockpit.recover\nonly when timeline rebuilds, paper-position closure and strategy disarming are intended.\nThe flag does not grant access; quantick_describe reports the effective scopes.\n"
    } else {
        ""
    };
    let deletion = if allow_alert_delete {
        "Alert deletion was requested explicitly. The window must separately grant cockpit.alert.delete.\nThis permits deleting alert definitions and clearing alert history; the flag never grants access.\n"
    } else {
        ""
    };
    let indicators = if allow_indicators {
        "Indicator changes were requested explicitly. Grant cockpit.indicators in Local agent access only when additions, settings changes, hiding and removal of saved native indicators (including layout mirrors), or hiding and removal of script indicators, are intended. Removed entries and overwritten settings have no undo. The flag does not grant access.\n"
    } else {
        ""
    };
    let verify = match client {
        SetupClient::Codex => "codex mcp list",
        SetupClient::Claude => "claude mcp get quantick   (or: claude mcp list)",
    };
    format!(
        "Register quantick-mcp with {label}\n\
         \n\
         1. Start Quantick and enable local agent access for this run\n   \
            (window menu > Settings > Local agent access > Enable observer access).\n\
         2. Register this binary as a local STDIO server:\n   \
            {command}\n\
         3. Verify the registration:\n   \
            {verify}\n\
         4. Start or restart the client and use /mcp to check the connection.\n\
         5. Call quantick_describe. With more than one instance running, pass\n   \
            the instance_id it lists before reading anything else.\n\
         \n\
         The adapter never starts Quantick and never stores a token: it discovers\n\
         the instance you opened through its private descriptor and connects with\n\
         the {profile} profile.\n{recovery}{deletion}{indicators}",
        label = client.label(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indicator_opt_in_survives_setup_and_names_its_required_grant() {
        for client in [SetupClient::Codex, SetupClient::Claude] {
            let text = walkthrough(
                client,
                Path::new("quantick-mcp"),
                "cockpit",
                false,
                false,
                true,
            );
            assert!(text.contains("--profile cockpit --allow-indicators"));
            assert!(text.contains("cockpit.indicators"));
            assert!(text.contains("no undo"));
            assert!(!text.contains("--allow-recovery"));
        }
    }

    #[test]
    fn the_commands_match_the_contract_and_carry_no_secret() {
        let exe = Path::new("C:\\tools\\quantick-mcp.exe");
        let codex = registration_command(SetupClient::Codex, exe, "observer", false, false, false);
        assert_eq!(
            codex,
            "codex mcp add quantick -- \"C:\\tools\\quantick-mcp.exe\" --profile observer"
        );
        let claude =
            registration_command(SetupClient::Claude, exe, "observer", false, false, false);
        assert!(claude.starts_with("claude mcp add --transport stdio --scope local quantick -- "));
        for text in [
            codex,
            claude,
            walkthrough(SetupClient::Claude, exe, "observer", false, false, false),
        ] {
            assert!(!text.contains("bearer"));
            assert!(!text.contains("token="));
        }
        assert_eq!(SetupClient::parse("claude-code"), Some(SetupClient::Claude));
        assert_eq!(SetupClient::parse("cursor"), None);
    }
}
