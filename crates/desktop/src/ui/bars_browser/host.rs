//! Nonblocking shell handle; the secondary window and COM live on another STA.
use super::{BARS_BROWSER_CHANGED, BrowserSession, INIT_FAILED, LIMITED};
use mpei_core::bars::{AcademicSnapshot, DiagnosticStage, Outcome, Trace};
use std::io;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, HWND};
use windows_sys::Win32::System::Threading::{CreateEventW, SetEvent};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

const BOOTING: u8 = 0;
const STARTED: u8 = 1;
const CANCELLED: u8 = 2;
const TIMED_OUT: u8 = 3;
pub(super) const INITIALIZING: &str = "Запускается WebView2…";
const TIMED_OUT_TEXT: &str =
    "WebView2 превысил время запуска. Приложение доступно; повторите позже.";
pub(super) const CLOSED: &str = "WebView2 закрыт. Для нового сеанса войдите снова.";
pub(super) const CLEANUP: &str =
    "WebView2 завершает очистку изолированного профиля. Повторите позже.";

static ACTIVE: AtomicBool = AtomicBool::new(false);
static LIMITED_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

pub(super) struct Active;
impl Drop for Active {
    fn drop(&mut self) {
        ACTIVE.store(false, Ordering::Release);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Fixture {
    Off,
    Normal,
    ControllerDelay,
    Watchdog,
    MissingRuntime,
    Extraction,
}

impl Fixture {
    fn selected() -> Self {
        if cfg!(feature = "bars-transport-diagnostics")
            && std::env::var_os("MPEI_WEBVIEW_SYNTHETIC").as_deref() == Some("1".as_ref())
        {
            match std::env::var("MPEI_WEBVIEW_TEST_DELAY").as_deref() {
                Ok("controller") => Self::ControllerDelay,
                Ok("watchdog") => Self::Watchdog,
                Ok("missing") => Self::MissingRuntime,
                Ok("extraction") => Self::Extraction,
                _ => Self::Normal,
            }
        } else {
            Self::Off
        }
    }
}

struct Update {
    status: &'static str,
    can_capture: bool,
    snapshot: Option<Box<AcademicSnapshot>>,
}

enum Watchdog {
    ArmSyntheticDelay,
    Done,
}

pub(super) struct Shared {
    parent: usize,
    wake: usize,
    state: AtomicU8,
    capture: AtomicBool,
    stage: Mutex<(DiagnosticStage, Instant)>,
    update: Mutex<Update>,
    startup_done: mpsc::SyncSender<Watchdog>,
    pub(super) trace: Trace,
}

impl Shared {
    pub(super) fn arm_synthetic_watchdog(&self) {
        let _ = self.startup_done.try_send(Watchdog::ArmSyntheticDelay);
    }

    pub(super) fn wake_handle(&self) -> HANDLE {
        self.wake as HANDLE
    }

    pub(super) fn wake(&self) {
        unsafe { SetEvent(self.wake_handle()) };
    }

    pub(super) fn stopping(&self) -> bool {
        self.state.load(Ordering::Acquire) >= CANCELLED
    }

    pub(super) fn stage(&self, stage: DiagnosticStage) -> Instant {
        let began = Instant::now();
        *self.stage.lock().unwrap() = (stage, began);
        self.trace.report_stage(stage, Outcome::Started, began);
        began
    }

    pub(super) fn started(&self) -> bool {
        let started = self
            .state
            .compare_exchange(BOOTING, STARTED, Ordering::AcqRel, Ordering::Acquire)
            .is_ok();
        let _ = self.startup_done.try_send(Watchdog::Done);
        started
    }

    pub(super) fn cancel(&self) {
        // Leave the watchdog's outcome visible if it already fired.
        if self.state.fetch_max(CANCELLED, Ordering::AcqRel) < CANCELLED {
            let _ = self.startup_done.try_send(Watchdog::Done);
        }
        self.wake();
    }

    pub(super) fn limit(&self) {
        *LIMITED_UNTIL.lock().unwrap() = Some(Instant::now() + Duration::from_secs(300));
    }

    fn expire(&self) {
        let mut update = self.update.lock().unwrap();
        let (stage, began) = *self.stage.lock().unwrap();
        if self
            .state
            .compare_exchange(BOOTING, TIMED_OUT, Ordering::AcqRel, Ordering::Acquire)
            .is_ok()
        {
            *update = Update {
                status: TIMED_OUT_TEXT,
                can_capture: false,
                snapshot: None,
            };
            drop(update);
            self.trace.report_stage(stage, Outcome::TimedOut, began);
            self.notify();
            self.wake();
        }
    }

    pub(super) fn publish(
        &self,
        status: &'static str,
        can_capture: bool,
        snapshot: Option<Box<AcademicSnapshot>>,
    ) {
        // Never overwrite the watchdog or publish a stale result after cancellation.
        let mut update = self.update.lock().unwrap();
        if self.stopping() {
            return;
        }
        update.status = status;
        update.can_capture = can_capture && update.snapshot.is_none() && snapshot.is_none();
        if snapshot.is_some() {
            update.snapshot = snapshot;
        }
        drop(update);
        self.notify();
    }

    pub(super) fn fail(&self, status: &'static str) {
        let mut update = self.update.lock().unwrap();
        if self.state.fetch_max(CANCELLED, Ordering::AcqRel) < CANCELLED {
            *update = Update {
                status,
                can_capture: false,
                snapshot: None,
            };
            let _ = self.startup_done.try_send(Watchdog::Done);
        }
        drop(update);
        self.notify();
        self.wake();
    }

    fn notify(&self) {
        unsafe { PostMessageW(self.parent as HWND, BARS_BROWSER_CHANGED, 0, 0) };
    }

    pub(super) fn take_capture(&self) -> bool {
        self.capture.swap(false, Ordering::AcqRel)
    }
}

impl Drop for Shared {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.wake_handle()) };
    }
}

