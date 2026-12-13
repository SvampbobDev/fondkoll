use thiserror::Error;

/// Errors produced by the core crate.
#[derive(Debug, Clone, PartialEq, Error)]
pub enum CoreError {
    #[error("invalid {kind} '{value}': {reason}")]
    InvalidIdentifier {
        kind: &'static str,
        value: String,
        reason: &'static str,
    },

    #[error("invalid currency code '{0}'")]
    InvalidCurrency(String),

    #[error("invalid country code '{0}'")]
    InvalidCountry(String),

    #[error("invalid valuation point '{value}': {reason}")]
    InvalidValuationPoint { value: String, reason: String },

    #[error("length mismatch: expected {expected}, got {actual}")]
    LengthMismatch { expected: usize, actual: usize },

    #[error("not enough data: need at least {needed} observations, got {got}")]
    InsufficientData { needed: usize, got: usize },

    #[error("matrix is singular or not positive definite")]
    Singular,

    #[error("non-finite value in input: {0}")]
    NonFinite(&'static str),
}
