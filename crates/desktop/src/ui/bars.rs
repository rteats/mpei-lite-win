//! Lazily constructed native sign-in and cached BARS records.
use super::{BARS_BROWSER_TIMER, Scale, bars_browser::BarsBrowser, control, wide};
use crate::bars_work::{Action, BarsWork, Phase, View};
use mpei_core::bars::AcademicSnapshot;
use std::cell::{Cell, RefCell};
use std::fmt::Write as _;
use std::rc::Rc;
use windows_sys::Win32::Foundation::{HWND, WPARAM};
use windows_sys::Win32::Graphics::Gdi::HFONT;
use windows_sys::Win32::UI::Controls::{BST_CHECKED, BST_UNCHECKED, EM_SETLIMITTEXT};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;
use zeroize::Zeroizing;

const CLOSE_BLOCKED: &str =
    "Закрытие отменено: удаление данных БАРС не завершено. Повторите удаление.";
const STATUS: usize = 320;
const USER_LABEL: usize = 321;
const USER: usize = 322;
const PASSWORD_LABEL: usize = 323;
const PASSWORD: usize = 324;
const SAVE: usize = 325;
const LOGIN: usize = 326;
const SAVED: usize = 327;
const CODE_LABEL: usize = 328;
const CODE: usize = 329;
const CONFIRM: usize = 330;
const SEND: usize = 331;
const REFRESH: usize = 332;
const CANCEL: usize = 333;
const LOGOUT: usize = 334;
const FRESHNESS: usize = 335;
const RECORDS: usize = 336;
const OPEN_BROWSER: usize = 337;
const CLOSE_BROWSER: usize = 338;
const IMPORT_BROWSER: usize = 339;

#[derive(Clone, Copy)]
struct Layout {
    dpi: i32,
    x: i32,
    y: i32,
    width: i32,
    height: i32,
}

pub(super) struct BarsPanel {
    controls: [HWND; 20],
    window: HWND,
    browser: RefCell<Option<Rc<BarsBrowser>>>,
    browser_records: Cell<bool>,
    work: BarsWork,
    phase: Cell<Phase>,
    pending: Cell<bool>,
    finishing: Cell<bool>,
    close_blocked: Cell<bool>,
    visible: Cell<bool>,
    saved_login: Cell<bool>,
    has_records: Cell<bool>,
    displayed_at: Cell<Option<u64>>,
    storage_warning: Cell<bool>,
    bounds: Cell<Option<Layout>>,
}

impl BarsPanel {
    pub(super) unsafe fn create(window: HWND, font: HFONT, work: BarsWork) -> Self {
        unsafe {
            let label = |id, name| control(window, w!("STATIC"), name, 0, id);
            let edit = |id, style, max| {
                let hwnd = control(
                    window,
                    w!("EDIT"),
                    w!(""),
                    WS_TABSTOP | WS_BORDER | style,
                    id,
                );
                SendMessageW(hwnd, EM_SETLIMITTEXT, max, 0);
                hwnd
            };
            let button =
                |id, name, style| control(window, w!("BUTTON"), name, WS_TABSTOP | style, id);
            let controls = [
                label(STATUS, w!("Загрузка сохранённых данных…")),
                label(USER_LABEL, w!("&Логин")),
                edit(USER, ES_AUTOHSCROLL as u32, 256),
                label(PASSWORD_LABEL, w!("&Пароль")),
                edit(PASSWORD, (ES_AUTOHSCROLL | ES_PASSWORD) as u32, 512),
                button(SAVE, w!("Сохранить пароль"), BS_AUTOCHECKBOX as u32),
                button(LOGIN, w!("Войти"), 0),
                button(SAVED, w!("Сохранённый пароль"), 0),
                label(CODE_LABEL, w!("Код из MAX")),
                edit(CODE, ES_AUTOHSCROLL as u32, 64),
                button(CONFIRM, w!("Подтвердить"), 0),
                button(SEND, w!("Отправить код"), 0),
                button(REFRESH, w!("Обновить"), 0),
                button(CANCEL, w!("Отмена"), 0),
                button(LOGOUT, w!("Выйти"), 0),
                label(FRESHNESS, w!("")),
                edit(
                    RECORDS,
                    WS_VSCROLL | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
                    32_000,
                ),
                button(OPEN_BROWSER, w!("Вход через WebView2"), 0),
                button(CLOSE_BROWSER, w!("Закрыть WebView2"), 0),
                button(IMPORT_BROWSER, w!("Загрузить оценки"), 0),
            ];
            let result = Self {
                controls,
                window,
                browser: RefCell::new(None),
                browser_records: Cell::new(false),
                work,
                phase: Cell::new(Phase::SignIn),
                pending: Cell::new(false),
                finishing: Cell::new(false),
                close_blocked: Cell::new(false),
                visible: Cell::new(true),
                saved_login: Cell::new(false),
                has_records: Cell::new(false),
                displayed_at: Cell::new(None),
                storage_warning: Cell::new(false),
                bounds: Cell::new(None),
            };
            result.font(font);
            result.start(Action::Load);
            result
        }
    }

