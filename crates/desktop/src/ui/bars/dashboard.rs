//! Native report tables and local what-if editor, independent of BARS transport.
use crate::ui::{Scale, control, wide};
use mpei_core::bars::{
    AcademicSnapshot, ActivityKind, Discipline, GradeChange,
    forecast::{
        AutoPlan, Forecast, ForecastError, ScenarioKey, activity_mark, assess_scenario,
        build_auto_plan, calculate_forecast, format_weighted_sum, parse_weight, scenario_key,
        should_show_forecast,
    },
    reports::{Report, ReportRow, ReportWeek, Section, overview},
};
use std::cell::{Cell, RefCell};
use std::sync::mpsc::{self, Receiver, Sender};
use tokio::runtime::Handle;
use windows_sys::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows_sys::Win32::Graphics::Gdi::{HFONT, InvalidateRect};
use windows_sys::Win32::UI::Controls::*;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

pub(super) const COMPLETE: usize = 370;
const TABS: usize = 360;
const TABLE: usize = 361;
const DETAILS: usize = 362;
const BACK: usize = 363;
const MARK: usize = 365;
const FORECAST: usize = 366;
const AUTO_PLAN: usize = 367;
const RESET: usize = 368;
const PLAN_STATUS: usize = 369;
const WEEK: usize = 371;
const CAPTION: usize = 372;
const TITLE: usize = 373;
const VARIANT: usize = 374;

#[derive(Clone, PartialEq, Eq)]
struct DisciplineKey {
    name: String,
    assessment: String,
    instructor: String,
}

impl DisciplineKey {
    fn matches(&self, discipline: &Discipline) -> bool {
        self.name == discipline.name
            && self.assessment == discipline.assessment
            && self.instructor == discipline.instructor
    }
}

impl From<&Discipline> for DisciplineKey {
    fn from(value: &Discipline) -> Self {
        Self {
            name: value.name.clone(),
            assessment: value.assessment.clone(),
            instructor: value.instructor.clone(),
        }
    }
}

#[derive(Default)]
struct Selection {
    row: Option<String>,
    top: Option<String>,
    sort: Option<(usize, bool)>,
    week: Option<u16>,
}

#[derive(Default)]
struct Table {
    columns: Vec<String>,
    rows: Vec<ReportRow>,
    weeks: Vec<ReportWeek>,
    activity_indices: Vec<usize>,
}

struct SavedScenario {
    discipline: DisciplineKey,
    input: ScenarioKey,
    marks: Vec<u8>,
}

struct Prediction {
    input: ScenarioKey,
    forecast: Forecast,
    choice: usize,
}

struct Editor {
    plan: AutoPlan,
    input: ScenarioKey,
    marks: Vec<u8>,
}

enum Calculation {
    Forecast(Result<Forecast, ForecastError>),
    AutoPlan(Result<AutoPlan, ForecastError>),
}

struct ResultMessage(u64, Calculation);

pub(super) struct Dashboard {
    tabs: HWND,
    table: HWND,
    details: HWND,
    back: HWND,
    mark: HWND,
    forecast: HWND,
    auto_plan: HWND,
    reset: HWND,
    plan_status: HWND,
    week: HWND,
    caption: HWND,
    title: HWND,
    variant: HWND,
    parent: HWND,
    runtime: Handle,
    sender: Sender<ResultMessage>,
    receiver: Receiver<ResultMessage>,
    writing: Cell<bool>,
    shown: Cell<bool>,
    bounds: Cell<(i32, i32, i32, i32, i32)>,
    snapshot: RefCell<Option<AcademicSnapshot>>,
    changes: RefCell<Vec<GradeChange>>,
    section: Cell<usize>,
    selection: RefCell<[Selection; 4]>,
    discipline: RefCell<Option<DisciplineKey>>,
    detail_selection: RefCell<Selection>,
    table_state: RefCell<Table>,
    scenarios: RefCell<Vec<SavedScenario>>,
    editor: RefCell<Option<Editor>>,
    prediction: RefCell<Option<Prediction>>,
    revision: Cell<u64>,
    calculating: Cell<bool>,
}

impl Dashboard {
    pub(super) unsafe fn create(parent: HWND, font: HFONT, runtime: Handle) -> Self {
        unsafe {
            let label = |id, name| control(parent, w!("STATIC"), name, 0, id);
            let button = |id, name| control(parent, w!("BUTTON"), name, WS_TABSTOP, id);
            let combo = |id| {
                control(
                    parent,
                    w!("COMBOBOX"),
                    w!(""),
                    WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
                    id,
                )
            };
            let tabs = control(
                parent,
                w!("SysTabControl32"),
                w!("Разделы БАРС"),
                WS_TABSTOP | TCS_FIXEDWIDTH,
                TABS,
            );
            for (index, section) in Section::ALL.iter().enumerate() {
                let mut title = wide(section.title());
                let item = TCITEMW {
                    mask: TCIF_TEXT,
                    pszText: title.as_mut_ptr(),
                    ..std::mem::zeroed()
                };
                SendMessageW(tabs, TCM_INSERTITEMW, index, &item as *const _ as LPARAM);
            }
            let table = control(
                parent,
                w!("SysListView32"),
                w!("Данные БАРС"),
                WS_TABSTOP | WS_BORDER | LVS_REPORT | LVS_SINGLESEL | LVS_SHOWSELALWAYS,
                TABLE,
            );
            let style = LVS_EX_FULLROWSELECT | LVS_EX_GRIDLINES | LVS_EX_DOUBLEBUFFER;
            SendMessageW(
                table,
                LVM_SETEXTENDEDLISTVIEWSTYLE,
                style as usize,
                style as LPARAM,
            );

            let (sender, receiver) = mpsc::channel();
            let result = Self {
                parent,
                runtime,
                sender,
                receiver,
                tabs,
                table,
                details: button(DETAILS, w!("&Подробнее")),
                back: button(BACK, w!("&К списку")),
                week: combo(WEEK),
                mark: combo(MARK),
                forecast: button(FORECAST, w!("Прогноз 4,2")),
                auto_plan: button(AUTO_PLAN, w!("Автоплан")),
                reset: button(RESET, w!("Рекомендуемые")),
                plan_status: label(PLAN_STATUS, w!("")),
                caption: label(CAPTION, w!("")),
                title: label(TITLE, w!("")),
                variant: combo(VARIANT),
                writing: Cell::new(false),
                shown: Cell::new(false),
                bounds: Cell::new((96, 0, 0, 0, 0)),
                snapshot: RefCell::new(None),
                changes: RefCell::new(Vec::new()),
                section: Cell::new(0),
                selection: RefCell::new(std::array::from_fn(|_| Selection::default())),
                discipline: RefCell::new(None),
                detail_selection: RefCell::new(Selection::default()),
                table_state: RefCell::new(Table::default()),
                scenarios: RefCell::new(Vec::new()),
                editor: RefCell::new(None),
                prediction: RefCell::new(None),
                revision: Cell::new(0),
                calculating: Cell::new(false),
            };
            result.populate_combo(result.mark, ["3", "4", "5"], None);
            result.font(font);
            result.sync();
            result
        }
    }

