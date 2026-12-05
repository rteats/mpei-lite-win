//! Native schedule controls and their UI-thread presentation state.
use super::timetable::{Grid, LessonSlot};
use super::timetable_dialogs::{LessonAction, lesson_details, pick_lesson, pick_week};
use super::{Scale, control, wide};
use crate::schedule_work::{ScheduleEvent, ScheduleWork};
use mpei_core::schedule::{
    Lesson, ScheduleProfile, ScheduleSource, ScheduleState, SearchRequest, Target, TargetKey,
    TargetType, WeekKey, WeekRequest, WeekStart, related_targets,
};
use std::cell::{Cell, RefCell};
use std::collections::HashSet;
use std::time::Duration;
use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Graphics::Gdi::{
    GetDC, GetTextMetricsW, HFONT, InvalidateRect, ReleaseDC, SelectObject, TEXTMETRICW,
};
use windows_sys::Win32::UI::Controls::{EM_GETLINECOUNT, EM_SETLIMITTEXT, EM_SETSEL};
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{EnableWindow, GetFocus, SetFocus};
use windows_sys::Win32::UI::WindowsAndMessaging::*;
use windows_sys::w;

pub(super) const MOSCOW_CLOCK_TIMER: usize = 2;

const QUERY: usize = 200;
const CATEGORY: usize = 201;
const SEARCH: usize = 202;
const RESULTS: usize = 203;
const OPEN: usize = 204;
const FAVORITE: usize = 205;
const NAME: usize = 206;
const RENAME: usize = 207;
const WEEK_GRID: usize = 208;
const REFRESH: usize = 209;
const PREVIOUS: usize = 210;
const TODAY: usize = 211;
const NEXT: usize = 212;
const ACTIVE: usize = 213;
const WEEK_STATUS: usize = 214;
const SEARCH_STATUS: usize = 215;
const RESULT_DESCRIPTION: usize = 216;
const PICK_DATE: usize = 217;
const SEARCH_PANEL: usize = 218;
const TYPES: [Option<TargetType>; 5] = [
    None,
    Some(TargetType::Group),
    Some(TargetType::Lecturer),
    Some(TargetType::Room),
    Some(TargetType::Person),
];

#[derive(Default)]
struct Model {
    profile: ScheduleProfile,
    state: ScheduleState,
    rows: Vec<Target>,
    ready: bool,
    preferences_available: bool,
    save_failed: bool,
    week: Option<WeekStart>,
    pending: Option<WeekRequest>,
    related: Option<RelatedSchedule>,
}

struct RelatedSchedule {
    name: String,
    kind: TargetType,
    week: WeekStart,
}

#[derive(Clone, Copy)]
struct ResultArea {
    x: i32,
    width: i32,
    top: i32,
    bottom: i32,
    line: i32,
    gap: i32,
}

pub struct SchedulePanel {
    window: HWND,
    work: ScheduleWork,
    model: RefCell<Model>,
    visible: Cell<bool>,
    clock_running: Cell<bool>,
    search_open: Cell<bool>,
    page: Cell<Option<[i32; 5]>>,
    text_height: Cell<i32>,
    result_area: Cell<Option<ResultArea>>,
    alias_target: Cell<Option<TargetKey>>,
    warned_revision: Cell<Option<u64>>,
    query_label: HWND,
    category_label: HWND,
    query: HWND,
    category: HWND,
    search: HWND,
    results_label: HWND,
    results: HWND,
    result_description: HWND,
    open: HWND,
    favorite: HWND,
    alias_label: HWND,
    alias: HWND,
    rename: HWND,
    search_status: HWND,
    active: HWND,
    previous: HWND,
    today: HWND,
    next: HWND,
    refresh: HWND,
    week_status: HWND,
    grid: Grid,
    pick_date: HWND,
    search_panel: HWND,
}

