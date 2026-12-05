//! The weekly grid uses a native report ListView for scrolling, headers and accessibility.
use super::timetable_dialogs::lesson_text;
use super::{Scale, control, wide};
use mpei_core::schedule::{
    Lesson, MoscowScheduleTime, ScheduleProfile, ScheduleWeek, TimetableDirection, WeekKey,
    next_timetable_slot, timetable_rows,
};
use std::cell::{Cell, RefCell};
use std::ptr::null;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::*;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, EmptyClipboard, OpenClipboard, SetClipboardData,
};
use windows_sys::Win32::System::Memory::{GMEM_MOVEABLE, GlobalAlloc, GlobalLock, GlobalUnlock};
use windows_sys::Win32::System::Ole::CF_UNICODETEXT;
use windows_sys::Win32::UI::Accessibility::{HCF_HIGHCONTRASTON, HIGHCONTRASTW};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    GetFocus, VK_DOWN, VK_LEFT, VK_RIGHT, VK_UP,
};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

const DAYS: [&str; 7] = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"];

#[derive(Clone)]
pub(super) struct LessonSlot {
    pub lessons: Vec<Lesson>,
    pub date: String,
}

struct LessonCell {
    slot: LessonSlot,
    additional: Vec<u16>,
    subject: Vec<u16>,
    compact: Vec<u16>,
    kind_room: Vec<u16>,
    time: Vec<u16>,
    accent: Option<COLORREF>,
}

struct DisplayRow {
    start: Option<String>,
    period: String,
    cells: [Option<LessonCell>; 7],
}

fn timetable_display_rows(week: &ScheduleWeek, profile: &ScheduleProfile) -> Vec<DisplayRow> {
    timetable_rows(week)
        .into_iter()
        .map(|row| DisplayRow {
            period: match (row.period, row.start.as_deref()) {
                (Some(period), Some(start)) => format!("{period} · {start}"),
                (_, Some(start)) => start.to_owned(),
                _ => "Без времени".into(),
            },
            start: row.start,
            cells: std::array::from_fn(|day| {
                let lesson = *row.lessons[day].first()?;
                let name = profile.subject_alias(&lesson.name).unwrap_or(&lesson.name);
                let (kind, accent) = lesson_type(&lesson.kind);
                let kind_room = if lesson.room.is_empty() {
                    kind.to_owned()
                } else {
                    format!("{kind} · {}", lesson.room)
                };
                let count = row.lessons[day].len() - 1;
                Some(LessonCell {
                    slot: LessonSlot {
                        lessons: row.lessons[day]
                            .iter()
                            .map(|&lesson| lesson.clone())
                            .collect(),
                        date: week.days[day].date.to_string(),
                    },
                    additional: if count > 0 {
                        wide(&format!("+{count}"))
                    } else {
                        Vec::new()
                    },
                    subject: wide(name),
                    compact: wide(&profile.compact_subject(&lesson.name)),
                    kind_room: wide(&kind_room),
                    time: wide(&format!("{}–{}", lesson.start, lesson.end)),
                    accent,
                })
            }),
        })
        .collect()
}

fn lesson_type(kind: &str) -> (&str, Option<COLORREF>) {
    let key = kind.trim().to_lowercase();
    if key.starts_with("лек") || key == "lecture" {
        ("Лекция", Some(rgb(56, 117, 184)))
    } else if key.starts_with("лаб") || matches!(key.as_str(), "лб" | "lab") {
        ("Лабораторная", Some(rgb(41, 126, 91)))
    } else if key.starts_with("прак")
        || key.starts_with("сем")
        || matches!(key.as_str(), "пр" | "practice")
    {
        ("Практика", Some(rgb(155, 103, 37)))
    } else if kind.trim().is_empty() {
        ("Занятие", None)
    } else {
        (kind, None)
    }
}

const fn rgb(r: u32, g: u32, b: u32) -> COLORREF {
    r | (g << 8) | (b << 16)
}

pub(super) struct Grid {
    pub window: HWND,
    rows: RefCell<Vec<DisplayRow>>,
    columns: Cell<usize>,
    week: Cell<Option<WeekKey>>,
    clock: Cell<Option<MoscowScheduleTime>>,
    active_day: Cell<i32>,
    row_height: Cell<i32>,
    horizontal_padding: Cell<i32>,
    high_contrast: Cell<bool>,
    images: Cell<HIMAGELIST>,
}

pub(super) struct GridNotice {
    pub result: LRESULT,
    pub slot: Option<LessonSlot>,
}

impl Grid {
    pub unsafe fn create(parent: HWND, id: usize) -> Self {
        unsafe {
            let window = control(
                parent,
                WC_LISTVIEWW,
                w!("Расписание на неделю"),
                WS_TABSTOP
                    | WS_BORDER
                    | LVS_REPORT
                    | LVS_SINGLESEL
                    | LVS_NOSORTHEADER
                    | LVS_SHOWSELALWAYS
                    | LVS_SHAREIMAGELISTS
                    | WS_CLIPSIBLINGS,
                id,
            );
            SendMessageW(
                window,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                0,
                (LVS_EX_GRIDLINES | LVS_EX_FULLROWSELECT | LVS_EX_DOUBLEBUFFER) as LPARAM,
            );
            Self {
                window,
                rows: RefCell::new(Vec::new()),
                columns: Cell::new(0),
                week: Cell::new(None),
                clock: Cell::new(None),
                active_day: Cell::new(1),
                row_height: Cell::new(0),
                horizontal_padding: Cell::new(5),
                high_contrast: Cell::new(false),
                images: Cell::new(0),
            }
        }
    }

