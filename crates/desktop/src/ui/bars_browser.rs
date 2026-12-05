//! Single-use WebView2 session on its own pumped STA.
mod cookies;
mod host;
pub(super) use host::{BarsBrowser, BrowserResult};

use super::{BARS_BROWSER_CHANGED, wide};
use crate::bars_browser_profile::Profile;
use crate::bars_browser_state::BrowserCookies;
use host::{CLEANUP, CLOSED, Fixture, INITIALIZING, Shared};
use mpei_core::bars::{
    AcademicSnapshot, BROWSER_START, BrowserCapture, BrowserExtraction, BrowserNext,
    DiagnosticKind, DiagnosticStage, Failure, Outcome, browser_can_capture,
    browser_navigation_allowed, browser_origin_allowed, browser_route,
};
use std::cell::{Cell, RefCell};
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::rc::{Rc, Weak};
use std::sync::{
    Arc,
    mpsc::{self, Receiver},
};
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::Win32::Foundation::{HWND as ComWindow, RECT as ComRect};
use windows::core::{Error, Interface, PCWSTR, PWSTR, Result};
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WAIT_FAILED, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{COLOR_WINDOW, HBRUSH};
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

const INIT_FAILED: &str =
    "Не удалось открыть WebView2. Установите актуальную версию Microsoft Edge WebView2 Runtime.";
const ISOLATION_FAILED: &str = "Не удалось безопасно изолировать профиль WebView2.";
const READY: &str = "Страница БАРС открыта. Войдите и подтвердите код MAX на сайте.";
const REPORTS: &str = "Завершите вход на сайте и нажмите «Загрузить оценки».";
const DENIED: &str = "БАРС отказал в доступе (HTTP 403). Запрос не повторён.";
const LIMITED: &str = "БАРС ограничил запросы (HTTP 429). Повторите позже.";
const BAD_PAGE: &str = "Не удалось открыть страницу БАРС. Автоматического повтора не будет.";
const PARSE_FAILED: &str = "Не удалось подтвердить оценки. Сохранённые данные не изменены.";
const EXPIRED: &str = "Сессия не подтверждена. Завершите вход на сайте.";
const FIXTURE_URL: &str = "https://mpei-bars-smoke.invalid/";
const FIXTURE_HTML: &[u8] = br#"<!doctype html><title>BARS synthetic offline fixture</title>
<input aria-label="Synthetic browser keyboard input">
<script>
let w = innerWidth, h = innerHeight;
addEventListener('resize', () => {
    if (innerWidth > w + 35 && innerHeight > h + 35) document.title = 'BARS synthetic resized';
});
</script>"#;
const FIXTURE_MAIN: &str = "https://bars.mpei.ru/bars_web/ST_Study/Main/Main?studentID=synth-a";
const FIXTURE_SUMMARY: &str =
    "https://bars.mpei.ru/bars_web/ST_Study/Main/Summary?studentID=synth-a";
const FIXTURE_MAIN_HTML: &str =
    include_str!("../../../core/tests/fixtures/bars/rendered-main.html");
const FIXTURE_SUMMARY_HTML: &str =
    include_str!("../../../core/tests/fixtures/bars/rendered-summary.html");
const SNAPSHOT_JS: &str = include_str!("bars_browser/snapshot.js");
const DOM_RETRIES: u8 = 8;
const DOM_RECHECK: Duration = Duration::from_millis(400);

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

const CLASS: *const u16 = w!("MPEI.Lite.Win.BarsBrowser");
const PROCESS_FAILED: &str =
    "Процесс WebView2 завершился или не отвечает. Откройте новый сеанс после очистки профиля.";

thread_local! {
    static SESSION: RefCell<Weak<BrowserSession>> = const { RefCell::new(Weak::new()) };
}

struct DomRead {
    generation: u64,
    uri: String,
    remaining: u8,
}

type Parse = (DomRead, BrowserCapture, BrowserExtraction);

enum Completion {
    Environment(Result<ICoreWebView2Environment>),
    Controller(Result<ICoreWebView2Controller>, ICoreWebView2Environment),
}

struct BrowserSession {
    window: HWND,
    label: HWND,
    shared: Arc<Shared>,
    controller: RefCell<Option<ICoreWebView2Controller>>,
    completion: RefCell<Option<Completion>>,
    pending: Cell<bool>,
    resize: Cell<bool>,
    focus: Cell<bool>,
    status: Cell<&'static str>,
    ready: Cell<bool>,
    restoring: Cell<bool>,
    sealed: Cell<bool>,
    cookie_export: RefCell<Option<Box<AcademicSnapshot>>>,
    nav_id: Cell<u64>,
    generation: Cell<u64>,
    capture: RefCell<Option<BrowserCapture>>,
    parser: RefCell<Option<Receiver<Parse>>>,
    requested: RefCell<Option<String>>,
    read_next: RefCell<Option<DomRead>>,
    read_retry: RefCell<Option<(Instant, DomRead)>>,
    deadline: Cell<Option<Instant>>,
    fixture: Fixture,
    defer_cleanup: Cell<bool>,
    process_exit_subscription: RefCell<Option<(ICoreWebView2Environment5, i64)>>,
    browser_process_exited: Cell<bool>,
}