    fn controls(&self) -> [HWND; 13] {
        [
            self.tabs,
            self.table,
            self.details,
            self.back,
            self.mark,
            self.forecast,
            self.auto_plan,
            self.reset,
            self.plan_status,
            self.week,
            self.caption,
            self.title,
            self.variant,
        ]
    }

    pub(super) fn font(&self, font: HFONT) {
        if !font.is_null() {
            for hwnd in self.controls() {
                unsafe { SendMessageW(hwnd, WM_SETFONT, font as WPARAM, 1) };
            }
        }
    }

    pub(super) fn show(&self, visible: bool) {
        self.shown.set(visible);
        self.sync();
    }

    pub(super) fn layout(&self, scale: &Scale, x: i32, y: i32, width: i32, height: i32) {
        self.bounds.set((scale.0, x, y, width, height));
        self.position();
    }

    fn position(&self) {
        let (dpi, x, y, width, height) = self.bounds.get();
        let scale = Scale(dpi);
        let px = |n| scale.px(n);
        let place = |hwnd, left, top, w: i32, h: i32| unsafe {
            MoveWindow(hwnd, x + left, y + top, w.max(0), h.max(0), 1);
        };
        let row = px(29);
        let mut bottom = 0;
        if self.discipline.borrow().is_none() {
            place(self.tabs, 0, 0, width, px(32));
            let tab_width = (width / 4 - px(2)).max(px(80));
            unsafe {
                SendMessageW(
                    self.tabs,
                    TCM_SETITEMSIZE,
                    0,
                    (tab_width as LPARAM & 0xFFFF) | ((px(26) as LPARAM) << 16),
                );
            }
            place(self.details, 0, px(35), px(110), row);
            let has_weeks = !self.table_state.borrow().weeks.is_empty();
            if has_weeks {
                place(self.week, px(116), px(35), px(130), px(180));
            }
            let left = px(if has_weeks { 253 } else { 118 });
            place(self.caption, left, px(35), width - left, px(34));
            bottom = px(70);
        } else {
            place(self.back, 0, 0, px(100), row);
            place(self.title, px(106), 0, width - px(106), px(37));
            bottom += px(39);
            if self.can_plan() {
                place(self.forecast, 0, bottom, px(104), row);
                place(self.auto_plan, px(110), bottom, px(86), row);
                if self.editor.borrow().is_some() {
                    place(self.reset, px(202), bottom, px(130), row);
                    place(self.mark, px(338), bottom, px(58), px(110));
                }
                place(self.variant, px(402), bottom, px(129), px(147));
                bottom += px(32);
                place(self.plan_status, 0, bottom, width, px(36));
                bottom += px(37);
            }
        }
        place(self.table, 0, bottom, width, height - bottom);
        self.resize_columns(width, &scale);
    }

    fn resize_columns(&self, width: i32, scale: &Scale) {
        let table = self.table_state.borrow();
        let count = i32::try_from(table.columns.len()).unwrap_or_default();
        if count == 0 {
            return;
        }
        let usable = (width - scale.px(22)).max(0);
        let first = if count == 1 {
            usable
        } else {
            (usable / 3).max(scale.px(150))
        };
        let rest = (usable - first) / (count - 1).max(1);
        for col in 0..count {
            let name = &table.columns[col as usize];
            let heading = (name.chars().count().min(32) as i32 * 7 + 24).max(73);
            let minimum = scale.px(heading);
            unsafe {
                SendMessageW(
                    self.table,
                    LVM_SETCOLUMNWIDTH,
                    col as usize,
                    if col == 0 { first } else { rest.max(minimum) } as LPARAM,
                );
            }
        }
    }