    pub unsafe fn font(&self, scale: &Scale, text_height: i32) {
        unsafe {
            self.horizontal_padding.set(scale.px(5));
            let height = 4 * text_height + scale.px(8);
            if self.row_height.get() != height {
                let images = ImageList_Create(1, height, ILC_COLOR32, 0, 1);
                if images != 0 {
                    SendMessageW(
                        self.window,
                        LVM_SETIMAGELIST,
                        LVSIL_SMALL as usize,
                        images as LPARAM,
                    );
                    let old = self.images.replace(images);
                    if old != 0 {
                        ImageList_Destroy(old);
                    }
                    self.row_height.set(height);
                }
            }
        }
    }

    pub unsafe fn layout(&self, scale: &Scale, x: i32, y: i32, width: i32, height: i32) {
        unsafe {
            MoveWindow(self.window, x, y, width.max(0), height.max(0), 1);
            self.size_columns(scale, width);
        }
    }

    unsafe fn size_columns(&self, scale: &Scale, width: i32) {
        unsafe {
            let gutter = scale.px(82);
            let days = self.columns.get().saturating_sub(1);
            if days == 0 {
                return;
            }
            let available = (width - gutter - scale.px(22)) / days as i32;
            let day_width = available.max(scale.px(135));
            SendMessageW(self.window, LVM_SETCOLUMNWIDTH, 0, gutter as LPARAM);
            for col in 1..=days {
                SendMessageW(self.window, LVM_SETCOLUMNWIDTH, col, day_width as LPARAM);
            }
        }
    }

    pub fn render(&self, week: Option<&ScheduleWeek>, profile: &ScheduleProfile) {
        let rows = week.map_or_else(Vec::new, |week| timetable_display_rows(week, profile));
        let day_count = if week.is_some_and(|week| !week.days[6].lessons.is_empty()) {
            7
        } else {
            6
        };
        let key = week.map(ScheduleWeek::key);
        let same_week = key.is_some() && self.week.get() == key;
        let day = (self.active_day.get() - 1) as usize;
        let old_selection = same_week
            .then(|| {
                let rows = self.rows.borrow();
                let row = rows.get(self.selected_row() as usize)?;
                row.cells.get(day)?.as_ref()?;
                Some(row.start.clone())
            })
            .flatten();
        let scroll = if same_week {
            self.scroll_position()
        } else {
            (0, 0)
        };
        self.week.set(key);
        self.clock.set(key.map(|_| MoscowScheduleTime::now()));
        unsafe {
            let visible = GetWindowLongPtrW(self.window, GWL_STYLE) as u32 & WS_VISIBLE != 0;
            if visible {
                SendMessageW(self.window, WM_SETREDRAW, 0, 0);
            }
            SendMessageW(self.window, LVM_DELETEALLITEMS, 0, 0);
            let column_count = if week.is_some() { day_count + 1 } else { 0 };
            let old_columns = self.columns.replace(column_count);
            for col in (column_count..old_columns).rev() {
                SendMessageW(self.window, LVM_DELETECOLUMN, col, 0);
            }
            if let Some(week) = week {
                self.write_headers(week.week, old_columns);
                for (index, row) in rows.iter().enumerate() {
                    let mut period = wide(&row.period);
                    let mut item = LVITEMW {
                        mask: LVIF_TEXT,
                        iItem: index as i32,
                        pszText: period.as_mut_ptr(),
                        ..LVITEMW::default()
                    };
                    if SendMessageW(self.window, LVM_INSERTITEMW, 0, &item as *const _ as LPARAM)
                        < 0
                    {
                        break;
                    }
                    for (day, cell) in row.cells.iter().enumerate().take(day_count) {
                        if let Some(cell) = cell {
                            let lesson = &cell.slot.lessons[0];
                            let name = profile.subject_alias(&lesson.name).unwrap_or(&lesson.name);
                            let count = cell.slot.lessons.len();
                            let summary = if count > 1 {
                                format!("{name} +{} · Всего занятий: {count}", count - 1)
                            } else {
                                name.to_owned()
                            };
                            let mut label = wide(&format!(
                                "{summary} · {} · {} · {}–{}",
                                lesson.kind, lesson.room, lesson.start, lesson.end
                            ));
                            item.iSubItem = day as i32 + 1;
                            item.pszText = label.as_mut_ptr();
                            SendMessageW(
                                self.window,
                                LVM_SETITEMTEXTW,
                                index,
                                &item as *const _ as LPARAM,
                            );
                        }
                    }
                }
            }
            let selection = old_selection.and_then(|start| {
                rows.iter()
                    .position(|row| row.start == start && row.cells[day].is_some())
            });
            self.active_day.set(if selection.is_some() {
                day as i32 + 1
            } else {
                1
            });
            self.rows.replace(rows);
            let mut client = RECT::default();
            GetClientRect(self.window, &mut client);
            self.size_columns(&Scale::for_window(self.window), client.right);
            if let Some(row) = selection {
                self.select_row(row as i32);
            }
            if visible {
                SendMessageW(self.window, WM_SETREDRAW, 1, 0);
            }
            // Let the ListView recalculate its scroll range after replacing the rows.
            self.restore_scroll(scroll);
            InvalidateRect(self.window, null(), 1);
        }
    }

    pub fn has_week(&self) -> bool {
        self.week.get().is_some()
    }

    pub fn tick(&self) {
        let Some(key) = self.week.get() else { return };
        let now = MoscowScheduleTime::now();
        let day = now.day_in(key.week);
        let before = self
            .clock
            .replace(Some(now))
            .and_then(|clock| clock.day_in(key.week));
        unsafe {
            if day != before {
                self.write_headers(key.week, self.columns.get());
            }
            if day != before || day.is_some() {
                InvalidateRect(self.window, null(), 0);
            }
        }
    }

