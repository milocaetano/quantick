//! Why a type annotation is refused.
use std::fmt;

/// A type annotation the checker cannot resolve.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum AnnotationError {
    /// A collection annotation names no element type.
    MissingElementType,
    /// A `type` annotation that is neither `array<..>` nor `map<..>` shaped.
    InvalidCollectionTypeAnnotation,
    /// A qualifier other than `const`, `input`, `simple` or `series`.
    UnknownQualifier(String),
    /// More than one qualifier or more than one type.
    ExpectedQualifierAndType,
    /// A type name the language does not define.
    UnknownType(String),
    /// An array of something other than scalars or user objects.
    UnsupportedArrayElement,
    /// A map whose key or value type is unsupported.
    UnsupportedMapElement,
    /// A collection annotation of the wrong shape.
    InvalidCollectionAnnotation,
    /// A user object annotated with a qualifier other than `series`.
    UserObjectQualifier,
}

impl fmt::Display for AnnotationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::MissingElementType => f.write_str("missing element type"),
            Self::InvalidCollectionTypeAnnotation => {
                f.write_str("invalid collection type annotation")
            }
            Self::UnknownQualifier(q) => write!(f, "unknown type qualifier `{q}`"),
            Self::ExpectedQualifierAndType => {
                f.write_str("expected an optional qualifier and one type")
            }
            Self::UnknownType(name) => write!(f, "unknown type `{name}`"),
            Self::UnsupportedArrayElement => f.write_str("unsupported array element type"),
            Self::UnsupportedMapElement => f.write_str("unsupported map element type"),
            Self::InvalidCollectionAnnotation => f.write_str("invalid collection annotation"),
            Self::UserObjectQualifier => f.write_str("user objects require a series qualifier"),
        }
    }
}

impl std::error::Error for AnnotationError {}
