//! Fallback chains over holdings sources.

use std::sync::Arc;

use chrono::NaiveDate;
use fondkoll_core::HoldingsSnapshot;

use crate::traits::HoldingsSource;
use crate::types::FundQuery;

/// What happened when one source in the chain was asked.
#[derive(Debug, Clone, PartialEq)]
pub enum AttemptOutcome {
    Found {
        as_of: NaiveDate,
        holdings: usize,
        disclosed_weight: f64,
    },
    NotCovered,
    Failed(String),
    /// The configured source id is not registered (e.g. not built yet).
    UnknownSource,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Attempt {
    pub source_id: String,
    pub outcome: AttemptOutcome,
}

/// The chain's result: the chosen snapshot plus a log of every attempt, so
/// the UI can show why a source was skipped.
#[derive(Debug, Clone, Default)]
pub struct ChainResult {
    pub snapshot: Option<HoldingsSnapshot>,
    pub attempts: Vec<Attempt>,
}

/// Tries holdings sources in a configured order and returns the first hit.
#[derive(Clone, Default)]
pub struct HoldingsChain {
    sources: Vec<Arc<dyn HoldingsSource>>,
}

impl std::fmt::Debug for HoldingsChain {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.sources.iter().map(|s| s.id())).finish()
    }
}

impl HoldingsChain {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with(mut self, source: Arc<dyn HoldingsSource>) -> Self {
        self.sources.push(source);
        self
    }

    pub fn source_ids(&self) -> Vec<&str> {
        self.sources.iter().map(|s| s.id()).collect()
    }

    /// Ask the sources named in `order` one by one. Errors are recorded and
    /// the next source is tried.
    pub async fn fetch(&self, fund: &FundQuery, order: &[String]) -> ChainResult {
        let mut result = ChainResult::default();
        for entry in order {
            // `id:key` passes `key` to the source as `source_keys[id]`.
            let (id, param) = crate::nav::split_entry(entry);
            let id = id.to_owned();
            let Some(source) = self.sources.iter().find(|s| s.id() == id) else {
                result.attempts.push(Attempt {
                    source_id: id,
                    outcome: AttemptOutcome::UnknownSource,
                });
                continue;
            };
            let query;
            let fund = match param {
                Some(p) => {
                    let mut q = fund.clone();
                    q.source_keys.insert(id.clone(), p.to_owned());
                    query = q;
                    &query
                }
                None => fund,
            };
            let outcome = match source.holdings(fund).await {
                Ok(Some(snap)) => {
                    let outcome = AttemptOutcome::Found {
                        as_of: snap.as_of,
                        holdings: snap.holdings.len(),
                        disclosed_weight: snap.disclosed_weight(),
                    };
                    result.snapshot = Some(snap);
                    result.attempts.push(Attempt {
                        source_id: id.clone(),
                        outcome,
                    });
                    return result;
                }
                Ok(None) => AttemptOutcome::NotCovered,
                Err(e) => {
                    tracing::warn!(source = %id, error = %e, "holdings source failed");
                    AttemptOutcome::Failed(e.to_string())
                }
            };
            result.attempts.push(Attempt {
                source_id: id.clone(),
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
    use fondkoll_core::SourceKind;

    struct Fixed {
        id: &'static str,
        answer: fn() -> Result<Option<HoldingsSnapshot>>,
    }

    #[async_trait]
    impl HoldingsSource for Fixed {
        fn id(&self) -> &str {
            self.id
        }
        fn kind(&self) -> SourceKind {
            SourceKind::Manual
        }
        async fn holdings(&self, _fund: &FundQuery) -> Result<Option<HoldingsSnapshot>> {
            (self.answer)()
        }
    }

    fn snap() -> Result<Option<HoldingsSnapshot>> {
        Ok(Some(HoldingsSnapshot {
            fund: "SE0003299999".parse().unwrap(),
            as_of: NaiveDate::from_ymd_opt(2026, 9, 30).unwrap(),
            source: SourceKind::Manual,
            source_id: "b".into(),
            holdings: vec![],
            country_weights: Vec::new(),
            refresh: Default::default(),
        }))
    }

    #[tokio::test]
    async fn falls_through_errors_and_misses() {
        let chain = HoldingsChain::new()
            .with(Arc::new(Fixed {
                id: "a",
                answer: || Err(DataError::Config("boom".into())),
            }))
            .with(Arc::new(Fixed {
                id: "none",
                answer: || Ok(None),
            }))
            .with(Arc::new(Fixed { id: "b", answer: snap }));
        let order: Vec<String> = ["x", "a", "none", "b", "never"].iter().map(|s| s.to_string()).collect();
        let r = chain.fetch(&FundQuery::default(), &order).await;
        assert!(r.snapshot.is_some());
        let outcomes: Vec<_> = r.attempts.iter().map(|a| (a.source_id.as_str(), &a.outcome)).collect();
        assert_eq!(outcomes.len(), 4); // stops at "b"
        assert_eq!(outcomes[0], ("x", &AttemptOutcome::UnknownSource));
        assert!(matches!(outcomes[1].1, AttemptOutcome::Failed(_)));
        assert_eq!(outcomes[2], ("none", &AttemptOutcome::NotCovered));
        assert!(matches!(outcomes[3].1, AttemptOutcome::Found { holdings: 0, .. }));
    }

    struct NeedsKey;

    #[async_trait]
    impl HoldingsSource for NeedsKey {
        fn id(&self) -> &str {
            "keyed"
        }
        fn kind(&self) -> SourceKind {
            SourceKind::Regulatory
        }
        async fn holdings(&self, fund: &FundQuery) -> Result<Option<HoldingsSnapshot>> {
            match fund.key_for("keyed") {
                Some("K1") => snap(),
                _ => Ok(None),
            }
        }
    }

    #[tokio::test]
    async fn entry_parameter_becomes_source_key() {
        let chain = HoldingsChain::new().with(Arc::new(NeedsKey));
        let r = chain.fetch(&FundQuery::default(), &["keyed".into()]).await;
        assert!(r.snapshot.is_none());
        let r = chain.fetch(&FundQuery::default(), &["keyed:K1".into()]).await;
        assert!(r.snapshot.is_some());
        assert_eq!(r.attempts[0].source_id, "keyed");
    }
}
