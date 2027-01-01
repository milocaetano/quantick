use super::*;

#[test]
fn ports_and_side_are_read_and_what_is_wrong_is_said() {
    let read = |name: &str| {
        let value = match name {
            "MT5_LISTEN_ADDR" => "127.0.0.1:9100",
            "MT5_PORTS" => "WIN$N=9101,WDO$N = 9102,bad,XAUUSD=no",
            "MT5_SIDE_SOURCE" => "flags",
            _ => return None,
        };
        Some(value.to_owned())
    };
    let settings = Settings::read(read);
    assert_eq!(settings.listen_addr_for("WIN$N"), "127.0.0.1:9101");
    assert_eq!(settings.listen_addr_for("WDO$N"), "127.0.0.1:9102");
    assert_eq!(settings.listen_addr_for("PETR4"), "127.0.0.1:9100");
    assert_eq!(settings.side_mode, SideMode::Flags);
    assert_eq!(settings.problems.len(), 2, "{:?}", settings.problems);
    assert_eq!(Settings::read(|_| None), Settings::default());
}
