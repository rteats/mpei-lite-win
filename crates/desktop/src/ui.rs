use crate::work::{COMMIT, Command, Event, VERSION, Worker};
mod bars;
mod bars_browser;
mod placement;
mod schedule;
mod timetable;
mod timetable_dialogs;

use crate::bars_work::BarsEvent;
use crate::schedule_work::ScheduleEvent;
use bars::BarsPanel;
use schedule::{MOSCOW_CLOCK_TIMER, SchedulePanel};

use mpei_core::{Settings, SettingsStatus, Stage, WindowPlacement, millis};
use placement::{capture_placement, restore_placement};
use std::cell::{Cell, OnceCell};
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::ptr::{null, null_mut};
use std::time::Instant;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::Threading::*;
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::HiDpi::{GetDpiForWindow, SystemParametersInfoForDpi};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::*;
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::{core::PCWSTR, w};

const CLASS: PCWSTR = w!("MPEI.Lite.Win.Main");
const TITLE: PCWSTR = w!("МЭИ Лайт");
const INSTANCE: PCWSTR = w!("Local\\MPEI.Lite.Win.Instance");
const READY: PCWSTR = w!("Local\\MPEI.Lite.Win.Ready");
const WORK_COMPLETE: u32 = WM_APP + 1;
const ACTIVATE: u32 = WM_APP + 2;
const BARS_BROWSER_CHANGED: u32 = WM_APP + 3;
const STARTUP_TIMER: usize = 1;
const SETTINGS_WAIT_MS: u32 = 200;
const OPEN_SETTINGS: usize = 100;
const EXIT: usize = 101;
const SIMULATE: usize = 102;
const EXPORT: usize = 103;
const EXPORT_STATUS: usize = 104;
const EXPORT_PATH: usize = 105;

const TABS: [PCWSTR; 3] = [w!("Расписание"), w!("БАРС"), w!("Почта")];
const UNAVAILABLE: [PCWSTR; 3] = [
    w!(""),
    w!("Подключение к БАРС пока недоступно."),
    w!("Подключение к университетской почте пока недоступно."),
];
const RUN_PROBE: PCWSTR = w!("Проверить отзывчивость");
const PROBE_RUNNING: PCWSTR = w!("Идёт имитация сети и диска…");

thread_local! {
    static UI: OnceCell<Ui> = const { OnceCell::new() };
}

struct KernelHandle(HANDLE);

impl Drop for KernelHandle {
    fn drop(&mut self) {
        unsafe { CloseHandle(self.0) };
    }
}

#[derive(Clone, Copy)]
struct Preferences {
    window: HWND,
    build: HWND,
    export: HWND,
    status: HWND,
    path: HWND,
    close: HWND,
    font: HFONT,
}

struct Ui {
    window: HWND,
    tab: HWND,
    description: HWND,
    probe: HWND,
    status: HWND,
    schedule: SchedulePanel,
    bars: OnceCell<BarsPanel>,
    font: Cell<HFONT>,
    prefs: Cell<Option<Preferences>>,
    worker: Worker,
    ready: KernelHandle,
    started: Instant,
    shown: Cell<bool>,
    save_placement: Cell<bool>,
    fallback_placement: Cell<Option<WindowPlacement>>,
    selected: Cell<usize>,
    running_probe: Cell<bool>,
    exporting: Cell<bool>,
    closing: Cell<bool>,
}