    unsafe fn write_headers(&self, week: mpei_core::schedule::WeekStart, old_columns: usize) {
        let today = self.clock.get().and_then(|clock| clock.day_in(week));
        let dates = std::iter::successors(Some(week.date()), |date| date.next_day());
        let days = DAYS
            .into_iter()
            .zip(dates)
            .enumerate()
            .map(|(day, (name, date))| {
                let today = if Some(day) == today {
                    " · Сегодня"
                } else {
                    ""
                };
                format!(
                    "{name} {:02}.{:02}{today}",
                    date.day(),
                    u8::from(date.month())
                )
            });
        let titles = std::iter::once("Пара / время".to_owned()).chain(days);
        for (col, caption) in titles.take(self.columns.get()).enumerate() {
            let mut text = wide(&caption);
            let column = LVCOLUMNW {
                mask: LVCF_TEXT,
                pszText: text.as_mut_ptr(),
                ..LVCOLUMNW::default()
            };
            let message = if col < old_columns {
                LVM_SETCOLUMNW
            } else {
                LVM_INSERTCOLUMNW
            };
            unsafe { SendMessageW(self.window, message, col, &column as *const _ as LPARAM) };
        }
    }

    fn scroll_position(&self) -> (i32, i32) {
        unsafe {
            let mut info = SCROLLINFO {
                cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                fMask: SIF_POS,
                ..SCROLLINFO::default()
            };
            GetScrollInfo(self.window, SB_HORZ, &mut info);
            (
                SendMessageW(self.window, LVM_GETTOPINDEX, 0, 0) as i32,
                info.nPos,
            )
        }
    }

    fn restore_scroll(&self, (top, horizontal): (i32, i32)) {
        let (current_top, current_x) = self.scroll_position();
        if (top, horizontal) == (current_top, current_x) {
            return;
        }
        let row_height = unsafe { self.cell_rect(0, 1) }.map_or(0, |rect| rect.bottom - rect.top);
        unsafe {
            SendMessageW(
                self.window,
                LVM_SCROLL,
                (horizontal - current_x) as usize,
                ((top - current_top) * row_height) as LPARAM,
            );
        }
    }

    unsafe fn select_row(&self, row: i32) {
        let state = LVIS_SELECTED | LVIS_FOCUSED;
        let item = LVITEMW {
            state,
            stateMask: state,
            ..LVITEMW::default()
        };
        unsafe {
            SendMessageW(
                self.window,
                LVM_SETITEMSTATE,
                row as usize,
                &item as *const _ as LPARAM,
            );
            SendMessageW(self.window, LVM_ENSUREVISIBLE, row as usize, 0);
        }
    }

    fn selected_row(&self) -> i32 {
        unsafe {
            SendMessageW(
                self.window,
                LVM_GETNEXTITEM,
                usize::MAX,
                (LVNI_FOCUSED | LVNI_SELECTED) as LPARAM,
            ) as i32
        }
    }

    pub fn selected_slot(&self) -> Option<LessonSlot> {
        self.slot(self.selected_row(), self.active_day.get())
    }

    pub fn copy_focused_lesson(&self) -> bool {
        if !self.has_focus() {
            return false;
        }
        if let Some(slot) = self.selected_slot() {
            let text = slot
                .lessons
                .iter()
                .map(|lesson| lesson_text(lesson, &slot.date))
                .collect::<Vec<_>>()
                .join("\r\n\r\n──────────\r\n\r\n");
            copy_text(self.window, &text);
        }
        // An empty cell has no clipboard data, and the grid still owns Ctrl+C.
        true
    }

    fn slot(&self, row: i32, column: i32) -> Option<LessonSlot> {
        let rows = self.rows.borrow();
        let cell = rows
            .get(row as usize)?
            .cells
            .get(column.checked_sub(1)? as usize)?
            .as_ref()?;
        Some(cell.slot.clone())
    }

    pub fn has_focus(&self) -> bool {
        unsafe { GetFocus() == self.window }
    }

    pub fn navigate(&self, key: usize) -> bool {
        if !self.has_focus() {
            return false;
        }
        let direction = match key as u16 {
            VK_LEFT => TimetableDirection::Left,
            VK_RIGHT => TimetableDirection::Right,
            VK_UP => TimetableDirection::Up,
            VK_DOWN => TimetableDirection::Down,
            _ => return false,
        };
        let row = self.selected_row();
        let day = (self.active_day.get() - 1).max(0) as usize;
        let next = {
            let rows = self.rows.borrow();
            let mut populated = rows.iter().enumerate().flat_map(|(row, item)| {
                item.cells
                    .iter()
                    .enumerate()
                    .filter_map(move |(day, cell)| cell.is_some().then_some((row, day)))
            });
            // Without a cursor, start over the first populated slot instead of
            // skipping it when the initial Monday/first-period cell is populated.
            if row < 0 {
                populated.next()
            } else {
                next_timetable_slot((row as usize, day), direction, populated)
            }
        };
        if let Some((row, day)) = next {
            let column = day as i32 + 1;
            self.active_day.set(column);
            unsafe {
                self.select_row(row as i32);
                if let Some(rect) = self.column_rect(column) {
                    let mut client = RECT::default();
                    GetClientRect(self.window, &mut client);
                    let dx = if rect.left < 0 {
                        rect.left
                    } else {
                        (rect.right - client.right).max(0)
                    };
                    if dx != 0 {
                        SendMessageW(self.window, LVM_SCROLL, dx as usize, 0);
                    }
                }
                InvalidateRect(self.window, null(), 0);
            }
        }
        true
    }