impl SchedulePanel {
    pub unsafe fn create(window: HWND, work: ScheduleWork) -> Option<Self> {
        unsafe {
            let make =
                |class, text, style, id| control(window, class, text, style | WS_CLIPSIBLINGS, id);
            let label = |text, id| make(w!("STATIC"), text, 0, id);
            let button = |text, id| make(w!("BUTTON"), text, WS_TABSTOP, id);
            let panel = Self {
                window,
                work,
                model: RefCell::new(Model::default()),
                visible: Cell::new(true),
                clock_running: Cell::new(false),
                search_open: Cell::new(true),
                page: Cell::new(None),
                text_height: Cell::new(0),
                result_area: Cell::new(None),
                alias_target: Cell::new(None),
                warned_revision: Cell::new(None),
                query_label: label(w!("Поисковый запрос"), 0),
                query: make(
                    w!("EDIT"),
                    w!(""),
                    WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
                    QUERY,
                ),
                category_label: label(w!("Категория"), 0),
                category: make(
                    w!("COMBOBOX"),
                    w!(""),
                    WS_TABSTOP | WS_VSCROLL | CBS_DROPDOWNLIST as u32,
                    CATEGORY,
                ),
                search: button(w!("Найти"), SEARCH),
                results_label: label(w!("Избранное и недавнее"), 0),
                results: make(
                    w!("LISTBOX"),
                    w!(""),
                    WS_TABSTOP | WS_BORDER | WS_VSCROLL | LBS_NOTIFY as u32,
                    RESULTS,
                ),
                result_description: make(
                    w!("EDIT"),
                    w!(""),
                    WS_TABSTOP | WS_VSCROLL | (ES_MULTILINE | ES_READONLY | ES_AUTOVSCROLL) as u32,
                    RESULT_DESCRIPTION,
                ),
                open: button(w!("Открыть"), OPEN),
                favorite: button(w!("В избранное"), FAVORITE),
                alias_label: label(w!("Имя в избранном"), 0),
                alias: make(
                    w!("EDIT"),
                    w!(""),
                    WS_TABSTOP | WS_BORDER | ES_AUTOHSCROLL as u32,
                    NAME,
                ),
                rename: button(w!("Сохранить"), RENAME),
                search_status: label(w!("Загрузка сохранённых настроек…"), SEARCH_STATUS),
                active: label(w!("Расписание не выбрано"), ACTIVE),
                previous: button(w!("Назад"), PREVIOUS),
                today: button(w!("Сегодня"), TODAY),
                next: button(w!("Вперёд"), NEXT),
                refresh: button(w!("Обновить"), REFRESH),
                week_status: label(
                    w!("Выберите группу, преподавателя или аудиторию."),
                    WEEK_STATUS,
                ),
                grid: Grid::create(window, WEEK_GRID),
                pick_date: button(w!("К дате…"), PICK_DATE),
                search_panel: button(w!("Скрыть поиск"), SEARCH_PANEL),
            };
            if panel.controls().any(|control| control.is_null()) {
                return None;
            }
            // The tab paints the page background; keep native page controls
            // above it while retaining their relative keyboard order.
            for child in panel.controls().rev() {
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
            for label in [
                w!("Все"),
                w!("Группы"),
                w!("Преподаватели"),
                w!("Аудитории"),
                w!("Люди"),
            ] {
                if SendMessageW(panel.category, CB_ADDSTRING, 0, label as LPARAM) < 0 {
                    return None;
                }
            }
            SendMessageW(panel.category, CB_SETCURSEL, 0, 0);
            SendMessageW(panel.query, EM_SETLIMITTEXT, 256, 0);
            SendMessageW(panel.alias, EM_SETLIMITTEXT, 80, 0);
            panel.render_actions(&panel.model.borrow(), true);
            panel.render_week(&panel.model.borrow(), true);
            Some(panel)
        }
    }

    fn search_controls(&self) -> [HWND; 14] {
        [
            self.query_label,
            self.query,
            self.category_label,
            self.category,
            self.search,
            self.results_label,
            self.results,
            self.result_description,
            self.open,
            self.favorite,
            self.alias_label,
            self.alias,
            self.rename,
            self.search_status,
        ]
    }

    fn timetable_controls(&self) -> [HWND; 9] {
        [
            self.search_panel,
            self.active,
            self.previous,
            self.today,
            self.next,
            self.pick_date,
            self.refresh,
            self.week_status,
            self.grid.window,
        ]
    }

    fn controls(&self) -> impl DoubleEndedIterator<Item = HWND> {
        self.search_controls()
            .into_iter()
            .chain(self.timetable_controls())
    }

    pub fn load(&self) {
        self.work.load_profile();
    }
    pub fn close(&self) -> bool {
        self.work.close()
    }

    /// A failed snapshot gets one visible warning before the user can close
    /// without it. A new edit starts a new revision and must be flushed again.
    pub fn confirm_close(&self, preferences_saved: bool) -> bool {
        let revision = self.work.preference_revision();
        if preferences_saved || self.warned_revision.get() == Some(revision) {
            return true;
        }
        self.warned_revision.set(Some(revision));
        self.set_search_open(true);
        self.render_search_status(&self.model.borrow());
        false
    }

    pub unsafe fn show(&self, visible: bool) {
        self.visible.set(visible);
        for control in self.timetable_controls() {
            unsafe { ShowWindow(control, if visible { SW_SHOWNA } else { SW_HIDE }) };
        }
        self.show_search();
        self.update_clock_timer();
    }

    pub fn update_clock_timer(&self) {
        unsafe {
            let needed = self.visible.get() && self.grid.has_week() && IsIconic(self.window) == 0;
            if needed && !self.clock_running.get() {
                self.grid.tick();
                self.clock_running
                    .set(SetTimer(self.window, MOSCOW_CLOCK_TIMER, 30_000, None) != 0);
            } else if !needed && self.clock_running.replace(false) {
                KillTimer(self.window, MOSCOW_CLOCK_TIMER);
            }
        }
    }

    pub fn tick_clock(&self) {
        if self.clock_running.get() {
            self.grid.tick();
        }
    }

    fn show_search(&self) {
        let visible = self.visible.get() && self.search_open.get();
        for control in self.search_controls() {
            unsafe { ShowWindow(control, if visible { SW_SHOWNA } else { SW_HIDE }) };
        }
    }

    fn set_search_open(&self, open: bool) {
        if self.search_open.replace(open) != open {
            set(
                self.search_panel,
                if open {
                    "Скрыть поиск"
                } else {
                    "Поиск и избранное"
                },
            );
            self.show_search();
            if let Some([dpi, x, y, width, height]) = self.page.get() {
                unsafe { self.layout(&Scale(dpi), x, y, width, height) };
            }
        }
    }
    pub unsafe fn font(&self, font: HFONT, scale: &Scale) {
        unsafe {
            let dc = GetDC(self.query);
            let mut metrics = TEXTMETRICW::default();
            if !dc.is_null() {
                let previous = SelectObject(dc, font);
                GetTextMetricsW(dc, &mut metrics);
                SelectObject(dc, previous);
                ReleaseDC(self.query, dc);
            }
            self.text_height.set(metrics.tmHeight.max(scale.px(16)));
            for control in self.controls() {
                SendMessageW(control, WM_SETFONT, font as WPARAM, 1);
            }
            self.grid.font(scale, self.text_height.get());
            // Native combo selection and popup items have independent heights.
            let field = self.text_height.get() + scale.px(4);
            SendMessageW(self.category, CB_SETITEMHEIGHT, 0, field as LPARAM);
            SendMessageW(self.category, CB_SETITEMHEIGHT, usize::MAX, field as LPARAM);
        }
    }

    pub unsafe fn layout(&self, scale: &Scale, x: i32, y: i32, width: i32, height: i32) {
        self.page.set(Some([scale.0, x, y, width, height]));
        let pad = scale.px(10);
        let gap = scale.px(4);
        let line = self.text_height.get().max(scale.px(16));
        let row = line + scale.px(10);
        let bottom = y + height.max(0);
        let at = |control, x, y, w: i32, h: i32| unsafe {
            MoveWindow(control, x, y, w.max(0), h.max(0), 1);
        };
        let left = (width * 44 / 100).clamp(scale.px(244), scale.px(268));
        let sidebar = if self.search_open.get() {
            left + pad
        } else {
            0
        };
        let rx = x + sidebar;
        let right = (width - sidebar).max(0);
        if self.search_open.get() {
            self.layout_search(x, y, left, bottom, scale);
        }
        let nav = [
            self.search_panel,
            self.previous,
            self.today,
            self.next,
            self.pick_date,
            self.refresh,
        ];
        let bar_height = if right >= scale.px(530) {
            let search_width = scale.px(142);
            let each = ((right - search_width - 5 * gap) / 5).min(scale.px(96));
            at(self.search_panel, rx, y, search_width, row);
            for (index, button) in nav.into_iter().skip(1).enumerate() {
                at(
                    button,
                    rx + search_width + gap + (each + gap) * index as i32,
                    y,
                    each,
                    row,
                );
            }
            row + gap
        } else {
            let each = ((right - 2 * gap) / 3).min(scale.px(124));
            for (index, button) in nav.into_iter().enumerate() {
                let width = if index == 0 { right } else { each };
                let (x, y) = if index == 0 {
                    (rx, y)
                } else {
                    (
                        rx + ((index - 1) % 3) as i32 * (each + gap),
                        y + (1 + (index - 1) / 3) as i32 * (row + gap),
                    )
                };
                at(button, x, y, width, row);
            }
            3 * (row + gap)
        };
        let y = y + bar_height;
        at(self.active, rx, y, right, 2 * line + gap);
        let status_y = y + 2 * line + 2 * gap;
        at(self.week_status, rx, status_y, right, 3 * line + gap);
        // A narrower label must wrap from scratch instead of retaining clipped pixels.
        unsafe { InvalidateRect(self.week_status, std::ptr::null(), 1) };
        let grid_y = status_y + 3 * line + 2 * gap;
        unsafe { self.grid.layout(scale, rx, grid_y, right, bottom - grid_y) };
    }

    fn layout_search(&self, x: i32, y: i32, left: i32, bottom: i32, scale: &Scale) {
        let pad = scale.px(10);
        let gap = scale.px(4);
        let line = self.text_height.get().max(scale.px(16));
        let label = line + scale.px(2);
        let row = line + scale.px(10);
        let at = |control, x, y, w: i32, h: i32| unsafe {
            MoveWindow(control, x, y, w.max(0), h.max(0), 1);
        };
        let query_width = (left - pad) / 2;
        let category_x = x + query_width + pad;
        let category_width = left - query_width - pad;
        let input_y = y + label + gap;
        at(self.query_label, x, y, query_width, label);
        at(self.category_label, category_x, y, category_width, label);
        at(self.query, x, input_y, query_width, row);
        at(self.category, category_x, input_y, category_width, 6 * row);
        // The drop-down's requested height is not its closed window height.
        let mut combo = RECT::default();
        unsafe { GetWindowRect(self.category, &mut combo) };
        let search_y = input_y + row.max(combo.bottom - combo.top) + gap;
        let action_width = left / 3;
        let action_x = x + left - action_width;
        at(
            self.results_label,
            x,
            search_y + (row - label) / 2,
            left - action_width - pad,
            label,
        );
        at(self.search, action_x, search_y, action_width, row);

        let status_height = 2 * line + gap;
        let status_y = bottom - status_height;
        let alias_y = status_y - gap - row;
        let alias_label_y = alias_y - gap - label;
        let actions_y = alias_label_y - gap - row;
        self.result_area.set(Some(ResultArea {
            x,
            width: left,
            top: search_y + row + gap,
            bottom: actions_y - gap,
            line,
            gap,
        }));
        self.layout_results();
        let open_width = (left - pad) * 38 / 100;
        at(self.open, x, actions_y, open_width, row);
        at(
            self.favorite,
            x + open_width + pad,
            actions_y,
            left - open_width - pad,
            row,
        );
        at(self.alias_label, x, alias_label_y, left, label);
        at(self.alias, x, alias_y, left - action_width - pad, row);
        at(self.rename, action_x, alias_y, action_width, row);
        at(self.search_status, x, status_y, left, status_height);
    }

    fn layout_results(&self) {
        let Some(ResultArea {
            x,
            width,
            top,
            bottom,
            line,
            gap,
        }) = self.result_area.get()
        else {
            return;
        };
        unsafe {
            // Leave room for one native result row, its border, and the gap above the summary.
            let item = SendMessageW(self.results, LB_GETITEMHEIGHT, 0, 0) as i32;
            let available = (bottom - top - item.max(line) - 2 * gap).max(0);
            let summary = self.result_description;
            // The edit control counts wrapped lines at the current width and font.
            MoveWindow(summary, x, bottom - available, width, available, 0);
            let lines = (SendMessageW(summary, EM_GETLINECOUNT, 0, 0) as i32).max(1);
            let height = (lines.saturating_mul(line) + gap / 2).min(available);
            let summary_top = bottom - height;
            MoveWindow(
                self.results,
                x,
                top,
                width,
                (summary_top - gap - top).max(0),
                1,
            );
            MoveWindow(summary, x, summary_top, width, height, 1);
            InvalidateRect(summary, std::ptr::null(), 1);
        }
    }

    fn category(&self) -> Option<TargetType> {
        let index = unsafe { SendMessageW(self.category, CB_GETCURSEL, 0, 0) };
        TYPES.get(index as usize).copied().flatten()
    }

    fn begin_search(&self, model: &mut Model, delay: Duration) {
        self.work.cancel_search();
        let query = get_text(self.query, 256);
        let kind = self.category();
        if model.ready
            && let Some(request) = model.state.begin_search(&query, kind, &model.profile)
        {
            self.work.search(request, delay);
        }
        self.render_results(model);
    }

    fn begin_week(&self, model: &mut Model, week: WeekStart, force: bool) {
        let Some(target) = model.profile.selected() else {
            return;
        };
        self.work.cancel_week();
        model.week = Some(week);
        let key = WeekKey {
            target: target.key(),
            week,
        };
        let before = model.state.visible_week().map(|visible| visible.week.key());
        model.pending = model.state.begin_week(key, None, force);
        if let Some(request) = model.pending {
            self.work.read_cache(request);
        }
        self.render_week(
            model,
            before != model.state.visible_week().map(|visible| visible.week.key()),
        );
    }

    fn chosen(&self, model: &Model) -> Option<Target> {
        let index = unsafe { SendMessageW(self.results, LB_GETCURSEL, 0, 0) };
        model.rows.get(index as usize).cloned()
    }

    pub fn focus_search(&self) {
        self.set_search_open(true);
        unsafe {
            SetFocus(self.query);
            SendMessageW(self.query, EM_SETSEL, 0, -1);
        }
    }

    pub fn refresh(&self) {
        if let Ok(mut model) = self.model.try_borrow_mut()
            && let Some(week) = model.week
            && !model.state.week_pending()
        {
            self.begin_week(&mut model, week, true);
        }
    }

    pub fn copy_lesson(&self) -> bool {
        self.grid.copy_focused_lesson()
    }

    pub fn enter(&self) -> bool {
        if self.grid.has_focus() {
            if let Some(slot) = self.grid.selected_slot() {
                self.open_slot(slot);
            }
            return true;
        }
        let focus = unsafe { GetFocus() };
        let id = if focus == self.query {
            SEARCH
        } else if focus == self.results {
            OPEN
        } else if focus == self.alias {
            RENAME
        } else {
            return false;
        };
        self.command(id, 0)
    }

    pub fn navigate_grid(&self, key: usize) -> bool {
        self.grid.navigate(key)
    }

    pub unsafe fn grid_notice(&self, lparam: LPARAM, interactive: bool) -> Option<LRESULT> {
        let notice = unsafe { self.grid.notice(lparam) }?;
        if interactive
            && self.visible.get()
            && let Some(slot) = notice.slot
        {
            self.open_slot(slot);
        }
        Some(notice.result)
    }

    fn open_slot(&self, slot: LessonSlot) {
        if let [lesson] = slot.lessons.as_slice() {
            self.open_lesson(lesson, &slot.date, false);
            return;
        }
        let mut selected = 0;
        while let Some(index) = pick_lesson(self.window, &slot.lessons, &slot.date, selected) {
            if !self.open_lesson(&slot.lessons[index], &slot.date, true) {
                break;
            }
            selected = index;
        }
    }

    /// Returns true to go back to the slot's lesson list.
    fn open_lesson(&self, lesson: &Lesson, date: &str, grouped: bool) -> bool {
        let (alias, week) = {
            let Ok(model) = self.model.try_borrow() else {
                return false;
            };
            let Some(week) = model.week else {
                return false;
            };
            (
                model.profile.subject_alias(&lesson.name).map(str::to_owned),
                week,
            )
        };
        let Some(action) = lesson_details(self.window, lesson, date, alias.as_deref(), grouped)
        else {
            return false;
        };
        let Ok(mut model) = self.model.try_borrow_mut() else {
            return false;
        };
        match action {
            LessonAction::SaveAlias(alias) => {
                model.profile.set_subject_alias(&lesson.name, &alias);
                self.save_profile(&model);
                self.render_week(&model, true);
            }
            LessonAction::OpenLecturer => {
                self.find_related(&mut model, &lesson.lecturer, TargetType::Lecturer, week);
            }
            LessonAction::OpenRoom => {
                self.find_related(&mut model, &lesson.room, TargetType::Room, week);
            }
            LessonAction::BackToList => return true,
        }
        false
    }

    fn find_related(&self, model: &mut Model, name: &str, kind: TargetType, week: WeekStart) {
        let query = if kind == TargetType::Lecturer {
            name.split_whitespace().next().unwrap_or("")
        } else {
            name.trim()
        };
        if query.is_empty() {
            return;
        }
        model.related = Some(RelatedSchedule {
            name: name.into(),
            kind,
            week,
        });
        self.set_search_open(true);
        unsafe {
            SendMessageW(
                self.category,
                CB_SETCURSEL,
                if kind == TargetType::Lecturer { 2 } else { 3 },
                0,
            );
        }
        set(self.query, query);
        self.begin_search(model, Duration::ZERO);
        if !model.state.search_pending() {
            self.open_unique_related(model);
        }
        if self.search_open.get() {
            unsafe { SetFocus(self.results) };
        }
    }

    fn open_unique_related(&self, model: &mut Model) {
        if let Some(related) = &model.related
            && let [target] = model.rows.as_slice()
        {
            let (target, week) = (target.clone(), related.week);
            self.open_target(model, target, week);
        }
    }

    fn open_target(&self, model: &mut Model, target: Target, week: WeekStart) {
        let already = model
            .profile
            .selected()
            .is_some_and(|selected| selected.key() == target.key());
        model.related = None;
        model.profile.select(target);
        self.save_profile(model);
        if !already || model.week != Some(week) || !model.state.week_pending() {
            self.begin_week(model, week, week == WeekStart::current_moscow());
        }
        self.render_results(model);
        self.set_search_open(false);
        unsafe { SetFocus(self.grid.window) };
    }

    pub fn command(&self, id: usize, code: u32) -> bool {
        if !self.visible.get()
            || !((QUERY..=NEXT).contains(&id) || id == PICK_DATE || id == SEARCH_PANEL)
        {
            return false;
        }
        if id == SEARCH_PANEL && code == 0 {
            if self.search_open.get() {
                self.set_search_open(false);
            } else {
                self.focus_search();
            }
            return true;
        }
        if id == PICK_DATE && code == 0 {
            let initial = self.model.try_borrow().ok().and_then(|model| model.week);
            if let Some(initial) = initial
                && let Some(week) = pick_week(self.window, initial)
                && let Ok(mut model) = self.model.try_borrow_mut()
            {
                model.related = None;
                if model.week != Some(week)
                    || (model.state.week_error().is_some() && !model.state.week_pending())
                {
                    self.begin_week(&mut model, week, week == WeekStart::current_moscow());
                }
            }
            return true;
        }
        let Ok(mut model) = self.model.try_borrow_mut() else {
            return true;
        };
        match (id, code) {
            (QUERY, EN_CHANGE) => {
                model.related = None;
                self.begin_search(&mut model, SearchRequest::TYPING_DEBOUNCE);
            }
            (CATEGORY, CBN_SELCHANGE) => {
                model.related = None;
                self.begin_search(&mut model, Duration::ZERO)
            }
            (SEARCH, 0) => self.begin_search(&mut model, Duration::ZERO),
            (RESULTS, LBN_SELCHANGE) => self.render_actions(&model, false),
            (OPEN, 0) | (RESULTS, LBN_DBLCLK) if model.ready => {
                if let Some(target) = self.chosen(&model) {
                    let week = model
                        .related
                        .as_ref()
                        .map_or_else(WeekStart::current_moscow, |request| request.week);
                    self.open_target(&mut model, target, week);
                }
            }
            (FAVORITE, 0) | (RENAME, 0) if model.ready => {
                if let Some(target) = self.chosen(&model) {
                    if id == FAVORITE {
                        model.profile.toggle_favorite(target);
                    } else {
                        model
                            .profile
                            .rename_favorite(target.key(), &get_text(self.alias, 80));
                    }
                    self.save_profile(&model);
                    // Explicit save/removal, unlike a result redraw, may reset the editor.
                    self.render_actions(&model, true);
                    // Recompute local results immediately with the renamed favorite.
                    self.begin_search(&mut model, SearchRequest::TYPING_DEBOUNCE);
                    self.render_week(&model, false);
                }
            }
            (PREVIOUS, 0) | (TODAY, 0) | (NEXT, 0) | (REFRESH, 0) => {
                if id != REFRESH {
                    // A week navigation supersedes automatic navigation from a lesson.
                    // Search may still finish and populate the sidebar.
                    model.related = None;
                }
                if let Some(selected) = model.week {
                    let current = WeekStart::current_moscow();
                    let requested = match id {
                        PREVIOUS => selected.offset(-1),
                        NEXT => selected.offset(1),
                        TODAY => Some(current),
                        _ => Some(selected),
                    };
                    if let Some(week) = requested
                        && (id == REFRESH || week != selected || model.state.week_error().is_some())
                        && (week != selected || !model.state.week_pending())
                    {
                        self.begin_week(&mut model, week, id == REFRESH || week == current);
                    }
                }
            }
            _ => {}
        }
        true
    }

    fn save_profile(&self, model: &Model) {
        if model.preferences_available {
            self.work.save_profile(model.profile.clone());
        }
    }

    pub fn receive(&self, event: ScheduleEvent) {
        let Ok(mut model) = self.model.try_borrow_mut() else {
            return;
        };
        match event {
            ScheduleEvent::Profile(result) => {
                model.ready = true;
                model.preferences_available = result.is_ok();
                model.profile = result.unwrap_or_default();
                let current = WeekStart::current_moscow();
                if model.profile.selected().is_some() {
                    self.begin_week(&mut model, current, true);
                    self.set_search_open(false);
                }
                self.work.prune(current);
                self.begin_search(&mut model, Duration::ZERO);
            }
            ScheduleEvent::Search(request, result) => {
                let found = result.as_ref().ok().cloned();
                let Model { state, profile, .. } = &mut *model;
                if state.finish_search(request, result, profile) {
                    if let Some(found) = found {
                        profile.remember_targets(&found);
                        self.work.save_index(profile.clone());
                    }
                    self.render_results(&mut model);
                    self.open_unique_related(&mut model);
                }
            }
            ScheduleEvent::Cache(request, result) if model.pending == Some(request) => {
                let updated = result
                    .ok()
                    .flatten()
                    .is_some_and(|week| model.state.apply_week_cache(request, week));
                if model.state.week_pending() {
                    if let Some(target) = model
                        .profile
                        .selected()
                        .filter(|t| t.key() == request.key.target)
                    {
                        self.work.refresh(request, target.clone());
                    }
                } else {
                    model.pending = None;
                }
                self.render_week(&model, updated);
            }
            ScheduleEvent::Week(request, result) if model.pending == Some(request) => {
                if model.state.finish_week(request, result) {
                    model.pending = None;
                    if let Some(visible) = model.state.visible_week()
                        && visible.source == ScheduleSource::Network
                        && model.state.week_error().is_none()
                    {
                        self.work.save_week(visible.week.clone());
                    }
                    self.render_week(&model, model.state.week_error().is_none());
                }
            }
            ScheduleEvent::PreferencesSaved(ok) => {
                model.save_failed = !ok;
                self.render_search_status(&model);
            }
            _ => {}
        }
    }

    fn render_results(&self, model: &mut Model) {
        let selected = self
            .chosen(model)
            .map(|t| t.key())
            .or_else(|| model.profile.selected().map(Target::key));
        let query = get_text(self.query, 256);
        let kind = self.category();
        let mut keys = HashSet::new();
        model.rows = if let Some(related) = &model.related {
            related_targets(&related.name, related.kind, model.state.search_results())
        } else if query.trim().is_empty() {
            model
                .profile
                .matching_favorites("", kind)
                .into_iter()
                .map(|f| f.target.clone())
                .chain(
                    model
                        .profile
                        .recent()
                        .iter()
                        .filter(|t| kind.is_none_or(|k| k == t.kind))
                        .cloned(),
                )
                .filter(|t| keys.insert(t.key()))
                .collect()
        } else {
            model
                .state
                .search_results()
                .iter()
                .filter(|t| keys.insert(t.key()))
                .cloned()
                .collect()
        };
        set(
            self.results_label,
            if query.trim().is_empty() {
                "Избранное и недавнее"
            } else {
                "Результаты поиска"
            },
        );
        unsafe {
            SendMessageW(self.results, LB_RESETCONTENT, 0, 0);
            for target in &model.rows {
                let mut label = format!(
                    "{} · {}",
                    display_target(&model.profile, target),
                    category_name(target.kind)
                );
                if !target.description.trim().is_empty() {
                    label.push_str(" · ");
                    label.push_str(&single_line(&target.description));
                }
                SendMessageW(
                    self.results,
                    LB_ADDSTRING,
                    0,
                    wide(&label).as_ptr() as LPARAM,
                );
            }
            let selected = selected
                .and_then(|key| model.rows.iter().position(|t| t.key() == key))
                .or_else(|| (!model.rows.is_empty()).then_some(0));
            if let Some(index) = selected {
                SendMessageW(self.results, LB_SETCURSEL, index, 0);
            }
        }
        self.render_actions(model, false);
        self.render_search_status(model);
    }

    fn render_search_status(&self, model: &Model) {
        let query = get_text(self.query, 256);
        let label = if !model.ready {
            "Загрузка сохранённых настроек…"
        } else if self.warned_revision.get() == Some(self.work.preference_revision()) {
            "Настройки не сохранены. Повторное закрытие отменит изменения."
        } else if !model.preferences_available || model.save_failed {
            "Изменения настроек не сохранены."
        } else if model.state.search_pending() {
            "Поиск на сервере… Локальные результаты доступны."
        } else if model.state.search_error().is_some() {
            "Сервер недоступен. Повторите поиск."
        } else if model.related.is_some() && model.rows.len() > 1 {
            "Выберите нужное расписание."
        } else if !query.trim().is_empty() && model.rows.is_empty() {
            "Ничего не найдено."
        } else {
            ""
        };
        set(self.search_status, label);
    }

    fn render_actions(&self, model: &Model, reset_alias: bool) {
        let picked = self.chosen(model);
        let favorite = picked
            .as_ref()
            .and_then(|t| favorite(&model.profile, t.key()));
        enable(self.open, model.ready && picked.is_some());
        enable(self.favorite, model.ready && picked.is_some());
        enable(self.alias, favorite.is_some());
        enable(self.rename, favorite.is_some());
        set(
            self.favorite,
            if favorite.is_some() {
                "Убрать из избранного"
            } else {
                "В избранное"
            },
        );
        let summary = picked.as_ref().map_or_else(String::new, |target| {
            let name = favorite.map_or(target.name.as_str(), |f| f.name());
            let description = target.description.trim();
            if description.is_empty() || description == name {
                name.to_owned()
            } else {
                format!("{name} · {description}")
            }
        });
        if get_text(self.result_description, summary.len() + 1) != summary {
            set(self.result_description, &summary);
            self.layout_results();
        }
        let editor_target = favorite.map(|f| f.target.key());
        let target_changed = self.alias_target.replace(editor_target) != editor_target;
        if reset_alias || target_changed {
            let value = favorite
                .filter(|f| f.name() != f.target.name)
                .map_or("", |f| f.name());
            set(self.alias, value);
        }
    }

    fn render_week(&self, model: &Model, update_grid: bool) {
        let selected = model.profile.selected();
        let pending = model.state.week_pending();
        for button in [self.previous, self.today, self.next, self.pick_date] {
            enable(button, selected.is_some());
        }
        enable(self.refresh, selected.is_some() && !pending);
        if let (Some(target), Some(week)) = (selected, model.week) {
            set(
                self.active,
                &format!(
                    "{}\r\n{} — {}",
                    display_target(&model.profile, target),
                    week.date(),
                    week.sunday()
                ),
            );
        }
        let visible = model.state.visible_week();
        let status = match (
            visible.map(|v| v.source),
            pending,
            model.state.week_error().is_some(),
        ) {
            (Some(ScheduleSource::Cache), true, _) => "Сохранённая копия. Обновление…",
            (Some(_), _, true) => "Не удалось обновить. Показаны сохранённые данные.",
            (Some(ScheduleSource::Cache), _, _) => "Сохранённая копия.",
            (Some(ScheduleSource::Network), true, _) => "Обновление…",
            (Some(ScheduleSource::Network), _, _) => "Обновлено с сервера.",
            (None, true, _) => "Загрузка расписания…",
            (None, _, true) => "Расписание недоступно. Нажмите «Обновить».",
            _ => "Выберите группу, преподавателя или аудиторию.",
        };
        let label = if let Some(visible) = visible {
            let source = if visible.source == ScheduleSource::Cache {
                "Кэш"
            } else {
                "Сервер"
            };
            let freshness = visible.week.fetched_at_moscow().map_or_else(
                || "время получения неизвестно".into(),
                |at| {
                    format!(
                        "{:02}.{:02}.{} {:02}:{:02} МСК",
                        at.day(),
                        u8::from(at.month()),
                        at.year(),
                        at.hour(),
                        at.minute()
                    )
                },
            );
            format!("{status}\r\n{source} · {freshness}")
        } else {
            status.into()
        };
        set(self.week_status, &label);
        if update_grid {
            self.grid
                .render(visible.map(|visible| &visible.week), &model.profile);
            self.update_clock_timer();
        }
    }
}

fn favorite(profile: &ScheduleProfile, key: TargetKey) -> Option<&mpei_core::schedule::Favorite> {
    profile.favorites().iter().find(|f| f.target.key() == key)
}
fn display_target(profile: &ScheduleProfile, target: &Target) -> String {
    single_line(favorite(profile, target.key()).map_or(target.name.as_str(), |f| f.name()))
}
fn category_name(kind: TargetType) -> &'static str {
    match kind {
        TargetType::Group => "группа",
        TargetType::Lecturer => "преподаватель",
        TargetType::Room => "аудитория",
        TargetType::Person => "люди",
    }
}
fn single_line(text: &str) -> String {
    text.chars()
        .take(150)
        .map(|ch| if ch.is_control() { ' ' } else { ch })
        .collect()
}
fn set(handle: HWND, text: &str) {
    unsafe {
        SetWindowTextW(handle, wide(text).as_ptr());
    }
}
fn enable(handle: HWND, on: bool) {
    unsafe {
        EnableWindow(handle, i32::from(on));
    }
}
fn get_text(handle: HWND, limit: usize) -> String {
    let mut buffer = vec![0; limit + 1];
    let len = unsafe { GetWindowTextW(handle, buffer.as_mut_ptr(), buffer.len() as i32) };
    String::from_utf16_lossy(&buffer[..len.max(0) as usize])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::ptr::null_mut;
    use windows_sys::Win32::Graphics::Gdi::{DT_CALCRECT, DT_WORDBREAK, DeleteObject, DrawTextW};
    use windows_sys::Win32::UI::Controls::{COMBOBOXINFO, GetComboBoxInfo};

    #[test]
    fn old_related_results_do_not_replace_explicit_week_or_target_navigation() {
        unsafe {
            let worker = crate::work::Worker::new(std::env::temp_dir()).unwrap();
            let window = CreateWindowExW(
                0,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                800,
                600,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            assert!(!window.is_null());
            let panel = SchedulePanel::create(window, worker.schedule(|| {}).unwrap()).unwrap();
            let target = |id, kind, name: &str| Target {
                id,
                kind,
                name: name.into(),
                description: String::new(),
            };
            let initial = target(1, TargetType::Group, "Fixture group");
            let room = target(2, TargetType::Room, "Fixture room");
            let alternate = target(3, TargetType::Group, "Other group");
            let lecturer = target(4, TargetType::Lecturer, "Fixture Instructor");
            let week = WeekStart::current_moscow();
            let request = {
                let mut model = panel.model.borrow_mut();
                model.ready = true;
                model.profile.select(initial.clone());
                model.week = Some(week);
                model.related = Some(RelatedSchedule {
                    name: room.name.clone(),
                    kind: room.kind,
                    week,
                });
                let Model { state, profile, .. } = &mut *model;
                state
                    .begin_search(&room.name, Some(room.kind), profile)
                    .unwrap()
            };
            panel.command(NEXT, 0);
            panel.receive(ScheduleEvent::Search(request, Ok(vec![room.clone()])));
            assert_eq!(panel.model.borrow().profile.selected(), Some(&initial));
            assert_eq!(panel.model.borrow().week, week.offset(1));

            let request = {
                let mut model = panel.model.borrow_mut();
                model.related = Some(RelatedSchedule {
                    name: lecturer.name.clone(),
                    kind: lecturer.kind,
                    week,
                });
                let Model { state, profile, .. } = &mut *model;
                state
                    .begin_search(&lecturer.name, Some(lecturer.kind), profile)
                    .unwrap()
            };
            {
                let mut model = panel.model.borrow_mut();
                model.rows = vec![alternate.clone()];
                let label = wide(&alternate.name);
                SendMessageW(panel.results, LB_ADDSTRING, 0, label.as_ptr() as LPARAM);
                SendMessageW(panel.results, LB_SETCURSEL, 0, 0);
            }
            panel.command(OPEN, 0);
            panel.receive(ScheduleEvent::Search(request, Ok(vec![lecturer])));
            assert_eq!(panel.model.borrow().profile.selected(), Some(&alternate));
            DestroyWindow(window);
        }
    }

    #[test]
    fn native_controls_fit_the_schedule_at_96_and_192_dpi_after_resize() {
        unsafe {
            let worker = crate::work::Worker::new(std::env::temp_dir()).unwrap();
            let window = CreateWindowExW(
                0,
                w!("STATIC"),
                w!(""),
                WS_POPUP,
                0,
                0,
                1600,
                1000,
                null_mut(),
                null_mut(),
                null_mut(),
                null_mut(),
            );
            assert!(!window.is_null());
            let panel = SchedulePanel::create(window, worker.schedule(|| {}).unwrap()).unwrap();
            let summary = wide("Длинное имя преподавателя · Лаборатория электрических машин");
            SetWindowTextW(panel.result_description, summary.as_ptr());
            let rect = |handle| {
                let mut rect = RECT::default();
                assert_ne!(GetWindowRect(handle, &mut rect), 0);
                rect
            };
            let mut old_font: HFONT = null_mut();
            for dpi in [96, 192, 96] {
                let scale = Scale(dpi);
                let font = super::super::message_font(&scale);
                assert!(!font.is_null());
                panel.font(font, &scale);
                DeleteObject(old_font);
                old_font = font;
                let dc = GetDC(window);
                assert!(!dc.is_null());
                let stock = SelectObject(dc, font);
                let mut metrics = TEXTMETRICW::default();
                assert_ne!(GetTextMetricsW(dc, &mut metrics), 0);
                let line = metrics.tmHeight;
                let mut prior_list_height = 0;
                for (width, height) in [(540, 260), (650, 350)] {
                    let x = scale.px(16);
                    let y = scale.px(38);
                    panel.layout(&scale, x, y, scale.px(width), scale.px(height));
                    let description = rect(panel.result_description);
                    let mut text_bounds = RECT {
                        right: description.right - description.left,
                        ..RECT::default()
                    };
                    let text_height = DrawTextW(
                        dc,
                        summary.as_ptr(),
                        -1,
                        &mut text_bounds,
                        DT_CALCRECT | DT_WORDBREAK,
                    );
                    assert!(text_height > line);
                    assert!(
                        description.bottom - description.top >= text_height,
                        "{dpi} DPI: selected summary clips ({text_height}px of text)"
                    );
                    assert!(rect(panel.results).bottom < description.top);
                    assert!(description.bottom < rect(panel.open).top);
                    assert!(description.bottom < rect(panel.favorite).top);
                    for (label, input) in [
                        (panel.query_label, panel.query),
                        (panel.category_label, panel.category),
                        (panel.alias_label, panel.alias),
                    ] {
                        assert!(
                            rect(label).bottom < rect(input).top,
                            "{dpi} DPI: label overlaps input"
                        );
                        assert!(rect(label).bottom - rect(label).top >= line);
                    }
                    for (handle, caption, margin) in [
                        (panel.query_label, "Поисковый запрос", 0),
                        (panel.favorite, "Убрать из избранного", 8),
                        (panel.rename, "Сохранить", 8),
                        (panel.refresh, "Обновить", 8),
                        (panel.category, "Преподаватели", 24),
                    ] {
                        let caption: Vec<_> = caption.encode_utf16().collect();
                        let mut size = SIZE::default();
                        assert_ne!(
                            windows_sys::Win32::Graphics::Gdi::GetTextExtentPoint32W(
                                dc,
                                caption.as_ptr(),
                                caption.len() as i32,
                                &mut size,
                            ),
                            0,
                        );
                        assert!(
                            rect(handle).right - rect(handle).left >= size.cx + scale.px(margin),
                            "{dpi} DPI: caption width {} (+ {margin} DIP) exceeds control width {}",
                            size.cx,
                            rect(handle).right - rect(handle).left,
                        );
                    }
                    for edit in [panel.query, panel.alias] {
                        let mut client = RECT::default();
                        assert_ne!(GetClientRect(edit, &mut client), 0);
                        assert!(
                            client.bottom >= line + scale.px(4),
                            "{dpi} DPI: edit text clips"
                        );
                    }
                    let mut combo = COMBOBOXINFO {
                        cbSize: std::mem::size_of::<COMBOBOXINFO>() as u32,
                        ..COMBOBOXINFO::default()
                    };
                    assert_ne!(GetComboBoxInfo(panel.category, &mut combo), 0);
                    let field = combo.rcItem.bottom - combo.rcItem.top;
                    assert!(
                        field >= line,
                        "{dpi} DPI: category text clips ({field}px for a {line}px font)"
                    );
                    assert!(
                        rect(panel.category).bottom < rect(panel.search).top,
                        "{dpi} DPI: category touches search"
                    );
                    assert!(
                        rect(panel.search).bottom < rect(panel.results).top,
                        "{dpi} DPI: search touches results"
                    );
                    let mut list = RECT::default();
                    assert_ne!(GetClientRect(panel.results, &mut list), 0);
                    let item = SendMessageW(panel.results, LB_GETITEMHEIGHT, 0, 0) as i32;
                    assert!(
                        list.bottom >= item && list.bottom > prior_list_height,
                        "{dpi} DPI: no room for results or list didn't grow"
                    );
                    prior_list_height = list.bottom;
                    for child in panel.controls() {
                        let child = rect(child);
                        assert!(
                            child.left >= x
                                && child.top >= y
                                && child.right <= x + scale.px(width)
                                && child.bottom <= y + scale.px(height),
                            "{dpi} DPI: control outside {width}x{height} page"
                        );
                    }
                }
                SelectObject(dc, stock);
                ReleaseDC(window, dc);
            }
            DestroyWindow(window);
            DeleteObject(old_font);
        }
    }
}
