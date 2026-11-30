//! The one window operation used by the Panels menu and all five control calls.
use quantick_control::error::ControlError;
use quantick_control_handlers::strategy_describe::{Command, Status as Wire, StrategyDescribeHost};
use quantick_ui_model::strategy_describe::{Intent, Status};

pub(crate) trait DescribeHost {
    fn dispatch(&mut self, intent: Intent) -> Result<Status, ControlError>;
}

/// The control calls' port on a window: each call is one command sent
/// through [`DescribeHost::dispatch`]. Named per host, since the port's
/// trait is foreign.
macro_rules! describe_host {
    ($host:ty) => {
        impl StrategyDescribeHost for $host {
            fn describe(&mut self, command: Command) -> Result<Wire, ControlError> {
                self.dispatch(Intent::Command(command)).map(Wire::from)
            }
        }
    };
}
describe_host!(crate::app::ControlWindow);
#[cfg(test)]
describe_host!(crate::app::control_host::tests::fake::FakeWindow);
