//! Test-only inbox for the signed two-build Schedule rehearsal.
//! Ordinary launches do not instantiate this adapter. It has no network or
//! install operations; only the private fixture supervisor promotes builds.
use mpei_update_verify_proof::{
    consent::{Flow, OfferId, RawOffer},
    worker,
};
use ring::digest;
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
};

pub const VERSION: &str = match option_env!("MPEI_SCHEDULE_FIXTURE_VERSION") {
    Some(version) => version,
    None => "2026.12.07.1",
};

#[derive(Clone)]
pub struct Inbox {
    root: PathBuf,
    pub key: [u8; 32],
}

impl Inbox {
    pub fn from_current_install() -> io::Result<Self> {
        let root = std::env::current_dir()?.canonicalize()?;
        let temp = std::env::temp_dir().canonicalize()?;
        let executable = std::env::current_exe()?.canonicalize()?;
        if root.parent() != Some(&temp)
            || !root
                .file_name()
                .and_then(|name| name.to_str())
                .is_some_and(|name| name.starts_with("mpei-schedule-rehearsal-"))
            || executable != root.join("schedule-fixture.exe")
        {
            return Err(io::Error::other("not a disposable Schedule installation"));
        }
        let key = bytes(&root.join("trusted-public-key"), 32)?
            .try_into()
            .map_err(|_| io::Error::other("wrong public key length"))?;
        Ok(Self { root, key })
    }

    pub fn authorize(&self, mut flow: Flow, id: &OfferId) -> io::Result<()> {
        let old = bytes(&self.root.join("schedule-fixture.exe"), 64 * 1024 * 1024)?;
        let stage = flow
            .stage(id, &old)
            .map_err(|error| io::Error::other(format!("{error:?}")))?;
        worker::resume(stage.directory(), &stage.seal(), |_| Ok(()))
            .map_err(|error| io::Error::other(format!("{error:?}")))?;
        let payload = bytes(
            &stage.directory().join("installed.fixture"),
            64 * 1024 * 1024,
        )?;
        let hash = digest::digest(&digest::SHA256, &payload);
        let mut receipt = tempfile::NamedTempFile::new_in(&self.root)?;
        receipt.write_all(hash.as_ref())?;
        receipt.as_file().sync_all()?;
        receipt
            .persist_noclobber(self.root.join("approval"))
            .map_err(|error| error.error)?;
        Ok(())
    }

    pub fn offer(&self) -> io::Result<Option<RawOffer>> {
        let manifest = match bytes(&self.root.join("manifest.json"), 16 * 1024) {
            Ok(manifest) => manifest,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        Ok(Some(RawOffer {
            manifest,
            signature: bytes(&self.root.join("manifest.sig"), 64)?,
            payload: bytes(&self.root.join("candidate.exe"), 64 * 1024 * 1024)?,
        }))
    }
}

fn bytes(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.file_type().is_file() || meta.len() > max as u64 {
        return Err(io::Error::other("invalid fixture file"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::Error::other("fixture file is a reparse point"));
        }
    }
    let file = File::open(path)?;
    let mut buffer = Vec::new();
    file.take(max as u64 + 1).read_to_end(&mut buffer)?;
    if buffer.len() > max {
        return Err(io::Error::other("oversized fixture file"));
    }
    Ok(buffer)
}
