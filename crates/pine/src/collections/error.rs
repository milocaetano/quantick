//! Why a collection call is refused, at check time or at run time.
use crate::types::model::Base;
use std::fmt;

/// A collection call the checker or the arena refuses.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum CollectionError {
    /// A size or index that is not a nonnegative integer within the cap.
    SizeOutOfRange,
    /// An array index that is not a number.
    IndexNotInteger,
    /// An array index past the end of the array.
    IndexOutOfBounds { index: f64, size: usize },
    /// A receiver that is not a handle of the expected collection kind.
    BadHandle,
    /// A collection that would exceed the element cap.
    TooManyElements,
    /// A map key that is `na`.
    NaKey,
    /// A read or remove on an empty array.
    EmptyArray,
    /// An `array.fill` range outside the array.
    FillRange,
    /// A sort order that is not `order.ascending` or `order.descending`.
    SortOrder,
    /// A percentile outside 0..100.
    PercentileRange,
    /// A `percentrank` index outside the array.
    PercentRankIndex,
    /// `array.covariance` over arrays of different sizes.
    CovarianceSizes,
    /// A slice grown after its start left its parent.
    SliceOutsideParent,
    /// An `array.slice` range that is not `0 <= from < to <= size`.
    SliceRange,
    /// A call with an argument count outside `min..=max`.
    Arity { min: usize, max: usize },
    /// An argument (1-based `position`) of the wrong type.
    ArgumentType { position: usize, expected: Base },
    /// `array.from` over elements that do not unify.
    FromIncompatible,
    /// `array.from` over an unsupported element type.
    FromElementType,
    /// A call without a receiver.
    ReceiverMissing,
    /// A receiver that is not the collection the call needs.
    ReceiverType,
    /// A binary search over a non-numeric array.
    BinarySearchType,
    /// A numeric-only call over another element type.
    NumericArray,
    /// A sort over an unsortable element type.
    SortingType,
    /// A join over an unjoinable element type.
    JoiningType,
}

impl fmt::Display for CollectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::SizeOutOfRange => {
                f.write_str("collection size/index must be a nonnegative integer within 100000")
            }
            Self::IndexNotInteger => f.write_str("array index must be an integer"),
            Self::IndexOutOfBounds { index, size } => {
                write!(f, "array index {index} out of bounds for size {size}")
            }
            Self::BadHandle => f.write_str("missing or wrong collection handle"),
            Self::TooManyElements => {
                f.write_str("collection exceeds 100000 elements (50000 key/value pairs)")
            }
            Self::NaKey => f.write_str("map key cannot be na"),
            Self::EmptyArray => f.write_str("cannot read/remove an empty array"),
            Self::FillRange => f.write_str("array.fill range out of bounds"),
            Self::SortOrder => {
                f.write_str("array sort order must be order.ascending or order.descending")
            }
            Self::PercentileRange => {
                f.write_str("array percentile percentage must be within 0..100")
            }
            Self::PercentRankIndex => f.write_str("array.percentrank index out of bounds"),
            Self::CovarianceSizes => f.write_str("array.covariance requires equal array sizes"),
            Self::SliceOutsideParent => {
                f.write_str("cannot grow a slice whose starting index is outside its parent")
            }
            Self::SliceRange => {
                f.write_str("array.slice requires 0 <= index_from < index_to <= size")
            }
            Self::Arity { min, max } => write!(f, "collection expects {min}..={max} arguments"),
            Self::ArgumentType { position, expected } => {
                write!(f, "collection argument {position} requires {expected:?}")
            }
            Self::FromIncompatible => f.write_str("array.from requires compatible element types"),
            Self::FromElementType => {
                f.write_str("array.from requires a scalar or user-object element type")
            }
            Self::ReceiverMissing => f.write_str("collection receiver is missing"),
            Self::ReceiverType => f.write_str("collection receiver has the wrong type"),
            Self::BinarySearchType => f.write_str("binary search requires a numeric array"),
            Self::NumericArray => f.write_str("numeric array required"),
            Self::SortingType => f.write_str("sorting requires a numeric or string array"),
            Self::JoiningType => f.write_str("joining requires a numeric or string array"),
        }
    }
}

impl std::error::Error for CollectionError {}
