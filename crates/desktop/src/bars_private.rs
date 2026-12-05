//! Current-user DPAPI vault. Only ciphertext reaches a temporary or final file.
use crate::bars_browser_state::BrowserState;
use mpei_core::bars::{AcademicSnapshot, GradeChangeTracker, Session};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use std::fs::{self, File};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom, CRYPT_INTEGER_BLOB,
    CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};
use zeroize::{Zeroize, Zeroizing};

// Reserve protected record space for persistent, unacknowledged observations.
const RECORD_LIMIT: usize = 2_262_144;
const SMALL_LIMIT: usize = 32_768;
const VERSION: u8 = 1;

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Record {
    #[serde(default)]
    pub browser: Option<BrowserState>,
    pub account: String,
    pub snapshot: AcademicSnapshot,
    #[serde(default)]
    pub grade_changes: GradeChangeTracker,
    pub session: Option<Session>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct SavedPassword {
    pub account: String,
    pub password: String,
}

impl Drop for SavedPassword {
    fn drop(&mut self) {
        self.password.zeroize();
    }
}

pub(crate) enum PasswordChange {
    Keep,
    Forget,
    Save(SavedPassword),
}

#[derive(Default)]
pub(crate) struct Restored {
    pub record: Option<Record>,
    pub password: Option<SavedPassword>,
    pub damaged: bool,
    pub cleanup_required: bool,
}

#[derive(Serialize, Deserialize)]
struct Envelope<T> {
    version: u8,
    kind: String,
    value: T,
}

#[derive(Debug)]
pub(crate) enum SaveFailure {
    Storage,
    CleanupRequired,
}

impl From<io::Error> for SaveFailure {
    fn from(_: io::Error) -> Self {
        Self::Storage
    }
}

pub(crate) struct Vault(pub PathBuf);

impl Vault {
    fn cleanup_marker(&self) -> PathBuf {
        // Outside the vault so recursive deletion can never remove the intent
        // before removing every protected account file.
        self.0.with_extension("cleanup-pending")
    }

    fn has_cleanup_marker(&self) -> bool {
        !matches!(fs::symlink_metadata(self.cleanup_marker()),
            Err(error) if error.kind() == io::ErrorKind::NotFound)
    }

    pub fn cleanup_pending(&self) -> bool {
        self.has_cleanup_marker()
            || (matches!(fs::symlink_metadata(self.0.join("active.bin")),
                Err(error) if error.kind() == io::ErrorKind::NotFound)
                && self.unpublished_files())
    }

    fn begin_cleanup(&self) -> io::Result<()> {
        let marker = self.cleanup_marker();
        fs::create_dir_all(marker.parent().ok_or_else(invalid)?)?;
        // The marker contains no identity or private data. Flush its existence
        // before touching the pointer, records or password.
        fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .open(marker)?
            .sync_all()
    }

    fn finish_cleanup(&self) -> io::Result<()> {
        remove_file(&self.cleanup_marker())
    }

    fn unpublished_files(&self) -> bool {
        match fs::read_dir(&self.0) {
            Ok(mut entries) => entries.next().is_some(),
            Err(err) => err.kind() != io::ErrorKind::NotFound,
        }
    }

    fn cleanup_state() -> Restored {
        Restored {
            damaged: true,
            cleanup_required: true,
            ..Restored::default()
        }
    }

    fn scope(&self) -> io::Result<Option<PathBuf>> {
        open::<String>(&self.0.join("active.bin"), "active", SMALL_LIMIT)?
            .map(|name| {
                if name.len() == 32 && name.bytes().all(|b| b.is_ascii_hexdigit()) {
                    Ok(self.0.join(name))
                } else {
                    Err(invalid())
                }
            })
            .transpose()
    }

    pub fn load(&self) -> Restored {
        if self.cleanup_pending() {
            return Self::cleanup_state();
        }
        let path = match self.scope() {
            Ok(Some(p)) => p,
            Ok(None) if self.unpublished_files() => return Self::cleanup_state(),
            Ok(None) => return Restored::default(),
            Err(_) => {
                return Restored {
                    damaged: true,
                    ..Restored::default()
                };
            }
        };
        let mut record = match read_record(&path) {
            Ok(Some(record)) => record,
            _ => {
                return Restored {
                    damaged: true,
                    ..Restored::default()
                };
            }
        };
        let mut damaged = false;
        if !record.grade_changes.valid_for(&record.snapshot) {
            record.grade_changes = GradeChangeTracker::default();
            damaged = true;
        }
        if record
            .session
            .as_ref()
            .is_some_and(|s| !s.matches(&record.snapshot))
        {
            record.session = None;
            damaged = true;
        }
        if let Some(browser) = &mut record.browser {
            if browser
                .cookies
                .as_ref()
                .is_some_and(|cookies| !cookies.valid())
            {
                browser.cookies = None;
                damaged = true;
            }
            if record.session.take().is_some() {
                damaged = true;
            }
        }
        let password =
            match open::<SavedPassword>(&path.join("password.bin"), "password", SMALL_LIMIT) {
                Ok(Some(value))
                    if record.browser.is_none()
                        && value.account == record.account
                        && !value.password.is_empty() =>
                {
                    Some(value)
                }
                Ok(None) => None,
                _ => {
                    damaged = true;
                    None
                }
            };
        Restored {
            record: Some(record),
            password,
            damaged,
            cleanup_required: false,
        }
    }

    pub fn write(&self, record: &Record, password: &PasswordChange) -> Result<(), SaveFailure> {
        if self.has_cleanup_marker()
            || (matches!(self.scope(), Ok(None)) && self.unpublished_files())
        {
            return Err(SaveFailure::CleanupRequired);
        }
        if record.account.is_empty()
            || record.account.len() > 512
            || !record.snapshot.valid()
            || !record.grade_changes.valid_for(&record.snapshot)
            || record.browser.as_ref().is_some_and(|browser| {
                record.session.is_some()
                    || matches!(password, PasswordChange::Save(_))
                    || browser
                        .cookies
                        .as_ref()
                        .is_some_and(|cookies| !cookies.valid())
            })
            || record
                .session
                .as_ref()
                .is_some_and(|s| !s.matches(&record.snapshot))
        {
            return Err(SaveFailure::Storage);
        }

        let old_scope = self.scope().ok().flatten();
        let same = old_scope
            .as_ref()
            .and_then(|path| read_record(path).ok().flatten())
            .is_some_and(|old| {
                old.browser.is_some() == record.browser.is_some()
                    && old.account == record.account
                    && old.snapshot.same_student(&record.snapshot)
            });
        if let Some(path) = old_scope.filter(|_| same) {
            let password_path = path.join("password.bin");
            match password {
                PasswordChange::Forget => {
                    self.begin_cleanup()
                        .map_err(|_| SaveFailure::CleanupRequired)?;
                    remove_file(&password_path).map_err(|_| SaveFailure::CleanupRequired)?;
                    self.finish_cleanup()
                        .map_err(|_| SaveFailure::CleanupRequired)?;
                }
                PasswordChange::Keep => {}
                PasswordChange::Save(saved) if saved.account == record.account => {
                    seal(&password_path, "password", saved, SMALL_LIMIT)?
                }
                PasswordChange::Save(_) => return Err(SaveFailure::Storage),
            }
            seal(&path.join("records.bin"), "records", record, RECORD_LIMIT)?;
            return Ok(());
        }

        // Keep the intent throughout both deletion and first publication.
        // A crash cannot advertise an old or partially written account.
        self.begin_cleanup()
            .map_err(|_| SaveFailure::CleanupRequired)?;
        self.delete_private_files()
            .map_err(|_| SaveFailure::CleanupRequired)?;
        let publish = || -> io::Result<()> {
            fs::create_dir_all(&self.0)?;
            let name = opaque_name()?;
            let path = self.0.join(&name);
            fs::create_dir(&path)?;
            if let PasswordChange::Save(saved) = password {
                if saved.account != record.account {
                    return Err(invalid());
                }
                seal(&path.join("password.bin"), "password", saved, SMALL_LIMIT)?;
            }
            seal(&path.join("records.bin"), "records", record, RECORD_LIMIT)?;
            seal(&self.0.join("active.bin"), "active", &name, SMALL_LIMIT)
        };
        publish().map_err(|_| SaveFailure::CleanupRequired)?;
        self.finish_cleanup()
            .map_err(|_| SaveFailure::CleanupRequired)
    }

    pub fn clear(&self) -> io::Result<()> {
        self.begin_cleanup()?;
        self.delete_private_files()?;
        crate::bars_browser_profile::purge(&self.0.with_file_name("browser-private-v1"))?;
        self.finish_cleanup()
    }

    fn delete_private_files(&self) -> io::Result<()> {
        // Unpublish first. If that or later deletion fails, the external
        // marker remains and load/write both fail closed until retry.
        remove_file(&self.0.join("active.bin"))?;
        match fs::remove_dir_all(&self.0) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }
}

fn read_record(path: &Path) -> io::Result<Option<Record>> {
    open::<Record>(&path.join("records.bin"), "records", RECORD_LIMIT).and_then(|value| {
        if value.as_ref().is_some_and(|record| {
            !record.snapshot.valid() || record.account.is_empty() || record.account.len() > 512
        }) {
            Err(invalid())
        } else {
            Ok(value)
        }
    })
}

// Bind ciphertext to its kind and opaque account directory; copying a
// different account's DPAPI blob to this directory cannot put it in scope.
fn context(path: &Path, kind: &str) -> Vec<u8> {
    let scope = if kind == "active" {
        "pointer"
    } else {
        path.parent()
            .and_then(Path::file_name)
            .and_then(|s| s.to_str())
            .unwrap_or_default()
    };
    format!("MPEI BARS v1:{kind}:{scope}").into_bytes()
}

fn invalid() -> io::Error {
    io::ErrorKind::InvalidData.into()
}

fn remove_file(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn opaque_name() -> io::Result<String> {
    let mut bytes = [0u8; 16];
    let status = unsafe {
        BCryptGenRandom(
            null_mut(),
            bytes.as_mut_ptr(),
            bytes.len() as u32,
            BCRYPT_USE_SYSTEM_PREFERRED_RNG,
        )
    };
    if status != 0 {
        return Err(io::Error::other("BARS private scope"));
    }
    const HEX: &[u8] = b"0123456789abcdef";
    Ok(bytes
        .into_iter()
        .flat_map(|b| {
            [
                HEX[(b >> 4) as usize] as char,
                HEX[(b & 15) as usize] as char,
            ]
        })
        .collect())
}

fn open<T: DeserializeOwned>(path: &Path, kind: &str, limit: usize) -> io::Result<Option<T>> {
    let file = match File::open(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(None),
        result => result?,
    };
    let mut bytes = Vec::new();
    file.take((limit + 4097) as u64).read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() > limit + 4096 {
        return Err(invalid());
    }
    let clear = Zeroizing::new(dpapi(&mut bytes, &mut context(path, kind), false)?);
    if clear.len() > limit {
        return Err(invalid());
    }
    let envelope: Envelope<T> = serde_json::from_slice(&clear).map_err(|_| invalid())?;
    if envelope.version != VERSION || envelope.kind != kind {
        return Err(invalid());
    }
    Ok(Some(envelope.value))
}

fn seal<T: Serialize>(path: &Path, kind: &str, value: &T, limit: usize) -> io::Result<()> {
    let mut bytes = Zeroizing::new(
        serde_json::to_vec(&Envelope {
            version: VERSION,
            kind: kind.to_owned(),
            value,
        })
        .map_err(|_| invalid())?,
    );
    if bytes.len() > limit {
        return Err(invalid());
    }
    let encrypted = dpapi(&mut bytes, &mut context(path, kind), true)?;
    let dir = path.parent().ok_or_else(invalid)?;
    let mut temporary = tempfile::Builder::new()
        .prefix("sealed-")
        .tempfile_in(dir)?;
    temporary.write_all(&encrypted)?;
    temporary.as_file().sync_all()?;
    temporary.persist(path).map_err(|e| e.error)?;
    Ok(())
}

fn dpapi(input: &mut [u8], context: &mut [u8], protect: bool) -> io::Result<Vec<u8>> {
    let input = CRYPT_INTEGER_BLOB {
        cbData: input.len().try_into().map_err(|_| invalid())?,
        pbData: input.as_mut_ptr(),
    };
    let entropy = CRYPT_INTEGER_BLOB {
        cbData: context.len().try_into().map_err(|_| invalid())?,
        pbData: context.as_mut_ptr(),
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    let ok = unsafe {
        if protect {
            CryptProtectData(
                &input,
                null(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                null_mut(),
                &entropy,
                null(),
                null(),
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        }
    };
    if ok == 0 {
        return Err(io::Error::last_os_error());
    }
    if output.pbData.is_null() || output.cbData == 0 {
        return Err(invalid());
    }
    unsafe {
        let raw = std::slice::from_raw_parts_mut(output.pbData, output.cbData as usize);
        let copy = raw.to_vec();
        raw.zeroize();
        LocalFree(output.pbData.cast());
        Ok(copy)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) fn record(account: &str, marker: &str) -> Record {
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_millis() as u64;
        let cell = |text| {
            serde_json::json!({"text": text, "colspan": 1, "rowspan": 1,
            "current_week": false, "highlighted": false})
        };
        let snapshot = serde_json::from_value(serde_json::json!({
            "student": marker, "fetched_at_ms": now, "name": marker, "group": "fixture",
            "semester": "Осенний 2026", "profile": [], "disciplines": [{"name": "fixture", "assessment": "",
                "instructor": "", "activities": [{"name": "fixture"}]}],
            "summary": {"grades": [[cell("Дисциплина"), cell("Балл")], [cell("Fixture course"), cell("5")]],
                       "attendance": [[cell("Дисциплина"), cell("Пропуски")], [cell("Fixture course"), cell("0")]], "notes": []}
        }))
        .unwrap();
        Record {
            browser: None,
            account: account.into(),
            snapshot,
            grade_changes: GradeChangeTracker::default(),
            session: None,
        }
    }

    #[test]
    fn failed_cleanup_quarantines_previous_account_across_restarts() {
        use std::os::windows::fs::OpenOptionsExt;
        const SHARE_READ_WRITE: u32 = 3; // No FILE_SHARE_DELETE.
        for locked in ["active.bin", "password.bin"] {
            let scratch = tempfile::tempdir().unwrap();
            let vault = Vault(scratch.path().join("bars"));
            let previous = record("fixture-a", "synthetic-student-a");
            let password = SavedPassword {
                account: previous.account.clone(),
                password: "synthetic".into(),
            };
            vault
                .write(&previous, &PasswordChange::Save(password))
                .unwrap();
            let file = if locked == "active.bin" {
                vault.0.join(locked)
            } else {
                vault.scope().unwrap().unwrap().join(locked)
            };
            let lock = fs::OpenOptions::new()
                .read(true)
                .share_mode(SHARE_READ_WRITE)
                .open(file)
                .unwrap();
            assert!(vault.clear().is_err(), "{locked}");
            let restarted = Vault(vault.0.clone());
            assert!(
                restarted.load().damaged,
                "no unresolved deletion reported for {locked}"
            );
            assert!(
                restarted.load().record.is_none() && restarted.load().password.is_none(),
                "{locked}"
            );
            for _ in 0..2 {
                assert!(
                    restarted
                        .write(
                            &record("fixture-b", "synthetic-student-b"),
                            &PasswordChange::Forget
                        )
                        .is_err()
                );
            }
            drop(lock);
            restarted.clear().unwrap();
            assert!(restarted.load().record.is_none() && !restarted.load().damaged);
            restarted
                .write(
                    &record("fixture-b", "synthetic-student-b"),
                    &PasswordChange::Forget,
                )
                .unwrap();
        }
    }

    #[test]
    fn failed_browser_profile_deletion_quarantines_protected_records_until_retry() {
        use std::os::windows::fs::OpenOptionsExt;
        let scratch = tempfile::tempdir().unwrap();
        let vault = Vault(scratch.path().join("bars"));
        let mut previous = record("webview2", "synthetic-student-a");
        previous.browser = Some(BrowserState::default());
        vault.write(&previous, &PasswordChange::Keep).unwrap();
        let profile = scratch
            .path()
            .join("browser-private-v1")
            .join("session-synthetic");
        fs::create_dir_all(&profile).unwrap();
        let file = profile.join("dummy");
        fs::write(&file, b"synthetic").unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(file)
            .unwrap();
        assert!(vault.clear().is_err());
        let restarted = Vault(vault.0.clone());
        assert!(restarted.load().cleanup_required && restarted.load().record.is_none());
        assert!(
            restarted
                .write(&record("new", "synthetic-student-b"), &PasswordChange::Keep)
                .is_err()
        );
        drop(lock);
        restarted.clear().unwrap();
        assert!(!profile.exists() && !restarted.cleanup_pending());
    }

    #[test]
    fn failed_opt_out_can_never_reload_the_saved_password() {
        use std::os::windows::fs::OpenOptionsExt;
        let scratch = tempfile::tempdir().unwrap();
        let vault = Vault(scratch.path().join("bars"));
        let previous = record("fixture-a", "synthetic-student-a");
        let password = SavedPassword {
            account: previous.account.clone(),
            password: "synthetic".into(),
        };
        vault
            .write(&previous, &PasswordChange::Save(password))
            .unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(vault.scope().unwrap().unwrap().join("password.bin"))
            .unwrap();
        assert!(vault.write(&previous, &PasswordChange::Forget).is_err());
        let restarted = Vault(vault.0.clone());
        assert!(restarted.load().damaged && restarted.load().password.is_none());
        drop(lock);
        restarted.clear().unwrap();
    }

    #[test]
    fn protected_vault_isolates_accounts_and_cleans_up_on_logout() {
        let scratch = tempfile::tempdir().unwrap();
        let vault = Vault(scratch.path().join("bars"));
        let first = record("fixture-a", "synthetic-student-a");
        let password = SavedPassword {
            account: first.account.clone(),
            password: "synthetic-password-marker".into(),
        };
        vault
            .write(&first, &PasswordChange::Save(password))
            .unwrap();
        let old_path = vault.scope().unwrap().unwrap();
        for path in [old_path.join("records.bin"), old_path.join("password.bin")] {
            let bytes = fs::read(path).unwrap();
            assert!(!bytes.windows(19).any(|w| w == b"synthetic-student-a"));
            assert!(!bytes.windows(25).any(|w| w == b"synthetic-password-marker"));
        }
        let previous_ciphertext = fs::read(old_path.join("records.bin")).unwrap();
        let state = vault.load();
        assert_eq!(state.record.unwrap().snapshot.name, "synthetic-student-a");
        assert!(state.password.is_some());
        fs::write(old_path.join("password.bin"), b"broken protected data").unwrap();
        let state = vault.load();
        assert!(state.damaged && state.record.is_some() && state.password.is_none());

        vault
            .write(
                &record("fixture-b", "synthetic-student-b"),
                &PasswordChange::Forget,
            )
            .unwrap();
        assert!(!old_path.exists());
        assert_eq!(
            vault.load().record.unwrap().snapshot.name,
            "synthetic-student-b"
        );
        let new_path = vault.scope().unwrap().unwrap();
        fs::write(new_path.join("records.bin"), previous_ciphertext).unwrap();
        assert!(vault.load().damaged && vault.load().record.is_none());
        vault.clear().unwrap();
        assert!(vault.load().record.is_none() && !vault.0.exists());
    }
}
