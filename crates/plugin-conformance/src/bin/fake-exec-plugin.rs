//! The reference plugin as a program; see [`quantick_plugin_conformance::reference`].

use std::process::ExitCode;

fn main() -> ExitCode {
    quantick_plugin_conformance::reference::main(std::env::args().skip(1))
}
