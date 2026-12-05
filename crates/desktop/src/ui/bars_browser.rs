//! Single-use, explicitly selected WebView2 controller. All COM objects are
//! confined to the UI's STA; the portable parser runs without COM or cookies.
use super::{BARS_BROWSER_CHANGED, wide};
use mpei_core::bars::{
    AcademicSnapshot, BROWSER_START, BrowserCapture, BrowserNext, DiagnosticKind, DiagnosticStage,
    Failure, Outcome, Trace, browser_can_capture, browser_navigation_allowed,
    browser_origin_allowed, browser_route,
};
use std::cell::{Cell, OnceCell, RefCell};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::rc::{Rc, Weak};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};
use webview2_com::Microsoft::Web::WebView2::Win32::*;
use webview2_com::*;
use windows::Win32::Foundation::{HWND as ComWindow, RECT};
use windows::core::{Error, Interface, PCWSTR, PWSTR, Result};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
use windows_sys::Win32::UI::WindowsAndMessaging::PostMessageW;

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
const FIXTURE_HTML: &[u8] =
    b"<!doctype html><title>BARS synthetic offline fixture</title><p>BARS synthetic offline fixture</p>";
const SNAPSHOT_JS: &str = r#"(() => {
  if (!document.documentElement ||
      document.querySelector('input[type="password"],input[name="AF2_Code"]')) return null;
  const html = document.documentElement.outerHTML;
  return html.length <= 1000000 ? html : null;
})()"#;

struct Apartment;
impl Drop for Apartment {
    fn drop(&mut self) {
        unsafe { CoUninitialize() };
    }
}

thread_local! {
    static STA: OnceCell<Apartment> = const { OnceCell::new() };
    static LIMITED_UNTIL: Cell<Option<Instant>> = const { Cell::new(None) };
    static ACTIVE: RefCell<Weak<BarsBrowser>> = const { RefCell::new(Weak::new()) };
    static PROFILE_CLEANUP: RefCell<Option<std::thread::JoinHandle<Option<PathBuf>>>> = const { RefCell::new(None) };
}

fn ensure_sta() -> bool {
    STA.with(|slot| {
        if slot.get().is_none() {
            if unsafe { CoInitializeEx(std::ptr::null(), COINIT_APARTMENTTHREADED as u32) } < 0 {
                return false;
            }
            let _ = slot.set(Apartment);
        }
        true
    })
}

type Parse = (
    u64,
    BrowserCapture,
    std::result::Result<BrowserNext, Failure>,
);

pub(super) struct BarsBrowser {
    parent: HWND,
    profile: Option<tempfile::TempDir>,
    controller: RefCell<Option<ICoreWebView2Controller>>,
    rect: Cell<RECT>,
    status: Cell<&'static str>,
    ready: Cell<bool>,
    terminal: Cell<bool>,
    nav_id: Cell<u64>,
    generation: Cell<u64>,
    capture: RefCell<Option<BrowserCapture>>,
    parser: RefCell<Option<Receiver<Parse>>>,
    result: RefCell<Option<Box<AcademicSnapshot>>>,
    requested: RefCell<Option<String>>,
    deadline: Cell<Option<Instant>>,
    fixture: bool,
    trace: Trace,
}