pub fn run() -> bool {
    let started = Instant::now();
    // The UI thread owns every HWND. The worker only posts a message after queuing a result.
    unsafe {
        let mutex = CreateMutexW(null(), 0, INSTANCE);
        let already_running = GetLastError() == ERROR_ALREADY_EXISTS;
        if mutex.is_null() {
            return false;
        }
        let _instance = KernelHandle(mutex);
        let ready = KernelHandle(CreateEventW(null(), 1, 0, READY));
        if ready.0.is_null() {
            return false;
        }
        if already_running {
            if WaitForSingleObject(ready.0, 5000) == WAIT_OBJECT_0 {
                let window = FindWindowW(CLASS, null());
                if !window.is_null() {
                    let mut pid = 0;
                    GetWindowThreadProcessId(window, &mut pid);
                    AllowSetForegroundWindow(pid);
                    PostMessageW(window, ACTIVATE, 0, 0);
                }
            }
            return true;
        }

        let Some(root) = std::env::var_os("LOCALAPPDATA") else {
            return false;
        };
        let Ok(worker) = Worker::new(PathBuf::from(root).join("MPEI Lite Win")) else {
            return false;
        };
        let common = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_TAB_CLASSES | ICC_LISTVIEW_CLASSES | ICC_DATE_CLASSES,
        };
        if InitCommonControlsEx(&common) == 0 {
            return false;
        }
        let instance = GetModuleHandleW(null());
        let class = WNDCLASSW {
            lpfnWndProc: Some(window_proc),
            hInstance: instance,
            hIcon: LoadIconW(null_mut(), IDI_APPLICATION),
            hCursor: LoadCursorW(null_mut(), IDC_ARROW),
            hbrBackground: (COLOR_BTNFACE + 1) as HBRUSH,
            lpszClassName: CLASS,
            ..zeroed()
        };
        if RegisterClassW(&class) == 0 {
            return false;
        }
        let Some(ui) = Ui::create(instance, ready, worker, started) else {
            return false;
        };
        UI.with(|slot| {
            let _ = slot.set(ui);
        });
        UI.with(|slot| {
            let ui = slot.get().unwrap();
            if SetTimer(ui.window, STARTUP_TIMER, SETTINGS_WAIT_MS, None) == 0 {
                ui.show_initial(None);
            }
            ui.submit(Command::LoadSettings);
        });

        let mut message: MSG = zeroed();
        loop {
            if let result @ (-1 | 0) = GetMessageW(&mut message, null_mut(), 0, 0) {
                // Stop the runtime before Windows runs thread-local destructors.
                UI.with(|slot| {
                    let ui = slot.get().unwrap();
                    ui.worker.shutdown();
                    DeleteObject(ui.font.get());
                });
                return result == 0;
            }
            let handled = UI.with(|slot| {
                let ui = slot.get().unwrap();
                if let Some(prefs) = ui.prefs.get()
                    && (message.hwnd == prefs.window || IsChild(prefs.window, message.hwnd) != 0)
                {
                    if message.hwnd == prefs.path
                        && message.message == WM_KEYDOWN
                        && message.wParam == b'A' as WPARAM
                        && GetKeyState(VK_CONTROL as i32) < 0
                    {
                        SendMessageW(prefs.path, EM_SETSEL, 0, -1);
                        return true;
                    }
                    return IsDialogMessageW(prefs.window, &message) != 0;
                }
                (message.hwnd == ui.window || IsChild(ui.window, message.hwnd) != 0)
                    && (ui.shortcut(&message) || IsDialogMessageW(ui.window, &message) != 0)
            });
            if !handled {
                TranslateMessage(&message);
                DispatchMessageW(&message);
            }
        }
    }
}

