//! Tab views lent by the control-plane port families.

use crate::shell::EguiShell;

pub(crate) type TabReads<'a> = quantick_control_handlers::tab_views::TabReads<'a, EguiShell>;
pub(crate) type TabsMut<'a> = quantick_control_handlers::tab_views::TabsMut<'a, EguiShell>;
