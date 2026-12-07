//! Enacts only consented, independently verified updates without elevation.
use mpei_update_verify_proof::{MAX_MANIFEST, consent::RawOffer, verify_candidate};
use ring::digest::{SHA256, digest};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{self, Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

const PREFIX: &str = ".mpei-update-";
const MAX_EXE: usize = 64 * 1024 * 1024;
const READY: &str = "worker-ready";
const STARTED: &str = "app-started";
const COMPLETE: &str = "worker-complete";
const HELPER: &str = "update-worker.exe";
const BACKUP: &str = "previous.exe";

#[derive(Clone, Copy)]
pub struct Trust {
    pub version: &'static str,
    pub key: [u8; 32],
}

impl Trust {
    pub fn from_build() -> Option<Self> {
        if !cfg!(feature = "public-schedule")
            || !(cfg!(windows) || cfg!(feature = "schedule-update-test"))
        {
            return None;
        }
        let (version, key) = if cfg!(feature = "schedule-update-test") {
            (
                option_env!("MPEI_GPUI_RELEASE_VERSION")?,
                option_env!("MPEI_GPUI_UPDATE_PUBLIC_KEY_HEX")?,
            )
        } else {
            // Keep the entire canonical identity in the binary for the offline signer.
            // black_box prevents the optimizer from retaining only its substrings.
            let identity = std::hint::black_box(option_env!("MPEI_GPUI_RELEASE_IDENTITY")?);
            let mut parts = identity.strip_prefix("MPEI-GPUI-RELEASE:")?.split(':');
            let version = parts.next()?;
            parts.next()?; // Source commit is authenticated when the release is sealed.
            (version, parts.next()?)
        };
        if key.len() != 64 || !key.bytes().all(|b| b.is_ascii_hexdigit()) {
            return None;
        }
        let mut raw = [0; 32];
        for (byte, offset) in raw.iter_mut().zip((0..64).step_by(2)) {
            *byte = u8::from_str_radix(&key[offset..offset + 2], 16).ok()?;
        }
        Some(Self { version, key: raw })
    }
}

/// Stage beside the installed executable so promotion is an atomic same-volume
/// operation. Do not close the UI until the exact worker holds our process.
pub fn handoff(offer: RawOffer, mode: Option<&Path>) -> io::Result<()> {
    let program = std::env::current_exe()?.canonicalize()?;
    let parent = program.parent().ok_or_else(invalid_stage)?;
    let dir = tempfile::Builder::new().prefix(PREFIX).tempdir_in(parent)?;
    let root = dir.path();
    let original = read_regular(&program, MAX_EXE)?;
    write_new(&root.join(BACKUP), &original)?;
    write_new(&root.join(HELPER), &original)?;
    executable(&root.join(HELPER))?;
    write_new(&root.join("update.json"), &offer.manifest)?;
    write_new(&root.join("update.json.sig"), &offer.signature)?;
    write_new(&root.join("candidate.exe"), &offer.payload)?;
    let mut command = Command::new(root.join(HELPER));
    command
        .arg("--mpei-update-worker")
        .arg(&program)
        .arg(process::id().to_string())
        .stdin(Stdio::null());
    if let Some(path) = mode {
        command.arg(path);
    }
    let mut child = command.spawn()?;
    let result = wait_for(&mut child, Duration::from_secs(8), || {
        Ok(read_regular(&root.join(READY), 32)
            .is_ok_and(|value| value == child_id_bytes(process::id())))
    });
    if let Err(error) = result {
        let _ = child.kill();
        let _ = child.wait();
        return Err(error);
    }
    let _ = dir.keep();
    Ok(())
}

pub fn worker(trust: Trust, program: &Path, pid: u32, mode: Option<&Path>) -> io::Result<()> {
    let helper = std::env::current_exe()?.canonicalize()?;
    let program = program.canonicalize()?;
    let stage = helper.parent().ok_or_else(invalid_stage)?;
    if helper.file_name() != Some(OsStr::new(HELPER)) || !stage_for(stage, &program) {
        return Err(invalid_stage());
    }
    let parent = Parent::open(pid, &program)?;
    let old = read_regular(&stage.join(BACKUP), MAX_EXE)?;
    ensure_identity(&program, &old)?;
    ensure_identity(&helper, &old)?;
    let metadata = read_regular(&stage.join("update.json"), MAX_MANIFEST)?;
    let signature = read_regular(&stage.join("update.json.sig"), 64)?;
    let candidate = read_regular(&stage.join("candidate.exe"), MAX_EXE)?;
    let verified = verify_candidate(trust.version, &trust.key, &metadata, &signature, &candidate)
        .map_err(|_| invalid_stage())?;
    write_new(&stage.join(READY), &child_id_bytes(pid))?;
    parent.wait()?;
    ensure_identity(&program, &old)?;

    if promote(&program, &candidate).is_ok() {
        let launch = start(&program, stage, "--mpei-update-attest", mode);
        if let Ok(mut child) = launch {
            let expected = format!("{} {}", child.id(), verified.version());
            if wait_for(&mut child, Duration::from_secs(15), || {
                Ok(read_regular(&stage.join(STARTED), 128)
                    .is_ok_and(|value| value == expected.as_bytes()))
            })
            .is_ok()
            {
                write_new(&stage.join(COMPLETE), b"new")?;
                return Ok(());
            }
            let _ = child.kill();
            let _ = child.wait();
        }
        // Never overwrite a different image that appeared after promotion.
        ensure_identity(&program, &candidate)?;
        promote(&program, &old)?;
    }
    ensure_identity(&program, &old)?;
    let _ = start(&program, stage, "--mpei-update-restored", mode)?;
    write_new(&stage.join(COMPLETE), b"old")
}

pub fn mark_visible(trust: Trust, stage: &Path, restored: bool) -> io::Result<()> {
    let program = std::env::current_exe()?.canonicalize()?;
    let stage = stage.canonicalize()?;
    if !stage_for(&stage, &program) {
        return Err(invalid_stage());
    }
    if !restored {
        let ack = format!("{} {}", process::id(), trust.version);
        write_new(&stage.join(STARTED), ack.as_bytes())?;
    }
    // The worker still owns its own executable on Windows until it exits.
    // Wait for its completion and remove only names created by this protocol.
    let deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < deadline {
        if read_regular(&stage.join(COMPLETE), 3).is_ok() {
            match fs::remove_file(stage.join(HELPER)) {
                Ok(()) => {
                    for name in [
                        READY,
                        STARTED,
                        COMPLETE,
                        BACKUP,
                        "update.json",
                        "update.json.sig",
                        "candidate.exe",
                    ] {
                        let _ = fs::remove_file(stage.join(name));
                    }
                    let _ = fs::remove_dir(&stage);
                    return Ok(());
                }
                Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
                Err(_) => {}
            }
        }
        thread::sleep(Duration::from_millis(100));
    }
    // A surviving backup is safer than guessing after an interrupted worker.
    Ok(())
}

fn start(program: &Path, stage: &Path, flag: &str, mode: Option<&Path>) -> io::Result<Child> {
    let mut command = Command::new(program);
    command.arg(flag).arg(stage).stdin(Stdio::null());
    if let Some(path) = mode {
        command.arg(path);
    }
    command.spawn()
}

fn wait_for(
    child: &mut Child,
    timeout: Duration,
    check: impl Fn() -> io::Result<bool>,
) -> io::Result<()> {
    let deadline = Instant::now() + timeout;
    loop {
        if child.try_wait()?.is_some() {
            return Err(io::Error::other(
                "process exited before validating the update",
            ));
        }
        if check()? {
            return Ok(());
        }
        if Instant::now() >= deadline {
            return Err(io::ErrorKind::TimedOut.into());
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn stage_for(stage: &Path, program: &Path) -> bool {
    stage.parent() == program.parent()
        && stage != program
        && stage.file_name().and_then(OsStr::to_str).is_some_and(|s| {
            s.strip_prefix(PREFIX).is_some_and(|tail| {
                tail.len() >= 6 && tail.bytes().all(|byte| byte.is_ascii_alphanumeric())
            })
        })
}

fn invalid_stage() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "invalid staged update")
}

fn child_id_bytes(pid: u32) -> Vec<u8> {
    pid.to_string().into_bytes()
}

fn ensure_identity(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let actual = read_regular(path, MAX_EXE)?;
    if digest(&SHA256, &actual).as_ref() != digest(&SHA256, bytes).as_ref() {
        return Err(invalid_stage());
    }
    Ok(())
}

pub fn read_regular(path: &Path, max: usize) -> io::Result<Vec<u8>> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.file_type().is_file() || meta.len() > max as u64 {
        return Err(invalid_stage());
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE: u32 = 0x400;
        if meta.file_attributes() & REPARSE != 0 {
            return Err(invalid_stage());
        }
    }
    let mut data = Vec::new();
    File::open(path)?
        .take(max as u64 + 1)
        .read_to_end(&mut data)?;
    if data.len() > max {
        return Err(invalid_stage());
    }
    Ok(data)
}

fn write_new(path: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = OpenOptions::new().write(true).create_new(true).open(path)?;
    file.write_all(data)?;
    file.sync_all()
}

fn executable(path: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    #[cfg(not(unix))]
    let _ = path;
    Ok(())
}

fn promote(program: &Path, data: &[u8]) -> io::Result<()> {
    let parent = program.parent().ok_or_else(invalid_stage)?;
    let mut staged = tempfile::NamedTempFile::new_in(parent)?;
    staged.write_all(data)?;
    executable(staged.path())?;
    staged.as_file().sync_all()?;
    for attempt in 0..=20 {
        match staged.persist(program) {
            Ok(_) => return Ok(()),
            Err(error)
                if cfg!(windows)
                    && attempt < 20
                    && matches!(error.error.raw_os_error(), Some(5 | 32 | 33)) =>
            {
                staged = error.file;
                thread::sleep(Duration::from_millis(100));
            }
            Err(error) => return Err(error.error),
        }
    }
    unreachable!()
}

#[cfg(windows)]
struct Parent(windows_sys::Win32::Foundation::HANDLE);

#[cfg(windows)]
impl Parent {
    fn open(pid: u32, expected: &Path) -> io::Result<Self> {
        use std::os::windows::ffi::OsStringExt;
        use windows_sys::Win32::System::Threading::{
            OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
        };
        // SYNCHRONIZE is the standard right needed by WaitForSingleObject.
        let handle =
            unsafe { OpenProcess(0x0010_0000 | PROCESS_QUERY_LIMITED_INFORMATION, 0, pid) };
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let managed = Self(handle);
        let mut name = vec![0u16; 32768];
        let mut len = name.len() as u32;
        let found =
            unsafe { QueryFullProcessImageNameW(managed.0, 0, name.as_mut_ptr(), &mut len) };
        if found == 0 {
            return Err(io::Error::last_os_error());
        }
        let path = PathBuf::from(std::ffi::OsString::from_wide(&name[..len as usize]));
        if path.canonicalize()? != expected {
            return Err(invalid_stage());
        }
        Ok(managed)
    }

    fn wait(&self) -> io::Result<()> {
        use windows_sys::Win32::Foundation::{WAIT_OBJECT_0, WAIT_TIMEOUT};
        use windows_sys::Win32::System::Threading::WaitForSingleObject;
        match unsafe { WaitForSingleObject(self.0, 20_000) } {
            WAIT_OBJECT_0 => Ok(()),
            WAIT_TIMEOUT => Err(io::ErrorKind::TimedOut.into()),
            _ => Err(io::Error::last_os_error()),
        }
    }
}
#[cfg(windows)]
impl Drop for Parent {
    fn drop(&mut self) {
        unsafe { windows_sys::Win32::Foundation::CloseHandle(self.0) };
    }
}

#[cfg(not(windows))]
struct Parent(PathBuf);

#[cfg(not(windows))]
impl Parent {
    fn open(pid: u32, expected: &Path) -> io::Result<Self> {
        // Linux is only the isolated rehearsal; public updating is Windows only.
        let process = PathBuf::from(format!("/proc/{pid}/exe"));
        if process.canonicalize()? != expected {
            return Err(invalid_stage());
        }
        Ok(Self(process))
    }

    fn wait(&self) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(20);
        while self.0.exists() {
            if Instant::now() >= deadline {
                return Err(io::ErrorKind::TimedOut.into());
            }
            thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }
}