    unsafe fn column_rect(&self, column: i32) -> Option<RECT> {
        unsafe {
            let header = SendMessageW(self.window, LVM_GETHEADER, 0, 0) as HWND;
            let mut rect = RECT::default();
            if SendMessageW(
                header,
                HDM_GETITEMRECT,
                column as usize,
                &mut rect as *mut _ as LPARAM,
            ) == 0
            {
                return None;
            }
            MapWindowPoints(header, self.window, (&mut rect as *mut RECT).cast(), 2);
            Some(rect)
        }
    }

    unsafe fn cell_rect(&self, row: usize, column: i32) -> Option<RECT> {
        let mut rect = RECT {
            top: column,
            left: LVIR_BOUNDS as i32,
            ..RECT::default()
        };
        let ok = unsafe {
            SendMessageW(
                self.window,
                LVM_GETSUBITEMRECT,
                row,
                &mut rect as *mut _ as LPARAM,
            )
        };
        if ok == 0 {
            return None;
        }
        if column == 0 {
            // Column zero's item bounds cover the whole row.
            let gutter = unsafe { self.column_rect(column)? };
            rect.left = gutter.left;
            rect.right = gutter.right;
        }
        Some(rect)
    }

    pub unsafe fn notice(&self, lparam: LPARAM) -> Option<GridNotice> {
        unsafe {
            let header = &*(lparam as *const NMHDR);
            if header.hwndFrom != self.window {
                return None;
            }
            let mut notice = GridNotice {
                result: 0,
                slot: None,
            };
            match header.code {
                NM_CUSTOMDRAW => notice.result = self.draw(&*(lparam as *const NMLVCUSTOMDRAW)),
                NM_SETFOCUS | NM_KILLFOCUS => {
                    InvalidateRect(self.window, null(), 0);
                }
                LVN_ITEMCHANGED => {
                    let item = &*(lparam as *const NMLISTVIEW);
                    if (item.uOldState ^ item.uNewState) & (LVIS_SELECTED | LVIS_FOCUSED) != 0 {
                        InvalidateRect(self.window, null(), 0);
                    }
                }
                NM_CLICK | NM_DBLCLK => {
                    let item = &*(lparam as *const NMITEMACTIVATE);
                    if item.iItem >= 0 {
                        self.active_day.set(item.iSubItem.max(0));
                        InvalidateRect(self.window, null(), 0);
                        if header.code == NM_DBLCLK {
                            notice.slot = self.slot(item.iItem, item.iSubItem);
                        }
                    }
                }
                _ => return None,
            }
            Some(notice)
        }
    }

