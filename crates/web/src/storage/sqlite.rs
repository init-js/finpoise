use super::*;
use rusqlite::{params, Connection, OptionalExtension, TransactionBehavior};
use std::{
    path::Path,
    sync::{Arc, Mutex},
};

pub(super) struct Sqlite {
    db: Arc<Mutex<Connection>>,
    master: String,
}

impl Sqlite {
    pub fn open(dir: &Path, path: &Path) -> Result<(Self, LocalKey)> {
        let db = Connection::open(dir.join("portfolio.sqlite3"))?;
        Self::init(db, |fresh| LocalKey::load(path, fresh))
    }

    pub fn memory(keys: &LocalKey) -> Result<Self> {
        Ok(Self::init(Connection::open_in_memory()?, |_| {
            Ok(LocalKey(keys.0.clone()))
        })?
        .0)
    }

    fn init(
        mut db: Connection,
        provider: impl FnOnce(bool) -> Result<LocalKey>,
    ) -> Result<(Self, LocalKey)> {
        db.busy_timeout(std::time::Duration::from_secs(5))?;
        db.execute_batch("PRAGMA foreign_keys=ON;")?;
        let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        tx.execute_batch("
        CREATE TABLE IF NOT EXISTS config(singleton INTEGER PRIMARY KEY CHECK(singleton=1), master TEXT NOT NULL);
        CREATE TABLE IF NOT EXISTS user_keys(
            owner TEXT PRIMARY KEY, key_id TEXT NOT NULL UNIQUE,
            nonce BLOB NOT NULL UNIQUE, wrapped BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS instruments(
            owner TEXT PRIMARY KEY REFERENCES user_keys(owner),
            nonce BLOB NOT NULL, ciphertext BLOB NOT NULL);
        CREATE TABLE IF NOT EXISTS snapshots(
            owner TEXT NOT NULL REFERENCES user_keys(owner),
            idx INTEGER NOT NULL, header TEXT NOT NULL,
            nonce BLOB NOT NULL, ciphertext BLOB NOT NULL,
            PRIMARY KEY(owner,idx), UNIQUE(owner,nonce));")?;
        let fresh: bool = tx.query_row(
            "SELECT NOT EXISTS(SELECT 1 FROM config) AND NOT EXISTS(SELECT 1 FROM user_keys)",
            [],
            |r| r.get(0),
        )?;
        let keys = provider(fresh)?;
        let master = keys.id();
        if fresh {
            tx.execute("INSERT INTO config VALUES(1,?)", [&master])?;
        }
        check_master(&tx, &master)?;
        tx.commit()?;
        Ok((
            Self {
                db: Arc::new(Mutex::new(db)),
                master,
            },
            keys,
        ))
    }

    pub(super) async fn rewrap(&self, old: LocalKey, path: PathBuf) -> Result<()> {
        self.run(true, move |db| {
            let next = LocalKey::create(&path)?;
            let mut stmt =
                db.prepare("SELECT owner,key_id,nonce,wrapped FROM user_keys ORDER BY owner")?;
            let records = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, String>(1)?,
                        Blob {
                            nonce: r.get(2)?,
                            ciphertext: r.get(3)?,
                        },
                    ))
                })?
                .collect::<rusqlite::Result<Vec<_>>>()?;
            for (owner, id, wrapped) in records {
                let key = old.unwrap_key(&owner, &id, &wrapped)?;
                let blob = next.wrap(&owner, &id, &key)?;
                db.execute(
                    "UPDATE user_keys SET nonce=?,wrapped=? WHERE owner=?",
                    params![blob.nonce, blob.ciphertext, owner],
                )?;
            }
            db.execute("UPDATE config SET master=? WHERE singleton=1", [next.id()])?;
            Ok(())
        })
        .await
    }

    async fn run<T: Send + 'static>(
        &self,
        write: bool,
        op: impl FnOnce(&Connection) -> Result<T> + Send + 'static,
    ) -> Result<T> {
        let db = self.db.clone();
        let master = self.master.clone();
        tokio::task::spawn_blocking(move || {
            let mut db = db.lock().map_err(|_| Error::Invalid)?;
            let tx = db.transaction_with_behavior(if write {
                TransactionBehavior::Immediate
            } else {
                TransactionBehavior::Deferred
            })?;
            check_master(&tx, &master)?;
            let result = op(&tx)?;
            tx.commit()?;
            Ok(result)
        })
        .await?
    }
}

