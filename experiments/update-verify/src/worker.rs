//! A process-boundary proof. The parent owns the temporary directory and
//! supplies the expected seal separately from the on-disk fixture bundle.
use crate::{
    VerifyError, hex,
    recovery::{
        Checkpoint, INSTALLED, LIMIT, Offer, RecoveryError, fingerprint, read, replace_at,
        write_atomic,
    },
    verify_candidate,
};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::Path;
use tempfile::TempDir;

const PREFIX: &str = "mpei-worker-proof-";
const JOURNAL: &str = "journal.fixture";
const MANIFEST: &str = "manifest.fixture";
const PAYLOAD: &str = "offer.fixture";
const MAX_JOURNAL: usize = 4096;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    schema: u32,
    original: [u8; 32],
    manifest_hash: [u8; 32],
    payload_hash: [u8; 32],
    installed_version: String,
    public_key: [u8; 32],
    signature_hex: String,
}

pub struct WorkerFixture {
    root: TempDir,
    seal: [u8; 32],
}

impl WorkerFixture {
    pub fn new(old: &[u8], offer: Offer<'_>) -> Result<Self, RecoveryError> {
        if old.is_empty()
            || old.len() > LIMIT
            || offer.payload.len() > LIMIT
            || old == offer.payload
        {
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
        let journal = Journal {
            schema: 1,
            original: fingerprint(old),
            manifest_hash: fingerprint(offer.manifest),
            payload_hash: fingerprint(offer.payload),
            installed_version: offer.installed_version.to_owned(),
            public_key: offer
                .public_key
                .try_into()
                .map_err(|_| RecoveryError::Authorization(VerifyError::UntrustedSignature))?,
            signature_hex: to_hex(offer.signature),
        };
        let bytes = serde_json::to_vec(&journal).map_err(|_| RecoveryError::Incoherent)?;
        let root = tempfile::Builder::new().prefix(PREFIX).tempdir()?;
        write_atomic(root.path(), INSTALLED, old)?;
        write_atomic(root.path(), MANIFEST, offer.manifest)?;
        write_atomic(root.path(), PAYLOAD, offer.payload)?;
        // Last write: an incomplete setup never acquires the parent's seal.
        write_atomic(root.path(), JOURNAL, &bytes)?;
        Ok(Self {
            root,
            seal: fingerprint(&bytes),
        })
    }

    pub fn directory(&self) -> &Path {
        self.root.path()
    }

    pub fn seal(&self) -> String {
        to_hex(&self.seal)
    }
}

/// Only reopen a disposable harness fixture. A journal or offer changed on
/// disk cannot replace the parent's independent seal or trusted key.
pub fn resume(
    directory: &Path,
    expected_seal: &str,
    checkpoint: impl FnMut(Checkpoint) -> io::Result<()>,
) -> Result<(), RecoveryError> {
    let sealed = hex::<32>(expected_seal).ok_or(RecoveryError::Incoherent)?;
    let dir_meta = std::fs::symlink_metadata(directory)?;
    if !dir_meta.file_type().is_dir() {
        return Err(RecoveryError::Io(io::ErrorKind::InvalidInput));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if dir_meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(RecoveryError::Io(io::ErrorKind::InvalidInput));
        }
    }
    let root = directory.canonicalize()?;
    let temp = std::env::temp_dir().canonicalize()?;
    if root.parent() != Some(&temp)
        || !root
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(PREFIX))
    {
        return Err(RecoveryError::Io(io::ErrorKind::InvalidInput));
    }

    let bytes = read(&root, JOURNAL)?.ok_or(RecoveryError::Incoherent)?;
    if bytes.len() > MAX_JOURNAL || fingerprint(&bytes) != sealed {
        return Err(RecoveryError::Incoherent);
    }
    let journal: Journal = serde_json::from_slice(&bytes).map_err(|_| RecoveryError::Incoherent)?;
    if journal.schema != 1 {
        return Err(RecoveryError::Incoherent);
    }
    let manifest = read(&root, MANIFEST)?.ok_or(RecoveryError::Incoherent)?;
    let payload = read(&root, PAYLOAD)?.ok_or(RecoveryError::Incoherent)?;
    if fingerprint(&manifest) != journal.manifest_hash
        || fingerprint(&payload) != journal.payload_hash
    {
        return Err(RecoveryError::Incoherent);
    }
    let signature = hex::<64>(&journal.signature_hex).ok_or(RecoveryError::Incoherent)?;
    replace_at(
        &root,
        journal.original,
        Offer {
            installed_version: &journal.installed_version,
            public_key: &journal.public_key,
            manifest: &manifest,
            signature: &signature,
            payload: &payload,
        },
        checkpoint,
    )
}

fn to_hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut buffer = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(buffer, "{byte:02x}").expect("writing to a String");
    }
    buffer
}