impl Ui {
    unsafe fn create(
        instance: HINSTANCE,
        ready: KernelHandle,
        worker: Worker,
        started: Instant,
    ) -> Option<Self> {
        unsafe {
            let menu = CreateMenu();
            let application = CreatePopupMenu();
            if menu.is_null()
                || application.is_null()
                || AppendMenuW(application, MF_STRING, OPEN_SETTINGS, w!("&Настройки…")) == 0
                || AppendMenuW(application, MF_STRING, EXIT, w!("&Выход")) == 0
                || AppendMenuW(menu, MF_POPUP, application as usize, w!("&Приложение")) == 0
            {
                return None;
            }
            let window = CreateWindowExW(
                WS_EX_CONTROLPARENT,
                CLASS,
                TITLE,
                WS_OVERLAPPEDWINDOW | WS_CLIPCHILDREN,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                CW_USEDEFAULT,
                null_mut(),
                menu,
                instance,
                null(),
            );
            if window.is_null() {
                return None;
            }
            let tab = control(
                window,
                WC_TABCONTROLW,
                w!("Разделы"),
                WS_TABSTOP | WS_CLIPSIBLINGS,
                0,
            );
            for (index, label) in TABS.iter().enumerate() {
                let item = TCITEMW {
                    mask: TCIF_TEXT,
                    pszText: label.cast_mut(),
                    ..zeroed()
                };
                if SendMessageW(tab, TCM_INSERTITEMW, index, &item as *const _ as LPARAM) == -1 {
                    return None;
                }
            }
            let description = control(window, w!("STATIC"), UNAVAILABLE[0], WS_CLIPSIBLINGS, 0);
            let probe = control(
                window,
                w!("BUTTON"),
                RUN_PROBE,
                WS_TABSTOP | WS_CLIPSIBLINGS,
                SIMULATE,
            );
            let status = control(window, w!("STATIC"), w!(""), WS_CLIPSIBLINGS, 0);
            if [tab, description, probe, status]
                .iter()
                .any(|handle| handle.is_null())
            {
                return None;
            }
            for child in [description, probe, status] {
                SetWindowPos(
                    child,
                    HWND_TOP,
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
            let notify_window = window as usize;
            let schedule_worker = worker.schedule(move || {
                PostMessageW(notify_window as HWND, WORK_COMPLETE, 0, 0);
            })?;
            let schedule = SchedulePanel::create(window, schedule_worker)?;
            ShowWindow(description, SW_HIDE);
            Some(Self {
                window,
                tab,
                description,
                probe,
                status,
                schedule,
                bars: OnceCell::new(),
                font: Cell::new(null_mut()),
                prefs: Cell::new(None),
                worker,
                ready,
                started,
                shown: Cell::new(false),
                save_placement: Cell::new(false),
                fallback_placement: Cell::new(None),
                selected: Cell::new(0),
                running_probe: Cell::new(false),
                exporting: Cell::new(false),
                closing: Cell::new(false),
            })
        }
    }

    fn submit(&self, command: Command) {
        let window = self.window as usize;
        self.worker.submit(command, move || unsafe {
            PostMessageW(window as HWND, WORK_COMPLETE, 0, 0);
        });
    }

    unsafe fn show_initial(&self, settings: Option<Settings>) {
        unsafe {
            if self.shown.replace(true) {
                return;
            }
            KillTimer(self.window, STARTUP_TIMER);
            let placement = settings.as_ref().and_then(|settings| settings.window);
            let show = restore_placement(self.window, placement).unwrap_or_else(|| {
                let scale = Scale::for_window(self.window);
                SetWindowPos(
                    self.window,
                    null_mut(),
                    0,
                    0,
                    scale.px(720),
                    scale.px(460),
                    SWP_NOMOVE | SWP_NOZORDER | SWP_NOACTIVATE,
                );
                SW_SHOWNORMAL
            });
            self.update_font();
            self.layout();
            ShowWindow(self.window, show);
            if settings.is_none() {
                self.fallback_placement.set(capture_placement(self.window));
            }
            SetFocus(self.tab);
            UpdateWindow(self.window);
            SetEvent(self.ready.0);
            self.schedule.load();
            self.submit(Command::Record(
                Stage::Started,
                millis(self.started.elapsed()),
            ));
        }
    }

    unsafe fn receive(&self) {
        unsafe {
            for event in self.worker.events.try_iter() {
                match event {
                    Event::Bars(BarsEvent::Flushed { cleanup_required }) if self.closing.get() => {
                        if cleanup_required {
                            self.report_bars_close_blocked();
                        } else {
                            self.close_schedule();
                        }
                    }
                    Event::Bars(BarsEvent::Flushed { .. }) => {}
                    Event::Bars(BarsEvent::View {
                        generation,
                        pending,
                        view,
                    }) => {
                        if let Some(panel) = self.bars.get() {
                            panel.receive(generation, pending, *view);
                        }
                    }
                    Event::Schedule(ScheduleEvent::Flushed { preferences_saved })
                        if self.closing.get() =>
                    {
                        if self.schedule.confirm_close(preferences_saved) {
                            self.finish_close();
                            break;
                        }
                        self.closing.set(false);
                        self.select(0);
                        if IsIconic(self.window) != 0 {
                            ShowWindow(self.window, SW_RESTORE);
                        }
                    }
                    Event::Schedule(event) if !self.closing.get() => self.schedule.receive(event),
                    Event::Schedule(_) => {}
                    Event::Loaded(settings, status) => {
                        self.save_placement
                            .set(status != SettingsStatus::Unavailable);
                        if !self.shown.get() {
                            self.show_initial(Some(settings));
                            if matches!(
                                status,
                                SettingsStatus::Invalid | SettingsStatus::Unavailable
                            ) {
                                SetWindowTextW(
                                    self.status,
                                    w!("Настройки недоступны. Применён исходный размер окна."),
                                );
                            }
                        } else {
                            self.submit(Command::Record(
                                Stage::SettingsLate,
                                millis(self.started.elapsed()),
                            ));
                        }
                        let stage = match status {
                            SettingsStatus::Invalid => Some(Stage::SettingsInvalid),
                            SettingsStatus::Unavailable => Some(Stage::SettingsUnavailable),
                            _ => None,
                        };
                        if let Some(stage) = stage {
                            self.submit(Command::Record(stage, millis(self.started.elapsed())));
                        }
                    }
                    Event::ProbeFinished(ok) => {
                        self.running_probe.set(false);
                        EnableWindow(self.probe, 1);
                        SetWindowTextW(self.probe, RUN_PROBE);
                        if self.selected.get() == 0 {
                            SetWindowTextW(
                                self.status,
                                if ok {
                                    w!("Проверка завершена. Запись добавлена в журнал.")
                                } else {
                                    w!("Проверка завершена. Журнал недоступен.")
                                },
                            );
                        }
                    }
                    Event::Exported(path) => {
                        self.exporting.set(false);
                        if let Some(prefs) = self.prefs.get() {
                            EnableWindow(prefs.export, 1);
                            if let Some(path) = path {
                                let path: Vec<u16> =
                                    path.as_os_str().encode_wide().chain([0]).collect();
                                SetWindowTextW(prefs.status, w!("Архив сохранён. Путь к файлу:"));
                                SetWindowTextW(prefs.path, path.as_ptr());
                                SendMessageW(prefs.path, EM_SETSEL, 0, 0);
                            } else {
                                SetWindowTextW(
                                    prefs.status,
                                    w!("Не удалось сохранить диагностический архив."),
                                );
                                SetWindowTextW(prefs.path, w!(""));
                            }
                        }
                    }
                    Event::Saved(ok) => {
                        if !ok {
                            self.submit(Command::Record(
                                Stage::SettingsSaveFailed,
                                millis(self.started.elapsed()),
                            ));
                            MessageBoxW(
                                self.window,
                                w!("Не удалось сохранить положение окна."),
                                TITLE,
                                MB_OK | MB_ICONWARNING,
                            );
                        }
                        DestroyWindow(self.window);
                        break;
                    }
                    Event::Recorded => {}
                }
            }
        }
    }

    unsafe fn layout(&self) {
        unsafe {
            let scale = Scale::for_window(self.window);
            let mut rect: RECT = zeroed();
            GetClientRect(self.window, &mut rect);
            let gap = scale.px(12);
            let width = (rect.right - 2 * gap).max(0);
            let height = (rect.bottom - 2 * gap).max(0);
            MoveWindow(self.tab, gap, gap, width, height, 1);
            let mut page = RECT {
                left: 0,
                top: 0,
                right: width,
                bottom: height,
            };
            SendMessageW(self.tab, TCM_ADJUSTRECT, 0, &mut page as *mut _ as LPARAM);
            let left = page.left + gap * 2;
            let top = page.top + gap * 2;
            let content_width = (page.right - left).max(0);
            let content_height = (page.bottom - top).max(0);
            let strip = scale.px(34);
            self.schedule
                .layout(&scale, left, top, content_width, content_height - strip);
            if let Some(panel) = self.bars.get() {
                panel.layout(&scale, left, top, content_width, content_height);
            }
            MoveWindow(self.description, left, top, content_width, scale.px(40), 1);
            let probe_width = scale.px(184);
            MoveWindow(
                self.probe,
                left,
                top + content_height - strip,
                probe_width,
                scale.px(28),
                1,
            );
            MoveWindow(
                self.status,
                left + if self.selected.get() == 0 {
                    probe_width + gap
                } else {
                    0
                },
                if self.selected.get() == 0 {
                    top + content_height - strip
                } else {
                    top + scale.px(42)
                },
                (content_width
                    - if self.selected.get() == 0 {
                        probe_width + gap
                    } else {
                        0
                    })
                .max(0),
                scale.px(29),
                1,
            );
        }
    }

    unsafe fn update_font(&self) {
        unsafe {
            let scale = Scale::for_window(self.window);
            let font = message_font(&scale);
            if font.is_null() {
                return;
            }
            for child in [self.tab, self.description, self.probe, self.status] {
                SendMessageW(child, WM_SETFONT, font as WPARAM, 1);
            }
            self.schedule.font(font, &scale);
            if let Some(panel) = self.bars.get() {
                panel.font(font);
            }
            DeleteObject(self.font.replace(font));
        }
    }

    unsafe fn select(&self, index: usize) {
        unsafe {
            if index >= TABS.len() {
                return;
            }
            if self.selected.replace(index) != index {
                SendMessageW(self.tab, TCM_SETCURSEL, index, 0);
                SetWindowTextW(self.description, UNAVAILABLE[index]);
                self.schedule.show(index == 0);
                if index == 1 && self.bars.get().is_none() {
                    let window = self.window as usize;
                    if let Some(work) = self.worker.bars(move || {
                        PostMessageW(window as HWND, WORK_COMPLETE, 0, 0);
                    }) {
                        let _ =
                            self.bars
                                .set(BarsPanel::create(self.window, self.font.get(), work));
                    }
                }
                if let Some(panel) = self.bars.get() {
                    panel.show(index == 1);
                }
                let fallback = index == 2 || (index == 1 && self.bars.get().is_none());
                ShowWindow(self.description, if fallback { SW_SHOWNA } else { SW_HIDE });
                ShowWindow(self.probe, if index == 0 { SW_SHOWNA } else { SW_HIDE });
                self.layout();
                SetWindowTextW(self.status, w!(""));
            }
        }
    }

    unsafe fn simulate(&self) {
        unsafe {
            if self.selected.get() != 0 || self.running_probe.get() || self.closing.get() {
                return;
            }
            self.running_probe.set(true);
            if GetFocus() == self.probe {
                SetFocus(self.tab);
            }
            EnableWindow(self.probe, 0);
            SetWindowTextW(self.probe, PROBE_RUNNING);
            SetWindowTextW(
                self.status,
                w!("Можно менять вкладки и размер окна во время проверки."),
            );
            self.submit(Command::SimulateRefresh);
        }
    }

    unsafe fn close(&self) {
        unsafe {
            if !self.closing.replace(true) {
                if let Some(panel) = self.bars.get() {
                    if !panel.flush() {
                        self.report_bars_close_blocked();
                    }
                } else {
                    // After restart, check the durable cleanup intent without
                    // constructing any BARS controls or HTTPS client.
                    let window = self.window as usize;
                    self.worker.check_bars_close(move || {
                        PostMessageW(window as HWND, WORK_COMPLETE, 0, 0);
                    });
                }
            }
        }
    }

    unsafe fn close_schedule(&self) {
        if !self.schedule.close() {
            unsafe {
                self.finish_close();
            }
        }
    }

    unsafe fn report_bars_close_blocked(&self) {
        unsafe {
            // Do not drain/disable Schedule until BARS has accepted close.
            self.select(1);
            if IsIconic(self.window) != 0 {
                ShowWindow(self.window, SW_RESTORE);
            }
            if let Some(panel) = self.bars.get() {
                panel.report_close_blocked();
            } else {
                MessageBoxW(
                    self.window,
                    w!("Не удалось подтвердить завершение работы с данными БАРС."),
                    TITLE,
                    MB_OK | MB_ICONWARNING,
                );
            }
            self.closing.set(false);
        }
    }

    unsafe fn finish_close(&self) {
        unsafe {
            let placement = capture_placement(self.window);
            let fallback = self.fallback_placement.get();
            if self.save_placement.get() && (fallback.is_none() || placement != fallback) {
                self.submit(Command::SaveAndExit(Settings::with_window(placement)));
            } else {
                DestroyWindow(self.window);
            }
        }
    }

    unsafe fn shortcut(&self, message: &MSG) -> bool {
        unsafe {
            if message.message != WM_KEYDOWN {
                return false;
            }
            if self.selected.get() == 1 && !self.closing.get() {
                let handled = match message.wParam as u16 {
                    VK_RETURN => self.bars.get().is_some_and(BarsPanel::enter),
                    VK_ESCAPE => self.bars.get().is_some_and(BarsPanel::escape),
                    _ => false,
                };
                if handled {
                    return true;
                }
            }
            if self.selected.get() == 0 && !self.closing.get() {
                if message.wParam == VK_RETURN as usize && self.schedule.enter() {
                    return true;
                }
                if GetKeyState(VK_CONTROL as i32) >= 0
                    && self.schedule.navigate_grid(message.wParam)
                {
                    return true;
                }
            }
            if GetKeyState(VK_CONTROL as i32) >= 0 {
                return false;
            }
            match message.wParam {
                0x43 if self.selected.get() == 0 && !self.closing.get() => {
                    return self.schedule.copy_lesson();
                }
                0x31..=0x33 => {
                    self.select(message.wParam - 0x31);
                    SetFocus(self.tab);
                }
                key if key == VK_TAB as usize => {
                    let offset = if GetKeyState(VK_SHIFT as i32) < 0 {
                        TABS.len() - 1
                    } else {
                        1
                    };
                    self.select((self.selected.get() + offset) % TABS.len());
                    SetFocus(self.tab);
                }
                0x46 => {
                    if self.selected.get() == 0 && !self.closing.get() {
                        self.schedule.focus_search();
                    } else {
                        SetWindowTextW(self.status, w!("Поиск в этом разделе пока недоступен."));
                    }
                }
                0x52 => {
                    if self.selected.get() == 0 && !self.closing.get() {
                        self.schedule.refresh();
                    } else if self.selected.get() == 1
                        && !self.closing.get()
                        && self.bars.get().is_some_and(BarsPanel::refresh)
                    {
                        return true;
                    } else {
                        SetWindowTextW(
                            self.status,
                            w!("Обновление в этом разделе пока недоступно."),
                        );
                    }
                }
                _ => return false,
            }
            true
        }
    }
}

unsafe extern "system" fn window_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    unsafe {
        if message == WM_DESTROY {
            PostQuitMessage(0);
            return 0;
        }
        if message == WM_CTLCOLORSTATIC {
            let dc = wparam as HDC;
            SetBkColor(dc, GetSysColor(COLOR_WINDOW));
            SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
            return GetSysColorBrush(COLOR_WINDOW) as LRESULT;
        }
        if message == WM_NOTIFY
            && let Some(result) = UI.with(|slot| {
                let ui = slot.get()?;
                ui.schedule.grid_notice(lparam, !ui.closing.get())
            })
        {
            return result;
        }
        let handled = UI.with(|slot| {
            let Some(ui) = slot.get() else { return false };
            match message {
                WM_SIZE => {
                    if wparam != SIZE_MINIMIZED as WPARAM {
                        ui.layout();
                    }
                    ui.schedule.update_clock_timer();
                }
                WM_TIMER if wparam == STARTUP_TIMER => ui.show_initial(None),
                WM_TIMER if wparam == MOSCOW_CLOCK_TIMER => ui.schedule.tick_clock(),
                BARS_BROWSER_CHANGED => {
                    if let Some(bars) = ui.bars.get() {
                        bars.browser_changed();
                    }
                }
                WM_TIMECHANGE => ui.schedule.tick_clock(),
                WM_DPICHANGED => {
                    let rect = &*(lparam as *const RECT);
                    ui.update_font();
                    SetWindowPos(
                        window,
                        null_mut(),
                        rect.left,
                        rect.top,
                        rect.right - rect.left,
                        rect.bottom - rect.top,
                        SWP_NOZORDER | SWP_NOACTIVATE,
                    );
                }
                WM_GETMINMAXINFO => {
                    let info = &mut *(lparam as *mut MINMAXINFO);
                    let scale = Scale::for_window(window);
                    info.ptMinTrackSize = POINT {
                        x: scale.px(620),
                        y: scale.px(450),
                    };
                }
                WM_NOTIFY => {
                    let header = &*(lparam as *const NMHDR);
                    if header.hwndFrom == ui.tab && header.code == TCN_SELCHANGE {
                        ui.select(SendMessageW(ui.tab, TCM_GETCURSEL, 0, 0) as usize);
                    } else if !ui.closing.get()
                        && ui
                            .bars
                            .get()
                            .is_some_and(|bars| bars.notify(header, lparam))
                    {
                        return true;
                    }
                }
                WM_COMMAND => match wparam & 0xffff {
                    OPEN_SETTINGS if !ui.closing.get() => ui.open_preferences(),
                    EXIT => ui.close(),
                    SIMULATE => ui.simulate(),
                    id if !ui.closing.get() && ui.schedule.command(id, (wparam >> 16) as u32) => {}
                    id if !ui.closing.get()
                        && ui
                            .bars
                            .get()
                            .is_some_and(|panel| panel.command(id, (wparam >> 16) as u32)) => {}
                    _ => return false,
                },
                WM_CLOSE => ui.close(),
                WORK_COMPLETE => ui.receive(),
                ACTIVATE => {
                    if IsIconic(window) != 0 {
                        ShowWindow(window, SW_RESTORE);
                    }
                    SetForegroundWindow(window);
                }
                _ => return false,
            }
            true
        });
        if handled {
            0
        } else {
            DefWindowProcW(window, message, wparam, lparam)
        }
    }
}

// An empty standard dialog template followed by its three zero-terminated fields.
#[repr(C, align(4))]
struct PreferencesTemplate {
    header: DLGTEMPLATE,
    menu: u16,
    class: u16,
    title: u16,
}

impl Ui {
    unsafe fn open_preferences(&self) {
        unsafe {
            if let Some(prefs) = self.prefs.get() {
                SetActiveWindow(prefs.window);
                return;
            }
            let template = PreferencesTemplate {
                header: DLGTEMPLATE {
                    style: WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_CENTER as u32,
                    dwExtendedStyle: 0,
                    cdit: 0,
                    x: 0,
                    y: 0,
                    cx: 300,
                    cy: 138,
                },
                menu: 0,
                class: 0,
                title: 0,
            };
            let dialog = CreateDialogIndirectParamW(
                GetModuleHandleW(null()),
                &template.header,
                self.window,
                Some(preferences_proc),
                0,
            );
            if dialog.is_null() {
                SetWindowTextW(self.status, w!("Не удалось открыть настройки."));
                return;
            }
            SetWindowTextW(dialog, w!("Настройки"));
            let mut prefs = Preferences::create(dialog);
            let scale = Scale::for_window(dialog);
            prefs.set_font(&scale);
            self.prefs.set(Some(prefs));
            place_preferences(prefs, &scale, None);
            EnableWindow(prefs.export, !self.exporting.get() as i32);
            ShowWindow(dialog, SW_SHOW);
            SetFocus(if self.exporting.get() {
                prefs.close
            } else {
                prefs.export
            });
        }
    }
}

unsafe extern "system" fn preferences_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    unsafe {
        UI.with(|slot| {
            let Some(ui) = slot.get() else { return 0 };
            let Some(mut prefs) = ui.prefs.get() else {
                return 0;
            };
            match message {
                WM_COMMAND if wparam & 0xffff == EXPORT => {
                    if !ui.exporting.replace(true) {
                        SetFocus(prefs.close);
                        EnableWindow(prefs.export, 0);
                        SetWindowTextW(prefs.path, w!(""));
                        SetWindowTextW(prefs.status, w!("Сохранение архива…"));
                        ui.submit(Command::ExportDiagnostics);
                    }
                }
                WM_COMMAND if wparam & 0xffff == IDCANCEL as usize => {
                    DestroyWindow(window);
                }
                WM_CLOSE => {
                    DestroyWindow(window);
                }
                WM_NCDESTROY => {
                    ui.prefs.set(None);
                    DeleteObject(prefs.font);
                    return 0;
                }
                WM_SIZE => layout_preferences(prefs, &Scale::for_window(window)),
                WM_DPICHANGED => {
                    let scale = Scale((wparam & 0xFFFF) as i32);
                    prefs.set_font(&scale);
                    ui.prefs.set(Some(prefs));
                    place_preferences(prefs, &scale, Some(*(lparam as *const RECT)));
                }
                _ => return 0,
            }
            1
        })
    }
}

