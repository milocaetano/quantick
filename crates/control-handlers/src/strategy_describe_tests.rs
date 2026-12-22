#![allow(clippy::unwrap_used)]
use super::*;
use quantick_control_wire::command::Invoke;

/// The command a call's input decodes to, through the call `C` docks.
fn decoded<C: DescribeCommand>(call: &Invoke) -> Command {
    assert_eq!(call.id, C::SPEC.spec.id);
    C::command(serde_json::from_value(call.input.clone()).unwrap())
}

/// Decodes a call's input back to the command it carries.
type Decode = fn(&Invoke) -> Command;

#[test]
fn every_command_sent_as_its_call_decodes_back_to_itself() {
    let rows: [(Command, Decode); 5] = [
        (Command::Open, decoded::<Empty>),
        (Command::Read, decoded::<Read>),
        (
            Command::Submit {
                revision: 3,
                text: "Ring at close".into(),
            },
            decoded::<Submit>,
        ),
        (Command::Cancel { revision: 4 }, decoded::<Revision>),
        (
            Command::Save {
                revision: 5,
                id: "my-alarm.pine".into(),
            },
            decoded::<Save>,
        ),
    ];
    for (command, decode) in rows {
        let call = command.clone().call();
        assert_eq!(decode(&call), command, "{}", call.id);
    }
}