pub(in crate::ui) struct BarsBrowser(Arc<Shared>);

impl BarsBrowser {
    pub(in crate::ui) fn open(parent: HWND, trace: Trace) -> Result<Self, &'static str> {
        if LIMITED_UNTIL
            .lock()
            .unwrap()
            .is_some_and(|until| until > Instant::now())
        {
            return Err(LIMITED);
        }
        if ACTIVE.swap(true, Ordering::AcqRel) {
            return Err(CLEANUP);
        }
        let active = Active;
        let wake = unsafe { CreateEventW(std::ptr::null(), 0, 0, std::ptr::null()) };
        if wake.is_null() {
            return Err(INIT_FAILED);
        }
        let fixture = Fixture::selected();
        let (startup_done, wait) = mpsc::sync_channel(2);
        let shared = Arc::new(Shared {
            parent: parent as usize,
            wake: wake as usize,
            state: AtomicU8::new(BOOTING),
            capture: AtomicBool::new(false),
            stage: Mutex::new((DiagnosticStage::BrowserSta, Instant::now())),
            update: Mutex::new(Update {
                status: INITIALIZING,
                can_capture: false,
                snapshot: None,
            }),
            startup_done,
            trace,
        });
        let watcher = shared.clone();
        spawn("BARS WebView watchdog", move || {
            match wait.recv_timeout(Duration::from_secs(30)) {
                Ok(Watchdog::Done) => {}
                Ok(Watchdog::ArmSyntheticDelay) => {
                    if wait.recv_timeout(Duration::from_secs(2)).is_err() {
                        watcher.expire();
                    }
                }
                Err(_) => watcher.expire(),
            }
        })
        .map_err(|_| INIT_FAILED)?;
        let worker = shared.clone();
        if spawn("BARS WebView STA", move || {
            let _active = active;
            BrowserSession::run(worker, fixture);
        })
        .is_err()
        {
            shared.cancel();
            return Err(INIT_FAILED);
        }
        Ok(Self(shared))
    }

    pub(in crate::ui) fn capture(&self) {
        if self.can_capture() {
            self.0.capture.store(true, Ordering::Release);
            self.0.wake();
        }
    }

    pub(in crate::ui) fn can_capture(&self) -> bool {
        !self.0.stopping() && self.0.update.lock().unwrap().can_capture
    }

    pub(in crate::ui) fn update(&self) -> (Option<Box<AcademicSnapshot>>, &'static str, bool) {
        let mut update = self.0.update.lock().unwrap();
        let stopped = self.0.stopping();
        let snapshot = if stopped {
            None
        } else {
            update.snapshot.take()
        };
        (snapshot, update.status, stopped)
    }
}

impl Drop for BarsBrowser {
    fn drop(&mut self) {
        self.0.cancel();
    }
}

pub(super) fn spawn(name: &str, body: impl FnOnce() + Send + 'static) -> io::Result<()> {
    std::thread::Builder::new()
        .name(name.into())
        .spawn(body)
        .map(|_| ())
}

/// A directory itself is the durable cleanup intent, under the application's
/// per-user data root. A lease also serializes other processes using that root.
pub(super) struct Profile {
    pub(super) directory: PathBuf,
    _lease: std::fs::File,
}

impl Profile {
    pub(super) fn open() -> io::Result<Self> {
        use std::{fs, os::windows::fs::MetadataExt};
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        let base = PathBuf::from(std::env::var_os("LOCALAPPDATA").ok_or(io::ErrorKind::NotFound)?)
            .join("MPEI Lite Win")
            .join("browser-private-v1");
        fs::create_dir_all(&base)?;
        if fs::symlink_metadata(&base)?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let lease = fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .open(base.join("lease"))?;
        lease.try_lock().map_err(io::Error::from)?;
        for entry in fs::read_dir(&base)? {
            let entry = entry?;
            if entry.file_name().to_string_lossy().starts_with("session-") {
                remove_profile(&entry.path())?;
            }
        }
        let directory = tempfile::Builder::new()
            .prefix("session-")
            .tempdir_in(base)?
            .keep();
        Ok(Self {
            directory,
            _lease: lease,
        })
    }

    pub(super) fn clean(&self) -> io::Result<()> {
        remove_profile(&self.directory)
    }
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
