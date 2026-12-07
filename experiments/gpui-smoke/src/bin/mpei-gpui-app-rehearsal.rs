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
    temporary
        .persist(root.join(PROGRAM))
        .map_err(|error| error.error)?;
    Ok(())
}

fn launch(
    root: &Path,
    profile: &Path,
    trace: &Path,
    simulate_failure: bool,
) -> io::Result<Running> {
    let mut child = Command::new(root.join(PROGRAM));
    child
        .current_dir(root)
        .arg("--app-update-fixture")
        .env("MPEI_GPUI_PROFILE_DIR", profile)
        .env("MPEI_GPUI_TRACE", trace)
        .env_remove("MPEI_GPUI_WEEK_SMOKE")
        .env_remove("MPEI_FIXTURE_ABORT_AT_START")
        .stdin(Stdio::null());
    if simulate_failure {
        child.env("MPEI_FIXTURE_ABORT_AT_START", "1");
    }
    Ok(Running(child.spawn()?))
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
    let mut original = launch(root, profile.path(), &original_trace, false)?;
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
    promote(root, new)?;
    let upgrade_trace = root.join("new.trace");
    if let Ok(mut replacement) = launch(
        root,
        profile.path(),
        &upgrade_trace,
        case == Case::FailNewLaunch,
    ) && replacement.attest(&upgrade_trace, NEW).is_ok()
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
    promote(root, old)?;
    fs::remove_file(root.join("manifest.json"))?;
    fs::remove_file(root.join("approval"))?;
    let rollback_trace = root.join("restored.trace");
    let mut restored = launch(root, profile.path(), &rollback_trace, false)?;
    restored.attest(&rollback_trace, OLD)?;
    println!("restored {OLD}");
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
            "expected old-build new-build signed|bad-signature|fail-launch",
        ));
    };
    let case = match case.to_str() {
        Some("signed") => Case::Signed,
        Some("bad-signature") => Case::BadSignature,
        Some("fail-launch") => Case::FailNewLaunch,
        _ => return Err(io::Error::other("unknown rehearsal case")),
    };
    rehearsal(
        &read_build(Path::new(old))?,
        &read_build(Path::new(new))?,
        case,
    )
}
