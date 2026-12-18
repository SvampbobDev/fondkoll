//! Core domain types and calculations for Fondkoll.
//!
//! This crate contains no I/O and no async code, so it can be reused unchanged by
//! the desktop app and by a future server. All returns are simple (not log)
//! returns expressed as fractions: `0.012` means +1.2 %.

pub mod accuracy;
pub mod confidence;
pub mod currency;
pub mod error;
pub mod estimate;
pub mod fund;
pub mod holding;
pub mod ids;
pub mod portfolio;
pub mod regression;
pub mod series;
pub mod signal;
pub mod valuation;
pub mod valuation_fit;

pub use accuracy::{AccuracyPoint, AccuracyStats};
pub use confidence::{Confidence, ConfidenceInputs, ConfidenceLevel};
pub use currency::{CountryCode, Currency, FxSnapshot};
pub use error::CoreError;
pub use estimate::{Bucket, Contribution, Estimate, EstimateInput, ResidualSignal};
pub use fund::{FundSpec, NavPoint};
pub use holding::{AssetClass, Holding, HoldingsSnapshot, NewerWeights, SourceKind, WeightRefresh};
pub use ids::{Cusip, Figi, Isin, SecurityId, Sedol, Symbol};
pub use portfolio::{Position, Total};
pub use regression::{LinearModel, RegressionOptions};
pub use signal::{PriceSignal, SignalStatus};
pub use valuation::{FxFixing, ValuationPoint};
pub use valuation_fit::{Candidate, CandidateScore, ValuationFit};