    fn hwnd(&self, id: usize) -> HWND {
        self.controls[id - STATUS]
    }

    pub(super) fn font(&self, font: HFONT) {
        if !font.is_null() {
            for hwnd in self.controls {
                unsafe {
                    SendMessageW(hwnd, WM_SETFONT, font as WPARAM, 1);
                }
            }
        }
    }

    pub(super) fn show(&self, visible: bool) {
        self.visible.set(visible);
        if !visible {
            self.close_browser();
        }
        self.sync_controls();
    }

    pub(super) fn layout(&self, scale: &Scale, x: i32, y: i32, width: i32, height: i32) {
        self.bounds.set(Some(Layout {
            dpi: scale.0,
            x,
            y,
            width,
            height,
        }));
        self.position();
    }

    fn position(&self) {
        let Some(Layout {
            dpi,
            x,
            y,
            width,
            height,
        }) = self.bounds.get()
        else {
            return;
        };
        let scale = Scale(dpi);
        let gap = scale.px(8);
        let row = scale.px(29);
        let label = scale.px(22);
        let status_h = scale.px(46);
        let button = scale.px(132);
        let place = |id, left, top, w: i32, h: i32| unsafe {
            MoveWindow(self.hwnd(id), x + left, y + top, w.max(0), h.max(0), 1);
        };
        place(STATUS, 0, 0, width, status_h);
        let top = status_h;
        if let Some(browser) = self.browser.borrow().as_ref() {
            place(CLOSE_BROWSER, 0, top, scale.px(160), row);
            place(IMPORT_BROWSER, scale.px(168), top, scale.px(168), row);
            browser.layout(windows::Win32::Foundation::RECT {
                left: x,
                top: y + top + row + gap,
                right: x + width,
                bottom: y + height.max(top + row + gap),
            });
            return;
        }
        let mut next;
        match self.phase.get() {
            Phase::SignIn | Phase::Expired | Phase::RestoreUnavailable => {
                let half = (width - gap) / 2;
                place(USER_LABEL, 0, top, half, label);
                place(USER, 0, top + label, half, row);
                place(PASSWORD_LABEL, half + gap, top, half, label);
                place(PASSWORD, half + gap, top + label, half, row);
                next = top + label + row + gap;
                place(SAVE, 0, next, scale.px(172), row);
                place(LOGIN, scale.px(180), next, scale.px(90), row);
                place(SAVED, scale.px(278), next, scale.px(170), row);
                next += row + gap;
            }
            Phase::Code => {
                place(CODE_LABEL, 0, top, scale.px(145), label);
                place(CODE, 0, top + label, scale.px(145), row);
                place(CONFIRM, scale.px(153), top + label, button, row);
                place(SEND, scale.px(293), top + label, button, row);
                next = top + label + row + gap;
            }
            Phase::Ready | Phase::Offline | Phase::CleanupRequired => next = top,
        }
        place(OPEN_BROWSER, 0, next, scale.px(185), row);
        place(REFRESH, 0, next, button, row);
        place(CANCEL, button + gap, next, button, row);
        if self.phase.get() == Phase::CleanupRequired {
            place(LOGOUT, 0, next, scale.px(180), row);
        } else {
            place(LOGOUT, 2 * (button + gap), next, button, row);
        }
        next += row + gap;
        place(FRESHNESS, 0, next, width, label);
        next += label + gap;
        place(RECORDS, 0, next, width, height - next);
    }

