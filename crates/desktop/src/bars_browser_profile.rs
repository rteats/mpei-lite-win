//! Ephemeral WebView2 profiles and durable cleanup, independent of COM.
use std::{
    io,
    path::PathBuf,
    time::{Duration, Instant},
};

/// A directory itself is the durable cleanup intent, under the application's
/// per-user data root. A lease also serializes other processes using that root.
pub(crate) struct Profile {
    pub(crate) directory: PathBuf,
    _lease: std::fs::File,
}

impl Profile {
    pub(crate) fn open() -> io::Result<Self> {
        let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?)
            .join("MPEI Lite Win")
            .join("browser-private-v1");
        Self::open_at(&base)
    }

    fn open_at(base: &std::path::Path) -> io::Result<Self> {
        std::fs::create_dir_all(base)?;
        let lease = lock(base)?;
        sweep(base)?;
        let directory = tempfile::Builder::new()
            .prefix("session-")
            .tempdir_in(base)?
            .keep();
        Ok(Self {
            directory,
            _lease: lease,
        })
    }

    pub(crate) fn clean(&self) -> io::Result<()> {
        remove_profile(&self.directory)
    }
}

pub(crate) fn purge(base: &std::path::Path) -> io::Result<()> {
    // At logout the cancelling STA may still own the profile. Wait only
    // on the blocking vault worker, and quarantine if release is uncertain.
    let deadline = Instant::now() + Duration::from_secs(2);
    let _lease = loop {
        match lock(base) {
            Ok(lease) => break lease,
            Err(error) if error.kind() == io::ErrorKind::NotFound && !base.exists() => {
                return Ok(());
            }
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock && Instant::now() < deadline =>
            {
                std::thread::sleep(Duration::from_millis(40))
            }
            Err(error) => return Err(error),
        }
    };
    sweep(base)
}

fn lock(base: &std::path::Path) -> io::Result<std::fs::File> {
    use std::{fs, os::windows::fs::MetadataExt};
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
    if fs::symlink_metadata(base)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
        return Err(io::ErrorKind::PermissionDenied.into());
    }
    let lease = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(base.join("lease"))?;
    lease.try_lock().map_err(io::Error::from)?;
    Ok(lease)
}

fn sweep(base: &std::path::Path) -> io::Result<()> {
    for entry in std::fs::read_dir(base)? {
        let entry = entry?;
        if entry.file_name().to_string_lossy().starts_with("session-") {
            remove_profile(&entry.path())?;
        }
    }
    Ok(())
}

fn remove_profile(path: &std::path::Path) -> io::Result<()> {
    // WebView2 utility processes and NTFS can briefly retain handles after the
    // browser exits. Allow those to drain, but don't treat a locked file as
    // absent. This is only called on the browser worker, while holding the lease.
    let mut pause = Duration::from_millis(40);
    let deadline = Instant::now() + Duration::from_secs(2);
    loop {
        // remove_dir_all does not follow directory symlinks or junctions on Windows.
        match std::fs::remove_dir_all(path) {
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(err)
                if (err.kind() == io::ErrorKind::PermissionDenied
                    || matches!(err.raw_os_error(), Some(32 | 33 | 145)))
                    && Instant::now() < deadline =>
            {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_millis(250));
            }
            result => return result,
        }
    }
}
