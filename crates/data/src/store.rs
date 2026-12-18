//! Local SQLite storage.
//!
//! One file (WAL mode) with schema migrations applied on open. Timestamps
//! are stored as Unix seconds, dates as `YYYY-MM-DD`, and nested domain
//! values (holdings snapshots, symbol resolutions) as JSON.
//!
//! The connection sits behind a mutex; every call is short, so async
//! callers can use it directly or from `spawn_blocking` for bulk writes.

use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard};

use async_trait::async_trait;
use chrono::{DateTime, NaiveDate, TimeDelta, Utc};
use fondkoll_core::{Currency, HoldingsSnapshot, Isin, NavPoint, SecurityId, Symbol};
use rusqlite::{Connection, OptionalExtension, params};

use crate::error::{DataError, Result};
use crate::resolve::{CachedResolution, ResolutionCache};
use crate::types::{Bar, Interval, PriceHistory, TimeRange};

/// Schema migrations, applied in order. Never edit a released entry; add a
/// new one. `PRAGMA user_version` records how many have been applied.
const MIGRATIONS: &[&str] = &[
    // 1: initial schema
    "
    CREATE TABLE resolutions (
        security_id TEXT PRIMARY KEY,
        resolution  TEXT,                 -- JSON; NULL records 'not found'
        fetched_at  INTEGER NOT NULL
    );
    CREATE TABLE holdings_snapshots (
        id         INTEGER PRIMARY KEY,
        fund_isin  TEXT NOT NULL,
        source_id  TEXT NOT NULL,
        as_of      TEXT NOT NULL,
        fetched_at INTEGER NOT NULL,
        snapshot   TEXT NOT NULL,         -- JSON HoldingsSnapshot
        UNIQUE (fund_isin, source_id, as_of)
    );
    CREATE TABLE symbols (
        symbol   TEXT PRIMARY KEY,
        currency TEXT
    );
    CREATE TABLE bars (
        symbol   TEXT NOT NULL,
        interval TEXT NOT NULL,
        ts       INTEGER NOT NULL,
        close    REAL NOT NULL,
        PRIMARY KEY (symbol, interval, ts)
    ) WITHOUT ROWID;
    CREATE TABLE navs (
        fund_isin TEXT NOT NULL,
        date      TEXT NOT NULL,
        value     REAL NOT NULL,
        currency  TEXT NOT NULL,
        source_id TEXT NOT NULL,
        PRIMARY KEY (fund_isin, date)
    ) WITHOUT ROWID;
    CREATE TABLE estimates_intraday (
        fund_isin   TEXT NOT NULL,
        ts          INTEGER NOT NULL,
        nav_return  REAL NOT NULL,
        base_return REAL NOT NULL,
        fx_return   REAL NOT NULL,
        coverage    REAL NOT NULL,
        confidence  REAL NOT NULL,
        backfilled  INTEGER NOT NULL,
        PRIMARY KEY (fund_isin, ts)
    ) WITHOUT ROWID;
    CREATE TABLE estimates_final (
        fund_isin  TEXT NOT NULL,
        nav_date   TEXT NOT NULL,
        estimated  REAL NOT NULL,
        actual     REAL,
        confidence REAL NOT NULL,
        PRIMARY KEY (fund_isin, nav_date)
    ) WITHOUT ROWID;
    ",
    // 2: reference prices per valuation instant, so restarts need no refetch
    "
    CREATE TABLE reference_prices (
        ref_ts INTEGER NOT NULL,
        symbol TEXT NOT NULL,
        price  REAL,                      -- NULL: no price available
        PRIMARY KEY (ref_ts, symbol)
    ) WITHOUT ROWID;
    ",
    // 3: the modelled part of each estimate (for tuning) and replayed finals
    "
    ALTER TABLE estimates_intraday ADD COLUMN residual_weight REAL NOT NULL DEFAULT 0;
    ALTER TABLE estimates_intraday ADD COLUMN residual_return REAL NOT NULL DEFAULT 0;
    ALTER TABLE estimates_intraday ADD COLUMN residual_beta REAL NOT NULL DEFAULT 1;
    ALTER TABLE estimates_final ADD COLUMN coverage REAL NOT NULL DEFAULT 0;
    ALTER TABLE estimates_final ADD COLUMN residual_weight REAL NOT NULL DEFAULT 0;
    ALTER TABLE estimates_final ADD COLUMN residual_return REAL NOT NULL DEFAULT 0;
    ALTER TABLE estimates_final ADD COLUMN residual_beta REAL NOT NULL DEFAULT 1;
    ALTER TABLE estimates_final ADD COLUMN replayed INTEGER NOT NULL DEFAULT 0;
    ",
    // 4: fund-wide tuning factor, and days the fund published no NAV
    "
    ALTER TABLE estimates_intraday ADD COLUMN scale REAL NOT NULL DEFAULT 1;
    ALTER TABLE estimates_final ADD COLUMN scale REAL NOT NULL DEFAULT 1;
    ALTER TABLE estimates_final ADD COLUMN no_nav INTEGER NOT NULL DEFAULT 0;
    ",
    // 5: small facts the engine remembers between runs (e.g. history fetched)
    "
    CREATE TABLE meta (
        key   TEXT PRIMARY KEY,
        value TEXT NOT NULL
    ) WITHOUT ROWID;
    ",
];

