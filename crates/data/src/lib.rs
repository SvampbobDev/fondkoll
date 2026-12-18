//! Data-source traits, source adapters and local storage.
//!
//! Every source sits behind a trait in [`traits`], so sources can be added or
//! swapped without touching `fondkoll-core`.

pub mod avanza;
pub mod calendar;
pub mod chain;
pub mod config;
pub mod config_doc;
pub mod error;
pub mod exchanges;
pub mod export;
pub mod holdings;
pub mod http;
pub mod nav;
pub mod resolve;
pub mod secrets;
pub mod store;
pub mod traits;
pub mod types;
pub mod update;
mod xml;
pub mod yahoo;

pub use calendar::TomlCalendar;
pub use chain::{Attempt, AttemptOutcome, ChainResult, HoldingsChain, describe as describe_attempts};
pub use config::{AlertConfig, Config, CountryProxies, Credentials, FundConfig, Language, Secret, UpdateConfig};
pub use config_doc::{
    ConfigDocument, CredentialEntry, CredentialKey, FundEntry, MovedConfig, move_legacy_config, parse_units,
};
pub use error::{DataError, Result};
pub use nav::{NavChain, NavChainResult};
pub use store::{FinalEstimate, IntradayPoint, ResidualPart, Store};
pub use traits::{FxSource, HoldingsSource, MarketCalendar, NavSource, QuoteSource, SymbolResolver};
pub use types::*;
pub use yahoo::YahooSource;