    unsafe fn draw(&self, draw: &NMLVCUSTOMDRAW) -> LRESULT {
        let custom = &draw.nmcd;
        match custom.dwDrawStage {
            CDDS_PREPAINT => {
                self.high_contrast.set(high_contrast());
                return CDRF_NOTIFYITEMDRAW as LRESULT;
            }
            CDDS_ITEMPREPAINT => {
                return (CDRF_NOTIFYSUBITEMDRAW | CDRF_SKIPPOSTPAINT) as LRESULT;
            }
            stage if stage == CDDS_ITEMPREPAINT | CDDS_SUBITEM && draw.iSubItem >= 0 => {}
            _ => return CDRF_DODEFAULT as LRESULT,
        }
        unsafe {
            let rows = self.rows.borrow();
            let Some(row) = rows.get(custom.dwItemSpec) else {
                return CDRF_DODEFAULT as LRESULT;
            };
            let Some(mut rect) = self.cell_rect(custom.dwItemSpec, draw.iSubItem) else {
                return CDRF_DODEFAULT as LRESULT;
            };
            let cell = draw
                .iSubItem
                .checked_sub(1)
                .and_then(|day| row.cells.get(day as usize))
                .and_then(Option::as_ref);
            let active = cell.is_some()
                && draw.iSubItem == self.active_day.get()
                && self.has_focus()
                && self.selected_row() == custom.dwItemSpec as i32;
            let dc = custom.hdc;
            let saved = SaveDC(dc);
            if saved == 0 {
                return CDRF_DODEFAULT as LRESULT;
            }
            rect.right -= 1;
            rect.bottom -= 1;
            FillRect(dc, &rect, GetSysColorBrush(COLOR_WINDOW));
            SetBkMode(dc, TRANSPARENT as i32);
            SetTextColor(dc, GetSysColor(COLOR_WINDOWTEXT));
            let pad = self.horizontal_padding.get();
            if draw.iSubItem == 0 {
                let mut label = RECT {
                    left: rect.left + pad,
                    right: rect.right - pad,
                    ..rect
                };
                let period = wide(&row.period);
                DrawTextW(
                    dc,
                    period.as_ptr(),
                    -1,
                    &mut label,
                    DT_SINGLELINE | DT_VCENTER | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
            if let Some(cell) = cell {
                if let Some(color) = cell.accent.filter(|_| !self.high_contrast.get()) {
                    let brush = CreateSolidBrush(color);
                    let stripe = RECT {
                        right: rect.left + (pad / 2).max(1),
                        ..rect
                    };
                    FillRect(dc, &stripe, brush);
                    DeleteObject(brush);
                }
                let progress = self
                    .week
                    .get()
                    .zip(self.clock.get())
                    .and_then(|(key, clock)| {
                        cell.slot.lessons.iter().find_map(|lesson| {
                            clock
                                .lesson_progress(key.week, draw.iSubItem as usize - 1, lesson)
                                .map(|progress| (progress, lesson))
                        })
                    });
                if let Some((progress, _)) = progress {
                    let width = ((rect.right - rect.left) as f32 * progress).round() as i32;
                    let bar = RECT {
                        top: rect.bottom - pad.max(3) / 2,
                        right: rect.left + width,
                        ..rect
                    };
                    FillRect(dc, &bar, GetSysColorBrush(COLOR_HOTLIGHT));
                }
                let mut text = RECT {
                    left: rect.left + pad,
                    right: rect.right - pad,
                    top: rect.top + pad / 2,
                    ..rect
                };
                let mut metrics = TEXTMETRICW::default();
                GetTextMetricsW(dc, &mut metrics);
                let line = metrics.tmHeight.max(1);
                let mut subject = text;
                let full_height = DrawTextW(
                    dc,
                    cell.subject.as_ptr(),
                    -1,
                    &mut subject,
                    DT_CALCRECT | DT_WORDBREAK | DT_NOPREFIX,
                );
                let subject = if full_height <= 2 * line && subject.right <= text.right {
                    &cell.subject
                } else {
                    &cell.compact
                };
                text.bottom = text.top + 2 * line;
                DrawTextW(
                    dc,
                    subject.as_ptr(),
                    -1,
                    &mut text,
                    DT_WORDBREAK | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                text.top += 2 * line;
                text.bottom += line;
                let mut kind = text;
                if !cell.additional.is_empty() {
                    let mut badge = text;
                    let mut bounds = RECT::default();
                    DrawTextW(
                        dc,
                        cell.additional.as_ptr(),
                        -1,
                        &mut bounds,
                        DT_CALCRECT | DT_SINGLELINE,
                    );
                    kind.right -= bounds.right + pad;
                    DrawTextW(
                        dc,
                        cell.additional.as_ptr(),
                        -1,
                        &mut badge,
                        DT_RIGHT | DT_SINGLELINE | DT_NOPREFIX,
                    );
                }
                DrawTextW(
                    dc,
                    cell.kind_room.as_ptr(),
                    -1,
                    &mut kind,
                    DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
                text.top += line;
                text.bottom += line;
                let current_time;
                let time = if let Some((_, lesson)) = progress {
                    current_time = wide(&format!("Сейчас · {}–{}", lesson.start, lesson.end));
                    current_time.as_ptr()
                } else {
                    cell.time.as_ptr()
                };
                DrawTextW(
                    dc,
                    time,
                    -1,
                    &mut text,
                    DT_SINGLELINE | DT_END_ELLIPSIS | DT_NOPREFIX,
                );
            }
            if active {
                let mut border = rect;
                let inset = (pad / 2).max(1);
                InflateRect(&mut border, -inset, -inset);
                FrameRect(dc, &border, GetSysColorBrush(COLOR_HIGHLIGHT));
            }
            RestoreDC(dc, saved);
            CDRF_SKIPDEFAULT as LRESULT
        }
    }
}

impl Drop for Grid {
    fn drop(&mut self) {
        let images = self.images.get();
        if images != 0 {
            unsafe { ImageList_Destroy(images) };
        }
    }
}

fn copy_text(owner: HWND, value: &str) {
    let text = wide(value);
    unsafe {
        // Prepare the movable Unicode buffer before touching the previous contents.
        let memory = GlobalAlloc(GMEM_MOVEABLE, std::mem::size_of_val(text.as_slice()));
        if memory.is_null() {
            return;
        }
        let buffer = GlobalLock(memory).cast::<u16>();
        let mut transferred = false;
        if !buffer.is_null() {
            std::ptr::copy_nonoverlapping(text.as_ptr(), buffer, text.len());
            GlobalUnlock(memory);
            if OpenClipboard(owner) != 0 {
                transferred = EmptyClipboard() != 0
                    && !SetClipboardData(CF_UNICODETEXT as u32, memory).is_null();
                CloseClipboard();
            }
        }
        if !transferred {
            GlobalFree(memory);
        }
        // After a successful SetClipboardData, Windows owns the buffer.
    }
}

fn high_contrast() -> bool {
    let mut contrast = HIGHCONTRASTW {
        cbSize: size_of::<HIGHCONTRASTW>() as u32,
        ..HIGHCONTRASTW::default()
    };
    (unsafe {
        SystemParametersInfoW(
            SPI_GETHIGHCONTRAST,
            contrast.cbSize,
            &mut contrast as *mut _ as *mut _,
            0,
        ) != 0
    }) && contrast.dwFlags & HCF_HIGHCONTRASTON != 0
}

#[cfg(test)]
mod tests {
    use super::*;
    use mpei_core::schedule::{ScheduleDay, Target, TargetType, WeekStart};

    fn test_week() -> ScheduleWeek {
        let week = WeekStart::from_calendar_date(2026, 12, 5).unwrap();
        let lesson = |name: &str, start: &str| Lesson {
            name: name.into(),
            start: start.into(),
            end: "21:55".into(),
            kind: "Лекция".into(),
            room: "А-100".into(),
            lecturer: String::new(),
            groups: Vec::new(),
        };
        let days = std::iter::successors(Some(week.date()), |date| date.next_day())
            .take(7)
            .enumerate()
            .map(|(day, date)| ScheduleDay {
                date,
                lessons: match day {
                    0 => vec![
                        lesson("Физика", "09:20"),
                        lesson("Оптика", "09:20"),
                        lesson("Практикум", "11:10"),
                    ],
                    6 => vec![lesson("Семинар", "20:30")],
                    _ => Vec::new(),
                },
            })
            .collect();
        ScheduleWeek {
            week,
            days,
            target: Target {
                id: 1,
                kind: TargetType::Group,
                name: "Группа".into(),
                description: String::new(),
            },
            fetched_at_ms: 0,
        }
    }

    #[test]
    fn the_grid_keeps_parallel_lessons_in_their_actual_period() {
        let rows = timetable_display_rows(&test_week(), &ScheduleProfile::default());
        assert_eq!(
            rows.len(),
            7,
            "simultaneous lessons must not add another native row"
        );
        assert_eq!(rows.last().unwrap().period, "7 · 20:30");
        let grouped = rows[0].cells[0].as_ref().unwrap();
        assert_eq!(grouped.slot.lessons.len(), 2);
        assert_eq!(grouped.slot.lessons[0].name, "Физика");
        assert_eq!(grouped.slot.lessons[1].name, "Оптика");
        assert_eq!(grouped.additional, wide("+1"));
        assert_eq!(
            rows[1].cells[0].as_ref().unwrap().slot.lessons[0].name,
            "Практикум"
        );
        assert_eq!(
            rows.last().unwrap().cells[6].as_ref().unwrap().slot.lessons[0].name,
            "Семинар"
        );
    }

    #[test]
    fn arrows_skip_empty_cells_wrap_and_scroll_the_selected_slot_at_both_dpis() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
        unsafe {
            let (parent, grid) = native_grid();
            let profile = ScheduleProfile::default();
            let mut week = test_week();
            let mut exercise = week.days[0].lessons[0].clone();
            exercise.name = "Занятие в среду".into();
            week.days[2].lessons.push(exercise);
            for dpi in [96, 192] {
                let scale = Scale(dpi);
                grid.font(&scale, scale.px(16));
                grid.layout(&scale, 0, 0, scale.px(270), scale.px(205));
                grid.render(None, &profile);
                grid.render(Some(&week), &profile);
                SetFocus(grid.window);
                for (key, row, column, expected) in [
                    (VK_RIGHT, 0, 1, "Физика"),
                    (VK_RIGHT, 0, 3, "Занятие в среду"),
                    (VK_RIGHT, 0, 1, "Физика"),
                    (VK_LEFT, 0, 3, "Занятие в среду"),
                    (VK_DOWN, 1, 1, "Практикум"),
                    (VK_DOWN, 0, 1, "Физика"),
                    (VK_UP, 1, 1, "Практикум"),
                    (VK_LEFT, 6, 7, "Семинар"),
                ] {
                    assert!(grid.navigate(key as usize));
                    assert_eq!(grid.selected_slot().unwrap().lessons[0].name, expected);
                    let rect = grid.cell_rect(row, column).unwrap();
                    let mut client = RECT::default();
                    GetClientRect(grid.window, &mut client);
                    // At the scroll limit Win32 can clip the outer border pixels.
                    // The entire inset focus frame, not the native outer row edge,
                    // must be visible.
                    let inset = (scale.px(5) / 2).max(1);
                    assert!(
                        rect.left + inset >= 0 && rect.right - 1 - inset <= client.right,
                        "{dpi} DPI: {expected} [{},{}] outside horizontal viewport [0,{}]; column {:?}, scroll {:?}",
                        rect.left,
                        rect.right,
                        client.right,
                        grid.column_rect(column)
                            .map(|header| (header.left, header.right)),
                        grid.scroll_position(),
                    );
                    assert!(
                        rect.top + inset >= 0 && rect.bottom - 1 - inset <= client.bottom,
                        "{dpi} DPI: {expected} [{},{}] outside vertical viewport [0,{}]; scroll {:?}",
                        rect.top,
                        rect.bottom,
                        client.bottom,
                        grid.scroll_position(),
                    );
                }

                let mut empty = week.clone();
                for day in &mut empty.days {
                    day.lessons.clear();
                }
                grid.render(Some(&empty), &profile);
                assert!(grid.navigate(VK_UP as usize));
                assert!(grid.selected_slot().is_none());
                empty.days[6].lessons.clone_from(&week.days[6].lessons);
                grid.render(Some(&empty), &profile);
                for key in [VK_UP, VK_LEFT, VK_DOWN, VK_RIGHT] {
                    assert!(grid.navigate(key as usize));
                    assert_eq!(grid.selected_slot().unwrap().lessons[0].name, "Семинар");
                }
            }
            DestroyWindow(parent);
        }
    }

    #[test]
    fn refresh_preserves_selected_lesson_and_both_scroll_axes() {
        unsafe {
            let (parent, grid) = native_grid();
            let with_scroll = |grid: &Grid| {
                let mut info = SCROLLINFO {
                    cbSize: std::mem::size_of::<SCROLLINFO>() as u32,
                    fMask: SIF_POS,
                    ..SCROLLINFO::default()
                };
                GetScrollInfo(grid.window, SB_HORZ, &mut info);
                (SendMessageW(grid.window, LVM_GETTOPINDEX, 0, 0), info.nPos)
            };
            let scale = Scale(96);
            grid.font(&scale, 16);
            grid.layout(&scale, 0, 0, 350, 190);
            let mut week = test_week();
            let profile = ScheduleProfile::default();
            grid.render(Some(&week), &profile);
            grid.select_row(0);
            assert_eq!(grid.selected_slot().unwrap().lessons.len(), 2);
            SendMessageW(grid.window, LVM_SCROLL, 220, 4 * 72);
            let old = with_scroll(&grid);
            assert!(old.0 > 1 && old.1 > 0, "test could not scroll: {old:?}");
            week.fetched_at_ms += 1;
            week.days[0].lessons.swap(0, 1);
            week.days[0].lessons[0].room = "Updated room".into();
            grid.render(Some(&week), &profile);
            let refreshed = grid.selected_slot().unwrap();
            assert_eq!(refreshed.lessons[0].name, "Оптика");
            assert_eq!(refreshed.lessons[0].room, "Updated room");
            assert_eq!(refreshed.lessons[1].name, "Физика");
            assert_eq!(with_scroll(&grid), old);
            week.target.id += 1;
            grid.render(Some(&week), &profile);
            assert!(grid.selected_slot().is_none());
            assert_eq!(with_scroll(&grid), (0, 0));
            DestroyWindow(parent);
        }
    }

    unsafe fn native_grid() -> (HWND, Grid) {
        unsafe {
            let common = INITCOMMONCONTROLSEX {
                dwSize: size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_LISTVIEW_CLASSES,
            };
            assert_ne!(InitCommonControlsEx(&common), 0);
            let parent = CreateWindowExW(
                0,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1440,
                1000,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                null(),
            );
            assert!(!parent.is_null());
            let grid = Grid::create(parent, 208);
            assert!(!grid.window.is_null());
            (parent, grid)
        }
    }

    #[test]
    fn long_cells_paint_inside_their_column_and_high_contrast_uses_system_colors() {
        unsafe {
            let (parent, grid) = native_grid();
            let mut week = test_week();
            week.days[0].lessons[0].name = "Теоретические основы электротехники ".repeat(20);
            week.days[0].lessons[0].room = "Длинное название аудитории ".repeat(10);
            grid.render(Some(&week), &ScheduleProfile::default());
            let screen = GetDC(parent);
            assert!(!screen.is_null());
            let dc = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, 800, 360);
            assert!(!dc.is_null() && !bitmap.is_null());
            let old_bitmap = SelectObject(dc, bitmap);
            for dpi in [96, 192] {
                let scale = Scale(dpi);
                let font = super::super::message_font(&scale);
                assert!(!font.is_null());
                let old_font = SelectObject(dc, font);
                grid.font(&scale, scale.px(16));
                grid.layout(&scale, 0, 0, scale.px(400), scale.px(160));
                let cell = grid.cell_rect(0, 1).unwrap();
                let draw = NMLVCUSTOMDRAW {
                    nmcd: NMCUSTOMDRAW {
                        dwDrawStage: CDDS_ITEMPREPAINT | CDDS_SUBITEM,
                        hdc: dc,
                        dwItemSpec: 0,
                        ..NMCUSTOMDRAW::default()
                    },
                    iSubItem: 1,
                    ..NMLVCUSTOMDRAW::default()
                };
                let x = cell.left;
                let y = cell.top + 1;
                let outside = cell.right + 1;
                let sentinel = rgb(255, 0, 255);
                SetPixel(dc, outside, y, sentinel);
                grid.high_contrast.set(false);
                assert_eq!(grid.draw(&draw), CDRF_SKIPDEFAULT as LRESULT);
                assert_eq!(GetPixel(dc, x, y), rgb(56, 117, 184));
                grid.high_contrast.set(true);
                assert_eq!(grid.draw(&draw), CDRF_SKIPDEFAULT as LRESULT);
                assert_eq!(GetPixel(dc, x, y), GetSysColor(COLOR_WINDOW));
                assert_eq!(GetPixel(dc, outside, y), sentinel);
                SelectObject(dc, old_font);
                DeleteObject(font);
            }
            SelectObject(dc, old_bitmap);
            DeleteObject(bitmap);
            DeleteDC(dc);
            ReleaseDC(parent, screen);
            DestroyWindow(parent);
        }
    }

    #[test]
    fn only_the_focused_populated_cell_gets_a_border_at_both_dpis() {
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;
        unsafe {
            let (parent, grid) = native_grid();
            let other = control(parent, w!("EDIT"), w!(""), WS_TABSTOP, 209);
            let screen = GetDC(parent);
            let dc = CreateCompatibleDC(screen);
            let bitmap = CreateCompatibleBitmap(screen, 800, 600);
            assert!(!dc.is_null() && !bitmap.is_null());
            let old_bitmap = SelectObject(dc, bitmap);
            grid.render(Some(&test_week()), &ScheduleProfile::default());
            for dpi in [96, 192] {
                let scale = Scale(dpi);
                grid.font(&scale, scale.px(16));
                grid.layout(&scale, 0, 0, scale.px(400), scale.px(280));
                let paint = |row, col| {
                    let rect = grid.cell_rect(row, col).unwrap();
                    let custom = NMLVCUSTOMDRAW {
                        nmcd: NMCUSTOMDRAW {
                            hdr: NMHDR {
                                hwndFrom: grid.window,
                                code: NM_CUSTOMDRAW,
                                ..NMHDR::default()
                            },
                            dwDrawStage: CDDS_ITEMPREPAINT | CDDS_SUBITEM,
                            hdc: dc,
                            dwItemSpec: row,
                            uItemState: CDIS_SELECTED, // Deliberately misleading on every row.
                            ..NMCUSTOMDRAW::default()
                        },
                        iSubItem: col,
                        ..NMLVCUSTOMDRAW::default()
                    };
                    let result = grid.notice(&custom as *const _ as LPARAM).unwrap().result;
                    (result, rect)
                };
                SetFocus(grid.window);
                assert!(grid.has_focus(), "native test grid must own focus");
                grid.select_row(0);
                let (_, other_row) = paint(1, 1);
                let (_, empty) = paint(2, 1);
                let background = GetSysColor(COLOR_WINDOW);
                let center = |r: RECT| (r.left + r.right) / 2;
                for (description, rect) in [("unselected lesson", other_row), ("empty cell", empty)]
                {
                    assert_eq!(
                        GetPixel(dc, center(rect), rect.bottom - scale.px(7)),
                        background,
                        "{dpi} DPI: false selection fill on {description}"
                    );
                }
                let (_, selected) = paint(0, 1);
                assert_eq!(
                    GetPixel(dc, center(selected), selected.bottom - scale.px(7)),
                    background,
                    "{dpi} DPI: even the selected lesson has no solid fill"
                );
                let has_border = |r: RECT| {
                    (r.top..r.top + scale.px(7))
                        .any(|y| GetPixel(dc, center(r), y) == GetSysColor(COLOR_HIGHLIGHT))
                };
                assert!(
                    has_border(selected),
                    "{dpi} DPI: selection border is missing"
                );
                assert!(!has_border(other_row) && !has_border(empty));
                let (gutter_result, _) = paint(0, 0);
                assert_eq!(
                    gutter_result, CDRF_SKIPDEFAULT as LRESULT,
                    "the native gutter must not turn blue"
                );

                SetFocus(other);
                assert!(!grid.has_focus());
                paint(0, 1);
                assert!(
                    !has_border(selected),
                    "{dpi} DPI: border stayed after focus left"
                );
                SetFocus(grid.window);
                paint(0, 1);
                assert!(
                    has_border(selected),
                    "{dpi} DPI: the selection was lost on refocus"
                );

                grid.select_row(2);
                paint(2, 1);
                assert!(
                    !has_border(empty),
                    "{dpi} DPI: a selected empty cell got a border"
                );
            }
            SelectObject(dc, old_bitmap);
            DeleteObject(bitmap);
            DeleteDC(dc);
            ReleaseDC(parent, screen);
            DestroyWindow(parent);
        }
    }

    #[test]
    fn copy_places_the_full_lesson_on_the_clipboard_and_ignores_empty_cells_at_both_dpis() {
        use windows_sys::Win32::System::DataExchange::GetClipboardData;
        use windows_sys::Win32::System::Memory::GlobalSize;
        use windows_sys::Win32::UI::Input::KeyboardAndMouse::SetFocus;

        // The real clipboard is shared with the desktop. Use the isolated runner,
        // or require an explicit local opt-in rather than replacing developer data.
        if std::env::var_os("GITHUB_ACTIONS").is_none()
            && std::env::var_os("MPEI_TEST_CLIPBOARD").is_none()
        {
            return;
        }
        unsafe {
            let (parent, grid) = native_grid();
            let other = control(parent, w!("EDIT"), w!(""), WS_TABSTOP, 209);
            let mut week = test_week();
            let lesson = &mut week.days[0].lessons[0];
            lesson.name = "Теоретические основы электротехники".into();
            lesson.lecturer = "Иванов Иван Иванович".into();
            lesson.groups = vec!["Гр-1".into(), "Гр-2".into()];
            let mut profile = ScheduleProfile::default();
            profile.set_subject_alias(&lesson.name, "ТОЭ");
            grid.render(Some(&week), &profile);
            let clipboard = || {
                assert_ne!(OpenClipboard(parent), 0);
                let handle = GetClipboardData(CF_UNICODETEXT as u32);
                assert!(!handle.is_null());
                let data = GlobalLock(handle).cast::<u16>();
                assert!(!data.is_null());
                let text = std::slice::from_raw_parts(data, GlobalSize(handle) / 2);
                let end = text.iter().position(|&n| n == 0).unwrap();
                let text = String::from_utf16(text.get(..end).unwrap()).unwrap();
                GlobalUnlock(handle);
                CloseClipboard();
                text
            };
            for dpi in [96, 192] {
                let scale = Scale(dpi);
                grid.font(&scale, scale.px(16));
                grid.layout(&scale, 0, 0, scale.px(400), scale.px(280));
                SetFocus(grid.window);
                grid.select_row(0);
                assert!(grid.copy_focused_lesson());
                let copied = clipboard();
                assert_eq!(
                    copied,
                    "Теоретические основы электротехники\r\n\r\n2026-11-30\r\nВремя: 09:20–21:55 (МСК)\r\nТип: Лекция\r\nПреподаватель: Иванов Иван Иванович\r\nАудитория: А-100\r\nГруппы: Гр-1, Гр-2\r\n\r\n──────────\r\n\r\nОптика\r\n\r\n2026-11-30\r\nВремя: 09:20–21:55 (МСК)\r\nТип: Лекция\r\nАудитория: А-100",
                    "{dpi} DPI: wrong lesson or truncated copy",
                );
                grid.select_row(2);
                assert!(grid.copy_focused_lesson()); // Empty cell: consume Ctrl+C, do not overwrite.
                assert_eq!(clipboard(), copied);

                grid.select_row(1);
                let mut click = NMITEMACTIVATE {
                    hdr: NMHDR {
                        hwndFrom: grid.window,
                        code: NM_CLICK,
                        ..NMHDR::default()
                    },
                    iItem: 1,
                    iSubItem: 0,
                    ..NMITEMACTIVATE::default()
                };
                grid.notice(&click as *const _ as LPARAM);
                assert!(grid.copy_focused_lesson()); // Gutter: never copy its row's lesson.
                assert_eq!(clipboard(), copied);
                click.iSubItem = 1;
                grid.notice(&click as *const _ as LPARAM);
                assert!(grid.copy_focused_lesson());
                let single = clipboard();
                assert!(single.starts_with("Практикум\r\n"));
                assert!(!single.contains("──────────"));

                SetFocus(other);
                assert!(!grid.copy_focused_lesson());
                assert_eq!(clipboard(), single);
            }
            DestroyWindow(parent);
        }
    }

    #[test]
    fn a_native_grid_row_can_paint_four_lines_at_both_dpis() {
        unsafe {
            let (parent, grid) = native_grid();
            grid.render(Some(&test_week()), &ScheduleProfile::default());
            for dpi in [96, 192, 96] {
                let scale = Scale(dpi);
                let line = scale.px(16);
                grid.font(&scale, line);
                grid.layout(&scale, 0, 0, scale.px(620), scale.px(240));
                let rect = grid.cell_rect(0, 1).unwrap();
                assert!(
                    rect.bottom - rect.top >= line * 4,
                    "{dpi} DPI: row was {} px",
                    rect.bottom - rect.top
                );
            }
            DestroyWindow(parent);
        }
    }
}
