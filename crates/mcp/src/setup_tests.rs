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
    let claude = registration_command(SetupClient::Claude, exe, "observer", false, false, false);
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
