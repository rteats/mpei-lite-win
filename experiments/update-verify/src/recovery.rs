//! Replacement proof for private synthetic scratch directories only.
use crate::{VerifyError, verify_candidate};
use ring::digest::{SHA256, digest};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::Path;
use tempfile::{NamedTempFile, TempDir};

pub(crate) const LIMIT: usize = crate::MAX_PAYLOAD;
pub(crate) const INSTALLED: &str = "installed.fixture";
const STAGED: &str = "candidate.fixture";
const BACKUP: &str = "backup.fixture";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Checkpoint {
    Staged,
    BackedUp,
    Promoted,
}

#[derive(Debug, PartialEq, Eq)]
pub enum RecoveryError {
    Authorization(VerifyError),
    Io(io::ErrorKind),
    Incoherent,
}

impl From<io::Error> for RecoveryError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.kind())
    }
}

pub struct Offer<'a> {
    pub installed_version: &'a str,
    pub public_key: &'a [u8],
    pub manifest: &'a [u8],
    pub signature: &'a [u8],
    pub payload: &'a [u8],
}

/// Only constructs a new temporary directory. No API accepts an install path.
pub struct Fixture {
    root: TempDir,
    original: [u8; 32],
}

impl Fixture {
    pub fn new(old: &[u8]) -> io::Result<Self> {
        if old.is_empty() || old.len() > LIMIT {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let root = tempfile::Builder::new()
            .prefix("mpei-replacement-proof-")
            .tempdir()?;
        let original = fingerprint(old);
        write_atomic(root.path(), INSTALLED, old)?;
        Ok(Self { root, original })
    }

    pub fn installed(&self) -> io::Result<Option<Vec<u8>>> {
        read(self.root.path(), INSTALLED)
    }

    pub fn backup(&self) -> io::Result<Option<Vec<u8>>> {
        read(self.root.path(), BACKUP)
    }

    /// Re-running with the same signed offer resumes from the visible files.
    /// The hook injects errors at operation boundaries; it does not certify
    /// persistence across a machine power loss.
    pub fn replace(
        &mut self,
        offer: Offer<'_>,
        checkpoint: impl FnMut(Checkpoint) -> io::Result<()>,
    ) -> Result<(), RecoveryError> {
        replace_at(self.root.path(), self.original, offer, checkpoint)
    }
}

pub(crate) fn replace_at(
    root: &Path,
    original: [u8; 32],
    offer: Offer<'_>,
    mut checkpoint: impl FnMut(Checkpoint) -> io::Result<()>,
) -> Result<(), RecoveryError> {
    if offer.payload.len() > LIMIT {
        return Err(RecoveryError::Io(io::ErrorKind::InvalidInput));
    }
    verify_candidate(
        offer.installed_version,
        offer.public_key,
        offer.manifest,
        offer.signature,
        offer.payload,
    )
    .map_err(RecoveryError::Authorization)?;
    let new = fingerprint(offer.payload);
    if new == original {
        return Err(RecoveryError::Incoherent);
    }

    let installed = read(root, INSTALLED)?;
    let backup = read(root, BACKUP)?;
    if backup
        .as_ref()
        .is_some_and(|bytes| fingerprint(bytes) != original)
    {
        return Err(RecoveryError::Incoherent);
    }

    if installed.as_deref() == Some(offer.payload) {
        return cleanup(root);
    }
    let old = match (installed.as_deref(), backup.as_deref()) {
        (Some(current), _) if fingerprint(current) == original => current,
        (_, Some(original)) => original,
        _ => return Err(RecoveryError::Incoherent),
    };

    // Preserve the installed file until a checked backup exists. Atomic
    // writes keep partial artifacts from being used on a retry.
    write_atomic(root, STAGED, offer.payload)?;
    checkpoint(Checkpoint::Staged)?;
    if backup.is_none() {
        write_atomic(root, BACKUP, old)?;
    }
    checkpoint(Checkpoint::BackedUp)?;
    if read(root, BACKUP)?
        .as_ref()
        .is_none_or(|bytes| fingerprint(bytes) != original)
        || read(root, STAGED)?.as_deref() != Some(offer.payload)
    {
        return Err(RecoveryError::Incoherent);
    }
    fs::rename(root.join(STAGED), root.join(INSTALLED))?;
    checkpoint(Checkpoint::Promoted)?;
    if read(root, INSTALLED)?.as_deref() != Some(offer.payload) {
        return Err(RecoveryError::Incoherent);
    }
    cleanup(root)
}

pub(crate) fn fingerprint(bytes: &[u8]) -> [u8; 32] {
    digest(&SHA256, bytes)
        .as_ref()
        .try_into()
        .expect("SHA-256 length")
}

pub(crate) fn write_atomic(root: &Path, name: &str, bytes: &[u8]) -> io::Result<()> {
    let mut tmp = NamedTempFile::new_in(root)?;
    tmp.write_all(bytes)?;
    tmp.as_file().sync_all()?;
    tmp.persist(root.join(name)).map_err(|error| error.error)?;
    Ok(())
}

pub(crate) fn read(root: &Path, name: &str) -> io::Result<Option<Vec<u8>>> {
    let path = root.join(name);
    let meta = match fs::symlink_metadata(&path) {
        Ok(meta) => meta,
        Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error),
    };
    if !meta.file_type().is_file() || meta.len() > LIMIT as u64 {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut bytes = Vec::new();
    File::open(path)?
        .take(LIMIT as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > LIMIT {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(Some(bytes))
}

fn cleanup(root: &Path) -> Result<(), RecoveryError> {
    for name in [STAGED, BACKUP] {
        match fs::remove_file(root.join(name)) {
            Ok(()) => (),
            Err(error) if error.kind() == io::ErrorKind::NotFound => (),
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

#[cfg(all(test, windows))]
mod windows_tests {
    use super::*;
    use ring::{
        rand::SystemRandom,
        signature::{Ed25519KeyPair, KeyPair},
    };
    use std::fs::OpenOptions;
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_SHARE_READ: u32 = 1;

    #[test]
    fn actual_windows_sharing_failure_preserves_both_old_copies() {
        let old = b"old synthetic Windows bytes";
        let new = b"new synthetic Windows bytes";
        let mut disk = Fixture::new(old).unwrap();
        let other = disk.root.path().join("unrelated.fixture");
        fs::write(&other, b"preserve me").unwrap();
        let lock = OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(disk.root.path().join(INSTALLED))
            .unwrap();
        let tmp = Ed25519KeyPair::generate_pkcs8(&SystemRandom::new()).unwrap();
        let key = Ed25519KeyPair::from_pkcs8(tmp.as_ref()).unwrap();
        let hash: String = fingerprint(new)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let manifest = serde_json::to_vec(&serde_json::json!({
            "schema": 1, "version": "2026.12.05.2", "asset": "MPEI-Lite-Win.exe",
            "platform": "windows-x64", "size": new.len(),
            "commit": "0123456789abcdef0123456789abcdef01234567", "sha256": hash,
        }))
        .unwrap();
        let sig = key.sign(&manifest);
        let offer = || Offer {
            installed_version: "2026.12.05.1",
            public_key: key.public_key().as_ref(),
            manifest: &manifest,
            signature: sig.as_ref(),
            payload: new,
        };
        assert!(matches!(
            disk.replace(offer(), |_| Ok(())),
            Err(RecoveryError::Io(_))
        ));
        assert_eq!(disk.installed().unwrap().as_deref(), Some(old.as_slice()));
        assert_eq!(disk.backup().unwrap().as_deref(), Some(old.as_slice()));
        drop(lock);
        disk.replace(offer(), |_| Ok(())).unwrap();
        assert_eq!(disk.installed().unwrap().as_deref(), Some(new.as_slice()));
        assert_eq!(disk.backup().unwrap(), None);
        assert_eq!(fs::read(other).unwrap(), b"preserve me");
    }
}