impl Preferences {
    unsafe fn create(window: HWND) -> Self {
        unsafe {
            let build_text = wide(&format!("Версия {}\r\nКоммит {}", VERSION, COMMIT));
            Self {
                window,
                build: control(window, w!("STATIC"), build_text.as_ptr(), 0, 0),
                export: control(
                    window,
                    w!("BUTTON"),
                    w!("Сохранить диагностический архив"),
                    WS_TABSTOP,
                    EXPORT,
                ),
                status: control(
                    window,
                    w!("STATIC"),
                    w!("Путь к диагностическому архиву:"),
                    0,
                    EXPORT_STATUS,
                ),
                path: control(
                    window,
                    w!("EDIT"),
                    w!(""),
                    WS_TABSTOP
                        | WS_BORDER
                        | WS_VSCROLL
                        | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
                    EXPORT_PATH,
                ),
                close: control(
                    window,
                    w!("BUTTON"),
                    w!("Закрыть"),
                    WS_TABSTOP,
                    IDCANCEL as usize,
                ),
                font: null_mut(),
            }
        }
    }

    fn controls(self) -> [HWND; 5] {
        [self.build, self.export, self.status, self.path, self.close]
    }

    unsafe fn set_font(&mut self, scale: &Scale) {
        unsafe {
            let font = message_font(scale);
            if !font.is_null() {
                for child in self.controls() {
                    SendMessageW(child, WM_SETFONT, font as WPARAM, 1);
                }
                DeleteObject(std::mem::replace(&mut self.font, font));
            }
        }
    }
}

