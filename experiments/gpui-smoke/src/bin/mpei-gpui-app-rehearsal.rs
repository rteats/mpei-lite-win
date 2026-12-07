//! An offline supervisor for two compiled Schedule fixture binaries.
//! It owns a freshly created temporary installation and never replaces an
//! input path. Neither the app nor a manifest supplies an executable path.
use mpei_update_verify_proof::verify_candidate;
use ring::{
    digest, rand,
    signature::{Ed25519KeyPair, KeyPair},
};
use std::{
    env,
    fmt::Write as _,
    fs,
    io::{self, Read, Write},
    path::Path,
    process::{Child, Command, ExitStatus, Stdio},
    thread,
    time::{Duration, Instant},
};

const OLD: &str = "2026.12.07.1";
const NEW: &str = "2026.12.07.2";
const PROGRAM: &str = "schedule-fixture.exe";
const LIMIT: u64 = 64 * 1024 * 1024;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Signed,
    BadSignature,
    FailNewLaunch,
    BlockedReplacement,
}

struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        if self.0.try_wait().ok().flatten().is_none() {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
}

impl Running {
    fn finish(&mut self) -> io::Result<ExitStatus> {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Some(status) = self.0.try_wait()? {
                return Ok(status);
            }
            if Instant::now() >= deadline {
                return Err(io::Error::other("rehearsal window did not close"));
            }
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn attest(&mut self, trace: &Path, version: &str) -> io::Result<()> {
        let deadline = Instant::now() + Duration::from_secs(20);
        let marker = format!("app-update window {version}");
        loop {
            if self.0.try_wait()?.is_some() {
                return Err(io::Error::other(
                    "client exited before presenting its window",
                ));
            }
            if fs::read_to_string(trace).is_ok_and(|log| {
                log.lines().any(|line| line == marker)
                    && log.lines().any(|line| line.starts_with("render "))
            }) {
                return Ok(());
            }
            if Instant::now() >= deadline {
                return Err(io::Error::other(
                    "client did not attest its compiled version",
                ));
            }
            thread::sleep(Duration::from_millis(50));
        }
    }
}

fn read_build(path: &Path) -> io::Result<Vec<u8>> {
    let source = fs::File::open(path)?;
    if !source.metadata()?.is_file() {
        return Err(io::Error::other("rehearsal build must be a regular file"));
    }
    let mut bytes = vec![];
    source.take(LIMIT + 1).read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() as u64 > LIMIT {
        return Err(io::Error::other("rehearsal build size"));
    }
    Ok(bytes)
}

const REPLACE_ATTEMPTS: usize = 21;

fn persist_replacement(
    mut staged: tempfile::NamedTempFile,
    destination: &Path,
    windows_retry: bool,
    mut pause: impl FnMut(),
    mut replace: impl FnMut(tempfile::NamedTempFile, &Path) -> Result<fs::File, tempfile::PersistError>,
) -> io::Result<()> {
    for attempt in 1..=REPLACE_ATTEMPTS {
        match replace(staged, destination) {
            Ok(_) => return Ok(()),
            Err(failure) => {
                // A Windows executable can remain temporarily busy even after
                // its process exits. Never delete or overwrite the target in place.
                if !windows_retry
                    || !matches!(failure.error.raw_os_error(), Some(5 | 32 | 33))
                    || attempt == REPLACE_ATTEMPTS
                {
                    return Err(failure.error);
                }
                staged = failure.file;
                pause();
            }
        }
    }
    unreachable!("the final replacement attempt returns")
}

fn promote(root: &Path, build: &[u8]) -> io::Result<()> {
    let mut temporary = tempfile::NamedTempFile::new_in(root)?;
    temporary.write_all(build)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        temporary
            .as_file()
            .set_permissions(fs::Permissions::from_mode(0o700))?;
    }
    temporary.as_file().sync_all()?;
    persist_replacement(
        temporary,
        &root.join(PROGRAM),
        cfg!(windows),
        || thread::sleep(Duration::from_millis(100)),
        |file, destination| file.persist(destination),
    )
}

fn promote_candidate(root: &Path, build: &[u8], case: Case) -> io::Result<()> {
    #[cfg(windows)]
    let _locked_old = if case == Case::BlockedReplacement {
        use std::os::windows::fs::OpenOptionsExt;
        // Allow reads while denying rename/delete of the existing executable.
        let handle = fs::OpenOptions::new()
            .read(true)
            .share_mode(1)
            .open(root.join(PROGRAM))?;
        println!("held Windows executable sharing lock");
        Some(handle)
    } else {
        None
    };
    #[cfg(not(windows))]
    if case == Case::BlockedReplacement {
        return Err(io::Error::from(io::ErrorKind::PermissionDenied));
    }
    promote(root, build)
}

#[derive(PartialEq, Eq)]
enum Startup {
    Normal,
    FailBeforeWindow,
    ReplacementBlocked,
}