/// One point of a fund's intraday estimate series.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IntradayPoint {
    pub ts: DateTime<Utc>,
    /// Estimated return since the last valuation point, in the NAV currency.
    pub nav_return: f64,
    /// The same in the base currency.
    pub base_return: f64,
    /// FX part of `base_return`.
    pub fx_return: f64,
    pub coverage: f64,
    /// Confidence without the tracking factor (`Confidence::data_score`).
    pub confidence: f64,
    /// Reconstructed after the fact from history rather than computed live.
    pub backfilled: bool,
    pub residual: ResidualPart,
    /// Fund-wide tuning factor the estimate was multiplied by.
    pub scale: f64,
}

/// The modelled part of an estimate: undisclosed weight and holdings
/// without a price, valued by a model rather than holding by holding.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ResidualPart {
    pub weight: f64,
    /// The model's return for it before tuning, in the NAV currency.
    pub raw_return: f64,
    /// Tuning factor applied: the estimate used `beta × raw_return`.
    pub beta: f64,
}

impl Default for ResidualPart {
    fn default() -> Self {
        ResidualPart {
            weight: 0.0,
            raw_return: 0.0,
            beta: 1.0,
        }
    }
}

impl ResidualPart {
    /// What the modelled part added to the estimate.
    pub fn contribution(&self) -> f64 {
        self.weight * self.beta * self.raw_return
    }
}

/// The estimate made at a valuation point and, once published, the actual
/// NAV return for the same day.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FinalEstimate {
    pub nav_date: NaiveDate,
    pub estimated: f64,
    pub actual: Option<f64>,
    /// Confidence without the tracking factor (`Confidence::data_score`).
    pub confidence: f64,
    pub coverage: f64,
    pub residual: ResidualPart,
    /// Reconstructed from price history rather than recorded live.
    pub replayed: bool,
    /// Fund-wide tuning factor `estimated` includes.
    pub scale: f64,
    /// The fund published no NAV this day; the estimate is folded into the
    /// next day that has one.
    pub no_nav: bool,
}

impl FinalEstimate {
    /// The estimate before the fund-wide tuning factor.
    pub fn unscaled(&self) -> f64 {
        if self.scale > 0.0 {
            self.estimated / self.scale
        } else {
            self.estimated
        }
    }

    /// The unscaled estimate without its modelled part.
    pub fn priced(&self) -> f64 {
        self.unscaled() - self.residual.contribution()
    }
}

#[derive(Debug)]
pub struct Store {
    conn: Mutex<Connection>,
    /// Changes to the intraday estimates through this store
    /// ([`Store::intraday_version`]).
    intraday_version: AtomicU64,
}

fn ts(t: DateTime<Utc>) -> i64 {
    t.timestamp()
}

fn from_ts(s: i64) -> rusqlite::Result<DateTime<Utc>> {
    DateTime::from_timestamp(s, 0).ok_or(rusqlite::Error::IntegralValueOutOfRange(0, s))
}

fn date(d: NaiveDate) -> String {
    d.format("%Y-%m-%d").to_string()
}

fn conv_err(col: usize, e: impl std::error::Error + Send + Sync + 'static) -> rusqlite::Error {
    rusqlite::Error::FromSqlConversionFailure(col, rusqlite::types::Type::Text, Box::new(e))
}

fn parse_date(col: usize, s: &str) -> rusqlite::Result<NaiveDate> {
    NaiveDate::parse_from_str(s, "%Y-%m-%d").map_err(|e| conv_err(col, e))
}

fn json<T: serde::Serialize>(v: &T) -> Result<String> {
    serde_json::to_string(v).map_err(|e| DataError::parse("JSON for database", e))
}

fn from_json<T: serde::de::DeserializeOwned>(s: &str) -> Result<T> {
    serde_json::from_str(s).map_err(|e| DataError::parse("JSON from database", e))
}

