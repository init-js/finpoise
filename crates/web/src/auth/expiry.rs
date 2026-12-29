//! Server-only state. Never expose serialized WebAuthn ceremonies to a client.
mod otp;
mod signing;

use super::{DENIED, INTERNAL};
use axum::http::StatusCode;
pub(super) use otp::{ATTEMPTS, COOLDOWN};
use rusqlite::{params, Connection, OptionalExtension};
use serde::{de::DeserializeOwned, Serialize};
use std::{
    io,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Duration,
};
use uuid::Uuid;

#[derive(Clone, Copy)]
pub struct ExpiryPolicy {
    pub confirmation: Duration,
    pub ceremony: Duration,
    pub session: Duration,
}

impl Default for ExpiryPolicy {
    fn default() -> Self {
        Self {
            confirmation: Duration::from_secs(600),
            ceremony: Duration::from_secs(120),
            session: Duration::from_secs(3600),
        }
    }
}

impl ExpiryPolicy {
    pub fn validate(self) -> io::Result<()> {
        for ttl in [self.confirmation, self.ceremony, self.session] {
            if ttl.is_zero() || ttl.subsec_nanos() != 0 || ttl.as_millis() > u32::MAX as u128 {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "expiry must be 1 to 4294967 whole seconds",
                ));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy, PartialEq)]
pub(super) enum Kind {
    Session,
    Confirmation,
    Ceremony,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Self::Session => "session",
            Self::Confirmation => "confirmation",
            Self::Ceremony => "ceremony",
        }
    }
}

#[derive(Clone)]
pub struct ExpiryStore(Arc<Mutex<Connection>>);

