//! AES-GCM record format. The final 16 bytes of each ciphertext are the tag.
use super::{Error, Result};
use openssl::{
    rand::rand_bytes,
    sha::sha256,
    symm::{decrypt_aead, encrypt_aead, Cipher},
};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::Path,
};
use zeroize::Zeroizing;

pub(super) type Key = Zeroizing<[u8; 32]>;

pub(super) fn generate() -> Result<Key> {
    let mut key = Key::default();
    rand_bytes(key.as_mut())?;
    Ok(key)
}

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
pub(super) enum EncryptionAlgorithm {
    Aes256Gcm,
}

pub(super) struct Blob {
    pub nonce: [u8; 12],
    pub ciphertext: Vec<u8>,
}

pub(super) fn seal(key: &Key, aad: &[u8], plain: &[u8]) -> Result<Blob> {
    let mut nonce = [0; 12];
    rand_bytes(&mut nonce)?;
    let mut tag = [0; 16];
    let mut ciphertext = encrypt_aead(
        Cipher::aes_256_gcm(),
        key.as_ref(),
        Some(&nonce),
        aad,
        plain,
        &mut tag,
    )?;
    ciphertext.extend_from_slice(&tag);
    Ok(Blob { nonce, ciphertext })
}

pub(super) fn open(key: &Key, aad: &[u8], record: &Blob) -> Result<Zeroizing<Vec<u8>>> {
    let len = record
        .ciphertext
        .len()
        .checked_sub(16)
        .ok_or(Error::Invalid)?;
    let (bytes, tag) = record.ciphertext.split_at(len);
    Ok(Zeroizing::new(decrypt_aead(
        Cipher::aes_256_gcm(),
        key.as_ref(),
        Some(&record.nonce),
        aad,
        bytes,
        tag,
    )?))
}

pub(super) trait KeyProvider: Send + Sync {
    fn id(&self) -> String;

    fn wrap(&self, owner: &str, id: &str, key: &Key) -> Result<Blob>;

    fn unwrap_key(&self, owner: &str, id: &str, blob: &Blob) -> Result<Key>;
}

pub(super) struct LocalKey(pub Key);

impl LocalKey {
    #[cfg(unix)]
    pub fn create(path: &Path) -> Result<Self> {
        use std::os::unix::fs::OpenOptionsExt;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?;
        let key = generate()?;
        file.write_all(key.as_ref())?;
        file.sync_all()?;
        if let Some(parent) = path.parent() {
            if !parent.as_os_str().is_empty() {
                File::open(parent)?.sync_all()?;
            }
        }
        Ok(Self(key))
    }

    #[cfg(not(unix))]
    pub fn create(_: &Path) -> Result<Self> {
        Err(Error::Invalid)
    }

    pub fn load(path: &Path, create: bool) -> Result<Self> {
        if create && !path.try_exists()? {
            return Self::create(path);
        }

        if !path.symlink_metadata()?.is_file() {
            return Err(Error::Invalid);
        }
        let mut file = File::open(path)?;
        let meta = file.metadata()?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if meta.permissions().mode() & 0o077 != 0 {
                return Err(Error::Invalid);
            }
        }
        if meta.len() != 32 {
            return Err(Error::Invalid);
        }
        let mut key = Key::default();
        file.read_exact(key.as_mut())?;
        Ok(Self(key))
    }

    fn context(&self, owner: &str, id: &str) -> Result<Vec<u8>> {
        Ok(serde_json::to_vec(&(
            "finpoise/key/v1",
            owner,
            id,
            self.id(),
        ))?)
    }
}

impl KeyProvider for LocalKey {
    fn id(&self) -> String {
        uuid::Uuid::from_slice(&sha256(self.0.as_ref())[..16])
            .unwrap()
            .to_string()
    }

    fn wrap(&self, owner: &str, id: &str, key: &Key) -> Result<Blob> {
        seal(&self.0, &self.context(owner, id)?, key.as_ref())
    }

    fn unwrap_key(&self, owner: &str, id: &str, blob: &Blob) -> Result<Key> {
        let raw = open(&self.0, &self.context(owner, id)?, blob)?;
        Ok(Zeroizing::new(
            raw.as_slice().try_into().map_err(|_| Error::Invalid)?,
        ))
    }
}