impl BrowserSession {
    fn run(shared: Arc<Shared>, fixture: Fixture) {
        use DiagnosticStage::*;
        if shared.stopping() {
            return;
        }
        let began = shared.stage(BrowserSta);
        let hr = unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) };
        if hr < 0 {
            shared
                .trace
                .report_browser_stage(BrowserSta, Outcome::InvalidState, began, Some(hr));
            shared.fail(INIT_FAILED);
            return;
        }
        let apartment = Apartment;
        shared.trace.report_stage(BrowserSta, Outcome::Ok, began);
        if shared.stopping() {
            return;
        }
        let began = shared.stage(BrowserProfile);
        // Reject overrides before creating any browser profile.
        if [
            "WEBVIEW2_USER_DATA_FOLDER",
            "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",
            "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        ]
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty()))
        {
            shared
                .trace
                .report_stage(BrowserProfile, Outcome::InvalidState, began);
            shared.fail(ISOLATION_FAILED);
            return;
        }
        let profile = match Profile::open() {
            Ok(profile) => profile,
            Err(_) => {
                shared
                    .trace
                    .report_stage(BrowserProfile, Outcome::CleanupRequired, began);
                shared.fail(CLEANUP);
                return;
            }
        };
        shared
            .trace
            .report_stage(BrowserProfile, Outcome::Ok, began);
        let mut defer_cleanup = false;
        if !shared.stopping() {
            let began = shared.stage(BrowserWindow);
            match Self::new(shared.clone(), fixture) {
                Some(view) => {
                    shared.trace.report_stage(BrowserWindow, Outcome::Ok, began);
                    SESSION.with(|slot| slot.replace(Rc::downgrade(&view)));
                    if view.start_environment(&profile).is_err() {
                        view.halt(INIT_FAILED);
                    }
                    view.pump(&profile);
                    defer_cleanup = view.defer_cleanup.get();
                    SESSION.with(|slot| slot.replace(Weak::new()));
                }
                None => {
                    shared
                        .trace
                        .report_stage(BrowserWindow, Outcome::InvalidState, began);
                    shared.fail(INIT_FAILED);
                }
            }
        }
        // Release COM on its owner before any profile filesystem work.
        drop(apartment);
        let began = shared.stage(BrowserCleanup);
        shared.trace.report_stage(
            BrowserCleanup,
            if !defer_cleanup && profile.clean().is_ok() {
                Outcome::Ok
            } else {
                Outcome::CleanupRequired
            },
            began,
        );
    }

    fn new(shared: Arc<Shared>, fixture: Fixture) -> Option<Rc<Self>> {
        unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            let class = WNDCLASSW {
                lpfnWndProc: Some(browser_window_proc),
                hInstance: instance,
                hCursor: LoadCursorW(std::ptr::null_mut(), IDC_ARROW),
                hbrBackground: (COLOR_WINDOW + 1) as HBRUSH,
                lpszClassName: CLASS,
                ..std::mem::zeroed()
            };
            // Only one session at a time; the class persists across attempts.
            if RegisterClassW(&class) == 0 && windows_sys::Win32::Foundation::GetLastError() != 1410
            {
                return None;
            }
            // Deliberately no owner HWND: Win32 must not attach the browser
            // input queue to the main STA via a cross-thread parent/owner.
            let window = CreateWindowExW(
                0,
                CLASS,
                w!("БАРС — Вход"),
                WS_OVERLAPPEDWINDOW,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                840,
                650,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            if window.is_null() {
                return None;
            }
            let label = CreateWindowExW(
                0,
                w!("STATIC"),
                w!("Запускается WebView2…"),
                WS_CHILD | WS_VISIBLE,
                12,
                12,
                350,
                28,
                window,
                std::ptr::null_mut(),
                instance,
                std::ptr::null(),
            );
            ShowWindow(window, SW_SHOWNORMAL);
            windows_sys::Win32::Graphics::Gdi::UpdateWindow(window);
            Some(Rc::new(Self {
                window,
                label,
                shared,
                fixture,
                controller: RefCell::new(None),
                completion: RefCell::new(None),
                pending: Cell::new(false),
                resize: Cell::new(false),
                focus: Cell::new(true),
                status: Cell::new(INITIALIZING),
                ready: Cell::new(false),
                restoring: Cell::new(false),
                sealed: Cell::new(false),
                cookie_export: RefCell::new(None),
                nav_id: Cell::new(0),
                generation: Cell::new(0),
                capture: RefCell::new(None),
                parser: RefCell::new(None),
                requested: RefCell::new(None),
                read_next: RefCell::new(None),
                read_retry: RefCell::new(None),
                deadline: Cell::new(None),
                defer_cleanup: Cell::new(false),
                process_exit_subscription: RefCell::new(None),
                browser_process_exited: Cell::new(false),
            }))
        }
    }

    fn start_environment(self: &Rc<Self>, profile: &Profile) -> Result<()> {
        use DiagnosticStage::*;
        if self.shared.stopping() {
            return Ok(());
        }
        unsafe {
            self.step(BrowserRuntime, || {
                if self.fixture == Fixture::MissingRuntime {
                    return Err(Error::from_hresult(windows::core::HRESULT(
                        0x8007_0002_u32 as i32,
                    )));
                }
                let mut version = PWSTR::null();
                GetAvailableCoreWebView2BrowserVersionString(PCWSTR::null(), &mut version)?;
                drop(take_pwstr(version));
                Ok(())
            })?;
        }
        if self.shared.stopping() {
            return Ok(());
        }
        let folder: Vec<u16> = profile
            .directory
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
        let pending = Rc::downgrade(self);
        let began = Instant::now();
        let done =
            CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
                if let Some(view) = pending.upgrade() {
                    let result = hr.and_then(|_| env.ok_or_else(Error::empty));
                    view.report_call(BrowserEnvironmentCallback, &result, began);
                    view.completion
                        .replace(Some(Completion::Environment(result)));
                    view.shared.wake();
                }
                Ok(())
            }));
        self.pending.set(true);
        let result = self.step(BrowserEnvironmentRequest, || unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                PCWSTR(folder.as_ptr()),
                None,
                &done,
            )
        });
        if result.is_err() {
            self.pending.set(false);
        } else if self.completion.borrow().is_none() {
            self.shared.stage(BrowserEnvironmentCallback);
        }
        result
    }

    fn step<T>(&self, stage: DiagnosticStage, call: impl FnOnce() -> Result<T>) -> Result<T> {
        let began = self.shared.stage(stage);
        let result = call();
        self.report_call(stage, &result, began);
        result
    }

    fn report_call<T>(&self, stage: DiagnosticStage, result: &Result<T>, began: Instant) {
        let hresult = result.as_ref().err().map(|error| error.code().0);
        let outcome = if stage == DiagnosticStage::BrowserRuntime
            && hresult == Some(0x8007_0002_u32 as i32)
        {
            Outcome::NotPresent
        } else {
            result_outcome(result)
        };
        self.shared
            .trace
            .report_browser_stage(stage, outcome, began, hresult);
    }

    fn create_controller(
        self: &Rc<Self>,
        env: ICoreWebView2Environment,
        profile: &Profile,
    ) -> Result<()> {
        use DiagnosticStage::*;
        unsafe {
            let Some((env10, options)) = self.step(BrowserControllerOptions, || {
                let env7 = env.cast::<ICoreWebView2Environment7>()?;
                let mut active = PWSTR::null();
                env7.UserDataFolder(&mut active)?;
                let active = take_pwstr(active);
                if profile.directory != Path::new(&active) {
                    self.halt(ISOLATION_FAILED);
                    return Ok(None);
                }
                self.subscribe_process_exit(&env)?;
                let env10 = env.cast::<ICoreWebView2Environment10>()?;
                let options = env10.CreateCoreWebView2ControllerOptions()?;
                options.SetIsInPrivateModeEnabled(true)?;
                Ok(Some((env10, options)))
            })?
            else {
                return Ok(());
            };
            let began = self.shared.stage(BrowserControllerRequest);
            if matches!(self.fixture, Fixture::ControllerDelay | Fixture::Watchdog) {
                self.set_status("WebView2 synthetic controller delay.");
                if self.fixture == Fixture::Watchdog {
                    self.shared.arm_synthetic_watchdog();
                }
                // Model an SDK call blocking this apartment before a controller
                // exists; there is deliberately no message pump in this wait.
                std::thread::sleep(Duration::from_secs(if self.fixture == Fixture::Watchdog {
                    12
                } else {
                    5
                }));
            }
            if self.shared.stopping() {
                self.shared
                    .trace
                    .report_stage(BrowserControllerRequest, Outcome::Cancelled, began);
                return Ok(());
            }
            let pending = Rc::downgrade(self);
            let callback_started = Instant::now();
            let done = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                move |hr, controller| {
                    if let Some(view) = pending.upgrade() {
                        let result = hr.and_then(|_| controller.ok_or_else(Error::empty));
                        view.report_call(BrowserControllerCallback, &result, callback_started);
                        view.completion
                            .replace(Some(Completion::Controller(result, env)));
                        view.shared.wake();
                    }
                    Ok(())
                },
            ));
            self.pending.set(true);
            let result = env10.CreateCoreWebView2ControllerWithOptions(
                ComWindow(self.window),
                &options,
                &done,
            );
            self.report_call(BrowserControllerRequest, &result, began);
            if result.is_err() {
                self.pending.set(false);
            } else if self.completion.borrow().is_none() {
                self.shared.stage(BrowserControllerCallback);
            }
            result
        }
    }

    fn pump(self: &Rc<Self>, profile: &Profile) {
        let mut hidden = false;
        loop {
            let completion = self.completion.borrow_mut().take();
            if let Some(completion) = completion {
                self.pending.set(false);
                let result = match completion {
                    Completion::Environment(env) if !self.shared.stopping() => {
                        env.and_then(|env| self.create_controller(env, profile))
                    }
                    Completion::Controller(ctrl, env) => ctrl.and_then(|ctrl| {
                        // Retain a late controller only to close it on this STA.
                        self.controller.replace(Some(ctrl.clone()));
                        if self.shared.stopping() {
                            return Ok(());
                        }
                        self.step(DiagnosticStage::BrowserConfigure, || {
                            self.attach(ctrl.clone(), &env)
                        })?;
                        if !self.shared.stopping() {
                            self.step(DiagnosticStage::BrowserInitialNavigate, || {
                                let wv = unsafe { ctrl.CoreWebView2()? };
                                self.restore_cookies(&wv)?;
                                self.deadline
                                    .set(Some(Instant::now() + Duration::from_secs(25)));
                                let url = match self.fixture {
                                    Fixture::Off => BROWSER_START,
                                    Fixture::Extraction
                                    | Fixture::ExtractionOffline
                                    | Fixture::ExtractionExpired => FIXTURE_MAIN,
                                    _ => FIXTURE_URL,
                                };
                                unsafe { wv.Navigate(PCWSTR(wide(url).as_ptr())) }
                            })?;
                            self.shared.started();
                        }
                        Ok(())
                    }),
                    _ => Ok(()),
                };
                if result.is_err() {
                    self.halt(INIT_FAILED);
                }
            }
            if self.shared.stopping() {
                if !hidden {
                    unsafe { ShowWindow(self.window, SW_HIDE) };
                    hidden = true;
                }
                // Do not tear down the apartment with the loader/controller
                // callback outstanding. Main shutdown does not wait on this STA.
                if !self.pending.get() {
                    break;
                }
            } else {
                if self.resize.replace(false) && self.resize_controller().is_err() {
                    self.halt(BAD_PAGE);
                    continue;
                }
                if self.focus.replace(false) && unsafe { GetForegroundWindow() == self.window } {
                    let ctrl = self.controller.borrow().clone();
                    if let Some(ctrl) = ctrl {
                        let _ =
                            unsafe { ctrl.MoveFocus(COREWEBVIEW2_MOVE_FOCUS_REASON_PROGRAMMATIC) };
                    }
                }
                if self.shared.take_capture() {
                    self.capture();
                }
                let next = self.read_next.borrow_mut().take().or_else(|| {
                    let mut retry = self.read_retry.borrow_mut();
                    if retry.as_ref().is_some_and(|(at, _)| Instant::now() >= *at) {
                        retry.take().map(|(_, read)| read)
                    } else {
                        None
                    }
                });
                if let Some(read) = next
                    && self.generation.get() == read.generation
                {
                    if let Some(wv) = self.webview()
                        && source(&wv).as_deref() == Ok(read.uri.as_str())
                    {
                        self.read(&wv, read);
                    } else {
                        self.restore_after_read(PARSE_FAILED);
                    }
                }
                self.poll();
            }
            let timeout = if self.shared.stopping() {
                u32::MAX
            } else {
                self.deadline
                    .get()
                    .into_iter()
                    .chain(self.read_retry.borrow().as_ref().map(|(at, _)| *at))
                    .min()
                    .map_or(u32::MAX, |at| {
                        (at.saturating_duration_since(Instant::now()).as_millis() as u32).max(1)
                    })
            };
            let wake = self.shared.wake_handle();
            unsafe {
                let wait = MsgWaitForMultipleObjectsEx(
                    1,
                    &wake,
                    timeout,
                    QS_ALLINPUT,
                    MWMO_INPUTAVAILABLE,
                );
                if wait == WAIT_FAILED {
                    self.defer_cleanup.set(self.pending.get());
                    self.halt(BAD_PAGE);
                    break;
                }
                dispatch_browser_messages();
            }
        }
        self.close();
    }

    fn synthetic(&self) -> bool {
        self.fixture != Fixture::Off
    }

    fn synthetic_shell(&self) -> bool {
        self.synthetic() && !self.fixture.extraction()
    }

    fn fixture_target(&self, uri: &str) -> bool {
        match self.fixture {
            Fixture::Off => false,
            fixture if fixture.extraction() => matches!(uri, FIXTURE_MAIN | FIXTURE_SUMMARY),
            _ => uri == FIXTURE_URL,
        }
    }

    fn fixture_response(&self, uri: &str) -> Option<Vec<u8>> {
        if self.shared.stopping() || !self.fixture_target(uri) {
            return None;
        }
        let source = match uri {
            FIXTURE_MAIN => FIXTURE_MAIN_HTML,
            FIXTURE_SUMMARY
                if std::env::var_os("MPEI_WEBVIEW_SYNTHETIC_DASHBOARD").as_deref()
                    == Some("1".as_ref()) =>
            {
                include_str!("../../../core/tests/fixtures/bars/rendered-dashboard-summary.html")
            }
            FIXTURE_SUMMARY => FIXTURE_SUMMARY_HTML,
            _ => return Some(FIXTURE_HTML.to_vec()),
        };
        let source = if uri == FIXTURE_MAIN
            && std::env::var_os("MPEI_WEBVIEW_SYNTHETIC_GRADE").as_deref()
                == Some("corrected".as_ref())
        {
            std::borrow::Cow::Owned(source.replace(
                "<td>Итоговая оценка</td><td>90</td>",
                "<td>Итоговая оценка</td><td>95</td>",
            ))
        } else {
            std::borrow::Cow::Borrowed(source)
        };
        // Exercise real WebView2 JSON decoding and a DOM AJAX-like update
        // without contacting BARS. Changing selectedIndex does not rewrite
        // the original selected attribute in the source markup.
        Some(
            format!(
                r#"<!doctype html><body><template>{source}</template><script>
            setTimeout(() => {{
                const contents = document.querySelector('template').content.cloneNode(true);
                if (contents.querySelector('#div-Student_SemesterSheet__Mark')) {{
                    contents.querySelector('#ddl_StudyFilterSemester').selectedIndex = 1;
                }}
                document.body.replaceChildren(contents);
            }}, 1400);
        </script>"#
            )
            .into_bytes(),
        )
    }

    fn resize_controller(&self) -> Result<()> {
        let ctrl = self.controller.borrow().clone();
        if let Some(ctrl) = ctrl {
            let mut r = RECT::default();
            if unsafe { GetClientRect(self.window, &mut r) } == 0 {
                return Err(Error::from_thread());
            }
            unsafe {
                ctrl.NotifyParentWindowPositionChanged()?;
                ctrl.SetBounds(ComRect {
                    left: r.left,
                    top: r.top,
                    right: r.right,
                    bottom: r.bottom,
                })?;
            }
        }
        Ok(())
    }

    fn attach(
        self: &Rc<Self>,
        ctrl: ICoreWebView2Controller,
        env: &ICoreWebView2Environment,
    ) -> Result<()> {
        unsafe {
            if self.shared.stopping() {
                return Ok(());
            }
            let wv = ctrl.CoreWebView2()?;
            let mut in_private = false.into();
            wv.cast::<ICoreWebView2_13>()?
                .Profile()?
                .IsInPrivateModeEnabled(&mut in_private)?;
            if self.shared.stopping() {
                return Ok(());
            }
            if !in_private.as_bool() {
                self.halt(ISOLATION_FAILED);
                return Ok(());
            }
            let settings = wv.Settings()?;
            settings.SetIsWebMessageEnabled(false)?;
            settings.SetAreHostObjectsAllowed(false)?;
            settings.SetAreDevToolsEnabled(false)?;
            settings.SetAreDefaultContextMenusEnabled(false)?;
            settings
                .cast::<ICoreWebView2Settings3>()?
                .SetAreBrowserAcceleratorKeysEnabled(false)?;
            let settings4 = settings.cast::<ICoreWebView2Settings4>()?;
            settings4.SetIsPasswordAutosaveEnabled(false)?;
            settings4.SetIsGeneralAutofillEnabled(false)?;
            let configuring_policy = self.shared.stage(DiagnosticStage::BrowserPolicy);
            let mut token = 0;
            wv.add_NewWindowRequested(
                &NewWindowRequestedEventHandler::create(Box::new(|_, args| {
                    args.ok_or_else(Error::empty)?.SetHandled(true)
                })),
                &mut token,
            )?;
            wv.add_PermissionRequested(
                &PermissionRequestedEventHandler::create(Box::new(|_, args| {
                    args.ok_or_else(Error::empty)?
                        .SetState(COREWEBVIEW2_PERMISSION_STATE_DENY)
                })),
                &mut token,
            )?;
            wv.cast::<ICoreWebView2_4>()?.add_DownloadStarting(
                &DownloadStartingEventHandler::create(Box::new(|_, args| {
                    let args = args.ok_or_else(Error::empty)?;
                    args.SetCancel(true)?;
                    args.SetHandled(true)
                })),
                &mut token,
            )?;
            wv.cast::<ICoreWebView2_14>()?
                .add_ServerCertificateErrorDetected(
                    &ServerCertificateErrorDetectedEventHandler::create(Box::new(|_, args| {
                        args.ok_or_else(Error::empty)?
                            .SetAction(COREWEBVIEW2_SERVER_CERTIFICATE_ERROR_ACTION_CANCEL)
                    })),
                    &mut token,
                )?;
            wv.cast::<ICoreWebView2_18>()?
                .add_LaunchingExternalUriScheme(
                    &LaunchingExternalUriSchemeEventHandler::create(Box::new(|_, args| {
                        args.ok_or_else(Error::empty)?.SetCancel(true)
                    })),
                    &mut token,
                )?;
            wv.add_FrameNavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(|_, args| {
                    let args = args.ok_or_else(Error::empty)?;
                    let target = event_uri(&args)?;
                    args.SetCancel(target != "about:blank" && !browser_navigation_allowed(&target))
                })),
                &mut token,
            )?;
            let env = env.clone();
            let policy = Rc::downgrade(self);
            wv.cast::<ICoreWebView2_22>()?
                .AddWebResourceRequestedFilterWithRequestSourceKinds(
                    PCWSTR(wide("*").as_ptr()),
                    COREWEBVIEW2_WEB_RESOURCE_CONTEXT_ALL,
                    COREWEBVIEW2_WEB_RESOURCE_REQUEST_SOURCE_KINDS_ALL,
                )?;
            wv.add_WebResourceRequested(
                &WebResourceRequestedEventHandler::create(Box::new(move |_, args| {
                    let args = args.ok_or_else(Error::empty)?;
                    let uri = request_uri(&args.Request()?)?;
                    let view = policy.upgrade();
                    if let Some(html) = view.as_ref().and_then(|view| view.fixture_response(&uri)) {
                        let stream = windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal(
                            windows::Win32::Foundation::HGLOBAL::default(), true)?;
                        stream.Write(html.as_ptr().cast(), html.len() as u32, None).ok()?;
                        stream.Seek(0, windows::Win32::System::Com::STREAM_SEEK_SET, None)?;
                        let status = match view.as_ref().map(|view| view.fixture) {
                            Some(Fixture::ExtractionOffline) => 503,
                            Some(Fixture::ExtractionExpired) => 401,
                            _ => 200,
                        };
                        let response = env.CreateWebResourceResponse(
                            &stream, status, PCWSTR(wide("Synthetic response").as_ptr()),
                            PCWSTR(wide("Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store").as_ptr()))?;
                        args.SetResponse(&response)?;
                        return Ok(());
                    }
                    let allowed = view.is_some_and(|view| !view.shared.stopping()
                        && !view.sealed.get() && !view.synthetic() && browser_origin_allowed(&uri));
                    if !allowed {
                        let response = env.CreateWebResourceResponse(
                            None,
                            403,
                            PCWSTR(wide("Blocked by host").as_ptr()),
                            PCWSTR::null(),
                        )?;
                        args.SetResponse(&response)?;
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let weak = Rc::downgrade(self);
            wv.add_NavigationStarting(
                &NavigationStartingEventHandler::create(Box::new(move |_, args| {
                    let args = args.ok_or_else(Error::empty)?;
                    let Some(view) = weak.upgrade() else {
                        return args.SetCancel(true);
                    };
                    let uri = event_uri(&args)?;
                    if view.shared.stopping()
                        || view.sealed.get()
                        || (view.synthetic() && !view.fixture_target(&uri))
                        || (!view.synthetic_shell() && !browser_navigation_allowed(&uri))
                    {
                        return args.SetCancel(true);
                    }
                    let allowed = {
                        let capture = view.capture.borrow();
                        let requested = view.requested.borrow();
                        if let (Some(capture), Some(requested)) =
                            (capture.as_ref(), requested.as_ref())
                        {
                            capture.allows_navigation(requested, &uri)
                        } else {
                            view.synthetic_shell()
                                || (capture.is_none()
                                    && view.parser.borrow().is_none()
                                    && BrowserCapture::is_passive_navigation(&uri))
                        }
                    };
                    if !allowed {
                        return args.SetCancel(true);
                    }
                    let mut id = 0;
                    args.NavigationId(&mut id)?;
                    view.nav_id.set(id);
                    view.generation.set(view.generation.get().wrapping_add(1));
                    view.ready.set(false);
                    view.deadline
                        .set(Some(Instant::now() + Duration::from_secs(25)));
                    view.notify();
                    Ok(())
                })),
                &mut token,
            )?;
            let weak = Rc::downgrade(self);
            wv.add_NavigationCompleted(
                &NavigationCompletedEventHandler::create(Box::new(move |sender, args| {
                    if let Some(view) = weak.upgrade()
                        && let (Some(wv), Some(args)) = (sender, args)
                        && view.completed(&wv, &args).is_err()
                    {
                        view.halt(BAD_PAGE);
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            let weak = Rc::downgrade(self);
            wv.cast::<ICoreWebView2_2>()?
                .add_WebResourceResponseReceived(
                    &WebResourceResponseReceivedEventHandler::create(Box::new(move |_, args| {
                        if let Some(view) = weak.upgrade()
                            && let Some(args) = args
                            && let Ok(uri) = request_uri(&args.Request()?)
                            && !view.sealed.get()
                            && browser_origin_allowed(&uri)
                            && uri.split('?').next().is_some_and(|u| {
                                u.ends_with("/Auth/JSON_SendAF2_Code")
                                    || u.ends_with("/Auth/LoginCode")
                            })
                        {
                            let mut status = 0;
                            args.Response()?.StatusCode(&mut status)?;
                            if status == 403 || status == 429 {
                                view.halt(if status == 403 { DENIED } else { LIMITED });
                            }
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            let weak = Rc::downgrade(self);
            wv.add_ProcessFailed(
                &ProcessFailedEventHandler::create(Box::new(move |_, _| {
                    if let Some(view) = weak.upgrade() {
                        view.process_failed();
                    }
                    Ok(())
                })),
                &mut token,
            )?;
            self.shared.trace.report_stage(
                DiagnosticStage::BrowserPolicy,
                Outcome::Ok,
                configuring_policy,
            );
            self.step(DiagnosticStage::BrowserBounds, || self.resize_controller())?;
            if !self.label.is_null() {
                ShowWindow(self.label, SW_HIDE);
            }
            ctrl.SetIsVisible(true)?;
            if self.synthetic_shell() {
                let view = Rc::downgrade(self);
                wv.add_DocumentTitleChanged(
                    &DocumentTitleChangedEventHandler::create(Box::new(move |sender, _| {
                        if let (Some(view), Some(wv)) = (view.upgrade(), sender) {
                            let mut title = PWSTR::null();
                            wv.DocumentTitle(&mut title)?;
                            if take_pwstr(title) == "BARS synthetic resized" {
                                view.set_status("WebView2 synthetic fixture resized.");
                            }
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
                self.set_status("WebView2 controller ready; rendering offline fixture.");
                let view = Rc::downgrade(self);
                wv.cast::<ICoreWebView2_2>()?.add_DOMContentLoaded(
                    &DOMContentLoadedEventHandler::create(Box::new(move |sender, _| {
                        if let Some(wv) = sender {
                            let view = view.clone();
                            let done = ExecuteScriptCompletedHandler::create(Box::new(
                                move |hr, result| {
                                    if let Some(view) = view.upgrade()
                                        && !view.shared.stopping()
                                        && hr.is_ok()
                                        && result == "true"
                                    {
                                        view.deadline.set(None);
                                        view.set_status("WebView2 synthetic fixture loaded.");
                                    }
                                    Ok(())
                                },
                            ));
                            wv.ExecuteScript(
                                PCWSTR(
                                    wide("document.title === 'BARS synthetic offline fixture'")
                                        .as_ptr(),
                                ),
                                &done,
                            )?;
                        }
                        Ok(())
                    })),
                    &mut token,
                )?;
            }
            self.focus.set(true);
            self.shared.wake();
            Ok(())
        }
    }

    fn completed(
        self: &Rc<Self>,
        wv: &ICoreWebView2,
        args: &ICoreWebView2NavigationCompletedEventArgs,
    ) -> Result<()> {
        unsafe {
            let mut id = 0;
            args.NavigationId(&mut id)?;
            if self.shared.stopping() || self.sealed.get() || id != self.nav_id.get() {
                return Ok(());
            }
            if self.synthetic_shell() {
                return Ok(());
            }
            self.deadline.set(None);
            let mut status = 0;
            args.cast::<ICoreWebView2NavigationCompletedEventArgs2>()?
                .HttpStatusCode(&mut status)?;
            let mut success = false.into();
            args.IsSuccess(&mut success)?;
            let uri = source(wv)?;
            self.shared
                .trace
                .measure(
                    DiagnosticStage::BrowserNavigation,
                    DiagnosticKind::Http,
                    Some(browser_route(&uri)),
                )
                .finish_http(
                    match status {
                        403 => Outcome::AccessDenied,
                        429 => Outcome::RateLimited,
                        400..=599 => Outcome::HttpFailure,
                        _ if success.as_bool() => Outcome::Ok,
                        _ => Outcome::Network,
                    },
                    u16::try_from(status).ok(),
                    None,
                );
            if self.restoring.get()
                && (status == 401
                    || ((200..300).contains(&status)
                        && uri.split('?').next().is_some_and(|url| {
                            url == "https://bars.mpei.ru/bars_web/Auth/Login"
                                || url == "https://bars.mpei.ru/bars_web/Auth/LoginCode"
                        })))
            {
                self.expire_session();
                return Ok(());
            }
            if !success.as_bool() || status >= 400 {
                self.halt(match status {
                    403 => DENIED,
                    429 => LIMITED,
                    _ => BAD_PAGE,
                });
                return Ok(());
            }
            if !browser_navigation_allowed(&uri) {
                self.halt(BAD_PAGE);
                return Ok(());
            }
            let continuing = self.capture.borrow().is_some();
            self.ready.set(if continuing {
                browser_can_capture(&uri)
            } else {
                BrowserCapture::is_entry_document(&uri)
            });
            if continuing && self.ready.get() {
                self.queue_read(uri);
            } else if self.restoring.get() && self.ready.get() && !continuing {
                // Capture only after the official entry route finishes.
                self.capture.replace(Some(BrowserCapture::default()));
                self.queue_read(uri);
            } else if self.restoring.get() {
                // An unfamiliar or incomplete page proves neither login nor expiry.
                self.halt(PARSE_FAILED);
            } else {
                if continuing {
                    self.capture.borrow_mut().take();
                    self.requested.borrow_mut().take();
                }
                self.set_status(if continuing {
                    EXPIRED
                } else if self.ready.get() {
                    REPORTS
                } else {
                    READY
                });
            }
            Ok(())
        }
    }

    pub(super) fn capture(self: &Rc<Self>) {
        if !self.can_capture() {
            return;
        }
        let Some(wv) = self.webview() else {
            return;
        };
        let Ok(uri) = source(&wv) else {
            return;
        };
        if !BrowserCapture::is_entry_document(&uri) {
            self.set_status(EXPIRED);
            return;
        }
        self.capture.replace(Some(BrowserCapture::default()));
        self.queue_read(uri);
    }

    fn queue_read(&self, uri: String) {
        self.read_next.replace(Some(DomRead {
            generation: self.generation.get(),
            uri,
            remaining: DOM_RETRIES,
        }));
        self.shared.wake();
    }

    fn read(self: &Rc<Self>, wv: &ICoreWebView2, read: DomRead) {
        self.set_status("Проверяем данные БАРС…");
        let weak = Rc::downgrade(self);
        let generation = read.generation;
        let uri = read.uri.clone();
        let done = ExecuteScriptCompletedHandler::create(Box::new(move |hr, body| {
            let Some(view) = weak.upgrade() else {
                return Ok(());
            };
            if view.shared.stopping() || view.generation.get() != read.generation {
                return Ok(());
            }
            if view.webview().and_then(|wv| source(&wv).ok()).as_ref() != Some(&read.uri) {
                view.restore_after_read(PARSE_FAILED);
                return Ok(());
            }
            if let Some(mut capture) = view.capture.borrow_mut().take() {
                let (send, receive) = mpsc::channel();
                let wake = view.shared.clone();
                view.parser.replace(Some(receive));
                std::thread::spawn(move || {
                    let result = capture.accept_script(
                        &read.uri,
                        hr.is_ok().then_some(body.as_str()),
                        read.remaining > 0,
                        &wake.trace,
                    );
                    let _ = send.send((read, capture, result));
                    wake.wake();
                });
            }
            Ok(())
        }));
        if unsafe { wv.ExecuteScript(PCWSTR(wide(SNAPSHOT_JS).as_ptr()), &done) }.is_err()
            && self.generation.get() == generation
        {
            if let Some(mut capture) = self.capture.borrow_mut().take() {
                let _ = capture.accept_script(&uri, None, false, &self.shared.trace);
            }
            self.restore_after_read(PARSE_FAILED);
        }
    }

    fn restore_after_read(&self, status: &'static str) {
        if self.restoring.get() {
            self.halt(status);
            return;
        }
        self.capture.borrow_mut().take();
        self.requested.borrow_mut().take();
        self.read_retry.borrow_mut().take();
        self.read_next.borrow_mut().take();
        self.ready.set(
            self.webview()
                .and_then(|wv| source(&wv).ok())
                .is_some_and(|uri| BrowserCapture::is_entry_document(&uri)),
        );
        self.set_status(status);
    }

    pub(super) fn poll(self: &Rc<Self>) {
        if self
            .deadline
            .get()
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            if self.cookie_export.borrow().is_some() {
                self.finish_cookie_export(None);
            } else {
                self.halt(BAD_PAGE);
            }
        }
        let parsed = self
            .parser
            .borrow()
            .as_ref()
            .and_then(|r| r.try_recv().ok());
        if let Some((mut read, capture, result)) = parsed {
            self.parser.borrow_mut().take();
            if self.shared.stopping() || read.generation != self.generation.get() {
                return;
            }
            match result {
                BrowserExtraction::Pending => {
                    read.remaining -= 1;
                    self.capture.replace(Some(capture));
                    self.read_retry
                        .replace(Some((Instant::now() + DOM_RECHECK, read)));
                    self.set_status("Ждём таблицу БАРС…");
                }
                BrowserExtraction::Finished(Ok(BrowserNext::Complete(records))) => {
                    self.export_cookies(records);
                }
                BrowserExtraction::Finished(Ok(BrowserNext::Navigate(url))) => {
                    self.capture.replace(Some(capture));
                    self.requested.replace(Some(url.clone()));
                    self.ready.set(false);
                    if !self.webview().is_some_and(|wv| unsafe {
                        wv.Navigate(PCWSTR(wide(&url).as_ptr())).is_ok()
                    }) {
                        self.halt(BAD_PAGE);
                    }
                }
                BrowserExtraction::Finished(Err(Failure::SessionExpired)) => {
                    if self.restoring.get() {
                        self.expire_session();
                    } else {
                        self.restore_after_read(EXPIRED);
                    }
                }
                BrowserExtraction::Finished(Err(_)) => self.restore_after_read(PARSE_FAILED),
            }
        }
    }

    fn expire_session(&self) {
        self.sealed.set(true);
        self.ready.set(false);
        self.capture.borrow_mut().take();
        self.deadline.set(None);
        self.shared.trace.report_stage(
            DiagnosticStage::BrowserSessionRestore,
            Outcome::SessionExpired,
            Instant::now(),
        );
        self.shared
            .publish(EXPIRED, false, Some(BrowserResult::Expired));
    }

    fn restore_cookies(&self, wv: &ICoreWebView2) -> Result<()> {
        let resume = self.shared.resume.lock().unwrap().take();
        let Some(resume) = resume else {
            // Exercise the real CookieManager on the offline smoke path, with
            // a synthetic session-only cookie and no live network requests.
            if self.fixture == Fixture::Extraction {
                use crate::bars_browser_state::{BrowserCookie, SameSite};
                cookies::restore(
                    wv,
                    &BrowserCookies(vec![BrowserCookie {
                        name: "SyntheticBarsSession".into(),
                        value: "private-fixture-cookie".into(),
                        domain: "bars.mpei.ru".into(),
                        path: "/bars_web/".into(),
                        expires: None,
                        http_only: true,
                        same_site: SameSite::Strict,
                    }]),
                )?;
            }
            return Ok(());
        };
        let started = Instant::now();
        let result = cookies::restore(wv, &resume);
        self.shared.trace.report_stage(
            DiagnosticStage::BrowserSessionRestore,
            match result {
                Ok(true) => Outcome::Ok,
                Ok(false) => Outcome::NotPresent,
                Err(_) => Outcome::InvalidState,
            },
            started,
        );
        self.restoring.set(result?);
        Ok(())
    }

    fn export_cookies(self: &Rc<Self>, snapshot: Box<AcademicSnapshot>) {
        self.sealed.set(true);
        self.ready.set(false);
        self.cookie_export.replace(Some(snapshot));
        self.deadline
            .set(Some(Instant::now() + Duration::from_secs(3)));
        let weak = Rc::downgrade(self);
        let done = GetCookiesCompletedHandler::create(Box::new(move |hr, list| {
            if let Some(view) = weak.upgrade()
                && !view.shared.stopping()
            {
                let cookies = list
                    .filter(|_| hr.is_ok())
                    .and_then(|list| cookies::read(list).ok());
                view.finish_cookie_export(cookies);
            }
            Ok(())
        }));
        let started = self
            .webview()
            .and_then(|wv| cookies::manager(&wv).ok())
            .is_some_and(|manager| unsafe { manager.GetCookies(PCWSTR::null(), &done).is_ok() });
        if !started {
            self.finish_cookie_export(None);
        }
    }

    fn finish_cookie_export(&self, cookies: Option<BrowserCookies>) {
        let Some(snapshot) = self.cookie_export.borrow_mut().take() else {
            return;
        };
        self.deadline.set(None);
        self.shared.trace.report_stage(
            DiagnosticStage::BrowserSessionRead,
            match &cookies {
                Some(cookies) if cookies.valid() => Outcome::Ok,
                Some(cookies) if cookies.0.is_empty() => Outcome::NotPresent,
                _ => Outcome::InvalidState,
            },
            Instant::now(),
        );
        self.shared.publish(
            self.status.get(),
            false,
            Some(BrowserResult::Verified(snapshot, cookies)),
        );
    }

    fn can_capture(&self) -> bool {
        self.ready.get()
            && !self.shared.stopping()
            && self.capture.borrow().is_none()
            && self.parser.borrow().is_none()
            && self.cookie_export.borrow().is_none()
    }

    fn webview(&self) -> Option<ICoreWebView2> {
        let ctrl = self.controller.borrow().clone()?;
        unsafe { ctrl.CoreWebView2().ok() }
    }

    fn halt(&self, status: &'static str) {
        if status == LIMITED {
            self.shared.limit();
        }
        self.ready.set(false);
        self.shared.fail(status);
    }

    fn set_status(&self, status: &'static str) {
        self.status.set(status);
        self.notify();
    }

    fn notify(&self) {
        self.shared
            .publish(self.status.get(), self.can_capture(), None);
    }

    fn process_failed(&self) {
        if !self.shared.stopping() {
            self.shared.trace.report_stage(
                DiagnosticStage::BrowserProcess,
                Outcome::InvalidState,
                Instant::now(),
            );
            self.halt(PROCESS_FAILED);
        }
    }

    fn subscribe_process_exit(self: &Rc<Self>, env: &ICoreWebView2Environment) -> Result<()> {
        let env = env.cast::<ICoreWebView2Environment5>()?;
        let weak = Rc::downgrade(self);
        let mut token = 0;
        unsafe {
            env.add_BrowserProcessExited(
                &BrowserProcessExitedEventHandler::create(Box::new(move |_, _| {
                    if let Some(view) = weak.upgrade() {
                        view.browser_process_exited.set(true);
                        view.process_failed();
                        view.shared.wake();
                    }
                    Ok(())
                })),
                &mut token,
            )?;
        }
        self.process_exit_subscription.replace(Some((env, token)));
        Ok(())
    }

    fn close(&self) {
        let began = self.shared.stage(DiagnosticStage::BrowserClose);
        let ctrl = self.controller.borrow_mut().take();
        let had_controller = ctrl.is_some();
        let close_result = ctrl.map_or(Ok(()), |ctrl| unsafe { ctrl.Close() });
        unsafe { DestroyWindow(self.window) };
        let subscription = self.process_exit_subscription.borrow_mut().take();
        if let Some((env, token)) = subscription {
            // The documented environment event includes the runtime's child
            // processes and release of its user data folder, not merely the
            // browser PID. Keep dispatching COM on this STA until it arrives.
            let watchdog = Instant::now() + Duration::from_secs(10);
            while had_controller && !self.browser_process_exited.get() && Instant::now() < watchdog
            {
                let ms = watchdog
                    .saturating_duration_since(Instant::now())
                    .as_millis() as u32;
                unsafe {
                    if MsgWaitForMultipleObjectsEx(
                        0,
                        std::ptr::null(),
                        ms.max(1),
                        QS_ALLINPUT,
                        MWMO_INPUTAVAILABLE,
                    ) == WAIT_FAILED
                    {
                        break;
                    }
                    dispatch_browser_messages();
                }
            }
            let _ = unsafe { env.remove_BrowserProcessExited(token) };
        }
        self.defer_cleanup.set(
            self.defer_cleanup.get() || (had_controller && !self.browser_process_exited.get()),
        );
        self.report_call(DiagnosticStage::BrowserClose, &close_result, began);
    }
}

unsafe fn dispatch_browser_messages() {
    unsafe {
        let mut message: MSG = std::mem::zeroed();
        // Bound each batch so flooded window messages can't starve cancel.
        for _ in 0..64 {
            if PeekMessageW(&mut message, std::ptr::null_mut(), 0, 0, PM_REMOVE) == 0 {
                break;
            }
            TranslateMessage(&message);
            DispatchMessageW(&message);
        }
    }
}

fn result_outcome<T>(result: &Result<T>) -> Outcome {
    if result.is_ok() {
        Outcome::Ok
    } else {
        Outcome::InvalidState
    }
}

unsafe extern "system" fn browser_window_proc(
    hwnd: HWND,
    message: u32,
    wp: WPARAM,
    lp: LPARAM,
) -> LRESULT {
    let view = SESSION.with(|slot| slot.borrow().upgrade());
    if let Some(view) = view {
        match message {
            WM_CLOSE => {
                view.halt(CLOSED);
                return 0;
            }
            WM_SIZE | WM_MOVE => {
                view.resize.set(true);
                view.shared.wake();
            }
            WM_ACTIVATE if (wp & 0xFFFF) != WA_INACTIVE as usize => {
                view.focus.set(true);
                view.shared.wake();
            }
            WM_DPICHANGED => unsafe {
                let r = &*(lp as *const RECT);
                SetWindowPos(
                    hwnd,
                    std::ptr::null_mut(),
                    r.left,
                    r.top,
                    r.right - r.left,
                    r.bottom - r.top,
                    SWP_NOZORDER | SWP_NOACTIVATE,
                );
                view.resize.set(true);
                view.shared.wake();
                return 0;
            },
            WM_GETMINMAXINFO => unsafe {
                use windows_sys::Win32::UI::HiDpi::GetDpiForWindow;
                let scale = GetDpiForWindow(hwnd).max(96) as i32;
                let info = &mut *(lp as *mut MINMAXINFO);
                info.ptMinTrackSize.x = 420 * scale / 96;
                info.ptMinTrackSize.y = 320 * scale / 96;
                return 0;
            },
            _ => {}
        }
    }
    unsafe { DefWindowProcW(hwnd, message, wp, lp) }
}

fn source(wv: &ICoreWebView2) -> Result<String> {
    unsafe {
        let mut uri = PWSTR::null();
        wv.Source(&mut uri)?;
        Ok(take_pwstr(uri))
    }
}

fn event_uri(args: &ICoreWebView2NavigationStartingEventArgs) -> Result<String> {
    unsafe {
        let mut uri = PWSTR::null();
        args.Uri(&mut uri)?;
        Ok(take_pwstr(uri))
    }
}

fn request_uri(req: &ICoreWebView2WebResourceRequest) -> Result<String> {
    unsafe {
        let mut uri = PWSTR::null();
        req.Uri(&mut uri)?;
        Ok(take_pwstr(uri))
    }
}