fn launch(root: &Path, profile: &Path, trace: &Path, startup: Startup) -> io::Result<Running> {
    let mut child = Command::new(root.join(PROGRAM));
    child
        .current_dir(root)
        .arg("--app-update-fixture")
        .env("MPEI_GPUI_PROFILE_DIR", profile)
        .env("MPEI_GPUI_TRACE", trace)
        .env_remove("MPEI_GPUI_WEEK_SMOKE")
        .env_remove("MPEI_FIXTURE_ABORT_AT_START")
        .env_remove("MPEI_FIXTURE_REPLACEMENT_BLOCKED")
        .stdin(Stdio::null());
    match startup {
        Startup::Normal => {}
        Startup::FailBeforeWindow => {
            child.env("MPEI_FIXTURE_ABORT_AT_START", "1");
        }
        Startup::ReplacementBlocked => {
            child.env("MPEI_FIXTURE_REPLACEMENT_BLOCKED", "1");
        }
    }
    Ok(Running(child.spawn()?))
}

fn check_original_build(root: &Path, old: &[u8]) -> io::Result<()> {
    if read_build(&root.join(PROGRAM))? != old {
        return Err(io::Error::other(
            "refusing to reopen unexpected executable bytes",
        ));
    }
    Ok(())
}

fn rehearsal(old: &[u8], new: &[u8], case: Case) -> io::Result<()> {
    if old == new {
        return Err(io::Error::other("compile distinct old and new builds"));
    }
    let root = tempfile::Builder::new()
        .prefix("mpei-schedule-rehearsal-")
        .tempdir()?;
    let root = root.path();
    let hash = digest::digest(&digest::SHA256, new);
    let mut hex = String::new();
    for byte in hash.as_ref() {
        write!(hex, "{byte:02x}").expect("write fixture digest");
    }
    let manifest = format!(
        r#"{{"schema":1,"version":"{NEW}","commit":"0123456789012345678901234567890123456789","asset":"MPEI-Lite-Win.exe","platform":"windows-x64","size":{},"sha256":"{hex}"}}"#,
        new.len()
    );
    let (key, signature) = {
        let pkcs8 = Ed25519KeyPair::generate_pkcs8(&rand::SystemRandom::new())
            .map_err(|_| io::Error::other("generate ephemeral rehearsal key"))?;
        let pair = Ed25519KeyPair::from_pkcs8(pkcs8.as_ref())
            .map_err(|_| io::Error::other("parse ephemeral rehearsal key"))?;
        (
            pair.public_key().as_ref().to_vec(),
            pair.sign(manifest.as_bytes()),
        )
    };
    verify_candidate(OLD, &key, manifest.as_bytes(), signature.as_ref(), new)
        .map_err(|error| io::Error::other(format!("self-check of fixture signature: {error:?}")))?;
    let mut detached = signature.as_ref().to_vec();
    if case == Case::BadSignature {
        detached[0] ^= 1;
    }
    let profile = tempfile::Builder::new()
        .prefix("mpei-gpui-profile.")
        .tempdir()?;
    fs::write(root.join("trusted-public-key"), key)?;
    fs::write(root.join("manifest.json"), manifest)?;
    fs::write(root.join("manifest.sig"), detached)?;
    fs::write(root.join("candidate.exe"), new)?;
    promote(root, old)?;
    let original_trace = root.join("old.trace");
    let mut original = launch(root, profile.path(), &original_trace, Startup::Normal)?;
    original.attest(&original_trace, OLD)?;
    println!("rehearsal-ready {}", root.display());
    io::stdout().flush()?;
    let status = original.finish()?;
    if !status.success() {
        return Err(io::Error::other("old app exited abnormally"));
    }
    let approval = match fs::read(root.join("approval")) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == io::ErrorKind::NotFound => {
            if fs::read(root.join(PROGRAM))? != old {
                return Err(io::Error::other("build changed without consent"));
            }
            println!("unchanged {OLD}");
            return Ok(());
        }
        Err(error) => return Err(error),
    };
    if case == Case::BadSignature || approval != hash.as_ref() {
        return Err(io::Error::other("no approval for this exact offer"));
    }
    println!("old-exited {OLD}");
    let startup = if let Err(cause) = promote_candidate(root, new, case) {
        // Promotion was atomic. Only reopen if the original can still be
        // identified byte-for-byte; never run unknown or partially changed bytes.
        check_original_build(root, old)?;
        eprintln!("approved replacement blocked: {cause}");
        Startup::ReplacementBlocked
    } else {
        let upgrade_trace = root.join("new.trace");
        let candidate_startup = if case == Case::FailNewLaunch {
            Startup::FailBeforeWindow
        } else {
            Startup::Normal
        };
        if let Ok(mut replacement) = launch(root, profile.path(), &upgrade_trace, candidate_startup)
            && replacement.attest(&upgrade_trace, NEW).is_ok()
        {
            println!("installed {NEW}");
            io::stdout().flush()?;
            if replacement.finish()?.success() {
                return Ok(());
            }
            return Err(io::Error::other(
                "replacement exited abnormally after attestation",
            ));
        }
        // A non-attested child has been stopped by the guard before restoring.
        promote(root, old)
            .map_err(|error| io::Error::other(format!("restore original build: {error}")))?;
        Startup::Normal
    };
    fs::remove_file(root.join("manifest.json"))?;
    fs::remove_file(root.join("approval"))?;
    let rollback_trace = root.join("restored.trace");
    let outcome = if startup == Startup::ReplacementBlocked {
        "blocked"
    } else {
        "restored"
    };
    let mut restored = launch(root, profile.path(), &rollback_trace, startup)?;
    restored.attest(&rollback_trace, OLD)?;
    println!("{outcome} {OLD}");
    io::stdout().flush()?;
    if restored.finish()?.success() {
        return Ok(());
    }
    Err(io::Error::other("rollback did not restore a usable app"))
}

