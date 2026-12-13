//! Official NAV sources and the fallback chain over them.
//!
//! Chain entries are source ids, optionally with a parameter after a colon
//! (`"yahoo:0P0000XXXX.ST"`). The parameter is passed to the source as its
//! `source_keys` entry, the same as `source_keys = { yahoo = "..." }`.

pub mod avanza;
pub mod eodhd;
pub mod manual;
pub mod yahoo;

use std::sync::Arc;

use chrono::NaiveDate;
use fondkoll_core::NavPoint;

pub use avanza::AvanzaNavSource;
pub use eodhd::EodhdNavSource;
pub use manual::ManualNavSource;
pub use yahoo::YahooNavSource;

use crate::chain::{Attempt, AttemptOutcome};
use crate::traits::NavSource;
use crate::types::FundQuery;

/// NAVs from the first source in the chain that had any.
#[derive(Debug, Clone, Default)]
pub struct NavChainResult {
    pub navs: Vec<NavPoint>,
    pub source_id: Option<String>,
    pub attempts: Vec<Attempt>,
}

#[derive(Clone, Default)]
pub struct NavChain {
    sources: Vec<Arc<dyn NavSource>>,
}

impl std::fmt::Debug for NavChain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.sources.iter().map(|s| s.id())).finish()
    }
}

/// Split `"id:param"` into the id and optional parameter.
pub fn split_entry(entry: &str) -> (&str, Option<&str>) {
    match entry.split_once(':') {
        Some((id, p)) if !p.trim().is_empty() => (id.trim(), Some(p.trim())),
        Some((id, _)) => (id.trim(), None),
        None => (entry.trim(), None),
    }
}

impl NavChain {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, source: Arc<dyn NavSource>) -> Self {
        self.sources.push(source);
        self
    }

    pub fn source_ids(&self) -> Vec<&str> {
        self.sources.iter().map(|s| s.id()).collect()
    }

    /// Ask each source in `order` for NAVs since `since`; the first non-empty
    /// answer wins. Errors are recorded and the next source is tried.
    pub async fn fetch(&self, fund: &FundQuery, order: &[String], since: NaiveDate) -> NavChainResult {
        let mut result = NavChainResult::default();
        for entry in order {
            let (id, param) = split_entry(entry);
            let Some(source) = self.sources.iter().find(|s| s.id() == id) else {
                result.attempts.push(Attempt {
                    source_id: id.to_owned(),
                    outcome: AttemptOutcome::UnknownSource,
                });
                continue;
            };
            let mut query = fund.clone();
            if let Some(p) = param {
                query.source_keys.insert(id.to_owned(), p.to_owned());
            }
            let outcome = match source.navs(&query, since).await {
                Ok(navs) if !navs.is_empty() => {
                    let last = navs.iter().map(|n| n.date).max().unwrap_or(since);
                    result.attempts.push(Attempt {
                        source_id: id.to_owned(),
                        outcome: AttemptOutcome::Found {
                            as_of: last,
                            holdings: navs.len(),
                            disclosed_weight: 1.0,
                        },
                    });
                    result.navs = navs;
                    result.source_id = Some(id.to_owned());
                    return result;
                }
                Ok(_) => AttemptOutcome::NotCovered,
                Err(e) => {
                    tracing::warn!(source = id, error = %e, "NAV source failed");
                    AttemptOutcome::Failed(e.to_string())
                }
            };
            result.attempts.push(Attempt {
                source_id: id.to_owned(),
                outcome,
            });
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::{DataError, Result};
    use async_trait::async_trait;
    use fondkoll_core::Currency;

    struct Fixed {
        id: &'static str,
        navs: Result<Vec<NavPoint>>,
    }

    #[async_trait]
    impl NavSource for Fixed {
        fn id(&self) -> &str {
            self.id
        }

        async fn navs(&self, fund: &FundQuery, _since: NaiveDate) -> Result<Vec<NavPoint>> {
            // Echo the parameter back through the value, to test passing.
            if let Some(p) = fund.key_for(self.id) {
                return Ok(vec![NavPoint {
                    date: NaiveDate::from_ymd_opt(2026, 12, 11).unwrap(),
                    value: p.len() as f64,
                    currency: Currency::SEK,
                }]);
            }
            match &self.navs {
                Ok(v) => Ok(v.clone()),
                Err(e) => Err(DataError::Task(e.to_string())),
            }
        }
    }

    #[test]
    fn entries_split() {
        assert_eq!(split_entry("yahoo:0P0000.ST"), ("yahoo", Some("0P0000.ST")));
        assert_eq!(split_entry("avanza"), ("avanza", None));
        assert_eq!(split_entry("yahoo:"), ("yahoo", None));
    }

    #[tokio::test]
    async fn falls_through_and_passes_parameters() {
        let chain = NavChain::new()
            .with(Arc::new(Fixed {
                id: "broken",
                navs: Err(DataError::Task("down".into())),
            }))
            .with(Arc::new(Fixed {
                id: "empty",
                navs: Ok(vec![]),
            }));
        let q = FundQuery::isin("SE0003299999".parse().unwrap());
        let since = NaiveDate::from_ymd_opt(2026, 1, 1).unwrap();
        let order = ["broken", "missing", "empty", "empty:abc"].map(String::from);
        let r = chain.fetch(&q, &order, since).await;
        assert_eq!(r.source_id.as_deref(), Some("empty"));
        assert_eq!(r.navs[0].value, 3.0);
        let outcomes: Vec<_> = r.attempts.iter().map(|a| &a.outcome).collect();
        assert!(matches!(outcomes[0], AttemptOutcome::Failed(_)));
        assert_eq!(outcomes[1], &AttemptOutcome::UnknownSource);
        assert_eq!(outcomes[2], &AttemptOutcome::NotCovered);
    }
}
