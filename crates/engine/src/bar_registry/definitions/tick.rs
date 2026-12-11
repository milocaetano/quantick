use crate::{
    TickBarBuilder,
    bar_registry::{BarDefinition, NumberKind, ParameterDescriptor, QuickAlias},
};
use rust_decimal::{Decimal, prelude::ToPrimitive};
#[allow(clippy::expect_used, reason = "the parameter was validated against its number kind when the configuration was built")]
pub static TICK: BarDefinition = BarDefinition {
    id: "tick",
    parameter: ParameterDescriptor {
        name: "count",
        unit: "trades",
        kind: NumberKind::Count,
        default: Decimal::from_parts(50, 0, 0, false, 0),
        minimum: None,
        editor: super::COUNT_EDITOR,
    },
    choice_parameter: None,
    choices: &[],
    default_choice: None,
    requirements: super::PRINTS,
    progress_unit: "ticks",
    fixed_time_interval: false,
    quick_alias: Some(QuickAlias {
        suffix: 't',
        singular: "Tick",
        plural: "Ticks",
    }),
    path_dependent: false,
    factory: |value, _| {
        Box::new(TickBarBuilder::new(
            value.to_u64().expect("count representation"),
        ))
    },
};