    fn sync_controls(&self) {
        let pending = self.pending.get();
        let phase = self.phase.get();
        let signin = matches!(
            phase,
            Phase::SignIn | Phase::Expired | Phase::RestoreUnavailable
        );
        let code = phase == Phase::Code;
        let cleanup = phase == Phase::CleanupRequired;
        self.set(
            LOGOUT,
            if cleanup {
                "Повторить удаление"
            } else {
                "Выйти"
            },
        );
        let browser = self.browser.borrow();
        for id in STATUS..=IMPORT_BROWSER {
            let show = self.visible.get()
                && if browser.is_some() {
                    matches!(id, STATUS | CLOSE_BROWSER | IMPORT_BROWSER)
                } else {
                    match id {
                        OPEN_BROWSER => {
                            phase == Phase::SignIn
                                && !self.pending.get()
                                && !self.saved_login.get()
                                && !self.has_records.get()
                                && !self.storage_warning.get()
                        }
                        CLOSE_BROWSER | IMPORT_BROWSER => false,
                        USER_LABEL | USER | PASSWORD_LABEL | PASSWORD | SAVE | LOGIN => {
                            signin && !self.browser_records.get()
                        }
                        SAVED => signin && self.saved_login.get() && !self.browser_records.get(),
                        CODE_LABEL | CODE | CONFIRM | SEND => code,
                        REFRESH => matches!(
                            phase,
                            Phase::Ready | Phase::Offline | Phase::RestoreUnavailable
                        ),
                        CANCEL => !cleanup && (pending || code),
                        LOGOUT => {
                            cleanup
                                || self.has_records.get()
                                || self.storage_warning.get()
                                || matches!(phase, Phase::Offline | Phase::Ready | Phase::Expired)
                        }
                        FRESHNESS | RECORDS => self.has_records.get(),
                        _ => true,
                    }
                };
            unsafe {
                ShowWindow(self.hwnd(id), if show { SW_SHOWNA } else { SW_HIDE });
                if id == IMPORT_BROWSER {
                    EnableWindow(
                        self.hwnd(id),
                        i32::from(browser.as_ref().is_some_and(|b| b.can_capture())),
                    );
                } else if matches!(id, LOGOUT | CANCEL) {
                    EnableWindow(self.hwnd(id), i32::from(!self.finishing.get()));
                } else if id != RECORDS {
                    EnableWindow(
                        self.hwnd(id),
                        i32::from(!pending || matches!(id, STATUS | FRESHNESS)),
                    );
                }
            }
        }
    }

    fn set(&self, id: usize, text: &str) {
        let text = wide(text);
        unsafe {
            SetWindowTextW(self.hwnd(id), text.as_ptr());
        }
    }

    fn input(&self, id: usize, limit: u16) -> Zeroizing<String> {
        let mut buffer = Zeroizing::new(vec![0u16; limit as usize + 1]);
        let len =
            unsafe { GetWindowTextW(self.hwnd(id), buffer.as_mut_ptr(), buffer.len() as i32) };
        Zeroizing::new(String::from_utf16_lossy(&buffer[..len.max(0) as usize]))
    }

    fn clear_private(&self) {
        self.set(RECORDS, "");
        self.set(FRESHNESS, "");
        self.displayed_at.set(None);
        self.has_records.set(false);
    }

    fn start(&self, action: Action) {
        if matches!(
            action,
            Action::Login { .. } | Action::SavedLogin | Action::Logout
        ) {
            self.clear_private();
        }
        self.finishing
            .set(matches!(action, Action::Cancel | Action::Logout));
        self.pending.set(self.work.push(action));
        if !self.pending.get() {
            self.finishing.set(false);
        }
        self.set(
            STATUS,
            if self.pending.get() {
                "Выполняется операция БАРС…"
            } else {
                "Служба БАРС недоступна."
            },
        );
        self.sync_controls();
    }