unsafe fn place_preferences(prefs: Preferences, scale: &Scale, suggested: Option<RECT>) {
    unsafe {
        timetable_dialogs::size_dialog(
            prefs.window,
            scale,
            scale.px(500),
            scale.px(230),
            suggested,
        );
        layout_preferences(prefs, scale);
    }
}

unsafe fn layout_preferences(prefs: Preferences, scale: &Scale) {
    unsafe {
        let mut client = RECT::default();
        GetClientRect(prefs.window, &mut client);
        let gap = scale.px(12);
        let width = (client.right - 2 * gap).max(0);
        let button_h = scale.px(30);
        let export_y = scale.px(60);
        let status_y = export_y + button_h + gap;
        let path_y = status_y + scale.px(23);
        let close_y = (client.bottom - gap - button_h).max(0);
        MoveWindow(prefs.build, gap, gap, width, scale.px(42), 1);
        MoveWindow(
            prefs.export,
            gap,
            export_y,
            width.min(scale.px(300)),
            button_h,
            1,
        );
        MoveWindow(prefs.status, gap, status_y, width, scale.px(22), 1);
        MoveWindow(
            prefs.path,
            gap,
            path_y,
            width,
            (close_y - gap - path_y).max(0),
            1,
        );
        let close_w = width.min(scale.px(98));
        MoveWindow(
            prefs.close,
            gap + width - close_w,
            close_y,
            close_w,
            button_h,
            1,
        );
    }
}

