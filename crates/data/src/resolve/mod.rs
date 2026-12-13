//! Security identifier → tradable listing resolution.
//!
//! [`CompositeResolver`] combines, in order:
//! 1. manual overrides from config,
//! 2. identifiers that already are provider symbols,
//! 3. the resolution cache,
//! 4. Yahoo search by ISIN (best at finding the primary listing),
//! 5. OpenFIGI (CUSIP/SEDOL/FIGI and anything Yahoo missed).
//!
//! Results, including "not found", are cached so each identifier is looked
//! up rarely. Failed lookups (network errors) are not cached.

pub mod openfigi;
pub mod rank;
pub mod yahoo_search;

use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use async_trait::async_trait;
use chrono::{DateTime, Utc};
use fondkoll_core::{SecurityId, Symbol};
use tokio::sync::Mutex;

pub use openfigi::OpenFigiResolver;
pub use yahoo_search::YahooSearchResolver;

use crate::error::Result;
use crate::exchanges::by_yahoo_symbol;
use crate::traits::SymbolResolver;
use crate::types::{Listing, ListingKind, Resolution, ResolveRequest};

/// A cached lookup result; `resolution: None` records "not found".
#[derive(Debug, Clone, PartialEq)]
pub struct CachedResolution {
    pub resolution: Option<Resolution>,
    pub fetched_at: DateTime<Utc>,
}

/// Persistent store for resolutions (SQLite from stage 3, memory in tests).
#[async_trait]
pub trait ResolutionCache: Send + Sync {
    async fn get(&self, id: &SecurityId) -> Result<Option<CachedResolution>>;
    async fn put(&self, id: &SecurityId, entry: CachedResolution) -> Result<()>;
}

/// In-memory [`ResolutionCache`].
#[derive(Debug, Default)]
pub struct MemoryCache {
    map: Mutex<HashMap<SecurityId, CachedResolution>>,
}

#[async_trait]
impl ResolutionCache for MemoryCache {
    async fn get(&self, id: &SecurityId) -> Result<Option<CachedResolution>> {
        Ok(self.map.lock().await.get(id).cloned())
    }

    async fn put(&self, id: &SecurityId, entry: CachedResolution) -> Result<()> {
        self.map.lock().await.insert(id.clone(), entry);
        Ok(())
    }
}

/// How long cached results stay valid.
#[derive(Debug, Clone, Copy)]
pub struct CachePolicy {
    pub found_ttl: Duration,
    pub not_found_ttl: Duration,
}

impl Default for CachePolicy {
    fn default() -> Self {
        CachePolicy {
            found_ttl: Duration::from_secs(90 * 86_400),
            not_found_ttl: Duration::from_secs(7 * 86_400),
        }
    }
}

/// A listing for an identifier that is itself a provider symbol, or for a
/// configured override symbol.
fn direct_resolution(id: &SecurityId, symbol: &Symbol, source: &str) -> Resolution {
    let ex = by_yahoo_symbol(symbol.as_str());
    Resolution {
        id: id.clone(),
        listings: vec![Listing {
            symbol: symbol.clone(),
            mic: ex.map(|e| e.mic.to_owned()),
            currency: ex.map(|e| e.currency()),
            kind: ListingKind::Primary,
        }],
        name: None,
        security_type: None,
        source: source.to_owned(),
    }
}

/// The resolver the app uses. See the module docs for the order of lookups.
pub struct CompositeResolver {
    overrides: HashMap<SecurityId, Symbol>,
    cache: Arc<dyn ResolutionCache>,
    policy: CachePolicy,
    /// Tried in order; each sees only the requests still unresolved.
    resolvers: Vec<Arc<dyn SymbolResolver>>,
}

impl std::fmt::Debug for CompositeResolver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CompositeResolver")
            .field("overrides", &self.overrides.len())
            .field("resolvers", &self.resolvers.iter().map(|r| r.id()).collect::<Vec<_>>())
            .finish()
    }
}

impl CompositeResolver {
    pub fn new(cache: Arc<dyn ResolutionCache>, resolvers: Vec<Arc<dyn SymbolResolver>>) -> Self {
        CompositeResolver {
            overrides: HashMap::new(),
            cache,
            policy: CachePolicy::default(),
            resolvers,
        }
    }