    fn sync(&self) {
        let shown = self.shown.get() && self.snapshot.borrow().is_some();
        let detail = self.discipline.borrow().is_some();
        let can_plan = detail && self.can_plan();
        let editor = can_plan && self.editor.borrow().is_some();
        for (hwnd, visible) in [
            (self.tabs, !detail),
            (self.details, !detail),
            (self.caption, !detail),
            (
                self.week,
                !detail && !self.table_state.borrow().weeks.is_empty(),
            ),
            (self.back, detail),
            (self.title, detail),
            (self.table, true),
            (self.forecast, can_plan),
            (self.auto_plan, can_plan),
            (self.plan_status, can_plan),
            (self.mark, editor),
            (self.reset, editor),
            (
                self.variant,
                can_plan
                    && self
                        .prediction
                        .borrow()
                        .as_ref()
                        .is_some_and(|p| !p.forecast.combinations.is_empty()),
            ),
        ] {
            unsafe {
                ShowWindow(hwnd, if shown && visible { SW_SHOWNA } else { SW_HIDE });
            }
        }
        let state = self.table_state.borrow();
        let row = self.selected_index().and_then(|i| state.rows.get(i));
        let mark = self
            .selected_index()
            .and_then(|i| state.activity_indices.get(i))
            .copied();
        let editor = self.editor.borrow();
        let candidate = editor.as_ref().and_then(|e| {
            e.plan
                .upcoming()
                .position(|slot| Some(slot.activity_index) == mark)
                .and_then(|i| e.marks.get(i))
                .map(|grade| usize::from(*grade - 3))
        });
        unsafe {
            EnableWindow(
                self.details,
                i32::from(!detail && row.is_some_and(|r| r.discipline.is_some())),
            );
            for hwnd in [self.forecast, self.auto_plan] {
                EnableWindow(hwnd, i32::from(!self.calculating.get()));
            }
            EnableWindow(self.mark, i32::from(candidate.is_some()));
            EnableWindow(
                self.reset,
                i32::from(editor.as_ref().is_some_and(|e| !e.marks.is_empty())),
            );
            SendMessageW(self.mark, CB_SETCURSEL, candidate.unwrap_or(usize::MAX), 0);
        }
    }

    fn set_text(&self, hwnd: HWND, value: &str) {
        unsafe {
            SetWindowTextW(hwnd, wide(value).as_ptr());
        }
    }

    fn can_plan(&self) -> bool {
        self.with_discipline(|d| should_show_forecast(&d.assessment))
            .unwrap_or(false)
    }

    fn with_discipline<T>(&self, action: impl FnOnce(&Discipline) -> T) -> Option<T> {
        let selected = self.discipline.borrow();
        let snapshot = self.snapshot.borrow();
        let discipline = snapshot.as_ref()?.disciplines.iter().find(|d| {
            selected.as_ref().is_some_and(|key| {
                key.name == d.name
                    && key.assessment == d.assessment
                    && key.instructor == d.instructor
            })
        })?;
        Some(action(discipline))
    }

    fn selected_index(&self) -> Option<usize> {
        let index = unsafe {
            SendMessageW(
                self.table,
                LVM_GETNEXTITEM,
                usize::MAX,
                LVNI_SELECTED as LPARAM,
            )
        };
        usize::try_from(index).ok()
    }

    fn selection<T>(&self, f: impl FnOnce(&mut Selection) -> T) -> T {
        if self.discipline.borrow().is_some() {
            f(&mut self.detail_selection.borrow_mut())
        } else {
            f(&mut self.selection.borrow_mut()[self.section.get()])
        }
    }

    fn remember_selection(&self) {
        let state = self.table_state.borrow();
        let row = self
            .selected_index()
            .and_then(|index| state.rows.get(index));
        let top = unsafe { SendMessageW(self.table, LVM_GETTOPINDEX, 0, 0) };
        let top = usize::try_from(top).ok().and_then(|i| state.rows.get(i));
        self.selection(|selection| {
            selection.row = row.map(|row| row.key.clone());
            selection.top = top.map(|row| row.key.clone());
        });
    }

    pub(super) fn update(&self, snapshot: &AcademicSnapshot, changes: &[GradeChange]) {
        let same_scope = self
            .snapshot
            .borrow()
            .as_ref()
            .is_some_and(|old| old.same_student(snapshot) && old.same_semester(snapshot));
        if same_scope {
            let identical = self
                .snapshot
                .borrow()
                .as_ref()
                .is_some_and(|old| old.fetched_at_ms == snapshot.fetched_at_ms)
                && self.changes.borrow().as_slice() == changes;
            if identical {
                return;
            }
            self.remember_selection();
        } else {
            self.reset_state();
        }
        self.scenarios.borrow_mut().retain(|saved| {
            snapshot
                .disciplines
                .iter()
                .any(|d| saved.discipline.matches(d) && saved.input == scenario_key(d))
        });
        self.snapshot.replace(Some(snapshot.clone()));
        self.changes.replace(changes.to_vec());
        if self.discipline.borrow().is_some() {
            if let Some(key) = self.with_discipline(scenario_key) {
                if self
                    .editor
                    .borrow()
                    .as_ref()
                    .is_some_and(|editor| editor.input != key)
                    || self
                        .prediction
                        .borrow()
                        .as_ref()
                        .is_some_and(|prediction| prediction.input != key)
                    || self.calculating.get()
                {
                    self.stop_calculation();
                    self.editor.borrow_mut().take();
                    self.prediction.borrow_mut().take();
                    self.set_text(
                        self.plan_status,
                        "Данные БАРС обновились. Рассчитайте план заново.",
                    );
                }
            } else {
                self.hide_detail(false);
                return;
            }
        }
        self.render();
    }

    pub(super) fn clear(&self) {
        if self.snapshot.borrow().is_none() {
            return;
        }
        self.reset_state();
        self.snapshot.borrow_mut().take();
        self.changes.borrow_mut().clear();
        self.empty_table();
        self.set_text(self.caption, "");
        self.set_text(self.title, "");
        self.set_text(self.plan_status, "");
        self.sync();
    }

    fn reset_state(&self) {
        self.discipline.borrow_mut().take();
        self.scenarios.borrow_mut().clear();
        self.editor.borrow_mut().take();
        self.prediction.borrow_mut().take();
        self.selection
            .replace(std::array::from_fn(|_| Selection::default()));
        self.detail_selection.replace(Selection::default());
        self.section.set(0);
        self.stop_calculation();
        unsafe {
            SendMessageW(self.tabs, TCM_SETCURSEL, 0, 0);
        }
    }

    fn empty_table(&self) {
        self.writing.set(true);
        self.remove_items();
        self.table_state.replace(Table::default());
        self.writing.set(false);
    }

    fn remove_items(&self) {
        unsafe {
            SendMessageW(self.table, LVM_DELETEALLITEMS, 0, 0);
            let count = self.table_state.borrow().columns.len();
            for index in (0..count).rev() {
                SendMessageW(self.table, LVM_DELETECOLUMN, index, 0);
            }
        }
    }

