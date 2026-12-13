//! Data-source traits, source adapters and local storage.
//!
//! Every source sits behind a trait in [`traits`], so sources can be added or
//! swapped without touching `fondkoll-core`.

pub mod chain;
pub mod error;
pub mod exchanges;
pub mod holdings;
pub mod http;
pub mod resolve;
pub mod traits;
pub mod types;
mod xml;

pub use chain::{Attempt, AttemptOutcome, ChainResult, HoldingsChain};
pub use error::{DataError, Result};
pub use traits::{FxSource, HoldingsSource, MarketCalendar, NavSource, QuoteSource, SymbolResolver};
pub use types::*;