impl ExpiryStore {
    pub async fn open(path: PathBuf) -> io::Result<Self> {
        tokio::task::spawn_blocking(move || {
            let mut file = std::fs::OpenOptions::new();
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                file.mode(0o600);
            }
            file.create(true).append(true).open(&path)?;
            Self::init(Connection::open(path).map_err(io::Error::other)?)
        })
        .await?
    }

    fn init(db: Connection) -> io::Result<Self> {
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS expiring (
            kind TEXT NOT NULL, id BLOB NOT NULL, payload BLOB NOT NULL, expires REAL NOT NULL,
            PRIMARY KEY(kind,id));
            CREATE INDEX IF NOT EXISTS expiry ON expiring(expires);
            CREATE TABLE IF NOT EXISTS registration_otp(
                address TEXT PRIMARY KEY, request BLOB UNIQUE NOT NULL,
                kid TEXT NOT NULL, verifier BLOB, remaining INTEGER NOT NULL,
                expires INTEGER NOT NULL, resend_at INTEGER NOT NULL);
            CREATE TABLE IF NOT EXISTS session_keys(
                kid TEXT PRIMARY KEY, secret BLOB NOT NULL CHECK(length(secret)=32),
                retain_until INTEGER NOT NULL);",
        )
        .map_err(io::Error::other)?;
        Ok(Self(Arc::new(Mutex::new(db))))
    }

    #[cfg(test)]
    pub fn memory() -> Self {
        Self::init(Connection::open_in_memory().unwrap()).unwrap()
    }

    async fn run<T: Send + 'static>(
        &self,
        op: impl FnOnce(&mut Connection) -> rusqlite::Result<T> + Send + 'static,
    ) -> Result<T, StatusCode> {
        let db = self.0.clone();
        tokio::task::spawn_blocking(move || {
            let mut db = db.lock().map_err(|_| INTERNAL)?;
            op(&mut db).map_err(|_| INTERNAL)
        })
        .await
        .map_err(|_| INTERNAL)?
    }

    async fn purge_expired(&self) -> Result<usize, StatusCode> {
        self.run(|db| {
            db.execute("DELETE FROM registration_otp WHERE resend_at<=unixepoch() AND (remaining=0 OR expires<=unixepoch())",[])?;
            db.execute("DELETE FROM session_keys WHERE substr(kid,2)<>strftime('%Y%m','now') AND retain_until<=unixepoch()",[])?;
            db.execute(
                "DELETE FROM expiring WHERE expires<=unixepoch('subsec')",
                [],
            )
        })
        .await
    }

    /// The first tick runs immediately. Concurrent workers can safely delete
    /// the same expired rows. Reads always enforce deadlines independently.
    pub async fn cleanup_loop(self, period: Duration) {
        let mut ticks = tokio::time::interval(period);
        ticks.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        loop {
            ticks.tick().await;
            if self.purge_expired().await.is_err() {
                eprintln!("Authentication cleanup failed. Retrying on the next tick.");
            }
        }
    }

    pub(super) async fn insert(
        &self,
        kind: Kind,
        id: Uuid,
        data: impl Serialize,
        ttl: Duration,
    ) -> Result<(), StatusCode> {
        let bytes = serde_json::to_vec(&data).map_err(|_| INTERNAL)?;
        let inserted = self
            .run(move |db| {
                db.execute(
                    "INSERT INTO expiring SELECT ?1,?2,?3,unixepoch('subsec')+?4
                     WHERE ?1='session' OR (SELECT count(*) FROM expiring
                         WHERE kind=?1 AND expires>unixepoch('subsec'))<64",
                    params![kind.name(), id.as_bytes(), bytes, ttl.as_secs_f64()],
                )
            })
            .await?;
        if inserted == 0 {
            return Err(StatusCode::TOO_MANY_REQUESTS);
        }
        Ok(())
    }

    // SQLite decides validity and consumes a one-shot value in one statement.
    async fn read<T: DeserializeOwned>(
        &self,
        kind: Kind,
        id: Uuid,
        consume: bool,
    ) -> Result<Option<T>, StatusCode> {
        let sql = if consume {
            "DELETE FROM expiring WHERE kind=?1 AND id=?2 AND expires>unixepoch('subsec') RETURNING payload"
        } else {
            "SELECT payload FROM expiring WHERE kind=?1 AND id=?2 AND expires>unixepoch('subsec')"
        };
        let bytes: Option<Vec<u8>> = self
            .run(move |db| {
                db.query_row(sql, params![kind.name(), id.as_bytes()], |row| row.get(0))
                    .optional()
            })
            .await?;
        bytes
            .map(|v| serde_json::from_slice(&v).map_err(|_| INTERNAL))
            .transpose()
    }

    pub(super) async fn take<T: DeserializeOwned>(
        &self,
        kind: Kind,
        id: Uuid,
    ) -> Result<T, StatusCode> {
        self.read(kind, id, true).await?.ok_or(DENIED)
    }

    pub(super) async fn session(&self, id: Uuid) -> Result<Option<Uuid>, StatusCode> {
        self.read(Kind::Session, id, false).await
    }

    #[cfg(test)]
    pub(super) async fn peek<T: DeserializeOwned>(&self, kind: Kind, id: Uuid) -> Option<T> {
        self.read(kind, id, false).await.unwrap()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn expiry_is_checked_on_read_without_waiting_for_cleanup() {
        let store = ExpiryStore::memory();
        let id = Uuid::new_v4();
        for kind in [Kind::Session, Kind::Confirmation, Kind::Ceremony] {
            store
                .insert(kind, id, id, Duration::from_secs(60))
                .await
                .unwrap();
        }
        store
            .run(|db| db.execute("UPDATE expiring SET expires=unixepoch('subsec')", []))
            .await
            .unwrap();
        assert!(store.session(id).await.unwrap().is_none());
        for kind in [Kind::Confirmation, Kind::Ceremony] {
            assert_eq!(store.take::<Uuid>(kind, id).await, Err(DENIED));
        }
    }

    #[tokio::test]
    async fn cleanup_only_deletes_expired_records_and_is_idempotent() {
        let store = ExpiryStore::memory();
        let expired = Uuid::nil();
        let active = Uuid::from_u128(1);
        for kind in [Kind::Session, Kind::Confirmation, Kind::Ceremony] {
            for id in [expired, active] {
                store
                    .insert(kind, id, id, Duration::from_secs(60))
                    .await
                    .unwrap();
            }
        }
        store
            .run(move |db| {
                db.execute(
                    "UPDATE expiring SET expires=unixepoch('subsec') WHERE id=?1",
                    [expired.as_bytes()],
                )
            })
            .await
            .unwrap();
        assert_eq!(store.purge_expired().await.unwrap(), 3);
        assert_eq!(store.purge_expired().await.unwrap(), 0);
        for kind in [Kind::Session, Kind::Confirmation, Kind::Ceremony] {
            assert_eq!(store.peek::<Uuid>(kind, active).await, Some(active));
        }
    }

    #[tokio::test]
    async fn concurrent_workers_share_revocation_and_single_use_records() {
        let path = std::env::temp_dir().join(format!("{}.sqlite3", Uuid::new_v4()));
        let a = ExpiryStore::open(path.clone()).await.unwrap();
        let key = Uuid::new_v4();
        let id = Uuid::new_v4();
        let ttl = Duration::from_secs(60);
        a.insert(Kind::Session, key, id, ttl).await.unwrap();
        drop(a);
        let a = ExpiryStore::open(path.clone()).await.unwrap();
        let b = ExpiryStore::open(path.clone()).await.unwrap();
        assert_eq!(a.session(key).await.unwrap(), Some(id));
        b.take::<Uuid>(Kind::Session, key).await.unwrap();
        assert_eq!(a.session(key).await.unwrap(), None);
        for kind in [Kind::Confirmation, Kind::Ceremony] {
            a.insert(kind, key, id, ttl).await.unwrap();
            let results = tokio::join!(a.take::<Uuid>(kind, key), b.take::<Uuid>(kind, key));
            assert!(results == (Ok(id), Err(DENIED)) || results == (Err(DENIED), Ok(id)));
        }
        drop((a, b));
        std::fs::remove_file(path).unwrap();
    }
}
