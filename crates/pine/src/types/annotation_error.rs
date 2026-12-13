//! Why a type annotation is refused.

/// A type annotation the checker cannot resolve.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub(crate) enum AnnotationError {
    /// A collection annotation names no element type.
    #[error("missing element type")]
    MissingElementType,
    /// A `type` annotation that is neither `array<..>` nor `map<..>` shaped.
    #[error("invalid collection type annotation")]
    InvalidCollectionTypeAnnotation,
    /// A qualifier other than `const`, `input`, `simple` or `series`.
    #[error("unknown type qualifier `{0}`")]
    UnknownQualifier(String),
    /// More than one qualifier or more than one type.
    #[error("expected an optional qualifier and one type")]
    ExpectedQualifierAndType,
    /// A type name the language does not define.
    #[error("unknown type `{0}`")]
    UnknownType(String),
    /// An array of something other than scalars or user objects.
    #[error("unsupported array element type")]
    UnsupportedArrayElement,
    /// A map whose key or value type is unsupported.
    #[error("unsupported map element type")]
    UnsupportedMapElement,
    /// A collection annotation of the wrong shape.
    #[error("invalid collection annotation")]
    InvalidCollectionAnnotation,
    /// A user object annotated with a qualifier other than `series`.
    #[error("user objects require a series qualifier")]
    UserObjectQualifier,
}