    fn render(&self) {
        let table = if self.discipline.borrow().is_some() {
            let Some(table) = self.with_discipline(|discipline| self.discipline_table(discipline))
            else {
                return;
            };
            table
        } else {
            let snapshot = self.snapshot.borrow();
            let Some(snapshot) = snapshot.as_ref() else {
                return;
            };
            let section = Section::ALL[self.section.get()];
            let (week, sort) = self.selection(|selection| (selection.week, selection.sort));
            let mut report = overview(snapshot, section, week);
            if let Some((column, descending)) = sort {
                report.sort_by_column(column, descending);
            }
            self.report_table(report, snapshot, sort)
        };

        self.writing.set(true);
        self.remove_items();
        unsafe {
            SendMessageW(self.table, WM_SETREDRAW, 0, 0);
            for (index, title) in table.columns.iter().enumerate() {
                let mut text = wide(title);
                let column = LVCOLUMNW {
                    mask: LVCF_TEXT | LVCF_SUBITEM,
                    pszText: text.as_mut_ptr(),
                    iSubItem: index as i32,
                    ..std::mem::zeroed()
                };
                SendMessageW(
                    self.table,
                    LVM_INSERTCOLUMNW,
                    index,
                    &column as *const _ as LPARAM,
                );
            }
            for (row_index, row) in table.rows.iter().enumerate() {
                for (column, cell) in row.cells.iter().enumerate() {
                    let mut text = wide(cell);
                    let item = LVITEMW {
                        mask: LVIF_TEXT,
                        iItem: row_index as i32,
                        iSubItem: column as i32,
                        pszText: text.as_mut_ptr(),
                        ..std::mem::zeroed()
                    };
                    let msg = if column == 0 {
                        LVM_INSERTITEMW
                    } else {
                        LVM_SETITEMTEXTW
                    };
                    let index = if column == 0 { 0 } else { row_index };
                    SendMessageW(self.table, msg, index, &item as *const _ as LPARAM);
                }
            }
        }
        self.table_state.replace(table);
        self.position();
        self.update_sort_heading();
        self.restore_selection();
        unsafe {
            SendMessageW(self.table, WM_SETREDRAW, 1, 0);
            InvalidateRect(self.table, std::ptr::null(), 1);
        }
        self.writing.set(false);
        self.sync();
    }

    fn update_sort_heading(&self) {
        let Some((column, descending)) = self.selection(|selection| selection.sort) else {
            return;
        };
        let direction = if descending { HDF_SORTDOWN } else { HDF_SORTUP };
        unsafe {
            let header = SendMessageW(self.table, LVM_GETHEADER, 0, 0) as HWND;
            let mut item = HDITEMW {
                mask: HDI_FORMAT,
                ..std::mem::zeroed()
            };
            if SendMessageW(header, HDM_GETITEMW, column, &mut item as *mut _ as LPARAM) != 0 {
                item.fmt |= direction;
                SendMessageW(header, HDM_SETITEMW, column, &item as *const _ as LPARAM);
            }
        }
    }

    fn restore_selection(&self) {
        let state = self.table_state.borrow();
        let find = |key: &str| state.rows.iter().position(|row| row.key == key);
        let (row, top) = self.selection(|selection| {
            (
                selection.row.as_deref().and_then(find),
                selection.top.as_deref().and_then(find),
            )
        });
        if let Some(row) = row {
            self.select_row(row);
        }
        if let Some(top) = top {
            unsafe {
                SendMessageW(self.table, LVM_ENSUREVISIBLE, top, 0);
                if state.rows.len() > top + 1 {
                    let mut rect = windows_sys::Win32::Foundation::RECT {
                        left: LVIR_BOUNDS as i32,
                        ..std::mem::zeroed()
                    };
                    if SendMessageW(
                        self.table,
                        LVM_GETITEMRECT,
                        top,
                        &mut rect as *mut _ as LPARAM,
                    ) != 0
                    {
                        let top_now = SendMessageW(self.table, LVM_GETTOPINDEX, 0, 0) as i32;
                        let dy = (top as i32 - top_now).saturating_mul(rect.bottom - rect.top);
                        SendMessageW(self.table, LVM_SCROLL, 0, dy as LPARAM);
                    }
                }
            }
        }
    }

    fn select_row(&self, row: usize) {
        let item = LVITEMW {
            stateMask: LVIS_SELECTED | LVIS_FOCUSED,
            state: LVIS_SELECTED | LVIS_FOCUSED,
            ..unsafe { std::mem::zeroed() }
        };
        unsafe {
            SendMessageW(
                self.table,
                LVM_SETITEMSTATE,
                row,
                &item as *const _ as LPARAM,
            );
            SendMessageW(self.table, LVM_ENSUREVISIBLE, row, 0);
        }
    }

