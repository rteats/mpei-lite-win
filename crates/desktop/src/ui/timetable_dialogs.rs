//! Native modal interactions for timetable dates, lesson details and subject aliases.
use super::{Scale, control, message_font, wide};
use mpei_core::schedule::{Lesson, WeekStart};
use std::cell::{Cell, RefCell};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{HWND, LPARAM, RECT, SIZE, SYSTEMTIME, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{
    DeleteObject, GetDC, GetMonitorInfoW, GetTextExtentPoint32W, HFONT, MONITOR_DEFAULTTONEAREST,
    MONITORINFO, MonitorFromWindow, ReleaseDC, SelectObject,
};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::UI::Controls::{
    EM_SETLIMITTEXT, GDTR_MAX, GDTR_MIN, MCM_GETCURSEL, MCM_GETMINREQRECT, MCM_SETCURSEL,
    MCM_SETFIRSTDAYOFWEEK, MCM_SETRANGE, MCS_NOTODAY, MCS_NOTODAYCIRCLE, MONTHCAL_CLASSW,
};
use windows_sys::Win32::UI::HiDpi::AdjustWindowRectExForDpi;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

const CALENDAR: i32 = 301;
const DETAILS: i32 = 302;
const ALIAS: i32 = 303;
const SAVE_ALIAS: i32 = 304;
const RESET_ALIAS: i32 = 305;
const LECTURER: i32 = 306;
const ROOM: i32 = 307;
const ALIAS_LABEL: i32 = 308;
const LESSON_LIST: i32 = 309;
const ALIAS_LIMIT: usize = 32;

pub(super) enum LessonAction {
    SaveAlias(String),
    OpenLecturer,
    OpenRoom,
    BackToList,
}

enum Input<'a> {
    Calendar {
        initial: WeekStart,
        chosen: Cell<Option<WeekStart>>,
    },
    Slot {
        title: Vec<u16>,
        entries: Vec<Vec<u16>>,
        selected: usize,
        chosen: Cell<Option<usize>>,
    },
    Lesson {
        lesson: &'a Lesson,
        date: &'a str,
        alias: Option<&'a str>,
        return_to_list: bool,
        action: RefCell<Option<LessonAction>>,
    },
}

struct Dialog<'a> {
    input: Input<'a>,
    font: Cell<HFONT>,
}

// Standard dialog template with empty menu, class and title fields.
#[repr(C, align(4))]
struct Template {
    header: DLGTEMPLATE,
    menu: u16,
    class: u16,
    title: u16,
}

const TEMPLATE: Template = Template {
    header: DLGTEMPLATE {
        style: WS_POPUP | WS_CAPTION | WS_SYSMENU | DS_MODALFRAME as u32 | DS_CENTER as u32,
        dwExtendedStyle: 0,
        cdit: 0,
        x: 0,
        y: 0,
        cx: 300,
        cy: 140,
    },
    menu: 0,
    class: 0,
    title: 0,
};

pub(super) fn pick_week(parent: HWND, initial: WeekStart) -> Option<WeekStart> {
    let dialog = Dialog::new(Input::Calendar {
        initial,
        chosen: Cell::new(None),
    });
    dialog.open(parent);
    match dialog.input {
        Input::Calendar { chosen, .. } => chosen.into_inner(),
        _ => None,
    }
}

