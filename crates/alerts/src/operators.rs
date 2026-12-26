//! Discoverable editor choices; target compatibility has one domain owner.
use crate::spec::{Operator, OperatorDescriptor, TargetKind};
use quantick_engine::invariant::Invariant;

const LINE: &[TargetKind] = &[TargetKind::Value, TargetKind::Line];
const COMPARE: &[TargetKind] = &[TargetKind::Value, TargetKind::Line, TargetKind::Rectangle];
const REGION: &[TargetKind] = &[TargetKind::Channel, TargetKind::Rectangle];

/// Preserve a compatible choice when editing a target, otherwise use its first
/// catalog choice. Every supported target kind has at least one operator.
pub fn for_target(current: Operator, target: TargetKind) -> Operator {
    if OPERATORS
        .iter()
        .any(|item| item.operator == current && item.targets.contains(&target))
    {
        current
    } else {
        OPERATORS
            .iter()
            .find(|item| item.targets.contains(&target))
            .invariant("every target kind has an operator")
            .operator
    }
}

/// The trader-facing name of `operator` on a `kind` target. A rectangle's
/// comparisons name the boundary they compare against.
pub fn label(kind: Option<TargetKind>, operator: Operator) -> &'static str {
    match (kind, operator) {
        (Some(TargetKind::Rectangle), Operator::GreaterThan) => "Above upper boundary",
        (Some(TargetKind::Rectangle), Operator::LessThan) => "Below lower boundary",
        _ => {
            OPERATORS
                .iter()
                .find(|item| item.operator == operator)
                .invariant("every operator has a catalog entry")
                .label
        }
    }
}

pub const OPERATORS: &[OperatorDescriptor] = &[
    OperatorDescriptor {
        operator: Operator::Crossing,
        label: "Crossing",
        targets: LINE,
    },
    OperatorDescriptor {
        operator: Operator::CrossingUp,
        label: "Crossing Up",
        targets: LINE,
    },
    OperatorDescriptor {
        operator: Operator::CrossingDown,
        label: "Crossing Down",
        targets: LINE,
    },
    OperatorDescriptor {
        operator: Operator::GreaterThan,
        label: "Greater Than",
        targets: COMPARE,
    },
    OperatorDescriptor {
        operator: Operator::LessThan,
        label: "Less Than",
        targets: COMPARE,
    },
    OperatorDescriptor {
        operator: Operator::Entering,
        label: "Entering",
        targets: REGION,
    },
    OperatorDescriptor {
        operator: Operator::Exiting,
        label: "Exiting",
        targets: REGION,
    },
    OperatorDescriptor {
        operator: Operator::Inside,
        label: "Inside",
        targets: REGION,
    },
    OperatorDescriptor {
        operator: Operator::Outside,
        label: "Outside",
        targets: REGION,
    },
];

#[cfg(test)]
#[path = "operators_tests.rs"]
mod operators_tests;