    /// Manual identifier → symbol mappings from config.
    pub fn with_overrides(mut self, overrides: HashMap<SecurityId, Symbol>) -> Self {
        self.overrides = overrides;
        self
    }

    pub fn with_policy(mut self, policy: CachePolicy) -> Self {
        self.policy = policy;
        self
    }

    fn fresh(&self, entry: &CachedResolution, now: DateTime<Utc>) -> bool {
        let ttl = if entry.resolution.is_some() {
            self.policy.found_ttl
        } else {
            self.policy.not_found_ttl
        };
        (now - entry.fetched_at).to_std().is_ok_and(|age| age <= ttl)
    }
}

#[async_trait]
impl SymbolResolver for CompositeResolver {
    fn id(&self) -> &str {
        "composite"
    }

    async fn resolve(&self, requests: &[ResolveRequest]) -> Result<Vec<Option<Resolution>>> {
        let now = Utc::now();
        let mut out: Vec<Option<Resolution>> = vec![None; requests.len()];
        let mut pending: Vec<usize> = Vec::new();

        for (i, req) in requests.iter().enumerate() {
            if let Some(sym) = self.overrides.get(&req.id) {
                out[i] = Some(direct_resolution(&req.id, sym, "override"));
            } else if let SecurityId::Symbol(sym) = &req.id {
                out[i] = Some(direct_resolution(&req.id, sym, "symbol"));
            } else if let Some(hit) = self.cache.get(&req.id).await?.filter(|c| self.fresh(c, now)) {
                out[i] = hit.resolution;
            } else {
                pending.push(i);
            }
        }

        // Positions each resolver answered without error (found or not).
        let mut answered = vec![false; requests.len()];
        for resolver in &self.resolvers {
            let todo: Vec<usize> = pending.iter().copied().filter(|&i| out[i].is_none()).collect();
            if todo.is_empty() {
                break;
            }
            let batch: Vec<ResolveRequest> = todo.iter().map(|&i| requests[i].clone()).collect();
            match resolver.resolve(&batch).await {
                Ok(results) => {
                    for (&i, r) in todo.iter().zip(results) {
                        answered[i] = true;
                        if r.is_some() {
                            out[i] = r;
                        }
                    }
                }
                Err(e) => tracing::warn!(resolver = resolver.id(), error = %e, "symbol resolver failed"),
            }
        }

        for &i in &pending {
            // Cache hits and confirmed misses; skip positions where every
            // resolver failed, so they are retried next time.
            if out[i].is_some() || answered[i] {
                let entry = CachedResolution {
                    resolution: out[i].clone(),
                    fetched_at: now,
                };
                self.cache.put(&requests[i].id, entry).await?;
            }
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::DataError;
    use std::sync::atomic::{AtomicUsize, Ordering};

    /// Resolves ISINs starting with `prefix` to `<ISIN>.TEST`, counting calls.
    struct Fake {
        id: &'static str,
        prefix: &'static str,
        calls: AtomicUsize,
        fail: bool,
    }

    impl Fake {
        fn new(id: &'static str, prefix: &'static str) -> Arc<Self> {
            Arc::new(Fake {
                id,
                prefix,
                calls: AtomicUsize::new(0),
                fail: false,
            })
        }
    }

    #[async_trait]
    impl SymbolResolver for Fake {
        fn id(&self) -> &str {
            self.id
        }
        async fn resolve(&self, reqs: &[ResolveRequest]) -> Result<Vec<Option<Resolution>>> {
            self.calls.fetch_add(reqs.len(), Ordering::SeqCst);
            if self.fail {
                return Err(DataError::Config("down".into()));
            }
            Ok(reqs
                .iter()
                .map(|r| {
                    let s = r.id.as_isin()?.to_string();
                    s.starts_with(self.prefix).then(|| {
                        let mut res = direct_resolution(&r.id, &Symbol::new(format!("{s}.TEST")), self.id);
                        res.source = self.id.to_owned();
                        res
                    })
                })
                .collect())
        }
    }

    fn req(s: &str) -> ResolveRequest {
        ResolveRequest::new(SecurityId::detect(s).unwrap())
    }

    #[tokio::test]
    async fn order_overrides_cache_and_fallback() {
        let yahoo = Fake::new("yahoo", "SE");
        let figi = Fake::new("figi", "US");
        let cache = Arc::new(MemoryCache::default());
        let mut overrides = HashMap::new();
        overrides.insert(SecurityId::detect("TW0002330008").unwrap(), Symbol::new("2330.TW"));
        let r = CompositeResolver::new(cache.clone(), vec![yahoo.clone(), figi.clone()]).with_overrides(overrides);

        let reqs = vec![
            req("SE0000115446"),
            req("US0378331005"),
            req("TW0002330008"),
            req("JP3371200001"),
            ResolveRequest::new(SecurityId::Symbol(Symbol::new("ES=F"))),
        ];
        let out = r.resolve(&reqs).await.unwrap();
        assert_eq!(out[0].as_ref().unwrap().source, "yahoo");
        assert_eq!(out[1].as_ref().unwrap().source, "figi");
        let tw = out[2].as_ref().unwrap();
        assert_eq!(tw.source, "override");
        assert_eq!(tw.primary().unwrap().mic.as_deref(), Some("XTAI"));
        assert!(out[3].is_none());
        assert_eq!(out[4].as_ref().unwrap().source, "symbol");
        // Yahoo saw 3 ISINs, OpenFIGI only the 2 Yahoo missed.
        assert_eq!(yahoo.calls.load(Ordering::SeqCst), 3);
        assert_eq!(figi.calls.load(Ordering::SeqCst), 2);

        // Second round: everything comes from the cache, including the miss.
        let out2 = r.resolve(&reqs).await.unwrap();
        assert_eq!(out, out2);
        assert_eq!(yahoo.calls.load(Ordering::SeqCst), 3);
        assert_eq!(figi.calls.load(Ordering::SeqCst), 2);
    }

    #[tokio::test]
    async fn failures_are_not_cached_and_expired_entries_refetch() {
        let failing = Arc::new(Fake {
            id: "down",
            prefix: "SE",
            calls: AtomicUsize::new(0),
            fail: true,
        });
        let cache = Arc::new(MemoryCache::default());
        let r = CompositeResolver::new(cache.clone(), vec![failing.clone()]);
        let reqs = vec![req("SE0000115446")];
        assert!(r.resolve(&reqs).await.unwrap()[0].is_none());
        assert!(cache.get(&reqs[0].id).await.unwrap().is_none());

        // An expired negative entry is looked up again.
        let ok = Fake::new("ok", "SE");
        cache
            .put(
                &reqs[0].id,
                CachedResolution {
                    resolution: None,
                    fetched_at: Utc::now() - chrono::Duration::days(30),
                },
            )
            .await
            .unwrap();
        let r = CompositeResolver::new(cache.clone(), vec![ok.clone()]);
        assert!(r.resolve(&reqs).await.unwrap()[0].is_some());
        assert_eq!(ok.calls.load(Ordering::SeqCst), 1);
    }
}

#[cfg(test)]
mod live {
    use super::*;
    use crate::http::{BROWSER_USER_AGENT, client};

    /// Against the real Yahoo and OpenFIGI APIs.
    /// Run with `cargo test -p fondkoll-data -- --ignored`.
    #[tokio::test]
    #[ignore = "calls Yahoo and OpenFIGI"]
    async fn live_resolution() {
        let http = client(BROWSER_USER_AGENT).unwrap();
        let r = CompositeResolver::new(
            Arc::new(MemoryCache::default()),
            vec![
                Arc::new(YahooSearchResolver::new(http.clone())),
                Arc::new(OpenFigiResolver::new(http, None)),
            ],
        );
        let cases = [
            ("SE0000115446", "VOLV-B.ST"),
            ("TW0002330008", "2330.TW"),
            ("US0846707026", "BRK-B"),
            ("KYG875721634", "0700.HK"),
            ("037833100", "AAPL"), // CUSIP, via OpenFIGI
        ];
        let reqs: Vec<ResolveRequest> = cases
            .iter()
            .map(|(id, _)| ResolveRequest::new(SecurityId::detect(id).unwrap()))
            .collect();
        let out = r.resolve(&reqs).await.unwrap();
        for ((id, want), got) in cases.iter().zip(&out) {
            let got = got.as_ref().unwrap_or_else(|| panic!("{id} not resolved"));
            assert_eq!(got.primary().unwrap().symbol.as_str(), *want, "{id} via {}", got.source);
        }
    }
}