struct Scale(i32);

impl Scale {
    unsafe fn for_window(window: HWND) -> Self {
        let dpi = unsafe { GetDpiForWindow(window) };
        Self(if dpi == 0 { 96 } else { dpi as i32 })
    }

    fn px(&self, logical: i32) -> i32 {
        (logical * self.0 + 48) / 96
    }
}

unsafe fn message_font(scale: &Scale) -> HFONT {
    unsafe {
        let mut metrics: NONCLIENTMETRICSW = zeroed();
        metrics.cbSize = size_of::<NONCLIENTMETRICSW>() as u32;
        if SystemParametersInfoForDpi(
            SPI_GETNONCLIENTMETRICS,
            metrics.cbSize,
            (&mut metrics as *mut NONCLIENTMETRICSW).cast(),
            0,
            scale.0 as u32,
        ) == 0
        {
            return null_mut();
        }
        CreateFontIndirectW(&metrics.lfMessageFont)
    }
}

unsafe fn control(parent: HWND, class: PCWSTR, text: PCWSTR, style: u32, id: usize) -> HWND {
    unsafe {
        let child = CreateWindowExW(
            0,
            class,
            text,
            WS_CHILD | WS_VISIBLE | style,
            0,
            0,
            0,
            0,
            parent,
            id as HMENU,
            GetModuleHandleW(null()),
            null(),
        );
        SendMessageW(
            child,
            WM_SETFONT,
            GetStockObject(DEFAULT_GUI_FONT) as WPARAM,
            0,
        );
        child
    }
}