impl BarsBrowser {
    pub(super) fn open(parent: HWND, trace: Trace) -> std::result::Result<Rc<Self>, &'static str> {
        if LIMITED_UNTIL.with(|until| until.get().is_some_and(|until| until > Instant::now())) {
            return Err(LIMITED);
        }
        if ACTIVE.with(|active| active.borrow().upgrade().is_some()) || !profile_is_clean() {
            return Err("WebView2 завершает очистку изолированного профиля. Повторите позже.");
        }
        if !ensure_sta() {
            return Err(INIT_FAILED);
        }
        // The loader can otherwise replace the requested user-data folder,
        // executable or command line. Do not start a changed configuration.
        if [
            "WEBVIEW2_USER_DATA_FOLDER",
            "WEBVIEW2_BROWSER_EXECUTABLE_FOLDER",
            "WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS",
        ]
        .iter()
        .any(|key| std::env::var_os(key).is_some_and(|v| !v.is_empty()))
        {
            return Err(ISOLATION_FAILED);
        }
        let profile = tempfile::Builder::new()
            .prefix("mpei-bars-view-")
            .tempdir()
            .map_err(|_| ISOLATION_FAILED)?;
        let folder: Vec<u16> = profile
            .path()
            .as_os_str()
            .encode_wide()
            .chain([0])
            .collect();
        let view = Rc::new(Self {
            parent,
            profile: Some(profile),
            controller: RefCell::new(None),
            rect: Cell::new(RECT::default()),
            status: Cell::new("Запускается WebView2…"),
            ready: Cell::new(false),
            terminal: Cell::new(false),
            nav_id: Cell::new(0),
            generation: Cell::new(0),
            capture: RefCell::new(None),
            parser: RefCell::new(None),
            result: RefCell::new(None),
            requested: RefCell::new(None),
            deadline: Cell::new(Some(Instant::now() + Duration::from_secs(30))),
            trace,
            fixture: cfg!(feature = "bars-transport-diagnostics")
                && std::env::var_os("MPEI_WEBVIEW_SYNTHETIC").as_deref() == Some("1".as_ref()),
        });
        ACTIVE.with(|slot| slot.replace(Rc::downgrade(&view)));
        let pending = view.clone();
        let done =
            CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(move |hr, env| {
                if !pending.terminal.get()
                    && hr
                        .and_then(|_| pending.create_controller(env.ok_or_else(Error::empty)?))
                        .is_err()
                {
                    pending.halt(INIT_FAILED);
                }
                Ok(())
            }));
        unsafe {
            CreateCoreWebView2EnvironmentWithOptions(
                PCWSTR::null(),
                PCWSTR(folder.as_ptr()),
                None,
                &done,
            )
            .map_err(|_| INIT_FAILED)?;
        }
        Ok(view)
    }

    fn create_controller(self: &Rc<Self>, env: ICoreWebView2Environment) -> Result<()> {
        if self.terminal.get() {
            return Ok(());
        }
        unsafe {
            let env7 = env.cast::<ICoreWebView2Environment7>()?;
            let mut active = PWSTR::null();
            env7.UserDataFolder(&mut active)?;
            let active = take_pwstr(active);
            if self
                .profile
                .as_ref()
                .is_none_or(|p| p.path() != Path::new(&active))
            {
                self.halt(ISOLATION_FAILED);
                return Ok(());
            }
            let env10 = env.cast::<ICoreWebView2Environment10>()?;
            let options = env10.CreateCoreWebView2ControllerOptions()?;
            options.SetIsInPrivateModeEnabled(true)?;
            // Keep the disposable directory alive until the asynchronous
            // callback. Closing the pane marks it terminal; a controller
            // delivered after cancellation is never attached or navigated.
            let pending = self.clone();
            let done = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                move |hr, controller| {
                    if pending.terminal.get() {
                        pending.controller.replace(controller);
                    } else if hr
                        .and_then(|_| pending.attach(controller.ok_or_else(Error::empty)?, &env))
                        .is_err()
                    {
                        pending.halt(INIT_FAILED);
                    }
                    Ok(())
                },
            ));
            env10.CreateCoreWebView2ControllerWithOptions(ComWindow(self.parent), &options, &done)
        }
    }

    fn attach(
        self: &Rc<Self>,
        ctrl: ICoreWebView2Controller,
        env: &ICoreWebView2Environment,
    ) -> Result<()> {
        unsafe {
            if self.terminal.get() {
                return ctrl.Close();
            }
            self.controller.replace(Some(ctrl.clone()));
            let wv = ctrl.CoreWebView2()?;
            let mut in_private = false.into();
            wv.cast::<ICoreWebView2_13>()?
                .Profile()?
                .IsInPrivateModeEnabled(&mut in_private)?;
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
                    if view.as_ref().is_some_and(|view| view.fixture && !view.terminal.get())
                        && uri == FIXTURE_URL
                    {
                        let stream = windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal(
                            windows::Win32::Foundation::HGLOBAL::default(), true)?;
                        stream.Write(FIXTURE_HTML.as_ptr().cast(), FIXTURE_HTML.len() as u32, None).ok()?;
                        stream.Seek(0, windows::Win32::System::Com::STREAM_SEEK_SET, None)?;
                        let response = env.CreateWebResourceResponse(
                            &stream, 200, PCWSTR(wide("OK").as_ptr()),
                            PCWSTR(wide("Content-Type: text/html; charset=utf-8\r\nCache-Control: no-store").as_ptr()))?;
                        args.SetResponse(&response)?;
                        return Ok(());
                    }
                    let allowed = view.is_some_and(|view| !view.terminal.get()
                        && !view.fixture && browser_origin_allowed(&uri));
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
                    let fixture = view.fixture && uri == FIXTURE_URL;
                    if view.terminal.get()
                        || (!fixture && (view.fixture || !browser_navigation_allowed(&uri)))
                    {
                        return args.SetCancel(true);
                    }
                    let capture = view.capture.borrow();
                    let requested = view.requested.borrow();
                    let allowed = if let (Some(capture), Some(requested)) =
                        (capture.as_ref(), requested.as_ref())
                    {
                        capture.allows_navigation(requested, &uri)
                    } else {
                        fixture
                            || (capture.is_none()
                                && view.parser.borrow().is_none()
                                && BrowserCapture::is_passive_navigation(&uri))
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
            ctrl.SetBounds(self.rect.get())?;
            ctrl.SetIsVisible(true)?;
            if self.fixture {
                self.set_status("WebView2 controller ready; rendering offline fixture.");
                let view = Rc::downgrade(self);
                wv.cast::<ICoreWebView2_2>()?.add_DOMContentLoaded(
                    &DOMContentLoadedEventHandler::create(Box::new(move |sender, _| {
                        if let Some(wv) = sender {
                            let view = view.clone();
                            let done = ExecuteScriptCompletedHandler::create(Box::new(
                                move |hr, result| {
                                    if let Some(view) = view.upgrade()
                                        && !view.terminal.get()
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
                wv.Navigate(PCWSTR(wide(FIXTURE_URL).as_ptr()))
            } else {
                wv.Navigate(PCWSTR(wide(BROWSER_START).as_ptr()))
            }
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
            if self.terminal.get() || id != self.nav_id.get() {
                return Ok(());
            }
            if self.fixture {
                return Ok(());
            }
            self.deadline.set(None);
            let mut status = 0;
            args.cast::<ICoreWebView2NavigationCompletedEventArgs2>()?
                .HttpStatusCode(&mut status)?;
            let mut success = false.into();
            args.IsSuccess(&mut success)?;
            let uri = source(wv)?;
            self.trace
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
                self.read(wv, uri)?;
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
        if self.read(&wv, uri).is_err() {
            self.halt(PARSE_FAILED);
        }
    }

    fn read(self: &Rc<Self>, wv: &ICoreWebView2, uri: String) -> Result<()> {
        self.set_status("Проверяем данные БАРС…");
        let weak = Rc::downgrade(self);
        let generation = self.generation.get();
        let done = ExecuteScriptCompletedHandler::create(Box::new(move |hr, body| {
            let Some(view) = weak.upgrade() else {
                return Ok(());
            };
            if view.terminal.get()
                || view.generation.get() != generation
                || view.webview().and_then(|wv| source(&wv).ok()).as_ref() != Some(&uri)
            {
                return Ok(());
            }
            let capture = view.capture.borrow_mut().take();
            if let Some(mut capture) = capture
                && hr.is_ok()
                && body.len() <= 6_000_000
            {
                let (send, receive) = mpsc::channel();
                let parent = view.parent as usize;
                let observation = view.trace.measure(
                    DiagnosticStage::BrowserExtraction,
                    DiagnosticKind::Verification,
                    Some(browser_route(&uri)),
                );
                view.parser.replace(Some(receive));
                std::thread::spawn(move || {
                    let result = serde_json::from_str::<String>(&body)
                        .map_err(|_| Failure::MalformedRecords)
                        .and_then(|body| capture.accept(&uri, body));
                    observation.result(&result, Outcome::Verified);
                    let _ = send.send((generation, capture, result));
                    unsafe { PostMessageW(parent as HWND, BARS_BROWSER_CHANGED, 0, 0) };
                });
            } else {
                view.set_status(PARSE_FAILED);
            }
            Ok(())
        }));
        unsafe { wv.ExecuteScript(PCWSTR(wide(SNAPSHOT_JS).as_ptr()), &done) }
    }

    pub(super) fn poll(&self) {
        if self
            .deadline
            .get()
            .is_some_and(|deadline| Instant::now() >= deadline)
        {
            self.halt(BAD_PAGE);
        }
        let parsed = self
            .parser
            .borrow()
            .as_ref()
            .and_then(|r| r.try_recv().ok());
        if let Some((generation, capture, result)) = parsed {
            self.parser.borrow_mut().take();
            if self.terminal.get() || generation != self.generation.get() {
                return;
            }
            match result {
                Ok(BrowserNext::Complete(records)) => {
                    self.result.replace(Some(records));
                }
                Ok(BrowserNext::Navigate(url)) => {
                    self.capture.replace(Some(capture));
                    self.requested.replace(Some(url.clone()));
                    self.ready.set(false);
                    if !self.webview().is_some_and(|wv| unsafe {
                        wv.Navigate(PCWSTR(wide(&url).as_ptr())).is_ok()
                    }) {
                        self.halt(BAD_PAGE);
                    }
                }
                Err(Failure::SessionExpired) => self.set_status(EXPIRED),
                Err(_) => self.set_status(PARSE_FAILED),
            }
        }
    }

    pub(super) fn cancel(&self) {
        self.terminal.set(true);
        self.deadline.set(None);
    }

    pub(super) fn take_snapshot(&self) -> Option<Box<AcademicSnapshot>> {
        self.result.borrow_mut().take()
    }

    pub(super) fn can_capture(&self) -> bool {
        self.ready.get()
            && !self.terminal.get()
            && self.capture.borrow().is_none()
            && self.parser.borrow().is_none()
    }

    pub(super) fn layout(&self, rect: RECT) {
        self.rect.set(rect);
        if let Some(ctrl) = self.controller.borrow().as_ref() {
            let _ = unsafe { ctrl.SetBounds(rect) };
        }
    }

    pub(super) fn wait_ms(&self) -> Option<u32> {
        self.deadline.get().map(|deadline| {
            (deadline
                .saturating_duration_since(Instant::now())
                .as_millis() as u32)
                .max(15)
        })
    }

    pub(super) fn status(&self) -> &'static str {
        self.status.get()
    }

    fn webview(&self) -> Option<ICoreWebView2> {
        self.controller
            .borrow()
            .as_ref()
            .and_then(|ctrl| unsafe { ctrl.CoreWebView2().ok() })
    }

    fn halt(&self, status: &'static str) {
        self.terminal.set(true);
        if status == LIMITED {
            LIMITED_UNTIL.with(|until| until.set(Some(Instant::now() + Duration::from_secs(300))));
        }
        self.deadline.set(None);
        self.ready.set(false);
        self.capture.borrow_mut().take();
        self.requested.borrow_mut().take();
        if let Some(wv) = self.webview() {
            let _ = unsafe { wv.Stop() };
        }
        self.set_status(status);
    }

    fn set_status(&self, status: &'static str) {
        self.status.set(status);
        self.notify();
    }

    fn notify(&self) {
        unsafe { PostMessageW(self.parent, BARS_BROWSER_CHANGED, 0, 0) };
    }
}

impl Drop for BarsBrowser {
    fn drop(&mut self) {
        let Some(ctrl) = self.controller.get_mut().take() else {
            return;
        };
        unsafe {
            let mut pid = 0;
            if let Ok(wv) = ctrl.CoreWebView2() {
                let _ = wv.BrowserProcessId(&mut pid);
                let _ = wv.Stop();
            }
            // Obtain the process handle before Close to prevent PID reuse.
            let handle = if pid > 0 {
                windows_sys::Win32::System::Threading::OpenProcess(0x0010_0000, 0, pid)
            } else {
                std::ptr::null_mut()
            };
            let _ = ctrl.Close();
            if let Some(profile) = self.profile.take() {
                let handle = handle as usize;
                let cleanup = std::thread::spawn(move || {
                    if handle != 0 {
                        let _ = windows_sys::Win32::System::Threading::WaitForSingleObject(
                            handle as _,
                            20_000,
                        );
                        let _ = windows_sys::Win32::Foundation::CloseHandle(handle as _);
                    }
                    let directory = profile.path().to_path_buf();
                    profile.close().err().map(|_| directory)
                });
                PROFILE_CLEANUP.with(|slot| {
                    slot.replace(Some(cleanup));
                });
            }
        }
    }
}

fn profile_is_clean() -> bool {
    PROFILE_CLEANUP.with(|slot| {
        let mut job = slot.borrow_mut();
        if job.as_ref().is_some_and(|job| !job.is_finished()) {
            return false;
        }
        if let Some(directory) = job.take().and_then(|job| job.join().ok().flatten()) {
            job.replace(std::thread::spawn(move || {
                match std::fs::remove_dir_all(&directory) {
                    Ok(()) => None,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
                    Err(_) => Some(directory),
                }
            }));
            return false;
        }
        true
    })
}

pub(super) fn finish_cleanup() {
    PROFILE_CLEANUP.with(|slot| {
        if let Some(job) = slot.borrow_mut().take() {
            let _ = job.join();
        }
    });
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