    pub(super) fn report_close_blocked(&self) {
        self.close_blocked.set(true);
        self.set(STATUS, CLOSE_BLOCKED);
    }

    pub(super) fn flush(&self) -> bool {
        self.close_browser();
        self.work.push(Action::Flush)
    }

    fn close_browser(&self) {
        let browser = self.browser.borrow_mut().take();
        if let Some(browser) = browser {
            browser.cancel();
            unsafe { KillTimer(self.window, BARS_BROWSER_TIMER) };
            self.set(STATUS, "WebView2 закрыт. Для нового сеанса войдите снова.");
            self.position();
        }
    }

    pub(super) fn browser_input(&self, hwnd: HWND) -> bool {
        if self.browser.borrow().is_none()
            || hwnd.is_null()
            || hwnd == self.window
            || self.controls.contains(&hwnd)
        {
            return false;
        }
        // Let WebView2 own default editing and keyboard navigation in its
        // own child windows rather than the shell's IsDialogMessage handler.
        unsafe { IsChild(self.window, hwnd) != 0 }
    }

    pub(super) fn browser_changed(&self) {
        let browser = self.browser.borrow().clone();
        if let Some(browser) = browser {
            browser.poll();
            if let Some(snapshot) = browser.take_snapshot() {
                self.close_browser();
                self.browser_records.set(true);
                self.has_records.set(true);
                self.set(RECORDS, &presentation(&snapshot));
                self.set(
                    FRESHNESS,
                    &format!("Получено: {}", snapshot.fetched_moscow()),
                );
                self.set(
                    STATUS,
                    "Данные проверены. Копия доступна до закрытия приложения или выхода.",
                );
                self.position();
            } else {
                self.set(STATUS, browser.status());
            }
            unsafe {
                KillTimer(self.window, BARS_BROWSER_TIMER);
                if self.browser.borrow().is_some()
                    && let Some(wait) = browser.wait_ms()
                {
                    SetTimer(self.window, BARS_BROWSER_TIMER, wait, None);
                }
            }
            self.sync_controls();
        }
    }

    pub(super) fn enter(&self) -> bool {
        let focus = unsafe { GetFocus() };
        match self.phase.get() {
            Phase::SignIn | Phase::Expired | Phase::RestoreUnavailable
                if focus == self.hwnd(USER) || focus == self.hwnd(PASSWORD) =>
            {
                self.command(LOGIN, 0)
            }
            Phase::Code if focus == self.hwnd(CODE) => self.command(CONFIRM, 0),
            _ => false,
        }
    }