fn wide(text: &str) -> Vec<u16> {
    std::ffi::OsStr::new(text)
        .encode_wide()
        .chain([0])
        .collect()
}

pub fn show_startup_error() {
    unsafe {
        MessageBoxW(
            null_mut(),
            w!("Не удалось запустить приложение."),
            TITLE,
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(test)]
mod preferences_tests {
    use super::*;

    #[test]
    fn settings_path_is_selectable_and_never_overlaps_close_at_both_dpis() {
        unsafe {
            let window = CreateWindowExW(
                0,
                w!("STATIC"),
                w!(""),
                WS_POPUP | WS_CAPTION | WS_SYSMENU,
                0,
                0,
                100,
                100,
                null_mut(),
                null_mut(),
                GetModuleHandleW(null()),
                null(),
            );
            assert!(!window.is_null());
            let mut prefs = Preferences::create(window);
            let test_path = format!(
                r"C:\Synthetic\{}\MPEI-Lite-Win-diagnostics.zip",
                "folded-folder\\".repeat(36)
            );
            for dpi in [96, 192, 96] {
                let scale = Scale(dpi);
                prefs.set_font(&scale);
                place_preferences(prefs, &scale, None);
                SetWindowTextW(prefs.path, wide(&test_path).as_ptr());
                let styles = GetWindowLongW(prefs.path, GWL_STYLE) as u32;
                assert_eq!(
                    styles & (WS_TABSTOP | WS_VSCROLL | (ES_READONLY | ES_MULTILINE) as u32),
                    WS_TABSTOP | WS_VSCROLL | (ES_READONLY | ES_MULTILINE) as u32,
                );
                SendMessageW(prefs.path, EM_SETSEL, 0, -1);
                let mut start = u32::MAX;
                let mut end = 0u32;
                SendMessageW(
                    prefs.path,
                    EM_GETSEL,
                    (&mut start as *mut u32) as WPARAM,
                    (&mut end as *mut u32) as LPARAM,
                );
                assert_eq!((start, end), (0, test_path.encode_utf16().count() as u32));
                let mut client = RECT::default();
                let mut origin = POINT::default();
                assert_ne!(GetClientRect(window, &mut client), 0);
                assert_ne!(ClientToScreen(window, &mut origin), 0);
                let mut previous_bottom = 0;
                for child in prefs.controls() {
                    let mut rect = RECT::default();
                    assert_ne!(GetWindowRect(child, &mut rect), 0);
                    assert!(
                        rect.left >= origin.x
                            && rect.right <= origin.x + client.right
                            && rect.top >= origin.y + previous_bottom
                            && rect.bottom <= origin.y + client.bottom
                            && rect.right > rect.left
                            && rect.bottom > rect.top,
                        "Settings control {:?} does not fit at {dpi} DPI",
                        child
                    );
                    previous_bottom = rect.bottom - origin.y;
                }
            }
            DestroyWindow(window);
            DeleteObject(prefs.font);
        }
    }
}
