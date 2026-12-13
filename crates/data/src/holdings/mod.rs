//! Holdings sources.

pub mod fi_se;
pub mod manual;

pub use fi_se::{FiSwedenConfig, FiSwedenSource};
pub use manual::ManualHoldingsSource;