pub(super) fn pick_lesson(
    parent: HWND,
    lessons: &[Lesson],
    date: &str,
    selected: usize,
) -> Option<usize> {
    let entries = lessons
        .iter()
        .enumerate()
        .map(|(index, lesson)| {
            let time = format!("{}–{}", lesson.start, lesson.end);
            let groups = lesson.groups.join(", ");
            let description = [
                lesson.name.as_str(),
                &time,
                &lesson.kind,
                &lesson.room,
                &lesson.lecturer,
                &groups,
            ]
            .into_iter()
            .filter(|value| !value.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
            wide(&format!("{}. {description}", index + 1))
        })
        .collect();
    let dialog = Dialog::new(Input::Slot {
        title: wide(&format!("Занятия в это время · {date}")),
        entries,
        selected,
        chosen: Cell::new(None),
    });
    dialog.open(parent);
    match dialog.input {
        Input::Slot { chosen, .. } => chosen.into_inner(),
        _ => None,
    }
}

pub(super) fn lesson_details(
    parent: HWND,
    lesson: &Lesson,
    date: &str,
    alias: Option<&str>,
    return_to_list: bool,
) -> Option<LessonAction> {
    let dialog = Dialog::new(Input::Lesson {
        lesson,
        date,
        alias,
        return_to_list,
        action: RefCell::new(None),
    });
    dialog.open(parent);
    match dialog.input {
        Input::Lesson { action, .. } => action.into_inner(),
        _ => None,
    }
}

impl<'a> Dialog<'a> {
    fn new(input: Input<'a>) -> Self {
        Self {
            input,
            font: Cell::new(null_mut()),
        }
    }

    fn open(&self, parent: HWND) {
        // The modal call keeps this state and all borrowed data alive until WM_NCDESTROY.
        unsafe {
            DialogBoxIndirectParamW(
                GetModuleHandleW(null()),
                &TEMPLATE.header,
                parent,
                Some(dialog_proc),
                self as *const Self as LPARAM,
            );
        }
    }

    unsafe fn init(&self, window: HWND) -> bool {
        unsafe {
            let button = |label, style, id| {
                control(window, w!("BUTTON"), label, WS_TABSTOP | style, id as usize)
            };
            let (focus, default) = match &self.input {
                Input::Calendar { initial, .. } => {
                    SetWindowTextW(window, w!("Выбор недели"));
                    let calendar = control(
                        window,
                        MONTHCAL_CLASSW,
                        w!("Дата недели"),
                        WS_TABSTOP | MCS_NOTODAY | MCS_NOTODAYCIRCLE,
                        CALENDAR as usize,
                    );
                    let range = [system_date(2000, 1, 1), system_date(2100, 12, 31)];
                    SendMessageW(
                        calendar,
                        MCM_SETRANGE,
                        (GDTR_MIN | GDTR_MAX) as usize,
                        range.as_ptr() as LPARAM,
                    );
                    let date = initial.date();
                    let selected = match date.year() {
                        ..2000 => range[0],
                        2101.. => range[1],
                        year => system_date(
                            year as u16,
                            u8::from(date.month()).into(),
                            date.day().into(),
                        ),
                    };
                    SendMessageW(calendar, MCM_SETCURSEL, 0, &selected as *const _ as LPARAM);
                    SendMessageW(calendar, MCM_SETFIRSTDAYOFWEEK, 0, 0);
                    button(w!("Перейти"), BS_DEFPUSHBUTTON as u32, IDOK);
                    button(w!("Отмена"), 0, IDCANCEL);
                    (calendar, IDOK)
                }
                Input::Slot {
                    title,
                    entries,
                    selected,
                    ..
                } => {
                    SetWindowTextW(window, title.as_ptr());
                    let list = control(
                        window,
                        w!("LISTBOX"),
                        w!("Занятия в это время"),
                        WS_BORDER
                            | WS_TABSTOP
                            | WS_VSCROLL
                            | WS_HSCROLL
                            | (LBS_NOTIFY | LBS_NOINTEGRALHEIGHT) as u32,
                        LESSON_LIST as usize,
                    );
                    for entry in entries {
                        if SendMessageW(list, LB_ADDSTRING, 0, entry.as_ptr() as LPARAM) < 0 {
                            EndDialog(window, 0);
                            return false;
                        }
                    }
                    SendMessageW(list, LB_SETCURSEL, *selected, 0);
                    button(w!("Открыть"), BS_DEFPUSHBUTTON as u32, IDOK);
                    button(w!("Закрыть"), 0, IDCANCEL);
                    (list, IDOK)
                }
                Input::Lesson {
                    lesson,
                    date,
                    alias,
                    return_to_list,
                    ..
                } => {
                    SetWindowTextW(window, w!("Сведения о занятии"));
                    let text = wide(&lesson_text(lesson, date));
                    let details = control(
                        window,
                        w!("EDIT"),
                        text.as_ptr(),
                        WS_TABSTOP
                            | WS_BORDER
                            | WS_VSCROLL
                            | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
                        DETAILS as usize,
                    );
                    control(
                        window,
                        w!("STATIC"),
                        w!("Со&кращение"),
                        0,
                        ALIAS_LABEL as usize,
                    );
                    let alias_text = wide(alias.unwrap_or(""));
                    let edit = control(
                        window,
                        w!("EDIT"),
                        alias_text.as_ptr(),
                        WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
                        ALIAS as usize,
                    );
                    SendMessageW(edit, EM_SETLIMITTEXT, ALIAS_LIMIT, 0);
                    button(w!("Сохранить"), 0, SAVE_ALIAS);
                    button(w!("Сбросить"), 0, RESET_ALIAS);
                    EnableWindow(
                        button(w!("Расписание преподавателя"), 0, LECTURER),
                        i32::from(!lesson.lecturer.trim().is_empty()),
                    );
                    EnableWindow(
                        button(w!("Расписание аудитории"), 0, ROOM),
                        i32::from(!lesson.room.trim().is_empty()),
                    );
                    let close = if *return_to_list {
                        w!("К списку")
                    } else {
                        w!("Закрыть")
                    };
                    button(close, BS_DEFPUSHBUTTON as u32, IDCANCEL);
                    (details, IDCANCEL)
                }
            };
            if focus.is_null() || !self.layout(window, None) {
                EndDialog(window, 0);
                return false;
            }
            SendMessageW(window, DM_SETDEFID, default as usize, 0);
            SetFocus(focus);
            false
        }
    }

    fn controls(&self) -> &'static [i32] {
        match self.input {
            Input::Calendar { .. } => &[CALENDAR, IDOK, IDCANCEL],
            Input::Slot { .. } => &[LESSON_LIST, IDOK, IDCANCEL],
            Input::Lesson { .. } => &[
                DETAILS,
                ALIAS_LABEL,
                ALIAS,
                SAVE_ALIAS,
                RESET_ALIAS,
                LECTURER,
                ROOM,
                IDCANCEL,
            ],
        }
    }

    unsafe fn layout(&self, window: HWND, suggested: Option<RECT>) -> bool {
        unsafe { self.layout_at(window, &Scale::for_window(window), suggested) }
    }

    unsafe fn layout_at(&self, window: HWND, scale: &Scale, suggested: Option<RECT>) -> bool {
        unsafe {
            let gap = scale.px(10);
            let button_h = scale.px(30);
            let font = message_font(scale);
            let place = |id, x, y, width, height| {
                MoveWindow(GetDlgItem(window, id), x, y, width, height, 1)
            };
            let ids = self.controls();
            if ids.iter().any(|id| GetDlgItem(window, *id).is_null()) {
                DeleteObject(font);
                return false;
            }
            if !font.is_null() {
                for id in ids {
                    SendMessageW(GetDlgItem(window, *id), WM_SETFONT, font as WPARAM, 1);
                }
                DeleteObject(self.font.replace(font));
            }
            let (width, height) = match self.input {
                Input::Calendar { .. } => {
                    let mut minimum = RECT::default();
                    let calendar = GetDlgItem(window, CALENDAR);
                    if SendMessageW(
                        calendar,
                        MCM_GETMINREQRECT,
                        0,
                        &mut minimum as *mut _ as LPARAM,
                    ) == 0
                    {
                        return false;
                    }
                    let button_w = scale.px(92);
                    let width = minimum.right.max(2 * button_w + gap);
                    let buttons_y = minimum.bottom + 2 * gap;
                    place(
                        CALENDAR,
                        gap + (width - minimum.right) / 2,
                        gap,
                        minimum.right,
                        minimum.bottom,
                    );
                    place(IDOK, width - 2 * button_w, buttons_y, button_w, button_h);
                    place(
                        IDCANCEL,
                        gap + width - button_w,
                        buttons_y,
                        button_w,
                        button_h,
                    );
                    (width + 2 * gap, buttons_y + button_h + gap)
                }
                Input::Slot { ref entries, .. } => {
                    let width = scale.px(510);
                    let list_h = scale.px(170);
                    let button_w = scale.px(90);
                    let y = list_h + 2 * gap;
                    place(LESSON_LIST, gap, gap, width, list_h);
                    place(IDOK, width - 2 * button_w, y, button_w, button_h);
                    place(IDCANCEL, gap + width - button_w, y, button_w, button_h);
                    let list = GetDlgItem(window, LESSON_LIST);
                    let dc = GetDC(list);
                    if !dc.is_null() {
                        let old = SelectObject(dc, self.font.get());
                        let max_width = entries
                            .iter()
                            .filter_map(|entry| {
                                let mut size = SIZE::default();
                                (GetTextExtentPoint32W(
                                    dc,
                                    entry.as_ptr(),
                                    entry.len() as i32 - 1,
                                    &mut size,
                                ) != 0)
                                    .then_some(size.cx)
                            })
                            .max()
                            .unwrap_or(0);
                        if !old.is_null() {
                            SelectObject(dc, old);
                        }
                        ReleaseDC(list, dc);
                        SendMessageW(list, LB_SETHORIZONTALEXTENT, (max_width + gap) as usize, 0);
                    }
                    (width + 2 * gap, y + button_h + gap)
                }
                Input::Lesson { .. } => {
                    let width = scale.px(510);
                    let details_h = scale.px(170);
                    let button_w = scale.px(90);
                    let label_w = scale.px(98);
                    let alias_y = details_h + 2 * gap;
                    let action_y = alias_y + button_h + gap;
                    let lecturer_w = scale.px(180);
                    let room_w = scale.px(157);
                    place(DETAILS, gap, gap, width, details_h);
                    place(ALIAS_LABEL, gap, alias_y + scale.px(6), label_w, button_h);
                    place(
                        ALIAS,
                        2 * gap + label_w,
                        alias_y,
                        width - label_w - 2 * button_w - 3 * gap,
                        button_h,
                    );
                    place(
                        SAVE_ALIAS,
                        width - 2 * button_w,
                        alias_y,
                        button_w,
                        button_h,
                    );
                    place(
                        RESET_ALIAS,
                        gap + width - button_w,
                        alias_y,
                        button_w,
                        button_h,
                    );
                    place(LECTURER, gap, action_y, lecturer_w, button_h);
                    place(ROOM, 2 * gap + lecturer_w, action_y, room_w, button_h);
                    place(
                        IDCANCEL,
                        gap + width - button_w,
                        action_y,
                        button_w,
                        button_h,
                    );
                    (width + 2 * gap, action_y + button_h + gap)
                }
            };
            size_dialog(window, scale, width, height, suggested);
            true
        }
    }

    unsafe fn choose(&self, window: HWND, id: i32) -> bool {
        unsafe {
            if id == IDCANCEL {
                let back = if let Input::Lesson {
                    return_to_list: true,
                    action,
                    ..
                } = &self.input
                {
                    action.replace(Some(LessonAction::BackToList));
                    true
                } else {
                    false
                };
                EndDialog(window, isize::from(back));
                return true;
            }
            match &self.input {
                Input::Calendar { chosen, .. } if id == IDOK => {
                    let mut date = SYSTEMTIME::default();
                    if SendDlgItemMessageW(
                        window,
                        CALENDAR,
                        MCM_GETCURSEL,
                        0,
                        &mut date as *mut _ as LPARAM,
                    ) != 0
                    {
                        chosen.set(WeekStart::from_calendar_date(
                            i32::from(date.wYear),
                            date.wMonth as u8,
                            date.wDay as u8,
                        ));
                        EndDialog(window, 1);
                    }
                }
                Input::Slot {
                    chosen, entries, ..
                } if id == IDOK => {
                    let index =
                        SendDlgItemMessageW(window, LESSON_LIST, LB_GETCURSEL, 0, 0) as usize;
                    if index < entries.len() {
                        chosen.set(Some(index));
                        EndDialog(window, 1);
                    }
                }
                Input::Lesson { lesson, action, .. } => {
                    let choice = match id {
                        SAVE_ALIAS => {
                            let mut value = [0; ALIAS_LIMIT + 1];
                            let length = GetDlgItemTextW(
                                window,
                                ALIAS,
                                value.as_mut_ptr(),
                                value.len() as i32,
                            );
                            LessonAction::SaveAlias(String::from_utf16_lossy(
                                &value[..length as usize],
                            ))
                        }
                        RESET_ALIAS => LessonAction::SaveAlias(String::new()),
                        LECTURER if !lesson.lecturer.trim().is_empty() => {
                            LessonAction::OpenLecturer
                        }
                        ROOM if !lesson.room.trim().is_empty() => LessonAction::OpenRoom,
                        _ => return false,
                    };
                    action.replace(Some(choice));
                    EndDialog(window, 1);
                }
                _ => return false,
            }
            true
        }
    }
}