fn main() -> io::Result<()> {
    let args: Vec<_> = env::args_os().skip(1).collect();
    let [old, new, case] = args.as_slice() else {
        return Err(io::Error::other(
            "expected old-build new-build signed|bad-signature|fail-launch|blocked-replacement",
        ));
    };
    let case = match case.to_str() {
        Some("signed") => Case::Signed,
        Some("bad-signature") => Case::BadSignature,
        Some("fail-launch") => Case::FailNewLaunch,
        Some("blocked-replacement") => Case::BlockedReplacement,
        _ => return Err(io::Error::other("unknown rehearsal case")),
    };
    rehearsal(
        &read_build(Path::new(old))?,
        &read_build(Path::new(new))?,
        case,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::Cell;

    #[test]
    fn transient_windows_denial_reuses_the_same_staged_file() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let destination = root.path().join(PROGRAM);
        fs::write(&destination, b"old")?;
        let mut staged = tempfile::NamedTempFile::new_in(&root)?;
        staged.write_all(b"approved new")?;
        let staged_path = staged.path().to_owned();
        let calls = Cell::new(0);
        persist_replacement(
            staged,
            &destination,
            true,
            || assert_eq!(fs::read(&destination).unwrap(), b"old"),
            |file, destination| {
                assert_eq!(file.path(), staged_path);
                calls.set(calls.get() + 1);
                match calls.get() {
                    1 | 2 => Err(tempfile::PersistError {
                        error: io::Error::from_raw_os_error(if calls.get() == 1 { 5 } else { 32 }),
                        file,
                    }),
                    _ => file.persist(destination),
                }
            },
        )?;
        assert_eq!(calls.get(), 3);
        assert_eq!(fs::read(destination)?, b"approved new");
        Ok(())
    }

    #[test]
    fn permanent_windows_denial_is_bounded_and_leaves_prior_bytes() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let destination = root.path().join(PROGRAM);
        fs::write(&destination, b"old")?;
        let staged = tempfile::NamedTempFile::new_in(&root)?;
        let attempts = Cell::new(0);
        let pauses = Cell::new(0);
        let error = persist_replacement(
            staged,
            &destination,
            true,
            || pauses.set(pauses.get() + 1),
            |file, _| {
                attempts.set(attempts.get() + 1);
                Err(tempfile::PersistError {
                    error: io::Error::from_raw_os_error(5),
                    file,
                })
            },
        )
        .unwrap_err();
        assert_eq!(error.raw_os_error(), Some(5));
        assert_eq!(attempts.get(), REPLACE_ATTEMPTS);
        assert_eq!(pauses.get(), REPLACE_ATTEMPTS - 1);
        assert_eq!(fs::read(destination)?, b"old");
        Ok(())
    }

    #[test]
    fn refuses_to_reopen_an_unexpected_old_executable() -> io::Result<()> {
        let root = tempfile::tempdir()?;
        let path = root.path().join(PROGRAM);
        fs::write(&path, b"unexpected")?;
        assert!(check_original_build(root.path(), b"old").is_err());
        assert_eq!(fs::read(path)?, b"unexpected");
        Ok(())
    }

    #[cfg(windows)]
    #[test]
    fn released_windows_share_lock_allows_the_atomic_replacement() -> io::Result<()> {
        use std::os::windows::fs::OpenOptionsExt;

        let root = tempfile::tempdir()?;
        let destination = root.path().join(PROGRAM);
        fs::write(&destination, b"old")?;
        // Simulates another process opening the old executable with read
        // sharing but without delete sharing.
        let mut locked = Some(
            fs::OpenOptions::new()
                .read(true)
                .share_mode(1)
                .open(&destination)?,
        );
        let mut staged = tempfile::NamedTempFile::new_in(&root)?;
        staged.write_all(b"approved new")?;
        let pauses = Cell::new(0);
        persist_replacement(
            staged,
            &destination,
            true,
            || {
                assert_eq!(fs::read(&destination).unwrap(), b"old");
                pauses.set(pauses.get() + 1);
                drop(locked.take());
            },
            |file, destination| file.persist(destination),
        )?;
        assert!(pauses.get() >= 1);
        assert_eq!(fs::read(destination)?, b"approved new");
        Ok(())
    }
}