fn check_master(db: &Connection, id: &str) -> Result<()> {
    let matches: bool =
        db.query_row("SELECT master=? FROM config WHERE singleton=1", [id], |r| {
            r.get(0)
        })?;
    if !matches {
        return Err(Error::Invalid);
    }
    Ok(())
}

impl Records for Sqlite {
    async fn load(&self, owner: String, index: Option<usize>) -> Result<Option<Loaded>> {
        self.run(false, move |db| {
            let mut stmt =
                db.prepare("SELECT idx, header FROM snapshots WHERE owner=? ORDER BY idx")?;
            let mut rows = stmt.query([&owner])?;
            let mut dates = vec![];
            let mut revision = 0;
            let mut selected = None;
            while let Some(row) = rows.next()? {
                let idx = row.get::<_, u32>(0)? as usize;
                let header: Header = serde_json::from_str(&row.get::<_, String>(1)?)?;
                if idx != dates.len() || header.index != idx || header.owner != owner {
                    return Err(Error::Invalid);
                }
                dates.push(header.date);
                revision = revision.max(header.revision);
                if index.is_none() || index == Some(idx) {
                    selected = Some(header)
                }
            }
            if dates.is_empty() {
                let exists: bool = db.query_row(
                    "SELECT EXISTS(SELECT 1 FROM user_keys WHERE owner=?)",
                    [&owner],
                    |r| r.get(0),
                )?;
                return if exists {
                    Err(Error::Invalid)
                } else {
                    Ok(None)
                };
            }
            let header = selected.ok_or(Error::Missing)?;
            let (wrapped, blob) = db.query_row(
                "SELECT k.nonce,k.wrapped,s.nonce,s.ciphertext
                FROM snapshots s JOIN user_keys k USING(owner)
                WHERE s.owner=? AND s.idx=? AND k.key_id=?",
                params![owner, header.index as i64, header.key_id],
                |r| {
                    Ok((
                        Blob {
                            nonce: r.get(0)?,
                            ciphertext: r.get(1)?,
                        },
                        Blob {
                            nonce: r.get(2)?,
                            ciphertext: r.get(3)?,
                        },
                    ))
                },
            )?;
            let registry = db
                .query_row(
                    "SELECT nonce,ciphertext FROM instruments WHERE owner=?",
                    [&owner],
                    |r| {
                        Ok(Blob {
                            nonce: r.get(0)?,
                            ciphertext: r.get(1)?,
                        })
                    },
                )
                .optional()?;
            Ok(Some(Loaded {
                registry,
                dates,
                revision,
                wrapped,
                row: Row {
                    header,
                    blob,
                    registry_update: None,
                },
            }))
        })
        .await
    }

    async fn save(&self, row: Row, initial_key: Option<Blob>) -> Result<()> {
        self.run(true, move |db| write_row(db, row, initial_key))
            .await
    }
}

fn write_row(db: &Connection, row: Row, initial_key: Option<Blob>) -> Result<()> {
    let h = &row.header;
    if let Some(key) = initial_key {
        let sql = "INSERT INTO user_keys VALUES(?,?,?,?) ON CONFLICT(owner) DO NOTHING";
        let inserted = db.execute(sql, params![h.owner, h.key_id, key.nonce, key.ciphertext])?;
        if inserted == 0 {
            return Err(Error::Conflict);
        }
    } else {
        let sql = "SELECT MAX(json_extract(header,'$.revision')) FROM snapshots WHERE owner=?";
        let previous: Option<u32> = db.query_row(sql, [&h.owner], |r| r.get(0))?;
        if previous.map(u64::from) != h.revision.checked_sub(1) {
            return Err(Error::Conflict);
        }
    }
    if let Some(registry) = row.registry_update {
        db.execute(
            "INSERT INTO instruments VALUES(?,?,?)
            ON CONFLICT(owner) DO UPDATE SET nonce=excluded.nonce,ciphertext=excluded.ciphertext",
            params![h.owner, registry.nonce, registry.ciphertext],
        )?;
    }
    let sql = "INSERT INTO snapshots VALUES(?,?,?,?,?)
        ON CONFLICT(owner,idx) DO UPDATE SET header=excluded.header,
        nonce=excluded.nonce,ciphertext=excluded.ciphertext";
    db.execute(
        sql,
        params![
            h.owner,
            h.index as i64,
            serde_json::to_string(h)?,
            row.blob.nonce,
            row.blob.ciphertext
        ],
    )?;
    Ok(())
}