unsafe extern "system" fn dialog_proc(
    window: HWND,
    message: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> isize {
    unsafe {
        if message == WM_INITDIALOG {
            SetWindowLongPtrW(window, GWLP_USERDATA, lparam);
        }
        let Some(dialog) = (GetWindowLongPtrW(window, GWLP_USERDATA) as *const Dialog<'_>).as_ref()
        else {
            return 0;
        };
        match message {
            WM_INITDIALOG => dialog.init(window) as isize,
            WM_COMMAND if wparam >> 16 == 0 => {
                dialog.choose(window, (wparam & 0xFFFF) as i32) as isize
            }
            WM_COMMAND
                if (wparam & 0xFFFF) as i32 == LESSON_LIST
                    && wparam >> 16 == LBN_DBLCLK as usize =>
            {
                dialog.choose(window, IDOK) as isize
            }
            WM_CLOSE => dialog.choose(window, IDCANCEL) as isize,
            WM_DPICHANGED => dialog.layout(window, Some(*(lparam as *const RECT))) as isize,
            WM_NCDESTROY => {
                SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                DeleteObject(dialog.font.replace(null_mut()));
                0
            }
            _ => 0,
        }
    }
}

fn system_date(year: u16, month: u16, day: u16) -> SYSTEMTIME {
    SYSTEMTIME {
        wYear: year,
        wMonth: month,
        wDay: day,
        ..SYSTEMTIME::default()
    }
}

pub(super) fn lesson_text(lesson: &Lesson, date: &str) -> String {
    let time = format!("{}–{} (МСК)", lesson.start, lesson.end);
    let groups = lesson.groups.join(", ");
    let mut text = format!("{}\r\n\r\n{}\r\nВремя: {time}", lesson.name, date);
    for (label, value) in [
        ("Тип", lesson.kind.as_str()),
        ("Преподаватель", &lesson.lecturer),
        ("Аудитория", &lesson.room),
        ("Группы", &groups),
    ] {
        if !value.trim().is_empty() {
            text.push_str(&format!("\r\n{label}: {value}"));
        }
    }
    text
}

pub(super) unsafe fn size_dialog(
    window: HWND,
    scale: &Scale,
    width: i32,
    height: i32,
    suggested: Option<RECT>,
) {
    unsafe {
        let mut frame = RECT {
            right: width,
            bottom: height,
            ..RECT::default()
        };
        AdjustWindowRectExForDpi(
            &mut frame,
            GetWindowLongW(window, GWL_STYLE) as u32,
            0,
            GetWindowLongW(window, GWL_EXSTYLE) as u32,
            scale.0 as u32,
        );
        let (width, height) = (frame.right - frame.left, frame.bottom - frame.top);
        let mut current = RECT::default();
        GetWindowRect(window, &mut current);
        let (x, y) = suggested.map_or_else(
            || {
                (
                    current.left + (current.right - current.left - width) / 2,
                    current.top + (current.bottom - current.top - height) / 2,
                )
            },
            |rect| (rect.left, rect.top),
        );
        let mut monitor = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..MONITORINFO::default()
        };
        let (x, y) = if GetMonitorInfoW(
            MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST),
            &mut monitor,
        ) != 0
        {
            let work = monitor.rcWork;
            (
                x.clamp(work.left, (work.right - width).max(work.left)),
                y.clamp(work.top, (work.bottom - height).max(work.top)),
            )
        } else {
            (x, y)
        };
        SetWindowPos(
            window,
            null_mut(),
            x,
            y,
            width,
            height,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::Foundation::POINT;
    use windows_sys::Win32::Graphics::Gdi::ClientToScreen;
    use windows_sys::Win32::UI::Controls::{
        ICC_DATE_CLASSES, INITCOMMONCONTROLSEX, InitCommonControlsEx, MCN_SELCHANGE, NMHDR,
        NMSELCHANGE,
    };

    #[test]
    fn calendar_browsing_commits_only_after_explicit_confirmation() {
        let dialog = Dialog::new(Input::Calendar {
            initial: WeekStart::from_calendar_date(2026, 12, 21).unwrap(),
            chosen: Cell::new(None),
        });
        let classes = INITCOMMONCONTROLSEX {
            dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_DATE_CLASSES,
        };
        unsafe {
            assert_ne!(InitCommonControlsEx(&classes), 0);
            let result = DialogBoxIndirectParamW(
                GetModuleHandleW(null()),
                &TEMPLATE.header,
                null_mut(),
                Some(browse_then_confirm),
                &dialog as *const _ as LPARAM,
            );
            assert_eq!(result, 1);
        }
        let Input::Calendar { chosen, .. } = dialog.input else {
            unreachable!();
        };
        assert_eq!(chosen.get(), WeekStart::from_calendar_date(2026, 12, 28));
    }

    #[test]
    fn both_dialogs_fit_without_overlapping_at_96_and_192_dpi() {
        let week = WeekStart::from_calendar_date(2026, 12, 21).unwrap();
        let lesson = Lesson {
            name: "Длинное название занятия по теоретическим основам электротехники".repeat(4),
            kind: "Лабораторная работа".into(),
            start: "09:20".into(),
            end: "10:55".into(),
            room: "А-200".into(),
            lecturer: "Имя Преподавателя".into(),
            groups: vec!["Группа".into()],
        };
        let calendar = Dialog::new(Input::Calendar {
            initial: week,
            chosen: Cell::new(None),
        });
        let details = Dialog::new(Input::Lesson {
            lesson: &lesson,
            date: "2026-12-21",
            alias: Some("Электротехника"),
            return_to_list: true,
            action: RefCell::new(None),
        });
        let list = Dialog::new(Input::Slot {
            title: wide("Занятия в это время"),
            entries: vec![wide("1. Физика"), wide(&lesson.name)],
            selected: 1,
            chosen: Cell::new(None),
        });
        unsafe {
            let classes = INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_DATE_CLASSES,
            };
            assert_ne!(InitCommonControlsEx(&classes), 0);
            for dialog in [&calendar, &details, &list] {
                assert_eq!(
                    DialogBoxIndirectParamW(
                        GetModuleHandleW(null()),
                        &TEMPLATE.header,
                        null_mut(),
                        Some(check_geometry),
                        dialog as *const _ as LPARAM,
                    ),
                    1,
                    "dialog control geometry failed",
                );
            }
        }
    }

    #[test]
    fn native_picker_activates_a_lesson_and_details_can_return_at_both_dpis() {
        let lesson = Lesson {
            name: "Оптика".into(),
            start: "09:20".into(),
            end: "10:55".into(),
            kind: "Лекция".into(),
            room: "А-200".into(),
            lecturer: "Имя Преподавателя".into(),
            groups: vec!["Группа".into()],
        };
        for dpi in [96, 192] {
            let list = Dialog::new(Input::Slot {
                title: wide("Занятия в это время"),
                entries: vec![wide("1. Физика"), wide("2. Оптика")],
                selected: 0,
                chosen: Cell::new(None),
            });
            let details = Dialog::new(Input::Lesson {
                lesson: &lesson,
                date: "2026-12-21",
                alias: None,
                return_to_list: true,
                action: RefCell::new(None),
            });
            for dialog in [&list, &details] {
                let state = (dialog, Scale(dpi));
                assert_eq!(
                    unsafe {
                        DialogBoxIndirectParamW(
                            GetModuleHandleW(null()),
                            &TEMPLATE.header,
                            null_mut(),
                            Some(exercise_native_dialog),
                            &state as *const _ as LPARAM,
                        )
                    },
                    1,
                    "{dpi} DPI: could not activate the native dialog",
                );
            }
            assert!(matches!(list.input, Input::Slot { chosen, .. } if chosen.get() == Some(1)));
            assert!(matches!(
                details.input, Input::Lesson { action, .. }
                    if matches!(*action.borrow(), Some(LessonAction::BackToList))
            ));
        }
    }

    unsafe extern "system" fn exercise_native_dialog(
        window: HWND,
        message: u32,
        wp: WPARAM,
        lp: LPARAM,
    ) -> isize {
        unsafe {
            if message != WM_INITDIALOG {
                return dialog_proc(window, message, wp, lp);
            }
            let &(dialog, ref scale) = &*(lp as *const (&Dialog<'_>, Scale));
            dialog_proc(window, message, wp, dialog as *const _ as LPARAM);
            if !dialog.layout_at(window, scale, None) {
                EndDialog(window, -2);
                return 0;
            }
            match dialog.input {
                Input::Slot { .. } => {
                    let list = GetDlgItem(window, LESSON_LIST);
                    if SendMessageW(list, LB_GETCOUNT, 0, 0) != 2
                        || SendMessageW(list, LB_SETCURSEL, 1, 0) != 1
                        || dialog_proc(
                            window,
                            WM_COMMAND,
                            LESSON_LIST as usize | ((LBN_DBLCLK as usize) << 16),
                            list as LPARAM,
                        ) == 0
                    {
                        EndDialog(window, -3);
                    }
                }
                Input::Lesson { .. } => {
                    use windows_sys::Win32::UI::Controls::{EM_GETSEL, EM_SETSEL};
                    let edit = GetDlgItem(window, DETAILS);
                    SendMessageW(edit, EM_SETSEL, 0, -1);
                    let mut end = 0u32;
                    SendMessageW(edit, EM_GETSEL, 0, &mut end as *mut _ as LPARAM);
                    if end as i32 != GetWindowTextLengthW(edit)
                        || end == 0
                        || dialog_proc(window, WM_COMMAND, IDCANCEL as usize, 0) == 0
                    {
                        EndDialog(window, -4);
                    }
                }
                _ => {
                    EndDialog(window, -5);
                }
            }
            0
        }
    }

    unsafe extern "system" fn check_geometry(
        window: HWND,
        message: u32,
        wp: WPARAM,
        lp: LPARAM,
    ) -> isize {
        unsafe {
            let result = dialog_proc(window, message, wp, lp);
            if message != WM_INITDIALOG {
                return result;
            }
            let dialog = &*(lp as *const Dialog<'_>);
            let ids = dialog.controls();
            for dpi in [96, 192, 96] {
                if !dialog.layout_at(window, &Scale(dpi), None) {
                    EndDialog(window, -(dpi as isize));
                    return result;
                }
                let mut client = RECT::default();
                let mut origin = POINT::default();
                GetClientRect(window, &mut client);
                ClientToScreen(window, &mut origin);
                let mut rects: Vec<RECT> = Vec::new();
                for &id in ids {
                    let mut r = RECT::default();
                    let ok = GetWindowRect(GetDlgItem(window, id), &mut r) != 0
                        && r.right > r.left
                        && r.bottom > r.top
                        && r.left >= origin.x
                        && r.top >= origin.y
                        && r.right <= origin.x + client.right
                        && r.bottom <= origin.y + client.bottom
                        && rects.iter().all(|other| {
                            r.right <= other.left
                                || other.right <= r.left
                                || r.bottom <= other.top
                                || other.bottom <= r.top
                        });
                    if !ok {
                        EndDialog(window, -((dpi * 1000 + id) as isize));
                        return result;
                    }
                    rects.push(r);
                }
            }
            EndDialog(window, 1);
            result
        }
    }

    unsafe extern "system" fn browse_then_confirm(
        window: HWND,
        message: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> isize {
        unsafe {
            let result = dialog_proc(window, message, wparam, lparam);
            if message == WM_INITDIALOG {
                let dialog = &*(lparam as *const Dialog<'_>);
                let Input::Calendar { chosen, .. } = &dialog.input else {
                    return result;
                };
                let calendar = GetDlgItem(window, CALENDAR);
                let date = system_date(2027, 1, 3);
                if SendMessageW(calendar, MCM_SETCURSEL, 0, &date as *const _ as LPARAM) == 0 {
                    EndDialog(window, -2);
                    return result;
                }
                let selection = NMSELCHANGE {
                    nmhdr: NMHDR {
                        hwndFrom: calendar,
                        idFrom: CALENDAR as usize,
                        code: MCN_SELCHANGE,
                    },
                    stSelStart: date,
                    stSelEnd: date,
                };
                SendMessageW(
                    window,
                    WM_NOTIFY,
                    CALENDAR as usize,
                    &selection as *const _ as LPARAM,
                );
                if chosen.get().is_none() {
                    SendMessageW(
                        window,
                        WM_COMMAND,
                        IDOK as usize,
                        GetDlgItem(window, IDOK) as LPARAM,
                    );
                } else {
                    EndDialog(window, -3);
                }
            }
            result
        }
    }
}