    pub(super) fn command(&self, id: usize, notification: u32) -> bool {
        if !self.visible.get()
            || notification != 0
            || !matches!(
                id,
                LOGIN
                    | SAVED
                    | CONFIRM
                    | SEND
                    | REFRESH
                    | CANCEL
                    | LOGOUT
                    | OPEN_BROWSER
                    | CLOSE_BROWSER
                    | IMPORT_BROWSER
            )
        {
            return false;
        }
        if self.finishing.get() || (self.pending.get() && !matches!(id, CANCEL | LOGOUT)) {
            return true;
        }
        let phase = self.phase.get();
        if phase == Phase::CleanupRequired && id != LOGOUT {
            return true;
        }
        if self.browser.borrow().is_some() {
            if id == CLOSE_BROWSER {
                self.close_browser();
                self.sync_controls();
            } else if id == IMPORT_BROWSER {
                let browser = self.browser.borrow().clone();
                if let Some(browser) = browser {
                    browser.capture();
                }
            }
            return true;
        }
        if id == OPEN_BROWSER {
            if !self.pending.get()
                && !self.saved_login.get()
                && !self.has_records.get()
                && !self.storage_warning.get()
                && phase == Phase::SignIn
            {
                self.set(PASSWORD, "");
                match BarsBrowser::open(self.window, self.work.browser_trace.clone()) {
                    Ok(browser) => {
                        self.browser.replace(Some(browser));
                        self.position();
                        self.browser_changed();
                    }
                    Err(status) => self.set(STATUS, status),
                }
            }
            return true;
        }
        if self.browser_records.get() && id != LOGOUT {
            return true;
        }
        if id == LOGOUT && self.browser_records.replace(false) {
            self.clear_private();
            self.set(STATUS, "Локальная копия WebView2 удалена.");
            self.sync_controls();
            return true;
        }
        let action = match id {
            LOGIN
                if matches!(
                    phase,
                    Phase::SignIn | Phase::Expired | Phase::RestoreUnavailable
                ) =>
            {
                let account = self.input(USER, 256).trim().to_owned();
                let password = self.input(PASSWORD, 512);
                if account.is_empty() || password.is_empty() {
                    self.set(STATUS, "Введите логин и пароль.");
                    return true;
                }
                self.set(PASSWORD, "");
                let save = unsafe {
                    SendMessageW(self.hwnd(SAVE), BM_GETCHECK, 0, 0) == BST_CHECKED as isize
                };
                unsafe {
                    SendMessageW(self.hwnd(SAVE), BM_SETCHECK, BST_UNCHECKED as WPARAM, 0);
                }
                Action::Login {
                    account,
                    password,
                    save,
                }
            }
            SAVED
                if self.saved_login.get()
                    && matches!(
                        phase,
                        Phase::SignIn | Phase::Expired | Phase::RestoreUnavailable
                    ) =>
            {
                Action::SavedLogin
            }
            CONFIRM if phase == Phase::Code => {
                let code = Zeroizing::new(self.input(CODE, 64).trim().to_owned());
                if code.is_empty() {
                    self.set(STATUS, "Введите код подтверждения.");
                    return true;
                }
                self.set(CODE, "");
                Action::Confirm(code)
            }
            SEND if phase == Phase::Code => Action::SendCode,
            REFRESH
                if matches!(
                    phase,
                    Phase::Ready | Phase::Offline | Phase::RestoreUnavailable
                ) =>
            {
                Action::Refresh
            }
            CANCEL => {
                self.set(PASSWORD, "");
                self.set(CODE, "");
                Action::Cancel
            }
            LOGOUT => {
                self.close_blocked.set(false);
                self.set(USER, "");
                self.set(PASSWORD, "");
                self.set(CODE, "");
                unsafe {
                    SendMessageW(self.hwnd(SAVE), BM_SETCHECK, BST_UNCHECKED as WPARAM, 0);
                }
                Action::Logout
            }
            _ => return true,
        };
        self.start(action);
        true
    }

    pub(super) fn receive(&self, generation: u64, pending: bool, view: View) {
        if !self.work.current(generation) {
            return;
        }
        self.phase.set(view.phase);
        self.pending.set(pending);
        if !pending {
            self.finishing.set(false);
        }
        self.saved_login.set(view.can_use_password);
        self.storage_warning.set(view.storage_warning);
        if self.close_blocked.get() && view.phase == Phase::CleanupRequired {
            self.set(STATUS, CLOSE_BLOCKED);
        } else if view.storage_warning && view.phase != Phase::CleanupRequired {
            self.set(
                STATUS,
                &format!("{} Ошибка защищённого хранилища.", view.status),
            );
        } else {
            self.set(STATUS, view.status);
        }
        if let Some(snapshot) = view.cached {
            self.has_records.set(true);
            let fresh = if view.phase == Phase::Ready {
                "Обновлено"
            } else {
                "Сохранённая копия"
            };
            self.set(
                FRESHNESS,
                &format!("{fresh}: {}", snapshot.fetched_moscow()),
            );
            if self.displayed_at.replace(Some(snapshot.fetched_at_ms))
                != Some(snapshot.fetched_at_ms)
            {
                self.set(RECORDS, &presentation(&snapshot));
            }
        } else {
            self.clear_private();
        }
        self.position();
        self.sync_controls();
    }
}

