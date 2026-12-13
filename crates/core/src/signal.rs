//! Price signals: how today's move of a holding is observed.

use serde::{Deserialize, Serialize};

use crate::currency::Currency;

/// How a holding's price move is known right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignalStatus {
    /// The holding's own listing is trading (or has traded since the reference).
    Live,
    /// Another listing of the same security (ADR, secondary exchange), FX-converted.
    AltListing,
    /// A related instrument (index future, country ETF) scaled by a beta.
    Proxy,
    /// Cash: its value in its own currency does not move.
    Cash,
    /// The listing's market has not opened since the reference, so its price
    /// is known to be unchanged; FX moves still apply.
    Closed,
    /// The market has traded since the reference but there is no newer price
    /// and no proxy: the price is assumed unchanged, but FX moves still apply.
    Stale,
    /// No price source at all.
    Untracked,
}

impl SignalStatus {
    /// Statuses that count towards price coverage.
    pub fn is_covered(self) -> bool {
        matches!(
            self,
            SignalStatus::Live
                | SignalStatus::AltListing
                | SignalStatus::Proxy
                | SignalStatus::Cash
                | SignalStatus::Closed
        )
    }

    /// Short label for the UI.
    pub fn label(self) -> &'static str {
        match self {
            SignalStatus::Live => "live",
            SignalStatus::AltListing => "alt listing",
            SignalStatus::Proxy => "proxy",
            SignalStatus::Cash => "cash",
            SignalStatus::Closed => "closed",
            SignalStatus::Stale => "stale",
            SignalStatus::Untracked => "untracked",
        }
    }
}

/// The observed move of a holding since the fund's reference instant.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct PriceSignal {
    pub status: SignalStatus,
    /// Price return since the reference instant, in `currency`.
    pub price_return: f64,
    /// Currency `price_return` is measured in. For an ADR this is the ADR's
    /// currency, not the underlying share's.
    pub currency: Currency,
}

impl PriceSignal {
    pub fn live(price_return: f64, currency: Currency) -> Self {
        PriceSignal {
            status: SignalStatus::Live,
            price_return,
            currency,
        }
    }

    pub fn alt_listing(price_return: f64, currency: Currency) -> Self {
        PriceSignal {
            status: SignalStatus::AltListing,
            price_return,
            currency,
        }
    }

    /// A proxy move: `beta × proxy_return`, in the proxy's currency.
    pub fn proxy(proxy_return: f64, beta: f64, currency: Currency) -> Self {
        PriceSignal {
            status: SignalStatus::Proxy,
            price_return: beta * proxy_return,
            currency,
        }
    }

    /// A listing whose market has not opened since the reference.
    pub fn closed(currency: Currency) -> Self {
        PriceSignal {
            status: SignalStatus::Closed,
            price_return: 0.0,
            currency,
        }
    }

    pub fn stale(currency: Currency) -> Self {
        PriceSignal {
            status: SignalStatus::Stale,
            price_return: 0.0,
            currency,
        }
    }

    pub fn cash(currency: Currency) -> Self {
        PriceSignal {
            status: SignalStatus::Cash,
            price_return: 0.0,
            currency,
        }
    }
}
