//! Own the only executable path this rehearsal can replace or launch.
use mpei_update_verify_proof::{
    consent::{Flow, OfferId},
    worker,
};
use std::{
    fs::{self, File},
    io::{self, Read, Write},
    path::Path,
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};
use tempfile::{NamedTempFile, TempDir};

pub const OLD: &str = "2026.12.07.1";
pub const NEW: &str = "2026.12.07.2";
pub const OLD_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/updater-old.exe"));
pub const NEW_BYTES: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/updater-new.exe"));

const PROGRAM: &str = "specimen.exe";
const LAUNCH_NOTE: &str = "version.fixture";
const TIMEOUT: Duration = Duration::from_secs(5);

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
    fn shutdown(mut self) -> io::Result<()> {
        // Closing the parent-owned pipe is the old specimen's normal exit path.
        drop(self.0.stdin.take());
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if let Some(status) = self.0.try_wait()? {
                return if status.success() {
                    Ok(())
                } else {
                    Err(io::Error::other("specimen exited abnormally"))
                };
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "specimen exit"));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub enum Restart {
    Installed,
    Restored,
}

pub struct Trial {
    // Drop the child before removing its directory (Windows may lock its file).
    active: Option<Running>,
    directory: TempDir,
}

impl Trial {
    pub fn start() -> io::Result<Self> {
        let mut trial = Self {
            active: None,
            directory: tempfile::Builder::new()
                .prefix("mpei-relaunch-")
                .tempdir()?,
        };
        trial.install(OLD_BYTES)?;
        trial.active = Some(trial.launch(OLD, false)?);
        eprintln!("specimen running {OLD}");
        Ok(trial)
    }

    pub fn apply(&mut self, mut flow: Flow, id: OfferId, fail: bool) -> io::Result<Restart> {
        let fixture = flow
            .stage(&id, OLD_BYTES)
            .map_err(|error| io::Error::other(format!("consent or staging: {error:?}")))?;
        eprintln!("staged {OLD}");
        // The sealed worker uses fixed filenames and no launch behaviour.
        worker::resume(fixture.directory(), &fixture.seal(), |_| Ok(()))
            .map_err(|error| io::Error::other(format!("worker recovery: {error:?}")))?;
        let verified = fs::read(fixture.directory().join("installed.fixture"))?;
        self.restart(&verified, fail)
    }

    /// The caller can only request the built-in newer specimen after supplying
    /// the authenticated worker's exact result. No path or command is accepted.
    fn restart(&mut self, verified: &[u8], simulate_start_failure: bool) -> io::Result<Restart> {
        if verified != NEW_BYTES || fs::read(self.program())? != OLD_BYTES {
            return Err(io::Error::new(io::ErrorKind::InvalidData, "specimen bytes"));
        }
        let old = self
            .active
            .take()
            .ok_or_else(|| io::Error::other("old specimen not running"))?;
        old.shutdown()?;
        eprintln!("specimen exited {OLD}");
        self.install(NEW_BYTES)?;
        eprintln!("specimen promoted {NEW}");
        match self.launch(NEW, simulate_start_failure) {
            Ok(new) => {
                self.active = Some(new);
                eprintln!("specimen launched {NEW}");
                Ok(Restart::Installed)
            }
            Err(error) => {
                eprintln!("specimen launch did not attest {NEW}: {error}");
                // Both originals are embedded. Restore once; never retry the
                // rejected launch or report success based solely on file bytes.
                self.install(OLD_BYTES)?;
                self.active = Some(self.launch(OLD, false)?);
                eprintln!("restored executable {OLD}");
                Ok(Restart::Restored)
            }
        }
    }

    fn program(&self) -> std::path::PathBuf {
        self.directory.path().join(PROGRAM)
    }

