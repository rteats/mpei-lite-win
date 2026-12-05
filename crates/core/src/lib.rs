pub mod bars;
pub mod schedule;

use serde::{Deserialize, Serialize};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const SETTINGS_LIMIT: u64 = 4096;
const LOG_LIMIT: u64 = 64 * 1024;
const SCHEMA_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
pub struct WindowPlacement {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub maximized: bool,
}

#[derive(Debug, Deserialize, Serialize)]
pub struct Settings {
    version: u32,
    pub window: Option<WindowPlacement>,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            version: SCHEMA_VERSION,
            window: None,
        }
    }
}

impl Settings {
    pub fn with_window(window: Option<WindowPlacement>) -> Self {
        Self {
            window,
            ..Self::default()
        }
    }

    fn decode(bytes: &[u8]) -> Option<Self> {
        let settings: Self = serde_json::from_slice(bytes).ok()?;
        (settings.version == SCHEMA_VERSION).then_some(settings)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SettingsStatus {
    Ready,
    Missing,
    Invalid,
    Unavailable,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    Started,
    SettingsInvalid,
    SettingsUnavailable,
    SettingsLate,
    SettingsSaveFailed,
    ProbeFinished,
    Bars,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Diagnostic {
    unix_ms: u64,
    elapsed_ms: u64,
    stage: Stage,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    bars: Option<bars::DiagnosticEvent>,
}

impl Diagnostic {
    fn valid(&self) -> bool {
        (self.stage == Stage::Bars) == self.bars.is_some()
            && self.bars.is_none_or(|event| {
                event
                    .http_status
                    .is_none_or(|code| (100..=599).contains(&code))
            })
    }
}

pub struct Storage {
    root: PathBuf,
}

impl Storage {
    pub fn new(root: PathBuf) -> Self {
        Self { root }
    }

    pub fn load_settings(&self) -> (Settings, SettingsStatus) {
        match read_bounded(&self.root.join("settings.json"), SETTINGS_LIMIT) {
            Ok(bytes) => match Settings::decode(&bytes) {
                Some(settings) => (settings, SettingsStatus::Ready),
                None => (Settings::default(), SettingsStatus::Invalid),
            },
            Err(error) => {
                let status = match error.kind() {
                    io::ErrorKind::NotFound => SettingsStatus::Missing,
                    io::ErrorKind::InvalidData => SettingsStatus::Invalid,
                    _ => SettingsStatus::Unavailable,
                };
                (Settings::default(), status)
            }
        }
    }

    pub fn save_settings(&self, settings: &Settings) -> io::Result<()> {
        fs::create_dir_all(&self.root)?;
        replace(&self.root.join("settings.json"), |file| {
            serde_json::to_writer(file, settings).map_err(io::Error::other)
        })
    }

    // The caller serializes access to this directory. The journal accepts only typed data.
    pub fn record(&self, stage: Stage, elapsed_ms: u64) -> io::Result<()> {
        self.append_diagnostic(stage, elapsed_ms, None)
    }

    pub fn record_bars(&self, event: bars::DiagnosticEvent) -> io::Result<()> {
        self.append_diagnostic(Stage::Bars, event.elapsed_ms, Some(event))
    }

    fn append_diagnostic(
        &self,
        stage: Stage,
        elapsed_ms: u64,
        bars: Option<bars::DiagnosticEvent>,
    ) -> io::Result<()> {
        let entry = Diagnostic {
            unix_ms: millis(
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default(),
            ),
            elapsed_ms,
            stage,
            bars,
        };
        if !entry.valid() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        let directory = self.root.join("diagnostics");
        fs::create_dir_all(&directory)?;
        let current = directory.join("runtime.jsonl");
        let mut line = serde_json::to_vec(&entry)?;
        line.push(b'\n');
        match fs::metadata(&current) {
            Ok(metadata) if metadata.len() > LOG_LIMIT - line.len() as u64 => {
                fs::rename(&current, directory.join("runtime.previous.jsonl"))?;
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {}
            Err(error) => return Err(error),
        }
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(current)?
            .write_all(&line)
    }

    pub fn export_diagnostics(&self, version: &str, commit: &str) -> io::Result<PathBuf> {
        let directory = self.root.join("diagnostics");
        fs::create_dir_all(&directory)?;
        let destination = directory.join("MPEI-Lite-Win-diagnostics.zip");
        replace(&destination, |file| {
            let mut archive = zip::ZipWriter::new(file);
            let options = zip::write::SimpleFileOptions::default();
            archive.start_file("info.txt", options)?;
            writeln!(
                archive,
                "MPEI Lite Win\nVersion: {version}\nCommit: {commit}"
            )?;
            for name in ["runtime.previous.jsonl", "runtime.jsonl"] {
                let bytes = match read_bounded(&directory.join(name), LOG_LIMIT) {
                    Ok(bytes) => bytes,
                    Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
                    Err(error) => return Err(error),
                };
                archive.start_file(name, options)?;
                for line in bytes.split(|byte| *byte == b'\n') {
                    if let Ok(entry) = serde_json::from_slice::<Diagnostic>(line)
                        && entry.valid()
                    {
                        serde_json::to_writer(&mut archive, &entry)?;
                        archive.write_all(b"\n")?;
                    }
                }
            }
            archive.finish()?;
            Ok(())
        })?;
        Ok(destination)
    }
}

pub fn millis(duration: std::time::Duration) -> u64 {
    duration.as_millis().try_into().unwrap_or(u64::MAX)
}

fn read_bounded(path: &Path, limit: u64) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    File::open(path)?.take(limit + 1).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > limit {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(bytes)
}

fn replace(path: &Path, write: impl FnOnce(&mut File) -> io::Result<()>) -> io::Result<()> {
    let temporary = path.with_extension("tmp");
    let result = (|| {
        let mut file = File::create(&temporary)?;
        write(&mut file)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temporary, path)
    })();
    if result.is_err() {
        let _ = fs::remove_file(temporary);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct Scratch(PathBuf);

    impl Scratch {
        fn new() -> Self {
            static NEXT: AtomicUsize = AtomicUsize::new(0);
            Self(std::env::temp_dir().join(format!(
                "mpei-win-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            )))
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn reads_current_settings_and_rejects_bad_schema_versions() {
        assert!(Settings::decode(br#"{"version":1,"window":null}"#).is_some());
        assert!(Settings::decode(br#"{"version":2,"window":null}"#).is_none());
        assert!(Settings::decode(br#"{"window":null}"#).is_none());
        assert!(Settings::decode(b"{").is_none());
    }

    #[test]
    fn replaces_settings_and_bounds_reads() {
        let scratch = Scratch::new();
        let storage = Storage::new(scratch.0.clone());
        assert_eq!(storage.load_settings().1, SettingsStatus::Missing);
        storage.save_settings(&Settings::default()).unwrap();
        let placement = WindowPlacement {
            left: 32,
            top: 64,
            right: 752,
            bottom: 504,
            maximized: true,
        };
        storage
            .save_settings(&Settings::with_window(Some(placement)))
            .unwrap();
        assert_eq!(storage.load_settings().0.window, Some(placement));
        fs::write(
            scratch.0.join("settings.json"),
            vec![b' '; SETTINGS_LIMIT as usize + 1],
        )
        .unwrap();
        assert_eq!(storage.load_settings().1, SettingsStatus::Invalid);
    }

    #[test]
    fn failed_replacement_preserves_the_previous_payload() {
        let scratch = Scratch::new();
        fs::create_dir_all(&scratch.0).unwrap();
        let file = scratch.0.join("settings.json");
        fs::write(&file, b"previous").unwrap();
        assert!(
            replace(&file, |temporary| {
                temporary.write_all(b"partial")?;
                Err(io::Error::other("simulated write failure"))
            })
            .is_err()
        );
        assert_eq!(fs::read(&file).unwrap(), b"previous");
        assert!(!file.with_extension("tmp").exists());
    }

    #[test]
    fn rotates_and_only_exports_typed_diagnostics() {
        let scratch = Scratch::new();
        let storage = Storage::new(scratch.0.clone());
        let directory = scratch.0.join("diagnostics");
        fs::create_dir_all(&directory).unwrap();
        let log = directory.join("runtime.jsonl");
        fs::write(&log, vec![b'a'; LOG_LIMIT as usize]).unwrap();
        storage.record(Stage::Started, 15).unwrap();
        let mut current = OpenOptions::new().append(true).open(log).unwrap();
        writeln!(
            current,
            r#"{{"unix_ms":1,"elapsed_ms":10,"stage":"started","extra":"private fixture"}}"#
        )
        .unwrap();
        drop(current);
        let archive = storage
            .export_diagnostics("test-build", "test-commit")
            .unwrap();
        let mut zip = zip::ZipArchive::new(File::open(archive).unwrap()).unwrap();
        assert_eq!(zip.len(), 3);
        let mut previous = String::new();
        zip.by_name("runtime.previous.jsonl")
            .unwrap()
            .read_to_string(&mut previous)
            .unwrap();
        assert!(previous.is_empty());
        let mut current = String::new();
        zip.by_name("runtime.jsonl")
            .unwrap()
            .read_to_string(&mut current)
            .unwrap();
        assert_eq!(current.lines().count(), 1);
        assert!(current.contains(r#""stage":"started""#));
        let mut info = String::new();
        zip.by_name("info.txt")
            .unwrap()
            .read_to_string(&mut info)
            .unwrap();
        assert!(info.contains("Commit: test-commit"));
    }
}
