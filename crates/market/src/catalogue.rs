//! EODHD directory acquisition and offline search. All operations are blocking.
mod eodhd;

use chrono::{DateTime, Utc};
pub use eodhd::HttpTransport;
use flate2::{read::GzDecoder, write::GzEncoder, Compression};
use rusqlite::{params, Connection, OpenFlags, OptionalExtension, TransactionBehavior};
use std::{
    io::{Read, Write},
    path::Path,
};

pub const MAX_BYTES: u64 = 64 * 1024 * 1024;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Catalogue database: {0}")]
    Db(#[from] rusqlite::Error),
    #[error("Cache I/O: {0}")]
    Io(#[from] std::io::Error),
    #[error("No cached {0} directory. Use rebuild --re-fetch to download it.")]
    Missing(&'static str),
    #[error("EODHD {0} returned HTTP {1}. No retry attempted.")]
    Http(&'static str, u16),
    #[error("EODHD {0} request failed. Check connectivity and credentials. No retry attempted.")]
    Network(&'static str),
    #[error("{0} invalid JSON or missing required field at line {1}, column {2}")]
    Json(&'static str, usize, usize),
    #[error("{0} row {1}: invalid {2}")]
    Invalid(&'static str, usize, &'static str),
    #[error("{0} directory looks incomplete ({1} listings, previously {2}). Rebuild cancelled.")]
    Incomplete(&'static str, usize, usize),
    #[error("Run symbols rebuild to upgrade the catalogue offline.")]
    NeedsMigration,
    #[error("Invalid cache path or directory selection")]
    Configuration,
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Feed {
    Toronto,
    Venture,
    Us,
}

impl Feed {
    pub const ALL: [Self; 3] = [Self::Toronto, Self::Venture, Self::Us];

    pub fn code(self) -> &'static str {
        match self {
            Self::Toronto => "TO",
            Self::Venture => "V",
            Self::Us => "US",
        }
    }

    fn venues(self) -> &'static [&'static str] {
        match self {
            Self::Toronto => &["TSX"],
            Self::Venture => &["TSXV"],
            Self::Us => &["NYSE", "NASDAQ", "NYSE ARCA"],
        }
    }
}

#[derive(Debug, PartialEq)]
pub struct Listing {
    pub symbol: String,
    pub alias: String,
    pub exchange: String,
    pub name: String,
    pub currency: String,
    pub security_type: String,
    pub isin: Option<String>,
}

pub struct Status {
    pub exchange: String,
    pub active: usize,
    pub inactive: usize,
    pub fetched: String,
    pub rebuilt: String,
    pub cached_bytes: u64,
}

pub struct Catalogue(Connection);

fn needs_migration(db: &Connection) -> Result<bool> {
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM pragma_table_info('listings') WHERE name='kind')",
        [],
        |row| row.get(0),
    )?)
}

impl Catalogue {
    pub fn read(path: &Path) -> Result<Self> {
        let db = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        if needs_migration(&db)? {
            return Err(Error::NeedsMigration);
        }
        Ok(Self(db))
    }

    /// Keep both SQLite files in rollback-journal mode so a single transaction
    /// publishes all validated listings and their corresponding compressed inputs.
    pub fn writer(path: &Path, cache: &Path) -> Result<Self> {
        let mut db = Connection::open(path)?;
        db.execute(
            "ATTACH DATABASE ? AS cache",
            [cache.to_str().ok_or(Error::Configuration)?],
        )?;
        db.execute_batch(include_str!("catalogue/schema.sql"))?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        if needs_migration(&tx)? {
            tx.execute_batch("ALTER TABLE listings RENAME COLUMN kind TO security_type")?;
        }
        tx.commit()?;
        Ok(Self(db))
    }

    /// With no transport, replay only. The timestamp records the rebuild time,
    /// never replacing the acquisition time of a replayed response.
    pub fn rebuild(
        &mut self,
        feeds: &[Feed],
        transport: Option<&dyn HttpTransport>,
        now: DateTime<Utc>,
    ) -> Result<()> {
        if feeds.is_empty()
            || feeds
                .iter()
                .enumerate()
                .any(|(i, f)| feeds[..i].contains(f))
        {
            return Err(Error::Configuration);
        }
        let tx = self
            .0
            .transaction_with_behavior(TransactionBehavior::Immediate)?;
        let at = now.to_rfc3339_opts(chrono::SecondsFormat::Secs, true);
        for &feed in feeds {
            let code = feed.code();
            let (bytes, fetched, compressed) = if let Some(http) = transport {
                let (status, body) = http.get(feed)?;
                if status != 200 {
                    return Err(Error::Http(code, status));
                }
                if body.len() as u64 > MAX_BYTES {
                    return Err(Error::Invalid(code, 0, "response size"));
                }
                let mut encoder = GzEncoder::new(Vec::new(), Compression::fast());
                encoder.write_all(&body)?;
                (body, at.clone(), encoder.finish()?)
            } else {
                let (time, gz): (String, Vec<u8>) = tx
                    .query_row(
                        "SELECT fetched,body FROM cache.responses WHERE feed=?",
                        [code],
                        |r| Ok((r.get(0)?, r.get(1)?)),
                    )
                    .optional()?
                    .ok_or(Error::Missing(code))?;
                let mut body = Vec::new();
                GzDecoder::new(&gz[..])
                    .take(MAX_BYTES + 1)
                    .read_to_end(&mut body)?;
                if body.len() as u64 > MAX_BYTES {
                    return Err(Error::Invalid(code, 0, "cache size"));
                }
                (body, time, gz)
            };
            let listings = eodhd::parse(feed, &bytes)?;
            for &venue in feed.venues() {
                let count = listings.iter().filter(|l| l.exchange == venue).count();
                let previous = tx.query_row(
                    "SELECT count(*) FROM listings WHERE exchange=? AND active=1",
                    [venue],
                    |r| r.get::<_, u32>(0),
                )? as usize;
                if count == 0 || count * 10 < previous * 9 {
                    return Err(Error::Incomplete(venue, count, previous));
                }
            }
            if transport.is_some() {
                tx.execute(
                    "INSERT OR REPLACE INTO cache.responses VALUES(?,?,?)",
                    params![code, fetched, compressed],
                )?;
            }
            tx.execute("UPDATE listings SET active=0 WHERE feed=?", [code])?;
            let mut insert = tx.prepare(include_str!("catalogue/upsert.sql"))?;
            for l in listings {
                insert.execute(params![
                    code,
                    l.exchange,
                    l.symbol,
                    l.alias,
                    l.name,
                    l.currency,
                    l.security_type,
                    l.isin
                ])?;
            }
            tx.execute(
                "INSERT OR REPLACE INTO directories VALUES(?,?,?,?)",
                params![code, fetched, at, compressed.len() as i64],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn status(&self) -> Result<Vec<Status>> {
        let mut stmt = self.0.prepare(
            "SELECT exchange,sum(active),sum(1-active),fetched,rebuilt,cached_bytes
            FROM listings JOIN directories USING(feed) GROUP BY exchange ORDER BY exchange",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(Status {
                exchange: r.get(0)?,
                active: r.get::<_, u32>(1)? as usize,
                inactive: r.get::<_, u32>(2)? as usize,
                fetched: r.get(3)?,
                rebuilt: r.get(4)?,
                cached_bytes: r.get::<_, u32>(5)?.into(),
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Resolve a selection again when saving. Never accept client-supplied
    /// listing metadata, or silently substitute a similarly named security.
    pub fn active_listing(&self, exchange: &str, alias: &str) -> Result<Option<Listing>> {
        let sql = "SELECT symbol, alias, exchange, name, currency, security_type, isin
            FROM listings WHERE active AND exchange=? AND alias=?";
        Ok(self
            .0
            .query_row(sql, params![exchange, alias], listing)
            .optional()?)
    }

    pub fn search(
        &self,
        query: &str,
        exchange: Option<&str>,
        currency: Option<&str>,
        limit: u16,
    ) -> Result<Vec<Listing>> {
        let mut stmt = self.0.prepare(include_str!("catalogue/search.sql"))?;
        let rows = stmt.query_map(
            params![query.trim().to_lowercase(), exchange, currency, limit],
            listing,
        )?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }
}

fn listing(r: &rusqlite::Row<'_>) -> rusqlite::Result<Listing> {
    Ok(Listing {
        symbol: r.get(0)?,
        alias: r.get(1)?,
        exchange: r.get(2)?,
        name: r.get(3)?,
        currency: r.get(4)?,
        security_type: r.get(5)?,
        isin: r.get(6)?,
    })
}