    fn populate_combo<I, S>(&self, hwnd: HWND, entries: I, selection: Option<usize>)
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        unsafe {
            SendMessageW(hwnd, CB_RESETCONTENT, 0, 0);
            for value in entries {
                SendMessageW(
                    hwnd,
                    CB_ADDSTRING,
                    0,
                    wide(value.as_ref()).as_ptr() as LPARAM,
                );
            }
            SendMessageW(hwnd, CB_SETCURSEL, selection.unwrap_or(usize::MAX), 0);
        }
    }

    fn report_table(
        &self,
        report: Report,
        snapshot: &AcademicSnapshot,
        sort: Option<(usize, bool)>,
    ) -> Table {
        let Report {
            mut columns,
            mut rows,
            weeks,
            selected_week,
            notes,
        } = report;
        let changes = self.changes.borrow();
        if matches!(Section::ALL[self.section.get()], Section::Disciplines) {
            columns.push("Изменения".into());
            let mut by_discipline = std::collections::BTreeMap::new();
            for change in changes.iter() {
                *by_discipline
                    .entry(&change.discipline_name)
                    .or_insert(0_u32) += 1;
            }
            let count = |row: &ReportRow| {
                row.discipline
                    .and_then(|i| snapshot.disciplines.get(i))
                    .and_then(|d| by_discipline.get(&d.name))
                    .copied()
                    .unwrap_or(0)
            };
            if let Some((column, descending)) = sort
                && column == columns.len() - 1
            {
                rows.sort_by(|a, b| {
                    let ordering = count(a).cmp(&count(b));
                    if descending {
                        ordering.reverse()
                    } else {
                        ordering
                    }
                });
            }
            for row in &mut rows {
                let count = count(row);
                row.cells.push(if count == 0 {
                    String::new()
                } else {
                    format!("● {count}")
                });
            }
        }
        let official_highlight = selected_week.is_some() && rows.iter().any(|row| row.emphasized);
        if official_highlight {
            for row in &mut rows {
                if row.emphasized
                    && let Some(mark) = row.cells.get_mut(1)
                {
                    mark.push_str(" ★");
                }
            }
        }
        let caption = if rows.is_empty() {
            "Нет записей для этого раздела.".to_owned()
        } else if !notes.is_empty() {
            notes.join(" · ")
        } else if official_highlight {
            "★ Оценка выделена в отчёте БАРС.".into()
        } else if !changes.is_empty() {
            format!("Новые и исправленные оценки: {}", changes.len())
        } else {
            String::new()
        };
        self.set_text(self.caption, &caption);
        let titles = weeks.iter().map(|week| {
            if week.current {
                format!("Неделя {} · сейчас", week.number)
            } else {
                format!("Неделя {}", week.number)
            }
        });
        self.populate_combo(
            self.week,
            titles,
            selected_week.and_then(|week| weeks.iter().position(|w| w.number == week)),
        );
        Table {
            columns,
            rows,
            weeks,
            activity_indices: Vec::new(),
        }
    }

    fn discipline_table(&self, discipline: &Discipline) -> Table {
        let header = [
            discipline.name.as_str(),
            discipline.assessment.as_str(),
            discipline.instructor.as_str(),
        ]
        .into_iter()
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(" · ");
        self.set_text(self.title, &header);
        let changes = self.changes.borrow();
        let editor = self.editor.borrow();
        let mut upcoming = vec![None; discipline.activities.len()];
        if let Some(editor) = editor.as_ref() {
            for (slot, &mark) in editor.plan.upcoming().zip(&editor.marks) {
                if let Some(value) = upcoming.get_mut(slot.activity_index) {
                    *value = Some(mark);
                }
            }
        }
        let prediction = self.prediction.borrow();
        let show_prediction = prediction.as_ref().is_some_and(|p| {
            p.forecast
                .combinations
                .get(p.choice)
                .is_some_and(|c| !c.marks.is_empty())
        });
        let mut predicted = vec![None; discipline.activities.len()];
        if let Some(prediction) = prediction.as_ref()
            && let Some(combo) = prediction.forecast.combinations.get(prediction.choice)
        {
            for (slot, &mark) in prediction.forecast.remaining.iter().zip(&combo.marks) {
                if let Some(value) = predicted.get_mut(slot.activity_index) {
                    *value = Some(mark);
                }
            }
        }
        let mut activities = discipline.activities.iter().enumerate().collect::<Vec<_>>();
        activities.sort_by_key(|(_, a)| a.kind != ActivityKind::Assessment);
        let mut keys = std::collections::BTreeMap::new();
        let mut rows: Vec<(usize, ReportRow)> = activities
            .into_iter()
            .map(|(index, activity)| {
                let identity = format!(
                    "{:?}:{}:{}",
                    activity.kind,
                    activity.name,
                    activity.week.as_deref().unwrap_or("")
                );
                let duplicate = keys
                    .entry(identity.clone())
                    .and_modify(|ordinal| *ordinal += 1)
                    .or_insert(0);
                let name = if activity.name.trim().is_empty() {
                    if activity.kind == ActivityKind::FinalMark {
                        "Итог"
                    } else {
                        "Контрольное мероприятие"
                    }
                } else {
                    activity.name.trim()
                };
                let candidates = || {
                    changes.iter().rev().filter(|change| {
                        change.discipline_name == discipline.name
                            && change.activity_kind == activity.kind
                            && change.activity_name.trim() == name
                            && change.week.as_deref().map(str::trim)
                                == activity.week.as_deref().map(str::trim)
                    })
                };
                let current = activity_mark(activity);
                let revision = candidates()
                    .find(|change| {
                        current.is_some_and(|mark| {
                            change.after.parse::<f32>().ok().map(f64::from) == Some(mark)
                        })
                    })
                    .or_else(|| candidates().next())
                    .map_or_else(String::new, |c| match &c.before {
                        Some(before) => format!("● {before} → {}", c.after),
                        None => format!("● Новая: {}", c.after),
                    });
                let mut cells = vec![
                    activity.name.clone(),
                    activity.weight.clone().unwrap_or_default(),
                    activity.week.clone().unwrap_or_default(),
                    activity.mark_and_date.as_deref().unwrap_or("—").to_owned(),
                    upcoming[index].map_or_else(String::new, |mark| mark.to_string()),
                    revision,
                ];
                if show_prediction {
                    cells.push(predicted[index].map_or_else(String::new, |mark| mark.to_string()));
                }
                (
                    index,
                    ReportRow {
                        key: format!("{identity}:{duplicate}"),
                        cells,
                        discipline: None,
                        emphasized: false,
                    },
                )
            })
            .collect();
        if let Some((col, descending)) = self.selection(|selection| selection.sort) {
            rows.sort_by(|(_, a), (_, b)| {
                let x = a.cells.get(col).map_or("", String::as_str);
                let y = b.cells.get(col).map_or("", String::as_str);
                cell_order(x, y, col, descending)
            });
        }
        let mut columns = [
            "Мероприятие",
            "Вес",
            "Неделя",
            "Оценка БАРС",
            "Ваш план",
            "Изменение",
        ]
        .map(str::to_owned)
        .to_vec();
        if show_prediction {
            columns.push("Прогноз".into());
        }
        let (activity_indices, rows) = rows.into_iter().unzip();
        Table {
            columns,
            rows,
            activity_indices,
            weeks: Vec::new(),
        }
    }

    fn open_detail(&self, row: usize) -> bool {
        let index = self
            .table_state
            .borrow()
            .rows
            .get(row)
            .and_then(|row| row.discipline);
        let key = self
            .snapshot
            .borrow()
            .as_ref()
            .and_then(|s| s.disciplines.get(index?))
            .map(DisciplineKey::from);
        let Some(key) = key else { return false };
        self.remember_selection();
        self.discipline.replace(Some(key));
        self.detail_selection.replace(Selection::default());
        self.set_text(
            self.plan_status,
            "Цель 4,20 по дисциплине. Это не гарантия оценки на экзамене.",
        );
        self.render();
        if !self.table_state.borrow().rows.is_empty() {
            self.select_row(0);
        }
        unsafe {
            SetFocus(self.table);
        }
        true
    }

    fn hide_detail(&self, focus: bool) {
        self.discipline.borrow_mut().take();
        self.editor.borrow_mut().take();
        self.prediction.borrow_mut().take();
        self.stop_calculation();
        self.set_text(self.plan_status, "");
        self.render();
        if focus {
            unsafe {
                SetFocus(self.table);
            }
        }
    }

    pub(super) fn escape(&self) -> bool {
        if self.shown.get() && self.discipline.borrow().is_some() {
            self.hide_detail(true);
            true
        } else {
            false
        }
    }

    pub(super) fn enter(&self) -> bool {
        if self.shown.get()
            && self.discipline.borrow().is_none()
            && unsafe { GetFocus() == self.table }
        {
            self.selected_index()
                .is_some_and(|row| self.open_detail(row))
        } else {
            false
        }
    }

    pub(super) fn notify(&self, header: &NMHDR, lparam: LPARAM) -> bool {
        if self.writing.get() || !self.shown.get() {
            return false;
        }
        if header.hwndFrom == self.tabs && header.code == TCN_SELCHANGE {
            let selected = unsafe { SendMessageW(self.tabs, TCM_GETCURSEL, 0, 0) };
            if let Ok(index) = usize::try_from(selected)
                && index < Section::ALL.len()
                && index != self.section.get()
            {
                self.remember_selection();
                self.section.set(index);
                self.render();
            }
            return true;
        }
        if header.hwndFrom != self.table {
            return false;
        }
        match header.code {
            LVN_ITEMCHANGED => self.sync(),
            LVN_COLUMNCLICK => {
                let event = unsafe { &*(lparam as *const NMLISTVIEW) };
                if let Ok(column) = usize::try_from(event.iSubItem) {
                    self.remember_selection();
                    self.selection(|state| {
                        state.sort = Some((
                            column,
                            matches!(state.sort, Some((c, false)) if c == column),
                        ));
                    });
                    self.render();
                }
            }
            NM_DBLCLK | NM_RETURN if self.discipline.borrow().is_none() => {
                if let Some(row) = self.selected_index() {
                    self.open_detail(row);
                }
            }
            _ => return false,
        }
        true
    }

    pub(super) fn command(&self, id: usize, code: u32) -> bool {
        if id == COMPLETE {
            self.finish_calculations();
            return true;
        }
        if !self.shown.get() {
            return false;
        }
        match (id, code) {
            (DETAILS, 0) => {
                if let Some(row) = self.selected_index() {
                    self.open_detail(row);
                }
            }
            (BACK, 0) => self.hide_detail(true),
            (FORECAST, 0) => self.calculate(false),
            (AUTO_PLAN, 0) => self.calculate(true),
            (RESET, 0) => {
                if let Some(editor) = self.editor.borrow_mut().as_mut() {
                    editor.marks.clone_from(&editor.plan.recommended);
                }
                self.save_scenario();
            }
            (MARK, CBN_SELCHANGE) => self.change_mark(),
            (VARIANT, CBN_SELCHANGE) => {
                let choice = unsafe { SendMessageW(self.variant, CB_GETCURSEL, 0, 0) };
                if let Ok(choice) = usize::try_from(choice) {
                    if let Some(prediction) = self.prediction.borrow_mut().as_mut()
                        && choice < prediction.forecast.combinations.len()
                    {
                        prediction.choice = choice;
                    }
                    self.render_forecast();
                }
            }
            (WEEK, CBN_SELCHANGE) => {
                let choice = unsafe { SendMessageW(self.week, CB_GETCURSEL, 0, 0) };
                let week = usize::try_from(choice)
                    .ok()
                    .and_then(|i| self.table_state.borrow().weeks.get(i).map(|w| w.number));
                self.remember_selection();
                self.selection(|state| state.week = week);
                self.render();
            }
            _ => return false,
        }
        true
    }

    fn stop_calculation(&self) {
        self.revision.set(self.revision.get().wrapping_add(1));
        self.calculating.set(false);
    }

    fn calculate(&self, auto: bool) {
        if self.calculating.get() || !self.can_plan() {
            return;
        }
        let Some(discipline) = self.with_discipline(Clone::clone) else {
            return;
        };
        self.stop_calculation();
        self.calculating.set(true);
        self.set_text(self.plan_status, "Расчёт…");
        self.sync();
        let revision = self.revision.get();
        let parent = self.parent as usize;
        let sender = self.sender.clone();
        self.runtime.spawn_blocking(move || {
            let result = if auto {
                Calculation::AutoPlan(build_auto_plan(&discipline))
            } else {
                Calculation::Forecast(calculate_forecast(&discipline))
            };
            if sender.send(ResultMessage(revision, result)).is_ok() {
                unsafe {
                    PostMessageW(parent as HWND, WM_COMMAND, COMPLETE, 0);
                }
            }
        });
    }

    fn finish_calculations(&self) {
        while let Ok(ResultMessage(revision, result)) = self.receiver.try_recv() {
            if revision != self.revision.get() || self.discipline.borrow().is_none() {
                continue;
            }
            self.calculating.set(false);
            match result {
                Calculation::Forecast(Ok(forecast)) => {
                    let Some(input) = self.with_discipline(scenario_key) else {
                        continue;
                    };
                    self.populate_combo(
                        self.variant,
                        (1..=forecast.combinations.len()).map(|n| format!("Вариант {n}")),
                        Some(0),
                    );
                    self.prediction.replace(Some(Prediction {
                        input,
                        forecast,
                        choice: 0,
                    }));
                    self.render_forecast();
                }
                Calculation::AutoPlan(Ok(plan)) => {
                    let Some(input) = self.with_discipline(scenario_key) else {
                        continue;
                    };
                    let discipline = self.discipline.borrow();
                    let marks = self
                        .scenarios
                        .borrow()
                        .iter()
                        .find(|saved| {
                            Some(&saved.discipline) == discipline.as_ref() && saved.input == input
                        })
                        .map_or_else(|| plan.recommended.clone(), |saved| saved.marks.clone());
                    drop(discipline);
                    self.editor.replace(Some(Editor { plan, input, marks }));
                    self.save_scenario();
                }
                Calculation::Forecast(Err(error)) | Calculation::AutoPlan(Err(error)) => {
                    self.set_text(self.plan_status, &error.to_string());
                }
            }
            self.sync();
        }
    }

    fn render_forecast(&self) {
        {
            let prediction = self.prediction.borrow();
            let Some(prediction) = prediction.as_ref() else {
                return;
            };
            let forecast = &prediction.forecast;
            let result = if let Some(combo) = forecast.combinations.get(prediction.choice) {
                let bounded = if forecast.truncated {
                    " Показаны лучшие варианты."
                } else {
                    ""
                };
                format!(
                    "Прогноз: {}. Цель 4,20 по дисциплине.{}",
                    format_weighted_sum(combo.weighted_sum),
                    bounded
                )
            } else {
                "Прогноз: 4,20 недостижимо даже с пятёрками.".into()
            };
            self.set_text(
                self.plan_status,
                &format!("{result}{}", weight_note(forecast.total_weight)),
            );
        }
        self.remember_selection();
        self.render();
    }

    fn change_mark(&self) {
        let selected = self
            .selected_index()
            .and_then(|row| self.table_state.borrow().activity_indices.get(row).copied());
        let grade = unsafe { SendMessageW(self.mark, CB_GETCURSEL, 0, 0) };
        if !(0..=2).contains(&grade) {
            return;
        }
        let mut editor = self.editor.borrow_mut();
        if let Some(editor) = editor.as_mut()
            && let Some(index) = editor
                .plan
                .upcoming()
                .position(|slot| Some(slot.activity_index) == selected)
            && let Some(mark) = editor.marks.get_mut(index)
        {
            *mark = (grade as u8) + 3;
        } else {
            return;
        }
        drop(editor);
        self.save_scenario();
    }

    fn save_scenario(&self) {
        let editor_guard = self.editor.borrow();
        let Some(editor) = editor_guard.as_ref() else {
            return;
        };
        let Some(discipline) = self.discipline.borrow().clone() else {
            return;
        };
        let Some(result) = assess_scenario(&editor.plan, &editor.marks) else {
            return;
        };
        let status = if !editor.plan.can_reach_target() {
            "4,20 недостижимо даже с пятёрками.".into()
        } else if result.reaches_target {
            "Цель 4,20 достигнута в этом плане; не гарантия экзамена.".into()
        } else {
            format!("До 4,20 не хватает {}.", format_weighted_sum(result.gap))
        };
        self.set_text(
            self.plan_status,
            &format!(
                "План: {}. {status}{}",
                format_weighted_sum(result.sum),
                weight_note(editor.plan.total_weight)
            ),
        );
        let Some(input) = self.with_discipline(scenario_key) else {
            return;
        };
        let saved = SavedScenario {
            discipline,
            input,
            marks: editor.marks.clone(),
        };
        let mut scenarios = self.scenarios.borrow_mut();
        scenarios.retain(|scenario| scenario.discipline != saved.discipline);
        scenarios.push(saved);
        drop(scenarios);
        drop(editor_guard);
        self.remember_selection();
        self.render();
    }
}

