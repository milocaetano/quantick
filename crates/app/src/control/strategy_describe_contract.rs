//! The one window operation used by the Panels menu and all five control calls.
use quantick_control::error::ControlError;
use quantick_control_handlers::strategy_describe::{Command, Status as Wire, StrategyDescribeHost};
use quantick_ui_model::strategy_describe::{Intent, Status};

pub(crate) trait DescribeHost {
    fn dispatch(&mut self, intent: Intent) -> Result<Status, ControlError>;
}

impl StrategyDescribeHost for crate::app::ControlWindow {
    fn describe(&mut self, command: Command) -> Result<Wire, ControlError> {
        self.dispatch(Intent::Command(command)).map(Wire::from)
    }
}
