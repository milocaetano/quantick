//! Why a collection call is refused, at check time or at run time.
use crate::types::model::Base;

/// A collection call the checker or the arena refuses.
#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub(crate) enum CollectionError {
    /// A size or index that is not a nonnegative integer within the cap.
    #[error("collection size/index must be a nonnegative integer within 100000")]
    SizeOutOfRange,
    /// An array index that is not a number.
    #[error("array index must be an integer")]
    IndexNotInteger,
    /// An array index past the end of the array.
    #[error("array index {index} out of bounds for size {size}")]
    IndexOutOfBounds { index: f64, size: usize },
    /// A receiver that is not a handle of the expected collection kind.
    #[error("missing or wrong collection handle")]
    BadHandle,
    /// A collection that would exceed the element cap.
    #[error("collection exceeds 100000 elements (50000 key/value pairs)")]
    TooManyElements,
    /// A map key that is `na`.
    #[error("map key cannot be na")]
    NaKey,
    /// A read or remove on an empty array.
    #[error("cannot read/remove an empty array")]
    EmptyArray,
    /// An `array.fill` range outside the array.
    #[error("array.fill range out of bounds")]
    FillRange,
    /// A sort order that is not `order.ascending` or `order.descending`.
    #[error("array sort order must be order.ascending or order.descending")]
    SortOrder,
    /// A percentile outside 0..100.
    #[error("array percentile percentage must be within 0..100")]
    PercentileRange,
    /// A `percentrank` index outside the array.
    #[error("array.percentrank index out of bounds")]
    PercentRankIndex,
    /// `array.covariance` over arrays of different sizes.
    #[error("array.covariance requires equal array sizes")]
    CovarianceSizes,
    /// A slice grown after its start left its parent.
    #[error("cannot grow a slice whose starting index is outside its parent")]
    SliceOutsideParent,
    /// An `array.slice` range that is not `0 <= from < to <= size`.
    #[error("array.slice requires 0 <= index_from < index_to <= size")]
    SliceRange,
    /// A call with an argument count outside `min..=max`.
    #[error("collection expects {min}..={max} arguments")]
    Arity { min: usize, max: usize },
    /// An argument (1-based `position`) of the wrong type.
    #[error("collection argument {position} requires {expected:?}")]
    ArgumentType { position: usize, expected: Base },
    /// `array.from` over elements that do not unify.
    #[error("array.from requires compatible element types")]
    FromIncompatible,
    /// `array.from` over an unsupported element type.
    #[error("array.from requires a scalar or user-object element type")]
    FromElementType,
    /// A call without a receiver.
    #[error("collection receiver is missing")]
    ReceiverMissing,
    /// A receiver that is not the collection the call needs.
    #[error("collection receiver has the wrong type")]
    ReceiverType,
    /// A binary search over a non-numeric array.
    #[error("binary search requires a numeric array")]
    BinarySearchType,
    /// A numeric-only call over another element type.
    #[error("numeric array required")]
    NumericArray,
    /// A sort over an unsortable element type.
    #[error("sorting requires a numeric or string array")]
    SortingType,
    /// A join over an unjoinable element type.
    #[error("joining requires a numeric or string array")]
    JoiningType,
}
