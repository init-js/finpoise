//! Owner-scoped encrypted inventory. Read the index, private instrument registry and one snapshot per request.
mod crypto;
mod sqlite;

use crate::{
    inventory::{Action, Edit, Inventory, Snapshot, View},
    Demo,
};
use chrono::NaiveDate;
use crypto::{Blob, EncryptionAlgorithm, KeyProvider, LocalKey};
use finpoise_finance::Instrument;
use finpoise_market::ObservationBook;
use serde::{Deserialize, Serialize};
use sqlite::Sqlite;
use std::{future::Future, path::PathBuf};
use uuid::Uuid;
use zeroize::Zeroizing;

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("Unknown snapshot")]
    Missing,
    #[error("Inventory changed. Refresh before editing again.")]
    Conflict,
    #[error("{0}")]
    Edit(String),
    #[error("Invalid portfolio record or key")]
    Invalid,
    #[error("Portfolio database unavailable")]
    Database(#[from] rusqlite::Error),
    #[error("Portfolio file unavailable")]
    File(#[from] std::io::Error),
    #[error("Portfolio operation failed")]
    Worker(#[from] tokio::task::JoinError),
    #[error("Portfolio authentication failed")]
    Crypto(#[from] openssl::error::ErrorStack),
    #[error("Invalid portfolio format")]
    Format(#[from] serde_json::Error),
}

type Result<T> = std::result::Result<T, Error>;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Header {
    version: u8,
    algorithm: EncryptionAlgorithm,
    owner: String,
    index: usize,
    date: NaiveDate,
    created_at: i64,
    status: String,
    revision: u64,
    key_id: String,
}

#[derive(Serialize, Deserialize)]
struct Document {
    version: u8,
    snapshot: Snapshot,
    // Embed exact fixture observations until a durable market archive exists.
    market: ObservationBook,
}

struct Row {
    registry_update: Option<Blob>,
    header: Header,
    blob: Blob,
}

struct Loaded {
    dates: Vec<NaiveDate>,
    revision: u64,
    wrapped: Blob,
    registry: Option<Blob>,
    row: Row,
}

/// A backend returns a consistent index and selected row, and atomically
/// compares the inventory revision on write. No plaintext holdings cross this boundary.
trait Records: Send + Sync {
    fn load(
        &self,
        owner: String,
        index: Option<usize>,
    ) -> impl Future<Output = Result<Option<Loaded>>> + Send;

    fn save(&self, row: Row, initial_key: Option<Blob>) -> impl Future<Output = Result<()>> + Send;
}

const REVISION_LIMIT: u64 = 1 << 24;

struct Encrypted<'a, R, K> {
    records: &'a R,
    keys: &'a K,
    seed: &'a Demo,
}

pub struct Store {
    records: Sqlite,
    keys: LocalKey,
    seed: Demo,
}

impl Store {
    pub async fn open(dir: PathBuf, key_path: PathBuf, seed: Demo) -> Result<Self> {
        let (records, keys) =
            tokio::task::spawn_blocking(move || Sqlite::open(&dir, &key_path)).await??;
        Ok(Self {
            records,
            keys,
            seed,
        })
    }

    pub fn memory(seed: Demo) -> Result<Self> {
        let keys = LocalKey(crypto::generate()?);
        Ok(Self {
            records: Sqlite::memory(&keys)?,
            keys,
            seed,
        })
    }

    /// Offline maintenance. Supply a fresh path and reopen workers with that path
    /// after success. Retain the prior file separately for older backups.
    pub async fn rotate_master_key(self, new_path: PathBuf) -> Result<()> {
        self.records.rewrap(self.keys, new_path).await
    }

    fn encrypted(&self) -> Encrypted<'_, Sqlite, LocalKey> {
        Encrypted {
            records: &self.records,
            keys: &self.keys,
            seed: &self.seed,
        }
    }

    pub async fn view(&self, owner: Uuid, index: Option<usize>) -> Result<View> {
        self.encrypted()
            .access(owner.to_string(), index, None)
            .await
    }

    pub async fn edit(&self, owner: Uuid, edit: Edit) -> Result<View> {
        let index = (!matches!(edit.action, Action::Copy { .. })).then_some(edit.index);
        self.encrypted()
            .access(owner.to_string(), index, Some(edit))
            .await
    }
}

impl<R: Records, K: KeyProvider> Encrypted<'_, R, K> {
    async fn seed_owner(&self, owner: String) -> Result<()> {
        let key = crypto::generate()?;
        let key_id = Uuid::new_v4().to_string();
        let wrapped = self.keys.wrap(&owner, &key_id, &key)?;
        let inventory = Inventory::new(self.seed.clone());
        let header = Header {
            owner,
            index: 0,
            date: self.seed.holdings.observed_on,
            created_at: chrono::Utc::now().timestamp(),
            status: "draft".into(),
            revision: 0,
            key_id,
            version: 1,
            algorithm: EncryptionAlgorithm::Aes256Gcm,
        };
        let row = encode(header, &key, inventory, 0)?;
        match self.records.save(row, Some(wrapped)).await {
            // Another worker may have initialized this owner first.
            Err(Error::Conflict) => Ok(()),
            result => result,
        }
    }

    async fn access(
        &self,
        owner: String,
        index: Option<usize>,
        edit: Option<Edit>,
    ) -> Result<View> {
        let loaded = match self.records.load(owner.clone(), index).await? {
            Some(data) => data,
            None => {
                self.seed_owner(owner.clone()).await?;
                self.records
                    .load(owner.clone(), index)
                    .await?
                    .ok_or(Error::Invalid)?
            }
        };
        let Loaded {
            mut dates,
            revision,
            wrapped,
            registry,
            row: Row {
                mut header, blob, ..
            },
        } = loaded;
        let key = self.keys.unwrap_key(&owner, &header.key_id, &wrapped)?;
        let registry_aad =
            serde_json::to_vec(&("finpoise/instruments/v1", &owner, &header.key_id))?;
        let custom: Vec<Instrument> = match registry {
            Some(record) => serde_json::from_slice(&crypto::open(&key, &registry_aad, &record)?)?,
            None => vec![],
        };
        let plain = crypto::open(&key, &serde_json::to_vec(&header)?, &blob)?;
        let doc: Document = serde_json::from_slice(&plain)?;
        if doc.version != 1
            || header.version != 1
            || header.status != "draft"
            || header.owner != owner
            || header.revision > revision
            || revision >= REVISION_LIMIT
        {
            return Err(Error::Invalid);
        }
        let custom_count = custom.len();
        let mut inventory =
            Inventory::from_snapshot(doc.snapshot, doc.market, revision as u32, custom);
        let mut view = if let Some(mut edit) = edit {
            if revision + 1 >= REVISION_LIMIT {
                return Err(Error::Invalid);
            }
            if edit.revision != revision {
                return Err(Error::Conflict);
            }
            if edit.index >= dates.len() {
                return Err(Error::Missing);
            }
            edit.index = 0;
            let mut result = inventory.edit(edit).map_err(Error::Edit)?;
            if result.index == 1 {
                header.index = dates.len();
                header.created_at = chrono::Utc::now().timestamp();
                header.date = result.dates[1];
                dates.push(header.date);
            }
            header.revision = result.revision;
            let mut row = encode(header, &key, inventory, result.index)?;
            if result.custom.len() != custom_count {
                let bytes = Zeroizing::new(serde_json::to_vec(&result.custom)?);
                row.registry_update = Some(crypto::seal(&key, &registry_aad, &bytes)?);
            }
            result.index = row.header.index;
            self.records.save(row, None).await?;

            result
        } else {
            let mut result = inventory.view(None).map_err(|_| Error::Invalid)?;
            result.index = header.index;
            result
        };
        view.dates = dates;
        Ok(view)
    }
}

fn encode(header: Header, key: &crypto::Key, inventory: Inventory, index: usize) -> Result<Row> {
    let (snapshot, market) = inventory.into_snapshot(index);
    let doc = Document {
        version: 1,
        snapshot,
        market,
    };
    let plain = Zeroizing::new(serde_json::to_vec(&doc)?);
    let blob = crypto::seal(key, &serde_json::to_vec(&header)?, &plain)?;
    Ok(Row {
        header,
        blob,
        registry_update: None,
    })
}