fn cell_order(a: &str, b: &str, col: usize, descending: bool) -> std::cmp::Ordering {
    use std::cmp::Ordering;
    let empty = |s: &str| matches!(s.trim(), "" | "—" | "-");
    match (empty(a), empty(b)) {
        (true, true) => return Ordering::Equal,
        (true, false) => return Ordering::Greater,
        (false, true) => return Ordering::Less,
        _ => {}
    }
    let numeric = |text: &str| match col {
        1 => parse_weight(text),
        2..=4 | 6 => text
            .split_whitespace()
            .next()?
            .replace(',', ".")
            .parse::<f64>()
            .ok()
            .filter(|n| n.is_finite()),
        _ => None,
    };
    let order = match (numeric(a), numeric(b)) {
        (Some(a), Some(b)) => a.total_cmp(&b),
        (Some(_), None) => return Ordering::Less,
        (None, Some(_)) => return Ordering::Greater,
        (None, None) => a.to_lowercase().cmp(&b.to_lowercase()),
    };
    if descending { order.reverse() } else { order }
}

fn weight_note(weight: f64) -> String {
    if weight + 0.0001 < 1.0 {
        format!(
            " Сумма весов {}%, без пересчёта.",
            format_weighted_sum(weight * 100.0)
        )
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use mpei_core::bars::{Activity, GradeChangeTracker};
    use windows_sys::Win32::Foundation::RECT;
    use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;

    fn with_dashboard(f: impl FnOnce(Dashboard)) {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .build()
            .unwrap();
        unsafe {
            let init = INITCOMMONCONTROLSEX {
                dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
                dwICC: ICC_TAB_CLASSES | ICC_LISTVIEW_CLASSES | ICC_STANDARD_CLASSES,
            };
            assert_ne!(InitCommonControlsEx(&init), 0);
            let host = CreateWindowExW(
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
            assert!(!host.is_null());
            f(Dashboard::create(
                host,
                std::ptr::null_mut(),
                runtime.handle().clone(),
            ));
            DestroyWindow(host);
        }
    }

    fn fixture() -> AcademicSnapshot {
        let mut fixture =
            crate::bars_private::tests::record("fixture", "synthetic-student-a").snapshot;
        fixture.disciplines[0].name = "Анализ".into();
        fixture.disciplines[0].assessment = "Экзамен".into();
        let activity = |name: &str, weight: &str, actual: Option<&str>| Activity {
            kind: ActivityKind::Assessment,
            name: name.into(),
            weight: Some(weight.into()),
            week: Some("5".into()),
            mark_and_date: actual.map(str::to_owned),
        };
        fixture.disciplines[0].activities = vec![
            activity("Первое", "40%", Some("4 10.11.2026")),
            activity("Второе", "0,60", None),
        ];
        fixture
    }

    fn cell(table: HWND, row: usize, column: i32) -> String {
        let mut text = [0; 128];
        let mut item = LVITEMW {
            iSubItem: column,
            pszText: text.as_mut_ptr(),
            cchTextMax: text.len() as i32,
            ..unsafe { std::mem::zeroed() }
        };
        let copied =
            unsafe { SendMessageW(table, LVM_GETITEMTEXTW, row, &mut item as *mut _ as LPARAM) };
        String::from_utf16_lossy(&text[..copied as usize])
    }

    fn finish_calculation(dashboard: &Dashboard) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(3);
        while dashboard.calculating.get() && std::time::Instant::now() < until {
            dashboard.command(COMPLETE, 0);
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        assert!(!dashboard.calculating.get());
    }

    #[test]
    fn native_details_preserve_official_marks_and_invalidate_closed_scenarios() {
        with_dashboard(|dashboard| {
            let original = fixture();
            dashboard.layout(&Scale(96), 0, 0, 538, 250);
            dashboard.update(&original, &[]);
            dashboard.show(true);
            assert_eq!(cell(dashboard.table, 0, 0), "Анализ");
            dashboard.select_row(0);
            assert!(dashboard.command(DETAILS, 0));
            assert_eq!(cell(dashboard.table, 0, 3), "4 10.11.2026");

            assert!(dashboard.command(AUTO_PLAN, 0));
            finish_calculation(&dashboard);
            dashboard.select_row(1);
            unsafe {
                SendMessageW(dashboard.mark, CB_SETCURSEL, 0, 0);
            }
            assert!(dashboard.command(MARK, CBN_SELCHANGE));
            assert_eq!(cell(dashboard.table, 1, 4), "3");
            assert_eq!(cell(dashboard.table, 0, 3), "4 10.11.2026");
            assert!(dashboard.escape());

            // A verified update with a different mark invalidates the plan
            // even while its discipline is closed. Returning to the original
            // data must not resurrect the once-invalid hypothetical grades.
            let mut changed = original.clone();
            changed.fetched_at_ms += 1;
            changed.disciplines[0].activities[0].mark_and_date = Some("3 10.11.2026".into());
            dashboard.update(&changed, &[]);
            let mut reverted = original;
            reverted.fetched_at_ms += 2;
            dashboard.update(&reverted, &[]);
            assert_eq!(dashboard.selected_index(), Some(0));
            assert!(dashboard.command(DETAILS, 0));
            assert!(dashboard.command(AUTO_PLAN, 0));
            finish_calculation(&dashboard);
            assert_eq!(cell(dashboard.table, 1, 4), "5");

            dashboard.show(false);
            dashboard.show(true);
            assert_eq!(cell(dashboard.table, 1, 4), "5");
            dashboard.clear();
            assert!(cell(dashboard.table, 0, 0).is_empty());
        });
    }

    #[test]
    fn native_details_highlight_confirmed_grades_and_fit_both_dpi_layouts() {
        with_dashboard(|dashboard| unsafe {
            let initial = fixture();
            let mut updated = initial.clone();
            updated.fetched_at_ms += 1;
            updated.disciplines[0].activities[1].mark_and_date = Some("5 10.11.2026".into());
            let mut changes = GradeChangeTracker::default();
            changes.observe(None, &initial);
            changes.observe(Some(&initial), &updated);
            assert_eq!(changes.pending().len(), 1);
            dashboard.update(&updated, changes.pending());
            dashboard.show(true);
            dashboard.select_row(0);
            assert!(dashboard.command(DETAILS, 0));
            assert!(cell(dashboard.table, 1, 5).contains("Новая"));
            for dpi in [96, 192, 96] {
                let scale = Scale(dpi);
                dashboard.layout(&scale, 0, 0, scale.px(538), scale.px(250));
                for hwnd in [
                    dashboard.back,
                    dashboard.title,
                    dashboard.forecast,
                    dashboard.auto_plan,
                    dashboard.plan_status,
                    dashboard.table,
                ] {
                    let mut bounds = RECT::default();
                    assert_ne!(GetWindowRect(hwnd, &mut bounds), 0);
                    assert!(
                        bounds.left >= 0
                            && bounds.top >= 0
                            && bounds.right <= scale.px(538)
                            && bounds.bottom <= scale.px(250)
                            && bounds.right > bounds.left
                            && bounds.bottom > bounds.top
                    );
                }
            }
            dashboard.update(&updated, &[]);
            assert!(cell(dashboard.table, 1, 5).is_empty());
        });
    }
}