impl Store {
    /// Open (or create) the database file and bring the schema up to date.
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        if let Some(dir) = path.as_ref().parent()
            && !dir.as_os_str().is_empty()
        {
            std::fs::create_dir_all(dir)?;
        }
        let conn = Connection::open(path)?;
        conn.pragma_update(None, "journal_mode", "WAL")?;
        conn.pragma_update(None, "synchronous", "NORMAL")?;
        Self::init(conn)
    }

    /// Open an existing database for reading only, e.g. from the UI while the
    /// engine writes to it. Runs no migrations; fails if the file does not
    /// exist yet or its schema is newer or older than this build's.
    pub fn open_reader(path: impl AsRef<Path>) -> Result<Self> {
        use rusqlite::OpenFlags;
        // Read-write flags without CREATE, so the WAL index can be shared;
        // `query_only` then refuses any write.
        let conn = Connection::open_with_flags(
            path,
            OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX | OpenFlags::SQLITE_OPEN_URI,
        )?;
        conn.busy_timeout(std::time::Duration::from_secs(2))?;
        conn.pragma_update(None, "query_only", true)?;
        let version = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
        if version != MIGRATIONS.len() {
            return Err(DataError::Config(format!(
                "database schema version {version}, expected {}",
                MIGRATIONS.len()
            )));
        }
        Ok(Store {
            conn: Mutex::new(conn),
            intraday_version: AtomicU64::new(0),
        })
    }

    pub fn open_in_memory() -> Result<Self> {
        Self::init(Connection::open_in_memory()?)
    }

    fn init(mut conn: Connection) -> Result<Self> {
        conn.busy_timeout(std::time::Duration::from_secs(5))?;
        migrate(&mut conn)?;
        Ok(Store {
            conn: Mutex::new(conn),
            intraday_version: AtomicU64::new(0),
        })
    }

    fn conn(&self) -> MutexGuard<'_, Connection> {
        // A panic while holding the lock cannot leave SQLite inconsistent
        // (statements are atomic), so a poisoned lock is still usable.
        self.conn.lock().unwrap_or_else(|e| e.into_inner())
    }

    pub fn schema_version(&self) -> Result<usize> {
        Ok(self
            .conn()
            .query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize)
    }

    // ------------------------------------------------------------ prices

    /// Insert or replace bars; returns how many rows were written.
    pub fn put_bars(&self, h: &PriceHistory) -> Result<usize> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        if let Some(c) = h.currency {
            tx.execute(
                "INSERT INTO symbols (symbol, currency) VALUES (?1, ?2)
                 ON CONFLICT (symbol) DO UPDATE SET currency = excluded.currency",
                params![h.symbol.as_str(), c.as_str()],
            )?;
        }
        let mut n = 0;
        {
            let mut stmt =
                tx.prepare_cached("INSERT OR REPLACE INTO bars (symbol, interval, ts, close) VALUES (?1, ?2, ?3, ?4)")?;
            for b in &h.bars {
                n += stmt.execute(params![h.symbol.as_str(), h.interval.as_str(), ts(b.ts), b.close])?;
            }
        }
        tx.commit()?;
        Ok(n)
    }

    /// Stored bars in `[range.start, range.end]`, oldest first.
    pub fn bars(&self, symbol: &Symbol, interval: Interval, range: TimeRange) -> Result<PriceHistory> {
        let conn = self.conn();
        let currency = conn
            .query_row(
                "SELECT currency FROM symbols WHERE symbol = ?1",
                [symbol.as_str()],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten()
            .and_then(|c| c.parse::<Currency>().ok());
        let mut stmt = conn.prepare_cached(
            "SELECT ts, close FROM bars WHERE symbol = ?1 AND interval = ?2 AND ts BETWEEN ?3 AND ?4 ORDER BY ts",
        )?;
        let bars = stmt
            .query_map(
                params![symbol.as_str(), interval.as_str(), ts(range.start), ts(range.end)],
                |r| {
                    Ok(Bar {
                        ts: from_ts(r.get(0)?)?,
                        close: r.get(1)?,
                    })
                },
            )?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(PriceHistory {
            symbol: symbol.clone(),
            currency,
            interval,
            bars,
        })
    }

    /// Time of the newest stored bar, to know where a backfill should start.
    pub fn last_bar_time(&self, symbol: &Symbol, interval: Interval) -> Result<Option<DateTime<Utc>>> {
        let t: Option<i64> = self.conn().query_row(
            "SELECT MAX(ts) FROM bars WHERE symbol = ?1 AND interval = ?2",
            params![symbol.as_str(), interval.as_str()],
            |r| r.get(0),
        )?;
        Ok(t.and_then(|t| DateTime::from_timestamp(t, 0)))
    }

    /// Delete bars of `interval` older than `before`; returns the count.
    pub fn prune_bars(&self, interval: Interval, before: DateTime<Utc>) -> Result<usize> {
        Ok(self.conn().execute(
            "DELETE FROM bars WHERE interval = ?1 AND ts < ?2",
            params![interval.as_str(), ts(before)],
        )?)
    }

    // ------------------------------------------------------------ holdings

    /// Store a snapshot. A snapshot with the same fund, source and date
    /// replaces the earlier one.
    pub fn put_holdings(&self, snap: &HoldingsSnapshot) -> Result<()> {
        self.conn().execute(
            "INSERT INTO holdings_snapshots (fund_isin, source_id, as_of, fetched_at, snapshot)
             VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT (fund_isin, source_id, as_of)
             DO UPDATE SET fetched_at = excluded.fetched_at, snapshot = excluded.snapshot",
            params![
                snap.fund.as_str(),
                snap.source_id,
                date(snap.as_of),
                ts(Utc::now()),
                json(snap)?
            ],
        )?;
        Ok(())
    }

    /// The newest snapshot for a fund, optionally from one source only,
    /// with the time it was fetched.
    pub fn latest_holdings(
        &self,
        fund: &Isin,
        source_id: Option<&str>,
    ) -> Result<Option<(HoldingsSnapshot, DateTime<Utc>)>> {
        let row: Option<(String, i64)> = self
            .conn()
            .query_row(
                "SELECT snapshot, fetched_at FROM holdings_snapshots
                 WHERE fund_isin = ?1 AND (?2 IS NULL OR source_id = ?2)
                 ORDER BY as_of DESC, fetched_at DESC LIMIT 1",
                params![fund.as_str(), source_id],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        row.map(|(s, t)| Ok((from_json(&s)?, from_ts(t)?))).transpose()
    }

    // ------------------------------------------------------------ NAVs

    pub fn put_navs(&self, fund: &Isin, source_id: &str, navs: &[NavPoint]) -> Result<usize> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        let mut n = 0;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO navs (fund_isin, date, value, currency, source_id)
                 VALUES (?1, ?2, ?3, ?4, ?5)",
            )?;
            for p in navs {
                n += stmt.execute(params![
                    fund.as_str(),
                    date(p.date),
                    p.value,
                    p.currency.as_str(),
                    source_id
                ])?;
            }
        }
        tx.commit()?;
        Ok(n)
    }

    /// NAVs on or after `since`, oldest first.
    pub fn navs(&self, fund: &Isin, since: NaiveDate) -> Result<Vec<NavPoint>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT date, value, currency FROM navs WHERE fund_isin = ?1 AND date >= ?2 ORDER BY date",
        )?;
        let rows = stmt.query_map(params![fund.as_str(), date(since)], |r| {
            Ok(NavPoint {
                date: parse_date(0, &r.get::<_, String>(0)?)?,
                value: r.get(1)?,
                currency: r.get::<_, String>(2)?.parse().map_err(|e| conv_err(2, e))?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    pub fn latest_nav(&self, fund: &Isin) -> Result<Option<NavPoint>> {
        let conn = self.conn();
        conn.query_row(
            "SELECT date, value, currency FROM navs WHERE fund_isin = ?1 ORDER BY date DESC LIMIT 1",
            [fund.as_str()],
            |r| {
                Ok(NavPoint {
                    date: parse_date(0, &r.get::<_, String>(0)?)?,
                    value: r.get(1)?,
                    currency: r.get::<_, String>(2)?.parse().map_err(|e| conv_err(2, e))?,
                })
            },
        )
        .optional()
        .map_err(Into::into)
    }

    // ------------------------------------------------------------ reference prices

    /// Store reference prices for valuation instant `at` (`None`: not available).
    pub fn put_reference_prices(&self, at: DateTime<Utc>, prices: &[(Symbol, Option<f64>)]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO reference_prices (ref_ts, symbol, price) VALUES (?1, ?2, ?3)",
            )?;
            for (s, p) in prices {
                stmt.execute(params![ts(at), s.as_str(), p])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn reference_prices(&self, at: DateTime<Utc>) -> Result<Vec<(Symbol, Option<f64>)>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached("SELECT symbol, price FROM reference_prices WHERE ref_ts = ?1")?;
        let rows = stmt.query_map(params![ts(at)], |r| {
            Ok((Symbol::new(r.get::<_, String>(0)?), r.get(1)?))
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Drop reference prices for instants before `before`.
    pub fn prune_reference_prices(&self, before: DateTime<Utc>) -> Result<usize> {
        Ok(self
            .conn()
            .execute("DELETE FROM reference_prices WHERE ref_ts < ?1", params![ts(before)])?)
    }

    // ------------------------------------------------------------ estimates

    pub fn put_intraday(&self, fund: &Isin, points: &[IntradayPoint]) -> Result<()> {
        let mut conn = self.conn();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare_cached(
                "INSERT OR REPLACE INTO estimates_intraday
                 (fund_isin, ts, nav_return, base_return, fx_return, coverage, confidence, backfilled,
                  residual_weight, residual_return, residual_beta, scale)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
            )?;
            for p in points {
                stmt.execute(params![
                    fund.as_str(),
                    ts(p.ts),
                    p.nav_return,
                    p.base_return,
                    p.fx_return,
                    p.coverage,
                    p.confidence,
                    p.backfilled,
                    p.residual.weight,
                    p.residual.raw_return,
                    p.residual.beta,
                    p.scale
                ])?;
            }
        }
        tx.commit()?;
        self.intraday_changed();
        Ok(())
    }

    pub fn intraday(&self, fund: &Isin, range: TimeRange) -> Result<Vec<IntradayPoint>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT ts, nav_return, base_return, fx_return, coverage, confidence, backfilled,
                    residual_weight, residual_return, residual_beta, scale
             FROM estimates_intraday WHERE fund_isin = ?1 AND ts BETWEEN ?2 AND ?3 ORDER BY ts",
        )?;
        let rows = stmt.query_map(params![fund.as_str(), ts(range.start), ts(range.end)], |r| {
            Ok(IntradayPoint {
                ts: from_ts(r.get(0)?)?,
                nav_return: r.get(1)?,
                base_return: r.get(2)?,
                fx_return: r.get(3)?,
                coverage: r.get(4)?,
                confidence: r.get(5)?,
                backfilled: r.get(6)?,
                residual: ResidualPart {
                    weight: r.get(7)?,
                    raw_return: r.get(8)?,
                    beta: r.get(9)?,
                },
                scale: r.get(10)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }

    /// Thin the intraday estimates before `before` to one point per fund and
    /// `bucket` (the last one in it, so the value at the end of each slot, and
    /// before each valuation instant, stays). Returns how many were deleted.
    pub fn thin_intraday(&self, before: DateTime<Utc>, bucket: TimeDelta) -> Result<usize> {
        let b = bucket.num_seconds().max(1);
        let n = self.conn().execute(
            "DELETE FROM estimates_intraday AS e
             WHERE e.ts < ?1
               AND EXISTS (SELECT 1 FROM estimates_intraday AS later
                           WHERE later.fund_isin = e.fund_isin
                             AND later.ts > e.ts
                             AND later.ts < (e.ts / ?2 + 1) * ?2
                             AND later.ts < ?1)",
            params![ts(before), b],
        )?;
        self.intraday_changed();
        Ok(n)
    }

    /// Delete every intraday and final estimate of a fund (its valuation
    /// point changed, so they were measured from the wrong instants).
    /// Returns how many rows were deleted.
    pub fn delete_estimates(&self, fund: &Isin) -> Result<usize> {
        let conn = self.conn();
        let n = conn.execute("DELETE FROM estimates_intraday WHERE fund_isin = ?1", [fund.as_str()])?;
        self.intraday_changed();
        Ok(n + conn.execute("DELETE FROM estimates_final WHERE fund_isin = ?1", [fund.as_str()])?)
    }

    /// Delete a fund's estimates from day `from` on: the final estimates of
    /// valuation days from `from` and the intraday points from its start
    /// (UTC). Older ones are kept.
    pub fn delete_estimates_from(&self, fund: &Isin, from: NaiveDate) -> Result<usize> {
        let conn = self.conn();
        let start = from.and_time(chrono::NaiveTime::MIN).and_utc();
        let n = conn.execute(
            "DELETE FROM estimates_intraday WHERE fund_isin = ?1 AND ts >= ?2",
            params![fund.as_str(), ts(start)],
        )?;
        self.intraday_changed();
        Ok(n + conn.execute(
            "DELETE FROM estimates_final WHERE fund_isin = ?1 AND nav_date >= ?2",
            params![fund.as_str(), date(from)],
        )?)
    }

    /// A number that grows with every change to the intraday estimates made
    /// through this store, so a reader can tell that what it read before is
    /// still current.
    pub fn intraday_version(&self) -> u64 {
        self.intraday_version.load(Ordering::Acquire)
    }

    fn intraday_changed(&self) {
        self.intraday_version.fetch_add(1, Ordering::AcqRel);
    }

    /// Number of intraday points in a range.
    pub fn intraday_count(&self, fund: &Isin, range: TimeRange) -> Result<usize> {
        Ok(self.conn().query_row(
            "SELECT count(*) FROM estimates_intraday WHERE fund_isin = ?1 AND ts BETWEEN ?2 AND ?3",
            params![fund.as_str(), ts(range.start), ts(range.end)],
            |r| r.get::<_, i64>(0),
        )? as usize)
    }

    // ------------------------------------------------------------ meta

    pub fn meta(&self, key: &str) -> Result<Option<String>> {
        Ok(self
            .conn()
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> Result<()> {
        self.conn().execute(
            "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
            params![key, value],
        )?;
        Ok(())
    }

    /// Record the estimate at a valuation point. An actual already stored
    /// for that day is kept.
    pub fn put_final(&self, fund: &Isin, f: &FinalEstimate) -> Result<()> {
        self.conn().execute(
            "INSERT INTO estimates_final (fund_isin, nav_date, estimated, actual, confidence, coverage,
                                          residual_weight, residual_return, residual_beta, replayed, scale, no_nav)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)
             ON CONFLICT (fund_isin, nav_date) DO UPDATE SET
               estimated = excluded.estimated,
               confidence = excluded.confidence,
               coverage = excluded.coverage,
               residual_weight = excluded.residual_weight,
               residual_return = excluded.residual_return,
               residual_beta = excluded.residual_beta,
               replayed = excluded.replayed,
               scale = excluded.scale,
               no_nav = excluded.no_nav,
               actual = COALESCE(excluded.actual, estimates_final.actual)",
            params![
                fund.as_str(),
                date(f.nav_date),
                f.estimated,
                f.actual,
                f.confidence,
                f.coverage,
                f.residual.weight,
                f.residual.raw_return,
                f.residual.beta,
                f.replayed,
                f.scale,
                f.no_nav
            ],
        )?;
        Ok(())
    }

    /// Set the published return for a day; returns false if no estimate
    /// exists for it.
    pub fn set_actual(&self, fund: &Isin, nav_date: NaiveDate, actual: f64) -> Result<bool> {
        let n = self.conn().execute(
            "UPDATE estimates_final SET actual = ?3 WHERE fund_isin = ?1 AND nav_date = ?2",
            params![fund.as_str(), date(nav_date), actual],
        )?;
        Ok(n > 0)
    }

    pub fn finals(&self, fund: &Isin, since: NaiveDate) -> Result<Vec<FinalEstimate>> {
        let conn = self.conn();
        let mut stmt = conn.prepare_cached(
            "SELECT nav_date, estimated, actual, confidence, coverage,
                    residual_weight, residual_return, residual_beta, replayed, scale, no_nav
             FROM estimates_final
             WHERE fund_isin = ?1 AND nav_date >= ?2 ORDER BY nav_date",
        )?;
        let rows = stmt.query_map(params![fund.as_str(), date(since)], |r| {
            Ok(FinalEstimate {
                nav_date: parse_date(0, &r.get::<_, String>(0)?)?,
                estimated: r.get(1)?,
                actual: r.get(2)?,
                confidence: r.get(3)?,
                coverage: r.get(4)?,
                residual: ResidualPart {
                    weight: r.get(5)?,
                    raw_return: r.get(6)?,
                    beta: r.get(7)?,
                },
                replayed: r.get(8)?,
                scale: r.get(9)?,
                no_nav: r.get(10)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<Vec<_>>>()?)
    }
}

fn migrate(conn: &mut Connection) -> Result<()> {
    let current = conn.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
    if current > MIGRATIONS.len() {
        return Err(DataError::Config(format!(
            "database schema version {current} is newer than this build supports ({}); upgrade Fondkoll",
            MIGRATIONS.len()
        )));
    }
    for (i, sql) in MIGRATIONS.iter().enumerate().skip(current) {
        let tx = conn.transaction()?;
        tx.execute_batch(sql)?;
        tx.pragma_update(None, "user_version", (i + 1) as i64)?;
        tx.commit()?;
        tracing::info!(version = i + 1, "applied database migration");
    }
    Ok(())
}

#[async_trait]
impl ResolutionCache for Store {
    async fn get(&self, id: &SecurityId) -> Result<Option<CachedResolution>> {
        let row: Option<(Option<String>, i64)> = self
            .conn()
            .query_row(
                "SELECT resolution, fetched_at FROM resolutions WHERE security_id = ?1",
                [id.to_string()],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .optional()?;
        row.map(|(res, t)| {
            Ok(CachedResolution {
                resolution: res.as_deref().map(from_json).transpose()?,
                fetched_at: from_ts(t)?,
            })
        })
        .transpose()
    }

    async fn put(&self, id: &SecurityId, entry: CachedResolution) -> Result<()> {
        let res = entry.resolution.as_ref().map(json).transpose()?;
        self.conn().execute(
            "INSERT OR REPLACE INTO resolutions (security_id, resolution, fetched_at) VALUES (?1, ?2, ?3)",
            params![id.to_string(), res, ts(entry.fetched_at)],
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Listing, ListingKind, Resolution};
    use chrono::TimeDelta;
    use fondkoll_core::{AssetClass, Holding, SourceKind};

    fn isin() -> Isin {
        "SE0003299999".parse().unwrap()
    }

    fn t(s: i64) -> DateTime<Utc> {
        DateTime::from_timestamp(1_797_000_000 + s, 0).unwrap()
    }

    fn d(s: &str) -> NaiveDate {
        s.parse().unwrap()
    }

    #[test]
    fn migrations_run_once_and_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("fondkoll.sqlite");
        {
            let s = Store::open(&path).unwrap();
            assert_eq!(s.schema_version().unwrap(), MIGRATIONS.len());
            s.put_navs(
                &isin(),
                "test",
                &[NavPoint {
                    date: d("2026-12-11"),
                    value: 100.0,
                    currency: Currency::SEK,
                }],
            )
            .unwrap();
        }
        let s = Store::open(&path).unwrap();
        assert_eq!(s.latest_nav(&isin()).unwrap().unwrap().value, 100.0);

        // A database from a newer build is refused.
        s.conn().pragma_update(None, "user_version", 99).unwrap();
        drop(s);
        assert!(Store::open(&path).is_err());
    }

    #[test]
    fn reader_sees_writes_and_refuses_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("fondkoll.sqlite");
        assert!(Store::open_reader(&path).is_err(), "no file yet");
        let w = Store::open(&path).unwrap();
        let r = Store::open_reader(&path).unwrap();
        let nav = |v| NavPoint {
            date: d("2026-12-11"),
            value: v,
            currency: Currency::SEK,
        };
        w.put_navs(&isin(), "test", &[nav(100.0)]).unwrap();
        assert_eq!(r.latest_nav(&isin()).unwrap().unwrap().value, 100.0);
        assert!(r.put_navs(&isin(), "test", &[nav(1.0)]).is_err());
    }

    #[test]
    fn meta_and_intraday_count() {
        let s = Store::open_in_memory().unwrap();
        assert_eq!(s.meta("k").unwrap(), None);
        s.set_meta("k", "1").unwrap();
        s.set_meta("k", "2").unwrap();
        assert_eq!(s.meta("k").unwrap().as_deref(), Some("2"));
        let p = |ts| IntradayPoint {
            ts,
            nav_return: 0.0,
            base_return: 0.0,
            fx_return: 0.0,
            coverage: 1.0,
            confidence: 1.0,
            backfilled: true,
            residual: ResidualPart::default(),
            scale: 1.0,
        };
        s.put_intraday(&isin(), &[p(t(0)), p(t(60)), p(t(120))]).unwrap();
        let range = TimeRange {
            start: t(30),
            end: t(120),
        };
        assert_eq!(s.intraday_count(&isin(), range).unwrap(), 2);
    }

    #[test]
    fn intraday_version_counts_every_change() {
        let s = Store::open_in_memory().unwrap();
        let p = IntradayPoint {
            ts: t(0),
            nav_return: 0.0,
            base_return: 0.0,
            fx_return: 0.0,
            coverage: 1.0,
            confidence: 1.0,
            backfilled: false,
            residual: ResidualPart::default(),
            scale: 1.0,
        };
        let mut seen = vec![s.intraday_version()];
        s.put_intraday(&isin(), &[p]).unwrap();
        seen.push(s.intraday_version());
        s.thin_intraday(t(0), TimeDelta::minutes(15)).unwrap();
        seen.push(s.intraday_version());
        s.delete_estimates_from(&isin(), t(0).date_naive()).unwrap();
        seen.push(s.intraday_version());
        s.delete_estimates(&isin()).unwrap();
        seen.push(s.intraday_version());
        assert!(seen.windows(2).all(|w| w[0] < w[1]), "{seen:?}");
        // Reading changes nothing.
        s.intraday(
            &isin(),
            TimeRange {
                start: t(0),
                end: t(60),
            },
        )
        .unwrap();
        assert_eq!(s.intraday_version(), *seen.last().unwrap());
    }

    #[test]
    fn bars_roundtrip_and_prune() {
        let s = Store::open_in_memory().unwrap();
        let sym = Symbol::new("VOD.L");
        let h = PriceHistory {
            symbol: sym.clone(),
            currency: Some(Currency::GBP),
            interval: Interval::M1,
            bars: (0..5)
                .map(|i| Bar {
                    ts: t(i * 60),
                    close: 1.0 + i as f64,
                })
                .collect(),
        };
        assert_eq!(s.put_bars(&h).unwrap(), 5);
        // Re-inserting overlapping bars replaces them.
        let mut again = h.clone();
        again.bars = vec![Bar { ts: t(240), close: 9.0 }];
        s.put_bars(&again).unwrap();

        let range = TimeRange {
            start: t(60),
            end: t(240),
        };
        let got = s.bars(&sym, Interval::M1, range).unwrap();
        assert_eq!(got.currency, Some(Currency::GBP));
        assert_eq!(
            got.bars.iter().map(|b| b.close).collect::<Vec<_>>(),
            vec![2.0, 3.0, 4.0, 9.0]
        );
        assert!(s.bars(&sym, Interval::M5, range).unwrap().bars.is_empty());
        assert_eq!(s.last_bar_time(&sym, Interval::M1).unwrap(), Some(t(240)));
        assert_eq!(s.last_bar_time(&sym, Interval::D1).unwrap(), None);

        assert_eq!(s.prune_bars(Interval::M1, t(120)).unwrap(), 2);
        assert_eq!(
            s.bars(
                &sym,
                Interval::M1,
                TimeRange {
                    start: t(0),
                    end: t(1000)
                }
            )
            .unwrap()
            .bars
            .len(),
            3
        );
    }

    #[test]
    fn holdings_latest_by_date_and_source() {
        let s = Store::open_in_memory().unwrap();
        let snap = |as_of: &str, source: &str, n: usize| HoldingsSnapshot {
            fund: isin(),
            as_of: d(as_of),
            source: SourceKind::Regulatory,
            source_id: source.into(),
            holdings: (0..n)
                .map(|i| Holding {
                    id: None,
                    name: format!("H{i}"),
                    weight: 0.1,
                    currency: Some(Currency::SEK),
                    country: None,
                    asset_class: AssetClass::Equity,
                })
                .collect(),
            country_weights: Vec::new(),
            refresh: Default::default(),
        };
        s.put_holdings(&snap("2026-06-30", "fi_se", 2)).unwrap();
        s.put_holdings(&snap("2026-09-30", "fi_se", 3)).unwrap();
        s.put_holdings(&snap("2026-11-30", "avanza", 1)).unwrap();
        s.put_holdings(&snap("2026-09-30", "fi_se", 4)).unwrap(); // replaces

        let (latest, _) = s.latest_holdings(&isin(), None).unwrap().unwrap();
        assert_eq!(latest.source_id, "avanza");
        let (fi, fetched) = s.latest_holdings(&isin(), Some("fi_se")).unwrap().unwrap();
        assert_eq!((fi.as_of, fi.holdings.len()), (d("2026-09-30"), 4));
        assert!(Utc::now() - fetched < TimeDelta::minutes(1));
        assert!(
            s.latest_holdings(&"US0378331005".parse().unwrap(), None)
                .unwrap()
                .is_none()
        );
    }

    #[test]
    fn reference_prices_round_trip() {
        let s = Store::open_in_memory().unwrap();
        let (a, b) = (t(1000), t(2000));
        s.put_reference_prices(a, &[(Symbol::new("AAPL"), Some(190.5)), (Symbol::new("NOPE"), None)])
            .unwrap();
        s.put_reference_prices(b, &[(Symbol::new("AAPL"), Some(191.0))])
            .unwrap();
        let mut got = s.reference_prices(a).unwrap();
        got.sort_by(|x, y| x.0.as_str().cmp(y.0.as_str()));
        assert_eq!(
            got,
            vec![(Symbol::new("AAPL"), Some(190.5)), (Symbol::new("NOPE"), None)]
        );
        assert_eq!(s.prune_reference_prices(b).unwrap(), 2);
        assert!(s.reference_prices(a).unwrap().is_empty());
        assert_eq!(s.reference_prices(b).unwrap().len(), 1);
    }

    #[test]
    fn navs_and_estimates() {
        let s = Store::open_in_memory().unwrap();
        let nav = |day: &str, v: f64| NavPoint {
            date: d(day),
            value: v,
            currency: Currency::SEK,
        };
        s.put_navs(&isin(), "avanza", &[nav("2026-12-10", 100.0), nav("2026-12-11", 101.0)])
            .unwrap();
        assert_eq!(
            s.navs(&isin(), d("2026-12-11")).unwrap(),
            vec![nav("2026-12-11", 101.0)]
        );

        let p = |i: i64, backfilled| IntradayPoint {
            ts: t(i * 60),
            nav_return: 0.001 * i as f64,
            base_return: 0.002,
            fx_return: 0.001,
            coverage: 0.95,
            confidence: 0.8,
            backfilled,
            residual: ResidualPart {
                weight: 0.2,
                raw_return: 0.01,
                beta: 0.9,
            },
            scale: 1.0,
        };
        s.put_intraday(&isin(), &[p(0, true), p(1, false), p(2, false)])
            .unwrap();
        let got = s
            .intraday(
                &isin(),
                TimeRange {
                    start: t(30),
                    end: t(1000),
                },
            )
            .unwrap();
        assert_eq!(got, vec![p(1, false), p(2, false)]);

        // Thinning to 15 minutes before minute 30: of minutes 0-29 only the
        // last of each slot (14 and 29) stays; minute 30 on is untouched.
        // t(300) is on a 15-minute boundary.
        let at = |i: i64| IntradayPoint {
            ts: t(300 + i * 60),
            ..p(i, false)
        };
        let many: Vec<IntradayPoint> = (0..40).map(at).collect();
        s.put_intraday(&isin(), &many).unwrap();
        let deleted = s.thin_intraday(t(300 + 30 * 60), TimeDelta::minutes(15)).unwrap();
        // The three points above (minutes -5 to -3 here) share one slot too.
        assert_eq!(deleted, 30);
        let all = TimeRange {
            start: t(0),
            end: t(100 * 60),
        };
        let left: Vec<i64> = s
            .intraday(&isin(), all)
            .unwrap()
            .iter()
            .map(|x| (x.ts - t(300)).num_minutes())
            .collect();
        assert_eq!(left, [-3, 14, 29, 30, 31, 32, 33, 34, 35, 36, 37, 38, 39]);
        assert_eq!(s.thin_intraday(t(300 + 30 * 60), TimeDelta::minutes(15)).unwrap(), 0);

        let f = FinalEstimate {
            nav_date: d("2026-12-11"),
            estimated: 0.0123,
            actual: None,
            confidence: 0.7,
            coverage: 0.8,
            residual: ResidualPart {
                weight: 0.2,
                raw_return: 0.01,
                beta: 0.9,
            },
            replayed: true,
            scale: 1.1,
            no_nav: false,
        };
        s.put_final(&isin(), &f).unwrap();
        assert!(s.set_actual(&isin(), d("2026-12-11"), 0.0118).unwrap());
        assert!(!s.set_actual(&isin(), d("2026-12-12"), 0.0).unwrap());
        // Re-recording the estimate keeps the actual.
        s.put_final(&isin(), &FinalEstimate { estimated: 0.0125, ..f }).unwrap();
        let finals = s.finals(&isin(), d("2026-01-01")).unwrap();
        assert_eq!(finals.len(), 1);
        assert_eq!((finals[0].estimated, finals[0].actual), (0.0125, Some(0.0118)));
        assert_eq!(finals[0].residual, f.residual);
        assert!(finals[0].replayed);
        assert!((finals[0].priced() - (0.0125 / 1.1 - 0.2 * 0.9 * 0.01)).abs() < 1e-15);
        assert_eq!(finals[0].scale, 1.1);

        // A changed valuation point deletes the fund's estimates, not its NAVs.
        let left = s.intraday(&isin(), all).unwrap().len();
        assert_eq!(s.delete_estimates(&isin()).unwrap(), left + 1);
        assert!(s.intraday(&isin(), all).unwrap().is_empty());
        assert!(s.finals(&isin(), d("2026-01-01")).unwrap().is_empty());
        assert_eq!(s.navs(&isin(), d("2026-01-01")).unwrap().len(), 2);
    }

    #[tokio::test]
    async fn resolution_cache() {
        let s = Store::open_in_memory().unwrap();
        let id = SecurityId::detect("SE0000115446").unwrap();
        let missing = SecurityId::detect("US0378331005").unwrap();
        assert!(s.get(&id).await.unwrap().is_none());
        let res = Resolution {
            id: id.clone(),
            listings: vec![Listing {
                symbol: Symbol::new("VOLV-B.ST"),
                mic: Some("XSTO".into()),
                currency: Some(Currency::SEK),
                kind: ListingKind::Primary,
            }],
            name: Some("Volvo B".into()),
            security_type: None,
            source: "yahoo_search".into(),
        };
        let at = t(0);
        s.put(
            &id,
            CachedResolution {
                resolution: Some(res.clone()),
                fetched_at: at,
            },
        )
        .await
        .unwrap();
        s.put(
            &missing,
            CachedResolution {
                resolution: None,
                fetched_at: at,
            },
        )
        .await
        .unwrap();
        assert_eq!(s.get(&id).await.unwrap().unwrap().resolution, Some(res));
        let miss = s.get(&missing).await.unwrap().unwrap();
        assert_eq!((miss.resolution, miss.fetched_at), (None, at));
    }

    #[test]
    fn deleting_estimates_from_a_day_keeps_older_ones() {
        let s = Store::open_in_memory().unwrap();
        let p = |ts: &str| IntradayPoint {
            ts: ts.parse().unwrap(),
            nav_return: 0.0,
            base_return: 0.0,
            fx_return: 0.0,
            coverage: 1.0,
            confidence: 1.0,
            backfilled: true,
            residual: ResidualPart::default(),
            scale: 1.0,
        };
        s.put_intraday(&isin(), &[p("2026-09-01T23:59:00Z"), p("2026-09-02T00:00:00Z")])
            .unwrap();
        let fin = |day: &str| FinalEstimate {
            nav_date: d(day),
            estimated: 0.01,
            actual: None,
            confidence: 0.7,
            coverage: 0.8,
            residual: ResidualPart::default(),
            replayed: true,
            scale: 1.0,
            no_nav: false,
        };
        s.put_final(&isin(), &fin("2026-09-01")).unwrap();
        s.put_final(&isin(), &fin("2026-09-02")).unwrap();
        assert_eq!(s.delete_estimates_from(&isin(), d("2026-09-02")).unwrap(), 2);
        let all = TimeRange {
            start: t(-1_000_000_000),
            end: t(1_000_000_000),
        };
        let left = s.intraday(&isin(), all).unwrap();
        assert_eq!(
            left.iter().map(|p| p.ts.to_rfc3339()).collect::<Vec<_>>(),
            ["2026-09-01T23:59:00+00:00"]
        );
        let finals = s.finals(&isin(), d("2026-01-01")).unwrap();
        assert_eq!(finals.iter().map(|f| f.nav_date).collect::<Vec<_>>(), [d("2026-09-01")]);
    }
}