    fn install(&self, specimen: &[u8]) -> io::Result<()> {
        let mut pending = NamedTempFile::new_in(self.directory.path())?;
        pending.write_all(specimen)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            pending
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o700))?;
        }
        pending.as_file().sync_all()?;
        pending
            .persist(self.program())
            .map_err(|error| error.error)?;
        Ok(())
    }

    fn launch(&self, expected: &str, fail: bool) -> io::Result<Running> {
        let expected_bytes = match expected {
            OLD => OLD_BYTES,
            NEW => NEW_BYTES,
            _ => {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "unknown specimen",
                ));
            }
        };
        if fs::read(self.program())? != expected_bytes {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "launch bytes changed",
            ));
        }
        let directory = self.directory.path();
        let log = directory.join(LAUNCH_NOTE);
        let output = File::create(&log)?;
        let mut command = Command::new(self.program());
        command
            .current_dir(directory)
            .env_remove("MPEI_FIXTURE_FAIL_START")
            .stdin(Stdio::piped())
            .stdout(Stdio::from(output))
            .stderr(Stdio::null());
        if fail {
            command.env("MPEI_FIXTURE_FAIL_START", "1");
        }
        let mut process = Running(spawn_specimen(&mut command, || {})?);
        let deadline = Instant::now() + TIMEOUT;
        loop {
            if process.0.try_wait()?.is_some() {
                return Err(io::Error::other("specimen exited before attestation"));
            }
            if startup_note(&log)? == expected {
                return Ok(process);
            }
            if Instant::now() >= deadline {
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "specimen version attestation",
                ));
            }
            thread::sleep(Duration::from_millis(10));
        }
    }
}

fn spawn_specimen(command: &mut Command, mut on_busy: impl FnMut()) -> io::Result<Child> {
    // A concurrent Linux fork can briefly keep a write handle alive. Retry
    // only a failed exec for this already-verified fixture, never a started
    // child or a launch that failed its version attestation.
    for _ in 0..10 {
        match command.spawn() {
            Err(error)
                if cfg!(target_os = "linux")
                    && error.kind() == io::ErrorKind::ExecutableFileBusy =>
            {
                on_busy();
                thread::sleep(Duration::from_millis(10));
            }
            result => return result,
        }
    }
    command.spawn()
}

fn startup_note(path: &Path) -> io::Result<String> {
    let mut log = String::new();
    File::open(path)?.take(60).read_to_string(&mut log)?;
    Ok(log.trim_end().to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_embedded_verified_specimen_restarts() {
        let mut trial = Trial::start().unwrap();
        let old_pid = trial.active.as_ref().unwrap().0.id();
        assert!(trial.restart(b"unverified", false).is_err());
        assert_eq!(trial.active.as_ref().unwrap().0.id(), old_pid);
        assert_eq!(fs::read(trial.program()).unwrap(), OLD_BYTES);
        assert_eq!(trial.restart(NEW_BYTES, false).unwrap(), Restart::Installed);
        assert_eq!(fs::read(trial.program()).unwrap(), NEW_BYTES);
        assert_eq!(
            startup_note(&trial.directory.path().join(LAUNCH_NOTE)).unwrap(),
            NEW
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn waits_for_a_temporary_writer_before_starting_the_verified_specimen() -> io::Result<()> {
        let trial = Trial {
            active: None,
            directory: tempfile::tempdir()?,
        };
        trial.install(NEW_BYTES)?;
        let mut writer = Some(fs::OpenOptions::new().write(true).open(trial.program())?);
        let mut command = Command::new(trial.program());
        command
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .env_remove("MPEI_FIXTURE_FAIL_START");
        let process = Running(spawn_specimen(&mut command, || drop(writer.take()))?);
        assert!(writer.is_none());
        assert_eq!(fs::read(trial.program())?, NEW_BYTES);
        process.shutdown()
    }

    #[test]
    fn failed_new_process_restores_and_starts_the_old_specimen() {
        let mut trial = Trial::start().unwrap();
        assert_eq!(trial.restart(NEW_BYTES, true).unwrap(), Restart::Restored);
        assert_eq!(fs::read(trial.program()).unwrap(), OLD_BYTES);
        assert_eq!(
            startup_note(&trial.directory.path().join(LAUNCH_NOTE)).unwrap(),
            OLD
        );
    }
}