fn presentation(snapshot: &AcademicSnapshot) -> String {
    let mut text = format!(
        "{} · {}\r\n{}\r\n",
        snapshot.name, snapshot.group, snapshot.semester
    );
    for discipline in &snapshot.disciplines {
        if text.len() > 25_000 {
            break;
        }
        let _ = write!(
            text,
            "\r\n{} · {}\r\n",
            discipline.name, discipline.assessment
        );
        for activity in &discipline.activities {
            if text.len() > 25_000 {
                break;
            }
            let _ = write!(
                text,
                "{}: {}\r\n",
                activity.name,
                activity.mark_and_date.as_deref().unwrap_or("нет оценки")
            );
        }
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

    #[test]
    fn native_sign_in_and_code_controls_fit_at_96_and_192_dpi() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_time()
            .build()
            .unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let work = BarsWork::new(runtime.handle(), scratch.path().join("bars"), None, |_| {});
        unsafe {
            let parent = CreateWindowExW(
                0,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1260,
                900,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                GetModuleHandleW(std::ptr::null()),
                std::ptr::null(),
            );
            assert!(!parent.is_null());
            let panel = BarsPanel::create(parent, std::ptr::null_mut(), work);
            assert_eq!(
                GetWindowLongW(panel.hwnd(PASSWORD), GWL_STYLE) & ES_PASSWORD,
                ES_PASSWORD
            );
            assert_eq!(
                SendMessageW(panel.hwnd(SAVE), BM_GETCHECK, 0, 0),
                BST_UNCHECKED as isize
            );
            for dpi in [96, 192, 96] {
                let scale = Scale(dpi);
                let font = super::super::message_font(&scale);
                panel.font(font);
                panel.layout(&scale, 0, 0, scale.px(538), scale.px(330));
                for (phase, ids) in [
                    (
                        Phase::SignIn,
                        &[
                            STATUS,
                            USER_LABEL,
                            USER,
                            PASSWORD_LABEL,
                            PASSWORD,
                            SAVE,
                            LOGIN,
                            SAVED,
                        ][..],
                    ),
                    (
                        Phase::Code,
                        &[STATUS, CODE_LABEL, CODE, CONFIRM, SEND, CANCEL][..],
                    ),
                ] {
                    panel.receive(
                        1,
                        false,
                        View {
                            phase,
                            status: "Проверка синтетического интерфейса",
                            cached: None,
                            can_use_password: true,
                            storage_warning: false,
                        },
                    );
                    let mut seen: Vec<RECT> = Vec::new();
                    for id in ids {
                        let hwnd = panel.hwnd(*id);
                        let mut rect = RECT::default();
                        assert_ne!(GetWindowRect(hwnd, &mut rect), 0);
                        assert_eq!(
                            GetWindowLongW(hwnd, GWL_STYLE) as u32 & WS_VISIBLE,
                            WS_VISIBLE
                        );
                        assert!(
                            rect.left >= 0
                                && rect.top >= 0
                                && rect.right <= scale.px(538)
                                && rect.bottom <= scale.px(330)
                                && rect.right > rect.left
                                && rect.bottom > rect.top,
                            "BARS control {id} clips at {dpi} DPI"
                        );
                        assert!(
                            seen.iter().all(|other| rect.right <= other.left
                                || other.right <= rect.left
                                || rect.bottom <= other.top
                                || other.bottom <= rect.top),
                            "BARS control {id} overlaps at {dpi} DPI"
                        );
                        seen.push(rect);
                    }
                }
                panel.font(windows_sys::Win32::Graphics::Gdi::GetStockObject(
                    windows_sys::Win32::Graphics::Gdi::DEFAULT_GUI_FONT,
                ));
                windows_sys::Win32::Graphics::Gdi::DeleteObject(font);
            }
            panel.receive(
                0,
                false,
                View {
                    phase: Phase::SignIn,
                    status: "Устаревший ответ",
                    cached: None,
                    can_use_password: false,
                    storage_warning: false,
                },
            );
            assert!(panel.phase.get() == Phase::Code);
            DestroyWindow(parent);
        }
    }
}
