use super::User;
use std::future::Future;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::{self, Write},
    path::PathBuf,
    sync::Arc,
};
use tokio::task::spawn_blocking;
use webauthn_rs::prelude::Uuid;

/// Persists the user snapshot separately from time-limited authentication state.
pub trait UserStore: Send {
    /// Retain this guard across a read-modify-write operation. Isolated stores
    /// need no coordination. Shared stores must serialize competing writers.
    fn lease(&mut self) -> impl Future<Output = io::Result<Box<dyn Send>>> + Send {
        async { Ok(Box::new(()) as Box<dyn Send>) }
    }

    fn load(&self) -> impl Future<Output = io::Result<HashMap<Uuid, User>>> + Send;

    /// Atomically replace the snapshot, retaining the old one on failure.
    fn save(
        &mut self,
        users: Arc<HashMap<Uuid, User>>,
    ) -> impl Future<Output = io::Result<()>> + Send;
}

pub struct FileUserStore {
    dir: PathBuf,
}

impl FileUserStore {
    pub async fn open(dir: PathBuf) -> io::Result<Self> {
        spawn_blocking(move || {
            fs::create_dir_all(&dir)?;

            Ok(Self { dir })
        })
        .await?
    }
}

impl UserStore for FileUserStore {
    async fn lease(&mut self) -> io::Result<Box<dyn Send>> {
        let path = self.dir.join("owner.lock");
        // Never wait on a file lock in the blocking pool: the holder may
        // need the same pool to finish its write.
        let file = spawn_blocking(move || File::create(path)).await??;
        for _ in 0..100 {
            match file.try_lock() {
                Ok(()) => return Ok(Box::new(file)),
                Err(std::fs::TryLockError::Error(e)) => return Err(e),
                Err(std::fs::TryLockError::WouldBlock) => {
                    tokio::time::sleep(std::time::Duration::from_millis(10)).await
                }
            }
        }
        Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "profile store busy",
        ))
    }

    async fn load(&self) -> io::Result<HashMap<Uuid, User>> {
        let dir = self.dir.clone();
        spawn_blocking(move || {
            let path = dir.join("users.json");
            let users = match fs::read(&path) {
                Ok(bytes) => serde_json::from_slice(&bytes)?,
                Err(e) if e.kind() == io::ErrorKind::NotFound => {
                    // Preserve pre-email installations, including the WebAuthn user handle.
                    let legacy = dir.join("owner.json");
                    if legacy.try_exists()? {
                        let user: User = serde_json::from_slice(&fs::read(legacy)?)?;
                        HashMap::from([(user.id, user)])
                    } else {
                        HashMap::new()
                    }
                }
                Err(e) => return Err(e),
            };
            Ok(users)
        })
        .await?
    }

    async fn save(&mut self, users: Arc<HashMap<Uuid, User>>) -> io::Result<()> {
        let path = self.dir.join("users.json");

        spawn_blocking(move || {
            let tmp = path.with_extension("tmp");
            let mut file = File::create(&tmp)?;
            file.write_all(&serde_json::to_vec(&*users)?)?;
            file.sync_all()?;
            fs::rename(tmp, &path)
        })
        .await?
    }
}

#[cfg(test)]
impl UserStore for HashMap<Uuid, User> {
    async fn load(&self) -> io::Result<HashMap<Uuid, User>> {
        Ok(self.clone())
    }

    async fn save(&mut self, users: Arc<HashMap<Uuid, User>>) -> io::Result<()> {
        self.clone_from(&users);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn file_store_locks_migrates_and_reopens() {
        let dir = std::env::temp_dir().join(Uuid::new_v4().to_string());
        let mut store = FileUserStore::open(dir.clone()).await.unwrap();
        let guard = store.lease().await.unwrap();
        assert!(File::open(dir.join("owner.lock"))
            .unwrap()
            .try_lock()
            .is_err());
        assert!(store.load().await.unwrap().is_empty());
        let id = Uuid::nil();
        fs::write(
            dir.join("owner.json"),
            serde_json::json!({"id":id,"keys":[]}).to_string(),
        )
        .unwrap();
        let mut users = store.load().await.unwrap();
        users
            .get_mut(&id)
            .unwrap()
            .emails
            .push(crate::auth::Email::unverified("demo@example.test".into()));
        store.save(Arc::new(users)).await.unwrap();
        drop(guard);
        drop(store);
        let reopened = FileUserStore::open(dir.clone()).await.unwrap();
        assert_eq!(
            reopened.load().await.unwrap()[&id].emails[0].address,
            "demo@example.test"
        );
        drop(reopened);
        fs::remove_dir_all(dir).unwrap();
    }
}
