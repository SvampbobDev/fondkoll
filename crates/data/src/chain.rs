//! Fallback chains: sources asked in a configured order until one answers.
//! [`HoldingsChain`] here and [`crate::NavChain`] share [`try_in_order`].
//!
//! Chain entries are source ids, optionally with a parameter after a colon
//! (`"yahoo:0P0000XXXX.ST"`). The parameter is passed to the source as its
//! `source_keys` entry, the same as `source_keys = { yahoo = "..." }`.

use std::sync::Arc;

use chrono::NaiveDate;
use fondkoll_core::HoldingsSnapshot;

use crate::error::Result;
use crate::traits::HoldingsSource;
use crate::types::FundQuery;

/// What happened when one source in the chain was asked.
#[derive(Debug, Clone, PartialEq)]
pub enum AttemptOutcome {
    /// It answered with `count` items (holdings or NAVs), the latest as of
    /// `as_of`.
    Found {
        as_of: NaiveDate,
        count: usize,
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

impl std::fmt::Display for Attempt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let id = &self.source_id;
        match &self.outcome {
            AttemptOutcome::Found { .. } => write!(f, "{id}"),
            AttemptOutcome::NotCovered => write!(f, "{id}: not covered"),
            AttemptOutcome::Failed(e) => write!(f, "{id}: {e}"),
            AttemptOutcome::UnknownSource => write!(f, "{id}: unknown source"),
        }
    }
}

/// Attempts as one line for logs and problems: `"a: not covered; b: …"`.
pub fn describe(attempts: &[Attempt]) -> String {
    attempts.iter().map(Attempt::to_string).collect::<Vec<_>>().join("; ")
}

/// Split `"id:param"` into the id and optional parameter.
pub fn split_entry(entry: &str) -> (&str, Option<&str>) {
    match entry.split_once(':') {
        Some((id, p)) if !p.trim().is_empty() => (id.trim(), Some(p.trim())),
        Some((id, _)) => (id.trim(), None),
        None => (entry.trim(), None),
    }
}

/// Ask the `sources` named in `order` one by one with `ask`, until one
/// answers `Some`. Errors are logged and recorded, and the next source is
/// tried. `found` gives an answer's date and item count for its attempt.
/// Returns the answer with its source id, and every attempt.
pub(crate) async fn try_in_order<S: ?Sized, T>(
    sources: &[Arc<S>],
    id_of: impl Fn(&S) -> &str,
    fund: &FundQuery,
    order: &[String],
    what: &str,
    ask: impl AsyncFn(&S, &FundQuery) -> Result<Option<T>>,
    found: impl Fn(&T) -> (NaiveDate, usize),
) -> (Option<(String, T)>, Vec<Attempt>) {
    let mut attempts = Vec::new();
    for entry in order {
        let (id, param) = split_entry(entry);
        let attempt = |outcome| Attempt {
            source_id: id.to_owned(),
            outcome,
        };
        let Some(source) = sources.iter().find(|s| id_of(s) == id) else {
            attempts.push(attempt(AttemptOutcome::UnknownSource));
            continue;
        };
        let keyed;
        let query = match param {
            Some(p) => {
                let mut q = fund.clone();
                q.source_keys.insert(id.to_owned(), p.to_owned());
                keyed = q;
                &keyed
            }
            None => fund,
        };
        match ask(source, query).await {
            Ok(Some(answer)) => {
                let (as_of, count) = found(&answer);
                attempts.push(attempt(AttemptOutcome::Found { as_of, count }));
                return (Some((id.to_owned(), answer)), attempts);
            }
            Ok(None) => attempts.push(attempt(AttemptOutcome::NotCovered)),
            Err(e) => {
                tracing::warn!(source = id, error = %e, "{what} source failed");
                attempts.push(attempt(AttemptOutcome::Failed(e.to_string())));
            }
        }
    }
    (None, attempts)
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

    /// Ask the sources named in `order` one by one for the fund's holdings;
    /// the first snapshot wins.
    pub async fn fetch(&self, fund: &FundQuery, order: &[String]) -> ChainResult {
        let (found, attempts) = try_in_order(
            &self.sources,
            |s| s.id(),
            fund,
            order,
            "holdings",
            async |s, q| s.holdings(q).await,
            |snap| (snap.as_of, snap.holdings.len()),
        )
        .await;
        ChainResult {
            snapshot: found.map(|(_, snap)| snap),
            attempts,
        }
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

    #[test]
    fn entries_split() {
        assert_eq!(split_entry("yahoo:0P0000.ST"), ("yahoo", Some("0P0000.ST")));
        assert_eq!(split_entry("avanza"), ("avanza", None));
        assert_eq!(split_entry("yahoo:"), ("yahoo", None));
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
        assert!(matches!(outcomes[3].1, AttemptOutcome::Found { count: 0, .. }));
        assert_eq!(
            describe(&r.attempts[..3]),
            "x: unknown source; a: configuration error: boom; none: not covered"
        );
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
