//! GPUI timetable with isolated fixture builds and a public Schedule build.
#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]

#[path = "../schedule/app_update.rs"]
mod app_update;
#[path = "../schedule/calendar.rs"]
mod calendar;
#[path = "../schedule/clipboard.rs"]
mod clipboard;
#[path = "../schedule/input.rs"]
mod input;
#[path = "../schedule/model.rs"]
mod model;
#[path = "../schedule/profile.rs"]
mod profile;
#[path = "../schedule/refresh.rs"]
mod refresh;
#[path = "../schedule/release_feed.rs"]
mod release_feed;
#[path = "../schedule/release_install.rs"]
mod release_install;
#[path = "../schedule/search.rs"]
mod search;
#[path = "../schedule/service.rs"]
mod service;

use calendar::Calendar;
use gpui::{
    App, Application, Bounds, Context, Div, Entity, FocusHandle, FontWeight, KeyDownEvent, Pixels,
    Point, ScrollHandle, Stateful, Task, TitlebarOptions, Window, WindowBounds, WindowOptions, div,
    prelude::*, px, relative, rgb, size,
};
use input::QueryInput;
use model::{Detail, FixtureSchedule, Slot};
use mpei_core::schedule::{
    Lesson, MoscowScheduleTime, ScheduleStore, SearchRequest, Target, TargetKey, TargetType,
    TimetableDirection, WeekKey, WeekStart, related_targets,
};
use mpei_update_verify_proof::consent::{Flow, OfferId, Status};
use service::ScheduleService;
use std::sync::mpsc::{Sender, channel};
use std::{cell::Cell, path::PathBuf, rc::Rc};
use std::{collections::HashMap, io::Write, time::Duration};

const TITLE: &str = "MPEI GPUI Schedule";
const TABS: [(&str, &str); 3] = [
    ("schedule", "Расписание"),
    ("bars", "БАРС"),
    ("mail", "Почта"),
];
const DAYS: [&str; 7] = ["Пн", "Вт", "Ср", "Чт", "Пт", "Сб", "Вс"];
const BACKGROUND: u32 = 0x101827;
const PANEL: u32 = 0x182338;
const BORDER: u32 = 0x293950;
const TEXT: u32 = 0xe9eff8;
const MUTED: u32 = 0xa9bad0;
const TAB_ACTIVE: u32 = 0x365782;
const OCCUPIED: u32 = 0x243b55;
const LESSON_PROGRESS: u32 = 0x54ccaa;
const SELECTED: u32 = 0x245d67;
const TODAY: u32 = 0x264664;

struct ScheduleUpdate {
    source: UpdateSource,
    version: &'static str,
    key: [u8; 32],
    flow: Flow,
    read_failed: bool,
    applying: bool,
    apply_failed: bool,
    replacement_blocked: bool,
}

#[derive(Clone)]
enum UpdateSource {
    Fixture(app_update::Inbox),
    Release {
        trust: release_install::Trust,
        replay: Option<PathBuf>,
    },
}

impl UpdateSource {
    fn offer(&self) -> std::io::Result<Option<mpei_update_verify_proof::consent::RawOffer>> {
        match self {
            Self::Fixture(inbox) => inbox.offer(),
            Self::Release {
                trust,
                replay: Some(path),
            } => release_feed::replay(trust.version, trust.key, path),
            Self::Release {
                trust,
                replay: None,
            } => tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()?
                .block_on(release_feed::check(trust.version, trust.key)),
        }
    }

    fn authorize(&self, mut flow: Flow, id: &OfferId) -> std::io::Result<()> {
        match self {
            Self::Fixture(inbox) => inbox.authorize(flow, id),
            Self::Release { replay, .. } => {
                let offer = flow
                    .take_approved(id)
                    .ok_or_else(|| std::io::Error::other("no matching approval"))?;
                release_install::handoff(offer, replay.as_deref())
            }
        }
    }
}

#[derive(Clone)]
enum RelatedSchedule {
    Fixture(Target),
    Search { query: String, kind: TargetType },
}

struct OrdinarySearch {
    query: String,
    kind: Option<TargetType>,
    highlighted: Option<TargetKey>,
}

struct Timetable {
    update: Option<ScheduleUpdate>,
    update_startup: Option<(release_install::Trust, PathBuf, bool)>,
    schedule: FixtureSchedule,
    service: Option<ScheduleService>,
    public_cache: Option<PathBuf>,
    requested_week: Option<WeekKey>,
    refresh: Option<refresh::Refresh>,
    fixtures: HashMap<TargetKey, FixtureSchedule>,
    search: search::Search,
    query: Entity<QueryInput>,
    alias: Entity<QueryInput>,
    editing: Option<TargetKey>,
    subject_editing: Option<String>,
    save: Option<Sender<profile::Save>>,
    search_open: bool,
    related_search: Option<(TargetType, WeekStart)>,
    ordinary_search: Option<OrdinarySearch>,
    calendar: Option<Calendar>,
    debounce: Option<Task<()>>,
    focus: FocusHandle,
    room_link_focus: FocusHandle,
    lecturer_link_focus: FocusHandle,
    bars_browser_focus: FocusHandle,
    trace: Option<Sender<String>>,
    active: usize,
    viewport: (u32, u32),
    scroll: ScrollHandle,
    reveal_slot: bool,
    reveal_details: bool,
    grid_viewport: Option<(WeekKey, Point<Pixels>)>,
    scroll_revision: Rc<Cell<u64>>,
    search_scroll: ScrollHandle,
    reveal_result: bool,
}

impl Timetable {
    fn start_timetable_clock(&self, cx: &mut Context<Self>) {
        let interval = match &self.service {
            Some(ScheduleService::Public { .. }) => Duration::from_secs(30),
            Some(ScheduleService::WireReplay(_))
                if std::env::var_os("MPEI_GPUI_WIRE_PROGRESS_CLOCK").is_some() =>
            {
                Duration::from_millis(200)
            }
            _ => return,
        };
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            loop {
                executor.timer(interval).await;
                if this
                    .update(cx, |this, cx| {
                        if this.active == 0
                            && !this.search_open
                            && this.calendar.is_none()
                            && this.subject_editing.is_none()
                        {
                            cx.notify();
                        }
                    })
                    .is_err()
                {
                    break;
                }
            }
        })
        .detach();
    }

    fn trace(&self, event: std::fmt::Arguments<'_>) {
        if let Some(trace) = &self.trace {
            let _ = trace.send(event.to_string());
        }
    }

    fn trace_state(&self) {
        let week = self.schedule.week().snapshot.week.date();
        let selection = self.schedule.selected.map_or_else(
            || "none".into(),
            |(row, day)| format!("{}:{}", day + 1, self.schedule.week().rows[row].start),
        );
        let detail = match (self.schedule.detail, self.schedule.selected) {
            (Detail::List(index), Some(slot)) => {
                format!(
                    "list:{} active:{}",
                    self.schedule.lessons(slot).len(),
                    index + 1
                )
            }
            (Detail::Lesson(index), Some(slot)) => self.schedule.lessons(slot)[index].name.clone(),
            _ => "closed".into(),
        };
        self.trace(format_args!(
            "state {} {week} {selection} {detail}",
            TABS[self.active].0
        ));
    }

    fn changed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.scroll_revision
            .set(self.scroll_revision.get().wrapping_add(1));
        if self.subject_editing.is_some() {
            self.alias.read(cx).focus.focus(window);
        } else if self.search_open && self.active == 0 {
            let input = if self.editing.is_some() {
                &self.alias
            } else {
                &self.query
            };
            input.read(cx).focus.focus(window);
        } else {
            self.focus.focus(window);
        }
        if let Some(refresh) = &mut self.refresh {
            refresh.select(self.schedule.week().snapshot.key());
        }
        self.begin_public_week(false, cx);
        self.trace_state();
        self.trace_search();
        self.trace_profile();
        cx.notify();
    }

    fn check_app_update(&mut self, cx: &mut Context<Self>) {
        let Some(update) = &mut self.update else {
            return;
        };
        if update.applying || matches!(update.flow.status(), Status::Checking) {
            return;
        }
        let request = update.flow.begin();
        update.apply_failed = false;
        update.replacement_blocked = false;
        update.read_failed = false;
        let source = update.source.clone();
        self.trace(format_args!("app-update checking"));
        let work = cx.background_executor().spawn(async move {
            let result = source.offer();
            let read_failed = result.is_err();
            (request.verify(result.ok().flatten()), read_failed)
        });
        cx.spawn(async move |this, cx| {
            let (receipt, read_failed) = work.await;
            let _ = this.update(cx, |this, cx| {
                let Some(update) = &mut this.update else {
                    return;
                };
                if !update.flow.complete(receipt) {
                    return;
                }
                update.read_failed = read_failed;
                let marker = match update.flow.status() {
                    Status::Available(version) => format!("offered {version}"),
                    Status::Rejected(_) => "rejected".into(),
                    _ if read_failed => "unreadable".into(),
                    _ => "no offer".into(),
                };
                this.trace(format_args!("app-update {marker}"));
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn accept_app_update(&mut self, id: OfferId, window: &Window, cx: &mut Context<Self>) {
        let Some(update) = &mut self.update else {
            return;
        };
        if !update.flow.approve(&id) {
            return;
        }
        update.applying = true;
        let source = update.source.clone();
        let flow = std::mem::replace(&mut update.flow, Flow::new(update.version, update.key));
        let work = cx
            .background_executor()
            .spawn(async move { source.authorize(flow, &id) });
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if let Err(error) = result {
                    eprintln!("Schedule update could not be prepared: {}", error.kind());
                    if let Some(update) = &mut this.update {
                        update.applying = false;
                        update.apply_failed = true;
                    }
                    this.trace(format_args!("app-update authorization failed"));
                    cx.notify();
                } else {
                    this.trace(format_args!("app-update consent recorded"));
                    window.remove_window();
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn app_update_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let update = self.update.as_ref()?;
        let fixture = matches!(&update.source, UpdateSource::Fixture(_));
        let text = if update.applying {
            "Подготовка проверенной сборки к перезапуску…".into()
        } else if update.replacement_blocked {
            format!(
                "Обновление не установлено. Открыта прежняя версия {}.",
                update.version
            )
        } else if update.apply_failed {
            "Не удалось подготовить обновление.".into()
        } else if update.read_failed {
            "Не удалось проверить обновление.".into()
        } else {
            match update.flow.status() {
                Status::Idle => format!(
                    "{} {}",
                    if fixture {
                        "Тестовая версия"
                    } else {
                        "Версия"
                    },
                    update.version
                ),
                Status::Checking => "Проверка подписанного обновления…".into(),
                Status::Rejected(_) => "Обновление отклонено.".into(),
                Status::Unavailable => "Новых версий нет.".into(),
                Status::Available(version) => {
                    if fixture {
                        format!("Доступна подписанная тестовая версия {version}")
                    } else {
                        format!("Доступна подписанная версия {version}")
                    }
                }
                Status::Approved(_) => "Подготовка версии к перезапуску…".into(),
            }
        };
        let actions = div()
            .flex()
            .items_center()
            .justify_end()
            .gap(px(8.))
            .h(px(31.))
            .child(
                button("app-update-check", "Проверить обновления", !update.applying)
                    .on_click(cx.listener(|me, _, _, cx| me.check_app_update(cx))),
            )
            .children(update.flow.available().map(|(_, id)| {
                div()
                    .flex()
                    .gap(px(6.))
                    .child(
                        button("app-update-later", "Позже", true)
                            .w(px(64.))
                            .flex_shrink_0()
                            .justify_center()
                            .on_click(cx.listener(|me, _, _, cx| {
                                if let Some(update) = &mut me.update {
                                    update.flow.cancel();
                                }
                                me.trace(format_args!("app-update declined"));
                                cx.notify();
                            })),
                    )
                    .child(
                        button("app-update-accept", "Обновить", true)
                            .w(px(80.))
                            .flex_shrink_0()
                            .justify_center()
                            .on_click(cx.listener(move |me, _, window, cx| {
                                me.accept_app_update(id.clone(), window, cx);
                            })),
                    )
            }));
        // Keep the offer text on its own row: changing fonts or text length
        // cannot push the explicit consent actions outside the client.
        Some(
            div()
                .flex()
                .flex_col()
                .flex_shrink_0()
                .gap(px(4.))
                .px(px(16.))
                .py(px(4.))
                .bg(rgb(PANEL))
                .child(
                    div()
                        .h(px(24.))
                        .when(update.replacement_blocked, |row| {
                            row.text_color(rgb(0xffd78c))
                        })
                        .child(text),
                )
                .child(actions),
        )
    }

    fn tabs(&self) -> &[(&'static str, &'static str)] {
        if self.service.is_some() {
            &TABS[..2]
        } else {
            &TABS
        }
    }

    fn select_tab(&mut self, index: usize) {
        if index >= self.tabs().len() {
            return;
        }
        self.calendar = None;
        if self.active != index && index == 0 {
            self.reveal_slot = true;
            self.reveal_details |= self.schedule.detail != Detail::Closed;
        }
        self.active = index;
    }

    fn move_selection(&mut self, direction: TimetableDirection) {
        self.schedule.move_slot(direction);
        self.reveal_slot = true;
    }

    fn lesson_panel_opened(&mut self, previous: Detail) {
        if self.schedule.detail != Detail::Closed {
            if previous == Detail::Closed {
                self.grid_viewport =
                    Some((self.schedule.week().snapshot.key(), self.scroll.offset()));
            }
            self.reveal_details = true;
        }
    }

    fn close_lesson_panel(&mut self) {
        if self.schedule.detail == Detail::Closed {
            return;
        }
        self.schedule.close_detail();
        self.reveal_slot = self.schedule.detail == Detail::Closed;
        self.reveal_details = !self.reveal_slot;
        if self.reveal_slot
            && let Some((key, offset)) = self.grid_viewport.take()
            && key == self.schedule.week().snapshot.key()
        {
            self.scroll.set_offset(offset);
        }
    }

    fn show_today(&mut self) {
        if let Some(service) = &self.service {
            self.schedule.show_public_today(service.now());
        } else {
            self.schedule.show_week(1);
        }
    }

    fn current_schedule_week(&self) -> WeekStart {
        self.service.as_ref().map_or_else(
            || self.schedule.today(),
            |service| WeekStart::at_moscow(service.now()),
        )
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        if self.subject_editing.is_some() {
            if !mods.modified() && !mods.shift && matches!(key, "enter" | "escape") {
                self.finish_subject_alias(key == "enter", window, cx);
                cx.stop_propagation();
                return;
            }
            if key != "q" || !mods.control {
                return;
            }
        }
        if mods.control && !mods.alt && !mods.platform && !mods.function {
            if key == "u" && !mods.shift && self.update.is_some() {
                self.check_app_update(cx);
                cx.stop_propagation();
                return;
            }
            if key == "q" && !mods.shift {
                window.remove_window();
                return;
            }
            let tab_count = self.tabs().len();
            let index = match (key, mods.shift) {
                ("1", false) => Some(0),
                ("2", false) => Some(1),
                ("3", false) => Some(2),
                ("tab", false) => Some((self.active + 1) % tab_count),
                ("tab", true) => Some((self.active + tab_count - 1) % tab_count),
                _ => None,
            };
            if key == "d"
                && !mods.shift
                && self.active == 0
                && self.search_open
                && self.editing.is_none()
                && let Some(target) = self.search.selected_result()
            {
                self.toggle_favorite(target, window, cx);
                cx.stop_propagation();
                return;
            }
            if key == "c" && self.active == 0 && !self.search_open && self.calendar.is_none() {
                self.copy_timetable_selection(mods.shift, cx);
                cx.stop_propagation();
                return;
            }
            if key == "r"
                && !mods.shift
                && self.active == 0
                && !self.search_open
                && self.calendar.is_none()
                && self.service.is_some()
            {
                self.begin_public_week(true, cx);
                cx.stop_propagation();
                return;
            }
            if key == "g" && !mods.shift && self.active == 0 && !self.search_open {
                self.open_calendar(window, cx);
                cx.stop_propagation();
                return;
            }
            if key == "f" && !mods.shift && self.active == 0 {
                self.open_search(window, cx);
                cx.stop_propagation();
                return;
            }
            if let Some(index) = index {
                self.select_tab(index);
                self.changed(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if self.active == 1 && key == "tab" && !mods.modified() {
            if self.bars_browser_focus.is_focused(window) {
                self.focus.focus(window);
            } else {
                self.bars_browser_focus.focus(window);
            }
            cx.notify();
            cx.stop_propagation();
            return;
        }
        if key == "f2" && !mods.modified() && !mods.shift && self.open_subject_alias(window, cx) {
            cx.stop_propagation();
            return;
        }
        if matches!(key, "tab" | "enter" | "space")
            && !mods.control
            && !mods.alt
            && !mods.platform
            && !mods.function
            && self.active == 0
            && !self.search_open
            && self.calendar.is_none()
            && let (Some(slot), Detail::Lesson(index)) =
                (self.schedule.selected, self.schedule.detail)
        {
            let lesson = &self.schedule.lessons(slot)[index];
            let room = self.related_schedule(&lesson.room, TargetType::Room);
            let lecturer = self.related_schedule(&lesson.lecturer, TargetType::Lecturer);
            if key == "tab" && (room.is_some() || lecturer.is_some() || self.service.is_none()) {
                let mut stops = vec![&self.focus];
                if room.is_some() {
                    stops.push(&self.room_link_focus);
                }
                if lecturer.is_some() {
                    stops.push(&self.lecturer_link_focus);
                }
                let index = stops
                    .iter()
                    .position(|stop| stop.is_focused(window))
                    .unwrap_or(0);
                let next = if mods.shift {
                    index + stops.len() - 1
                } else {
                    index + 1
                } % stops.len();
                stops[next].focus(window);
                if self.viewport.0 < 1000 && next != 0 {
                    self.scroll.scroll_to_bottom();
                }
                cx.stop_propagation();
                return;
            }
            if !mods.shift && matches!(key, "enter" | "space") {
                let target = if self.room_link_focus.is_focused(window) {
                    room
                } else if self.lecturer_link_focus.is_focused(window) {
                    lecturer
                } else {
                    None
                };
                if let Some(related) = target {
                    self.follow_related(related, window, cx);
                    cx.stop_propagation();
                    return;
                }
            }
        }
        if mods.modified() || mods.shift {
            return;
        }
        if self.active != 0 {
            return;
        }
        if self.search_open {
            if self.editing.is_some() {
                match key {
                    "enter" => self.save_alias(window, cx),
                    "escape" => {
                        self.editing = None;
                        self.changed(window, cx);
                    }
                    _ => return,
                }
                cx.stop_propagation();
                return;
            }
            match key {
                "f2" => {
                    if let Some(target) = self.search.selected_result() {
                        self.edit_alias(target.key(), window, cx);
                    }
                }
                "up" | "down" => {
                    self.search.move_highlight(if key == "up" { -1 } else { 1 });
                    self.reveal_result = true;
                }
                "enter" => {
                    if let Some(target) = self.search.selected_result() {
                        self.open_target(target, window, cx);
                    }
                }
                "escape" if self.search.profile.selected().is_some() => {
                    self.close_search();
                }
                _ => return,
            }
            self.changed(window, cx);
            cx.stop_propagation();
            return;
        }
        if let Some(calendar) = &mut self.calendar {
            match key {
                "pageup" => calendar.step_month(false),
                "pagedown" => calendar.step_month(true),
                "left" => calendar.step_days(-1),
                "right" => calendar.step_days(1),
                "up" => calendar.step_days(-7),
                "down" => calendar.step_days(7),
                "home" => calendar.selected = calendar.first(),
                "end" => calendar.selected = calendar.last(),
                "enter" => {
                    self.confirm_calendar(window, cx);
                    cx.stop_propagation();
                    return;
                }
                "escape" => {
                    self.calendar = None;
                    self.changed(window, cx);
                    cx.stop_propagation();
                    return;
                }
                _ => return,
            }
            self.calendar_changed(cx);
            cx.stop_propagation();
            return;
        }
        match key {
            "f5" if self.refresh.is_some() => {
                self.begin_refresh(cx);
                cx.stop_propagation();
                return;
            }
            "pageup" => self.schedule.step_week(-1),
            "pagedown" => self.schedule.step_week(1),
            "home" => self.show_today(),
            "up" if matches!(self.schedule.detail, Detail::List(_)) => {
                self.schedule.move_group_selection(-1);
            }
            "down" if matches!(self.schedule.detail, Detail::List(_)) => {
                self.schedule.move_group_selection(1);
            }
            "left" => self.move_selection(TimetableDirection::Left),
            "right" => self.move_selection(TimetableDirection::Right),
            "up" => self.move_selection(TimetableDirection::Up),
            "down" => self.move_selection(TimetableDirection::Down),
            "enter" => {
                let previous = self.schedule.detail;
                self.schedule.open_selection();
                self.lesson_panel_opened(previous);
            }
            "escape" => self.close_lesson_panel(),
            _ => return,
        }
        self.changed(window, cx);
        cx.stop_propagation();
    }

    fn trace_search(&self) {
        let kind = self.search.kind.map_or("all", TargetType::api_name);
        let status = if self.search.state.search_pending() {
            "searching"
        } else if self.search.offline {
            "error"
        } else if self.search.query.trim().is_empty() {
            "idle"
        } else if self.search.state.search_results().is_empty() {
            "empty"
        } else {
            "ready"
        };
        let choices = self
            .search
            .state
            .search_results()
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>()
            .join("|");
        self.trace(format_args!(
            "search {} {} {kind} {status} {:?} [{choices}]",
            TABS[self.active].0,
            if self.search_open { "open" } else { "closed" },
            self.search.query
        ));
    }

    fn open_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.related_search = None;
        if let Some(saved) = self.ordinary_search.take() {
            self.search.query = self
                .query
                .update(cx, |input, cx| input.prefill(&saved.query, cx));
            self.search.kind = saved.kind;
            self.search.highlighted = saved.highlighted;
            // Use the existing request token to displace any shortcut reply.
            // Defer this until ordinary search is opened, not while reading the timetable.
            self.begin_search(Duration::ZERO, cx);
        }
        self.show_search(window, cx);
    }

    fn show_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.calendar = None;
        self.search_open = true;
        self.search_scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.changed(window, cx);
    }

    fn close_search(&mut self) {
        self.search_open = false;
        self.related_search = None;
        self.reveal_slot = true;
    }

    fn query_changed(&mut self, input: Entity<QueryInput>, _: &mut Window, cx: &mut Context<Self>) {
        if let Some(text) = input.read(cx).committed()
            && self.search.query != text
        {
            self.search.query = text.to_owned();
            self.begin_search(SearchRequest::TYPING_DEBOUNCE, cx);
        }
    }

    fn begin_search(&mut self, delay: Duration, cx: &mut Context<Self>) {
        // Dropping the task cancels a superseded debounce. Once dispatched,
        // fake work can complete out of order; only core may accept a token.
        self.debounce.take();
        if let Some(request) = self.search.begin() {
            let executor = cx.background_executor().clone();
            self.debounce = Some(cx.spawn(async move |this, cx| {
                executor.timer(delay).await;
                let _ = this.update(cx, |this, cx| {
                    this.trace(format_args!(
                        "dispatch {} {:?}",
                        request.kind.map_or("all", TargetType::api_name),
                        request.query
                    ));
                    let executor = cx.background_executor().clone();
                    let service = this.service.clone();
                    let work = executor.clone().spawn(async move {
                        let result = if let Some(service) = service {
                            if matches!(service, ScheduleService::WireReplay(_))
                                && request.kind == Some(TargetType::Lecturer)
                            {
                                // Exercise a shortcut reply that arrives after ordinary search resumes.
                                executor.timer(Duration::from_secs(3)).await;
                            }
                            service.search(&request).await
                        } else {
                            executor.timer(search::delay(&request)).await;
                            search::respond(&request)
                        };
                        (request, result)
                    });
                    cx.spawn(async move |this, cx| {
                        let (request, result) = work.await;
                        let _ = this.update(cx, |this, cx| {
                            let query = request.query.clone();
                            let kind = request.kind.map_or("all", TargetType::api_name);
                            let succeeded = result.is_ok();
                            let accepted = this.search.finish(request, result);
                            if succeeded && accepted {
                                this.save_profile();
                            }
                            this.trace(format_args!("completion {kind} {accepted} {query:?}"));
                            if accepted {
                                this.trace_search();
                                cx.notify();
                            }
                        });
                    })
                    .detach();
                });
            }));
        }
        self.trace_search();
        cx.notify();
    }

    fn open_target(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        let week = self
            .related_search
            .take()
            .filter(|(kind, _)| *kind == target.kind)
            .map(|(_, week)| week);
        self.open_target_on_week(target, week, window, cx);
    }

    fn open_target_on_week(
        &mut self,
        target: Target,
        week: Option<WeekStart>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let current = self.schedule.week().snapshot.target.key();
        let wanted = target.key();
        if self.service.is_some() {
            self.schedule.select_public(
                target.clone(),
                week.unwrap_or_else(|| self.current_schedule_week()),
            );
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        } else if current != wanted {
            let Some(mut next) = self.fixtures.remove(&wanted) else {
                return;
            };
            if let Some(week) = week {
                next.show_date(week.date());
            } else {
                next.show_week(1);
            }
            next.selected = None;
            next.detail = Detail::Closed;
            self.fixtures
                .insert(current, std::mem::replace(&mut self.schedule, next));
            self.scroll.set_offset(gpui::point(px(0.), px(0.)));
        }
        self.search.highlighted = Some(wanted);
        self.search.profile.select(target.clone());
        self.editing = None;
        self.save_profile();
        self.search_open = false;
        self.reveal_slot = true;
        self.trace(format_args!(
            "target {} {}",
            target.kind.api_name(),
            target.name
        ));
        self.changed(window, cx);
    }

    fn begin_public_week(&mut self, manual: bool, cx: &mut Context<Self>) {
        let Some(service) = self.service.clone() else {
            return;
        };
        let snapshot = &self.schedule.week().snapshot;
        let key = snapshot.key();
        if snapshot.target.id <= 0
            || (self.requested_week == Some(key) && (!manual || self.search.state.week_pending()))
        {
            return;
        }
        self.requested_week = Some(key);
        let force_network = manual || key.week >= self.current_schedule_week();
        let Some(request) = self.search.state.begin_week(key, None, force_network) else {
            return;
        };
        let target = snapshot.target.clone();
        self.trace(format_args!(
            "public-week loading {} {}",
            key.target.id,
            key.week.date()
        ));
        let executor = cx.background_executor().clone();
        let cache = self.public_cache.clone().filter(|_| !manual);
        cx.spawn(async move |this, cx| {
            if let Some(path) = cache {
                let cached = executor
                    .spawn(async move { ScheduleStore::new(path).read_week(key).ok().flatten() })
                    .await;
                if let Some(cached) = cached {
                    let _ = this.update(cx, |this, cx| {
                        if this.search.state.apply_week_cache(request, cached)
                            && let Some(week) = this.search.state.visible_week()
                        {
                            this.schedule.replace_current(week.week.clone());
                            this.trace(format_args!(
                                "public-week {} {} cache",
                                key.target.id,
                                key.week.date()
                            ));
                            cx.notify();
                        }
                    });
                    // A historical cache hit consumes this request; no network
                    // work is needed even if navigation superseded the cache read.
                    if !force_network {
                        return;
                    }
                }
            }
            let timer = executor.clone();
            let result = executor
                .spawn(async move {
                    if matches!(service, ScheduleService::WireReplay(_))
                        && target.id == 701
                        && key.week.date().day() == 5
                    {
                        let delay =
                            if !manual && matches!(service, ScheduleService::WireReplay(Some(_))) {
                                2500
                            } else {
                                1000
                            };
                        timer.timer(Duration::from_millis(delay)).await;
                    } else if matches!(service, ScheduleService::WireReplay(Some(_)))
                        && target.id == 701
                        && key.week.date().day() == 12
                    {
                        timer.timer(Duration::from_millis(2500)).await;
                    }
                    service.week(target, key.week).await
                })
                .await;
            let _ = this.update(cx, |this, cx| {
                if !this.search.state.finish_week(request, result) {
                    this.trace(format_args!("public-week stale"));
                    return;
                }
                if let Some(week) = this.search.state.visible_week() {
                    let current = this.current_schedule_week();
                    if this.public_cache.is_some()
                        && current.retains(key.week)
                        && this.search.state.week_error().is_none()
                        && let Some(save) = &this.save
                    {
                        let _ = save.send(profile::Save::Week(week.week.clone(), current));
                    }
                    this.schedule.replace_current(week.week.clone());
                }
                this.trace(format_args!(
                    "public-week {} {} {}",
                    key.target.id,
                    key.week.date(),
                    if this.search.state.week_error().is_some() {
                        "error"
                    } else {
                        "ready"
                    }
                ));
                this.trace_state();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn public_refresh_button(&self, cx: &mut Context<Self>) -> Option<Stateful<Div>> {
        self.service.as_ref()?;
        let enabled =
            self.schedule.week().snapshot.target.id > 0 && !self.search.state.week_pending();
        Some(
            button("refresh-public-week", "Обновить · Ctrl+R", enabled)
                .h(px(18.))
                .when(enabled, |button| {
                    button.on_click(cx.listener(|this, _, _, cx| this.begin_public_week(true, cx)))
                }),
        )
    }

    fn public_week_notice(&self, cx: &mut Context<Self>) -> Option<Div> {
        self.service.as_ref()?;
        let snapshot = &self.schedule.week().snapshot;
        let visible = self
            .search
            .state
            .visible_week()
            .filter(|visible| visible.week.key() == snapshot.key());
        let cached = visible
            .is_some_and(|visible| visible.source == mpei_core::schedule::ScheduleSource::Cache);
        let pending = self.search.state.week_pending();
        let failed = self.search.state.week_error().is_some();
        let freshness = if cached || (visible.is_some() && (pending || failed)) {
            snapshot
                .fetched_at_moscow()
                .map(|time| {
                    format!(
                        " · {:02}.{:02} {:02}:{:02} МСК",
                        time.day(),
                        time.month() as u8,
                        time.hour(),
                        time.minute()
                    )
                })
                .unwrap_or_default()
        } else {
            String::new()
        };
        let message = if snapshot.target.id <= 0 {
            "Найдите свою группу через поиск."
        } else if cached && failed {
            "Кеш · не удалось обновить"
        } else if cached && pending {
            "Кеш · обновляем расписание…"
        } else if pending && visible.is_some() {
            "Обновляем расписание…"
        } else if pending {
            "Загружаем расписание…"
        } else if failed && visible.is_some() {
            "Не удалось обновить расписание."
        } else if failed {
            "Не удалось загрузить расписание."
        } else if snapshot.days.iter().all(|day| day.lessons.is_empty()) {
            if cached {
                "Кеш · на эту неделю занятий нет."
            } else {
                "На эту неделю занятий нет."
            }
        } else if cached {
            "Кеш · сохранённое расписание"
        } else {
            return None;
        };
        Some(
            div()
                .flex()
                .gap(px(8.))
                .items_center()
                .text_size(px(13.))
                .text_color(rgb(MUTED))
                .child(format!("{message}{freshness}"))
                .children(failed.then(|| {
                    button("retry-public-week", "Повторить", true)
                        .on_click(cx.listener(|this, _, _, cx| this.begin_public_week(true, cx)))
                })),
        )
    }

    fn save_profile(&self) {
        if let Some(save) = &self.save {
            let _ = save.send(profile::Save::Profile(self.search.profile.clone()));
        }
    }

    fn trace_profile(&self) {
        if self.trace.is_none() {
            return;
        }
        let profile = &self.search.profile;
        let faves = profile
            .favorites()
            .iter()
            .map(|f| f.name())
            .collect::<Vec<_>>()
            .join("|");
        let recent = profile
            .recent()
            .iter()
            .map(|t| t.name.as_str())
            .collect::<Vec<_>>()
            .join("|");
        self.trace(format_args!(
            "profile favorites=[{faves}] recent=[{recent}] selected={}",
            profile.selected().map_or("-", |t| t.name.as_str())
        ));
    }

    fn toggle_favorite(&mut self, target: Target, window: &mut Window, cx: &mut Context<Self>) {
        if self.editing == Some(target.key()) {
            self.editing = None;
        }
        self.search.profile.toggle_favorite(target);
        self.begin_search(Duration::ZERO, cx);
        self.save_profile();
        self.changed(window, cx);
    }

    fn edit_alias(&mut self, key: TargetKey, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(favorite) = self
            .search
            .profile
            .favorites()
            .iter()
            .find(|f| f.target.key() == key)
        {
            let initial = if favorite.name() == favorite.target.name {
                ""
            } else {
                favorite.name()
            };
            self.alias.update(cx, |input, cx| {
                input.set_alias(initial, "Название избранного", cx)
            });
            self.editing = Some(key);
            self.changed(window, cx);
        }
    }

    fn save_alias(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(key) = self.editing
            && let Some(value) = self.alias.read(cx).committed()
        {
            self.search.profile.rename_favorite(key, value);
            self.editing = None;
            // Saved names affect core ranking, not just the favorites lane.
            self.begin_search(Duration::ZERO, cx);
            self.save_profile();
            self.changed(window, cx);
        }
    }

    fn target_row(
        &self,
        lane: &'static str,
        i: usize,
        target: &Target,
        title: &str,
        reveal: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let target_key = target.key();
        let in_result = self
            .search
            .state
            .search_results()
            .iter()
            .any(|t| t.key() == target_key);
        let in_favorite = self
            .search
            .favorites()
            .iter()
            .any(|f| f.target.key() == target_key);
        let active = self.search.highlighted == Some(target_key)
            && lane
                == if in_result {
                    "result"
                } else if in_favorite {
                    "favorite"
                } else {
                    "recent"
                };
        let target = target.clone();
        let favorite = self
            .search
            .profile
            .favorites()
            .iter()
            .any(|f| f.target.key() == target.key());
        let week_target = target.clone();
        let toggle_target = target.clone();
        let key = target.key();
        let scroll = self.search_scroll.clone();
        div()
            .when(active && reveal, |row| {
                row.on_children_prepainted(move |children, window, _| {
                    let Some(bounds) = children.first() else {
                        return;
                    };
                    let viewport = scroll.bounds();
                    let delta = if bounds.top() < viewport.top() {
                        viewport.top() - bounds.top()
                    } else if bounds.bottom() > viewport.bottom() {
                        viewport.bottom() - bounds.bottom()
                    } else {
                        return;
                    };
                    let offset = scroll.offset();
                    scroll.set_offset(gpui::point(offset.x, offset.y + delta));
                    window.refresh();
                })
            })
            .id((lane, i))
            .child(
                div()
                    .id(i)
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .h(px(45.))
                    .px(px(8.))
                    .rounded_md()
                    .bg(rgb(if active { SELECTED } else { PANEL }))
                    .child(
                        div()
                            .id("open")
                            .flex_1()
                            .h_full()
                            .min_w_0()
                            .flex()
                            .items_center()
                            .justify_between()
                            .gap(px(8.))
                            .px(px(4.))
                            .cursor_pointer()
                            .rounded_md()
                            .hover(|style| style.bg(rgb(0x415879)))
                            .child(
                                div()
                                    .text_size(px(16.))
                                    .min_w_0()
                                    .truncate()
                                    .child(title.to_owned()),
                            )
                            .child(div().text_size(px(13.)).text_color(rgb(MUTED)).child(
                                match target.kind {
                                    TargetType::Group => "Группа",
                                    TargetType::Lecturer => "Преподаватель",
                                    TargetType::Room => "Аудитория",
                                    TargetType::Person => "Персона",
                                },
                            ))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.open_target(week_target.clone(), window, cx)
                            })),
                    )
                    .when(lane == "favorite", |row| {
                        row.child(button("rename", "Имя", true).on_click(
                            cx.listener(move |this, _, window, cx| {
                                this.edit_alias(key, window, cx)
                            }),
                        ))
                    })
                    .child(
                        button(
                            "favorite-toggle",
                            if favorite {
                                "Убрать"
                            } else {
                                "В избранное"
                            },
                            true,
                        )
                        .w(px(100.))
                        .flex_shrink_0()
                        .on_click(cx.listener(
                            move |this, _, window, cx| {
                                this.toggle_favorite(toggle_target.clone(), window, cx)
                            },
                        )),
                    ),
            )
    }

    fn search_view(&self, reveal: bool, cx: &mut Context<Self>) -> Stateful<Div> {
        let status = if self.search.state.search_pending() {
            "Ищем расписания…"
        } else if self.search.state.search_error().is_some() {
            "Поиск недоступен. Измените запрос или выберите другой тип."
        } else if self.search.offline {
            "Поиск недоступен. Показаны результаты из локального списка."
        } else if self.search.query.trim().is_empty() {
            if self.service.is_some() {
                "Введите название или код группы, преподавателя или аудитории."
            } else {
                "Введите название или код. Например, ТЕСТ-01 или Т-206."
            }
        } else if self.search.state.search_results().is_empty() {
            "Ничего не найдено."
        } else {
            "↑ ↓ выбрать   ·   Enter открыть"
        };
        div()
            .id("target-search")
            .flex()
            .flex_col()
            .items_center()
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.search_scroll)
            .p(px(20.))
            .child(
                div()
                    .w_full()
                    .max_w(px(680.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(
                        div()
                            .flex()
                            .justify_between()
                            .items_center()
                            .child(
                                div()
                                    .text_size(px(22.))
                                    .font_weight(FontWeight::BOLD)
                                    .child("Найти расписание"),
                            )
                            .when(self.search.profile.selected().is_some(), |line| {
                                line.child(
                                    button("back-to-timetable", "К расписанию", true).on_click(
                                        cx.listener(|this, _, window, cx| {
                                            this.close_search();
                                            this.changed(window, cx);
                                        }),
                                    ),
                                )
                            }),
                    )
                    .child(self.query.clone())
                    .child(
                        div().flex().gap(px(6.)).children(
                            [
                                (None, "Все"),
                                (Some(TargetType::Group), "Группы"),
                                (Some(TargetType::Lecturer), "Преподаватели"),
                                (Some(TargetType::Room), "Аудитории"),
                            ]
                            .into_iter()
                            .enumerate()
                            .map(|(i, (kind, name))| {
                                button(("search-filter", i), name, true)
                                    .when(self.search.kind == kind, |b| b.bg(rgb(TAB_ACTIVE)))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.search.kind = kind;
                                        this.query.read(cx).focus.focus(window);
                                        this.begin_search(Duration::ZERO, cx);
                                    }))
                            }),
                        ),
                    )
                    .child(
                        div()
                            .text_size(px(13.))
                            .text_color(rgb(if self.search.offline { 0xffc28c } else { MUTED }))
                            .child(status),
                    )
                    .when_some(self.editing, |body, _| {
                        body.child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(5.))
                                .child(
                                    div()
                                        .text_size(px(13.))
                                        .child("Имя избранного · пустое поле вернёт исходное имя"),
                                )
                                .child(self.alias.clone())
                                .child(
                                    div()
                                        .flex()
                                        .gap(px(8.))
                                        .child(button("save-alias", "Сохранить", true).on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.save_alias(window, cx)
                                            }),
                                        ))
                                        .child(button("cancel-alias", "Отмена", true).on_click(
                                            cx.listener(|this, _, window, cx| {
                                                this.editing = None;
                                                this.changed(window, cx);
                                            }),
                                        )),
                                ),
                        )
                    })
                    .children(self.search.state.search_results().iter().enumerate().map(
                        |(i, target)| {
                            self.target_row("result", i, target, &target.name, reveal, cx)
                        },
                    ))
                    .when(!self.search.favorites().is_empty(), |body| {
                        body.child(
                            div()
                                .text_size(px(17.))
                                .font_weight(FontWeight::BOLD)
                                .child("Избранное"),
                        )
                        .children(
                            self.search
                                .favorites()
                                .into_iter()
                                .enumerate()
                                .map(|(i, favorite)| {
                                    self.target_row(
                                        "favorite",
                                        i,
                                        &favorite.target,
                                        favorite.name(),
                                        reveal,
                                        cx,
                                    )
                                }),
                        )
                    })
                    .when(self.search.recent().next().is_some(), |body| {
                        body.child(
                            div()
                                .text_size(px(17.))
                                .font_weight(FontWeight::BOLD)
                                .child("Недавние"),
                        )
                        .children(self.search.recent().enumerate().map(|(i, target)| {
                            self.target_row("recent", i, target, &target.name, reveal, cx)
                        }))
                    }),
            )
    }

    fn bars_view(&self, window: &Window) -> Div {
        div()
            .bg(rgb(PANEL))
            .p(px(12.))
            .rounded_md()
            .flex()
            .flex_col()
            .items_start()
            .gap(px(6.))
            .child(div().font_weight(FontWeight::BOLD).child("БАРС"))
            .child(
                div()
                    .text_size(px(13.))
                    .text_color(rgb(MUTED))
                    .child("Вход и оценки доступны на сайте МЭИ. Приложение не входит в аккаунт."),
            )
            .child(
                button("open-bars-browser", "Открыть БАРС в браузере", true)
                    .track_focus(&self.bars_browser_focus)
                    .when(self.bars_browser_focus.is_focused(window), |button| {
                        button.bg(rgb(TAB_ACTIVE))
                    })
                    .on_click(|_, _, cx| cx.open_url(mpei_core::bars::BROWSER_START)),
            )
    }

    fn tab_bar(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .gap(px(6.))
            .children(
                self.tabs()
                    .iter()
                    .copied()
                    .enumerate()
                    .map(|(index, (id, name))| {
                        button(id, name, true)
                            .w(px(100.))
                            .bg(rgb(if self.active == index {
                                TAB_ACTIVE
                            } else {
                                PANEL
                            }))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.select_tab(index);
                                this.changed(window, cx);
                            }))
                    }),
            )
    }

    fn trace_refresh(&self) {
        if let Some(state) = self.refresh.as_ref().and_then(refresh::Refresh::status) {
            self.trace(format_args!("refresh {}", state.trace()));
        }
    }

    fn begin_refresh(&mut self, cx: &mut Context<Self>) {
        let Some((request, response)) = self.refresh.as_mut().and_then(refresh::Refresh::begin)
        else {
            return;
        };
        self.trace_refresh();
        let executor = cx.background_executor().clone();
        let task = executor.clone().spawn(async move {
            executor.timer(Duration::from_millis(1500)).await;
            response
        });
        cx.spawn(async move |this, cx| {
            let response = task.await;
            let _ = this.update(cx, |this, cx| {
                let Some(refresh) = &mut this.refresh else {
                    return;
                };
                match refresh.finish(request, response) {
                    refresh::Completion::Stale => {
                        this.trace(format_args!("refresh stale result ignored"));
                        return;
                    }
                    refresh::Completion::Failed => {}
                    refresh::Completion::Applied(week) => this.schedule.replace_current(week),
                }
                this.trace_refresh();
                this.trace_state();
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn refresh_bar(&self, cx: &mut Context<Self>) -> Option<Div> {
        let refresh = self.refresh.as_ref()?;
        let state = refresh.status()?;
        let tone = match state {
            refresh::Status::Failed => 0x422934,
            refresh::Status::Synchronized => 0x17413d,
            _ => PANEL,
        };
        let pending = state == refresh::Status::Checking;
        Some(
            div()
                .h(px(18.))
                .flex_1()
                .min_w_0()
                .px(px(8.))
                .bg(rgb(tone))
                .rounded_md()
                .flex()
                .items_center()
                .justify_between()
                .text_size(px(11.))
                .child(state.description())
                .child(
                    button(
                        "refresh",
                        if pending {
                            "Обновление…"
                        } else if state == refresh::Status::Failed {
                            "Повторить · F5"
                        } else {
                            "Обновить · F5"
                        },
                        !pending,
                    )
                    .h(px(18.))
                    .text_size(px(11.))
                    .when(!pending, |button| {
                        button.on_click(cx.listener(|me, _, _, cx| me.begin_refresh(cx)))
                    }),
                ),
        )
    }

    fn open_calendar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.calendar = Some(Calendar::from_week(
            self.schedule.week().snapshot.week.date(),
        ));
        self.focus.focus(window);
        self.calendar_changed(cx);
    }

    fn calendar_changed(&self, cx: &mut Context<Self>) {
        if let Some(calendar) = self.calendar {
            self.trace(format_args!("calendar {}", calendar.selected));
        }
        cx.notify();
    }

    fn confirm_calendar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(calendar) = self.calendar.take() {
            self.schedule.show_date(calendar.selected);
            self.reveal_slot = true;
            self.changed(window, cx);
        }
    }

    fn calendar_view(&self, calendar: Calendar, cx: &mut Context<Self>) -> Div {
        div().p(px(16.)).child(
            div()
                .w(px(350.))
                .p(px(12.))
                .bg(rgb(PANEL))
                .rounded_lg()
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(17.))
                        .font_weight(FontWeight::BOLD)
                        .child("Выбор даты"),
                )
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .items_center()
                        .child(
                            button("calendar-prev", "‹", true)
                                .w(px(42.))
                                .on_click(cx.listener(|me, _, _, cx| {
                                    if let Some(calendar) = &mut me.calendar {
                                        calendar.step_month(false);
                                    }
                                    me.calendar_changed(cx);
                                })),
                        )
                        .child(calendar.title())
                        .child(button("calendar-next", "›", true).w(px(42.)).on_click(
                            cx.listener(|me, _, _, cx| {
                                if let Some(calendar) = &mut me.calendar {
                                    calendar.step_month(true);
                                }
                                me.calendar_changed(cx);
                            }),
                        )),
                )
                .child(div().flex().gap(px(4.)).children(DAYS.map(|day| {
                    div()
                        .flex()
                        .justify_center()
                        .w(px(42.))
                        .text_size(px(12.))
                        .text_color(rgb(MUTED))
                        .child(day)
                })))
                .children(calendar.cells().map(|row| {
                    div().flex().gap(px(4.)).children(row.map(|date| {
                        if let Some(date) = date {
                            button(
                                ("calendar-day", date.day() as usize),
                                date.day().to_string(),
                                true,
                            )
                            .w(px(42.))
                            .when(date == calendar.selected, |b| b.bg(rgb(SELECTED)))
                            .on_click(cx.listener(move |me, _, _, cx| {
                                if let Some(calendar) = &mut me.calendar {
                                    calendar.selected = date;
                                }
                                me.calendar_changed(cx);
                            }))
                            .into_any_element()
                        } else {
                            div().w(px(42.)).h(px(31.)).into_any_element()
                        }
                    }))
                }))
                .child(
                    div()
                        .flex()
                        .gap(px(6.))
                        .child(
                            button("calendar-cancel", "Отмена", true).on_click(cx.listener(
                                |me, _, window, cx| {
                                    me.calendar = None;
                                    me.changed(window, cx);
                                },
                            )),
                        )
                        .child(
                            button("calendar-confirm", "Открыть неделю", true)
                                .bg(rgb(TAB_ACTIVE))
                                .on_click(
                                    cx.listener(|me, _, window, cx| {
                                        me.confirm_calendar(window, cx)
                                    }),
                                ),
                        ),
                ),
        )
    }

    fn week_bar(&self, cx: &mut Context<Self>) -> Div {
        let week = self.schedule.week().snapshot.week;
        let first = week.date();
        let last = week.sunday();
        let label = format!(
            "{:02}.{:02} – {:02}.{:02}.{}",
            first.day(),
            u8::from(first.month()),
            last.day(),
            u8::from(last.month()),
            last.year()
        );
        let can_prev = self.schedule.can_step_week(-1);
        let can_next = self.schedule.can_step_week(1);
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(
                button("open-calendar", format!("{label} ▾"), true)
                    .text_size(px(17.))
                    .font_weight(FontWeight::BOLD)
                    .on_click(cx.listener(|this, _, window, cx| this.open_calendar(window, cx))),
            )
            .child(
                div()
                    .flex()
                    .gap(px(6.))
                    .child(
                        button("prev", "‹ Пред.", can_prev)
                            .w(px(80.))
                            .when(can_prev, |b| {
                                b.on_click(cx.listener(|this, _, window, cx| {
                                    this.schedule.step_week(-1);
                                    this.changed(window, cx);
                                }))
                            }),
                    )
                    .child(
                        button("today", "Сегодня", true)
                            .w(px(80.))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.show_today();
                                this.changed(window, cx);
                            })),
                    )
                    .child(
                        button("next", "След. ›", can_next)
                            .w(px(80.))
                            .when(can_next, |b| {
                                b.on_click(cx.listener(|this, _, window, cx| {
                                    this.schedule.step_week(1);
                                    this.changed(window, cx);
                                }))
                            }),
                    ),
            )
    }

    fn grid(&self, wide: bool, reveal: Option<usize>, cx: &mut Context<Self>) -> Div {
        let week = self.schedule.week();
        let clock = self
            .service
            .as_ref()
            .map_or(self.schedule.clock, |service| {
                MoscowScheduleTime::from_instant(service.now())
            });
        let today = clock.day_in(week.snapshot.week);
        let header = div()
            .flex()
            .h(px(30.))
            .child(gutter("Время".into(), 30.))
            .children(week.snapshot.days.iter().enumerate().map(|(day, date)| {
                let date = date.date;
                column()
                    .flex()
                    .items_center()
                    .justify_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .bg(rgb(if today == Some(day) { TODAY } else { PANEL }))
                    .child(format!(
                        "{} {:02}.{:02}",
                        DAYS[day],
                        date.day(),
                        u8::from(date.month())
                    ))
            }));
        div()
            .rounded_md()
            .border_1()
            .border_color(rgb(BORDER))
            .overflow_hidden()
            .child(header)
            .when_some(reveal, |grid, row_index| {
                let scroll = self.scroll.clone();
                let revision = self.scroll_revision.clone();
                grid.on_children_prepainted(move |children, window, _| {
                    let Some(row) = children.get(row_index + 1) else {
                        return;
                    };
                    reveal_in_scroll(&scroll, &revision, row.top(), row.bottom(), window);
                })
            })
            .children(week.rows.iter().enumerate().map(|(row_index, row)| {
                let time = row.period.map_or_else(
                    || row.start.clone(),
                    |period| format!("{period} · {}", row.start),
                );
                div()
                    .flex()
                    .h(px(48.))
                    .border_t_1()
                    .border_color(rgb(BORDER))
                    .child(gutter(time, 47.))
                    .children(row.cells.iter().enumerate().map(|(day, lessons)| {
                        let progress = lessons.iter().find_map(|lesson| {
                            clock.lesson_progress(week.snapshot.week, day, lesson)
                        });
                        self.cell((row_index, day), lessons, wide, progress, cx)
                    }))
            }))
    }

    fn cell(
        &self,
        slot: Slot,
        lessons: &[Lesson],
        wide: bool,
        progress: Option<f32>,
        cx: &mut Context<Self>,
    ) -> Div {
        let Some(lesson) = lessons.first() else {
            return column().bg(rgb(BACKGROUND));
        };
        let name = if let Some(alias) = self.search.profile.subject_alias(&lesson.name) {
            alias.to_owned()
        } else if wide || lesson.name.chars().count() <= 13 {
            lesson.name.clone()
        } else {
            self.search.profile.compact_subject(&lesson.name)
        };
        let more = lessons.len().saturating_sub(1);
        let selected = self.schedule.selected == Some(slot);
        let fill = if selected { SELECTED } else { OCCUPIED };
        column().overflow_hidden().child(
            div()
                .id(("slot", slot.0 * 7 + slot.1))
                .relative()
                .size_full()
                .bg(rgb(fill))
                .cursor_pointer()
                .hover(|style| style.bg(rgb(if selected { SELECTED } else { 0x304c67 })))
                .px(px(5.))
                .py(px(2.))
                .flex()
                .flex_col()
                .text_size(px(11.))
                .line_height(px(14.))
                .child(
                    div()
                        .flex()
                        .gap(px(3.))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .truncate()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(name),
                        )
                        .when(more != 0, |row| {
                            row.child(
                                div()
                                    .flex_shrink_0()
                                    .text_color(rgb(0xbde9ff))
                                    .child(format!("+{more}")),
                            )
                        }),
                )
                .child(div().truncate().text_color(rgb(MUTED)).child(format!(
                    "{}{}",
                    kind(lesson, false),
                    if lesson.room.is_empty() {
                        String::new()
                    } else {
                        format!(" · {}", lesson.room)
                    }
                )))
                .child(
                    div()
                        .truncate()
                        .text_color(rgb(MUTED))
                        .child(format!("{}–{}", lesson.start, lesson.end)),
                )
                .when_some(progress, |cell, fraction| {
                    cell.child(
                        div()
                            .absolute()
                            .bottom_0()
                            .left_0()
                            .h(px(3.))
                            .w(relative(fraction))
                            .bg(rgb(LESSON_PROGRESS)),
                    )
                })
                .on_click(cx.listener(move |this, _, window, cx| {
                    let previous = this.schedule.detail;
                    this.schedule.open_slot(slot);
                    this.lesson_panel_opened(previous);
                    this.changed(window, cx);
                })),
        )
    }

    fn related_schedule(&self, value: &str, kind: TargetType) -> Option<RelatedSchedule> {
        if self.service.is_some() {
            let query = value.trim();
            (matches!(kind, TargetType::Room | TargetType::Lecturer) && !query.is_empty()).then(
                || RelatedSchedule::Search {
                    query: query.to_owned(),
                    kind,
                },
            )
        } else {
            related_target(value, kind).map(RelatedSchedule::Fixture)
        }
    }

    fn follow_related(
        &mut self,
        related: RelatedSchedule,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let week = self.schedule.week().snapshot.week;
        match related {
            RelatedSchedule::Fixture(target) => {
                self.open_target_on_week(target, Some(week), window, cx);
            }
            RelatedSchedule::Search { query, kind } => {
                if self.ordinary_search.is_none() {
                    self.ordinary_search = Some(OrdinarySearch {
                        query: self.search.query.clone(),
                        kind: self.search.kind,
                        highlighted: self.search.highlighted,
                    });
                }
                self.related_search = Some((kind, week));
                self.search.kind = Some(kind);
                self.search.query = self.query.update(cx, |input, cx| input.prefill(&query, cx));
                self.search.highlighted = None;
                self.begin_search(Duration::ZERO, cx);
                self.show_search(window, cx);
            }
        }
    }

    fn related_field(
        &self,
        label: &str,
        value: &str,
        kind: TargetType,
        cx: &mut Context<Self>,
    ) -> Div {
        let text = format!("{label}: {}", if value.is_empty() { "—" } else { value });
        let Some(related) = self.related_schedule(value, kind) else {
            return div().child(text);
        };
        let focus = if kind == TargetType::Room {
            &self.room_link_focus
        } else {
            &self.lecturer_link_focus
        };
        div().child(
            div()
                .id(if kind == TargetType::Room {
                    "related-room"
                } else {
                    "related-lecturer"
                })
                .track_focus(focus)
                .cursor_pointer()
                .underline()
                .text_color(rgb(0x9acaec))
                .focus(|style| style.bg(rgb(TAB_ACTIVE)))
                .hover(|style| style.text_color(rgb(TEXT)))
                .child(text)
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.follow_related(related.clone(), window, cx);
                })),
        )
    }

    fn open_subject_alias(&mut self, window: &mut Window, cx: &mut Context<Self>) -> bool {
        if self.active != 0 || self.search_open || self.calendar.is_some() || self.service.is_none()
        {
            return false;
        }
        let (Some(slot), Detail::Lesson(index)) = (self.schedule.selected, self.schedule.detail)
        else {
            return false;
        };
        let subject = &self.schedule.lessons(slot)[index].name;
        if subject.trim().is_empty() {
            return false;
        }
        let subject = subject.clone();
        let initial = self.search.profile.subject_alias(&subject).unwrap_or("");
        self.alias.update(cx, |input, cx| {
            input.set_alias(initial, "Название предмета", cx)
        });
        self.trace(format_args!("subject-alias editing {subject:?}"));
        self.trace(format_args!("subject-alias value {initial:?}"));
        self.subject_editing = Some(subject);
        self.changed(window, cx);
        true
    }

    fn finish_subject_alias(&mut self, save: bool, window: &mut Window, cx: &mut Context<Self>) {
        if save {
            let (Some(subject), Some(alias)) = (
                self.subject_editing.as_deref(),
                self.alias.read(cx).committed(),
            ) else {
                return;
            };
            self.search.profile.set_subject_alias(subject, alias);
            self.trace(format_args!(
                "subject-alias saved {subject:?} {:?}",
                self.search.profile.subject_alias(subject)
            ));
            self.save_profile();
        }
        self.subject_editing = None;
        self.reveal_slot = true;
        self.changed(window, cx);
    }

    fn subject_alias_view(&self, subject: &str, cx: &mut Context<Self>) -> Stateful<Div> {
        div()
            .id("subject-alias-editor")
            .flex()
            .flex_col()
            .items_center()
            .overflow_y_scroll()
            .p(px(20.))
            .child(
                div()
                    .w_full()
                    .max_w(px(680.))
                    .flex()
                    .flex_col()
                    .gap(px(12.))
                    .child(div().text_size(px(22.)).child("Название предмета"))
                    .child(div().text_color(rgb(MUTED)).child(subject.to_owned()))
                    .child(self.alias.clone())
                    .child("Оставьте поле пустым, чтобы вернуть обычное название в расписании.")
                    .child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .child(button("save-subject-alias", "Сохранить", true).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.finish_subject_alias(true, window, cx);
                                }),
                            ))
                            .child(button("cancel-subject-alias", "Отмена", true).on_click(
                                cx.listener(|this, _, window, cx| {
                                    this.finish_subject_alias(false, window, cx);
                                }),
                            )),
                    ),
            )
    }

    fn copy_timetable_selection(&self, only_open_lesson: bool, cx: &mut Context<Self>) {
        let Some(slot) = self.schedule.selected else {
            return;
        };
        let Some(day) = self.schedule.week().snapshot.days.get(slot.1) else {
            return;
        };
        let lessons = self.schedule.lessons(slot);
        let copied = if only_open_lesson {
            let Detail::Lesson(index) = self.schedule.detail else {
                return;
            };
            let Some(lesson) = lessons.get(index) else {
                return;
            };
            std::slice::from_ref(lesson)
        } else {
            lessons
        };
        if let Some(text) = clipboard::slot_text(day.date, copied) {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text));
        }
    }

    fn details(&self, wide: bool, cx: &mut Context<Self>) -> Div {
        let panel = div()
            .bg(rgb(PANEL))
            .border_1()
            .border_color(rgb(BORDER))
            .rounded_md()
            .p(px(12.))
            .flex()
            .flex_col()
            .gap(px(if wide { 7. } else { 5. }))
            .text_size(px(13.));
        let Some(slot) = self.schedule.selected else {
            return panel
                .child(div().font_weight(FontWeight::SEMIBOLD).child("Занятие"))
                .child(
                    div()
                        .text_color(rgb(MUTED))
                        .child("Выберите занятие в расписании."),
                );
        };
        let lessons = self.schedule.lessons(slot);
        let date = self.schedule.week().snapshot.days[slot.1].date;
        let date = format!(
            "{:02}.{:02}.{}",
            date.day(),
            u8::from(date.month()),
            date.year()
        );
        let selected = self.schedule.detail;
        let title = match selected {
            Detail::Closed => "Занятие",
            Detail::List(_) => "Занятия в это время",
            Detail::Lesson(_) => "Подробности",
        };
        let panel = panel.child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .gap(px(6.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                .when(selected != Detail::Closed, |row| {
                    row.child(
                        div()
                            .flex()
                            .gap(px(8.))
                            .when(
                                self.service.is_some() && matches!(selected, Detail::Lesson(_)),
                                |actions| {
                                    actions.child(
                                        button("edit-subject-alias", "Имя предмета · F2", true)
                                            .h(px(25.))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.open_subject_alias(window, cx);
                                            })),
                                    )
                                },
                            )
                            .child(
                                button(
                                    "back",
                                    if matches!(selected, Detail::Lesson(_)) && lessons.len() > 1 {
                                        "Назад"
                                    } else {
                                        "Закрыть"
                                    },
                                    true,
                                )
                                .h(px(25.))
                                .on_click(cx.listener(
                                    |this, _, window, cx| {
                                        this.close_lesson_panel();
                                        this.changed(window, cx);
                                    },
                                )),
                            ),
                    )
                }),
        );
        match selected {
            Detail::Closed => panel.child(
                div()
                    .text_color(rgb(MUTED))
                    .child("Нажмите Enter, чтобы открыть выбранное занятие."),
            ),
            Detail::List(active) => panel
                .child(div().text_color(rgb(MUTED)).child(format!(
                    "{date} · {}",
                    self.schedule.week().rows[slot.0].start
                )))
                .children(lessons.iter().enumerate().map(|(index, lesson)| {
                    button(("lesson", index), lesson.name.clone(), true)
                        .justify_start()
                        .when(index == active, |button| {
                            button
                                .bg(rgb(SELECTED))
                                .hover(|style| style.bg(rgb(SELECTED)))
                        })
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.schedule.detail = Detail::Lesson(index);
                            this.reveal_details = true;
                            this.changed(window, cx);
                        }))
                })),
            Detail::Lesson(index) => {
                let lesson = &lessons[index];
                let field = |label: &str, value: &str| {
                    div().child(format!(
                        "{label}: {}",
                        if value.is_empty() { "—" } else { value }
                    ))
                };
                panel
                    .child(
                        div()
                            .text_size(px(16.))
                            .font_weight(FontWeight::BOLD)
                            .child(lesson.name.clone()),
                    )
                    .child(div().text_color(rgb(MUTED)).child(format!(
                        "{date} · {}–{} · {}",
                        lesson.start,
                        lesson.end,
                        kind(lesson, true)
                    )))
                    .child(
                        div()
                            .flex()
                            .gap(px(7.))
                            .when(wide, |row| row.flex_col())
                            .child(
                                self.related_field("Аудитория", &lesson.room, TargetType::Room, cx)
                                    .when(!wide, |col| col.flex_1()),
                            )
                            .child(
                                self.related_field(
                                    "Преподаватель",
                                    &lesson.lecturer,
                                    TargetType::Lecturer,
                                    cx,
                                )
                                .when(!wide, |col| col.flex_1()),
                            ),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_wrap()
                            .items_center()
                            .justify_between()
                            .gap(px(4.))
                            .child(field("Группы", &lesson.groups.join(", ")))
                            .child(
                                button("copy-lesson", "Копировать", true)
                                    .h(px(18.))
                                    .on_click(cx.listener(|me, _, _, cx| {
                                        me.copy_timetable_selection(true, cx);
                                    })),
                            ),
                    )
            }
        }
    }
}

fn reveal_in_scroll(
    scroll: &ScrollHandle,
    revision: &Rc<Cell<u64>>,
    top: Pixels,
    bottom: Pixels,
    window: &mut Window,
) {
    let viewport = scroll.bounds();
    let delta = if top < viewport.top() {
        viewport.top() - top
    } else if bottom > viewport.bottom() {
        viewport.bottom() - bottom
    } else {
        return;
    };
    let offset = scroll.offset();
    let next = (offset.y + delta).clamp(-scroll.max_offset().height, px(0.));
    if next != offset.y {
        // The current frame already has the old offset baked into its layout.
        let scroll = scroll.clone();
        let revision = revision.clone();
        let expected = revision.get();
        window.on_next_frame(move |window, _| {
            // A newer interactive action (e.g. Close) invalidates this reveal.
            if revision.get() == expected {
                scroll.set_offset(gpui::point(offset.x, next));
                window.refresh();
            }
        });
    }
}

fn related_target(value: &str, kind: TargetType) -> Option<Target> {
    let mut matches = related_targets(value, kind, &search::targets());
    (matches.len() == 1).then(|| matches.remove(0))
}

fn column() -> Div {
    div()
        .flex_1()
        .min_w_0()
        .border_l_1()
        .border_color(rgb(BORDER))
}

fn gutter(label: String, height: f32) -> Div {
    div()
        .w(px(75.))
        .h(px(height))
        .flex_shrink_0()
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(PANEL))
        .text_size(px(12.))
        .text_color(rgb(MUTED))
        .child(label)
}

fn button(
    id: impl Into<gpui::ElementId>,
    label: impl Into<gpui::SharedString>,
    enabled: bool,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(31.))
        .px(px(8.))
        .rounded_md()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(13.))
        .bg(rgb(if enabled { BORDER } else { PANEL }))
        .text_color(rgb(if enabled { TEXT } else { MUTED }))
        .when(enabled, |button| {
            button.cursor_pointer().hover(|s| s.bg(rgb(0x415879)))
        })
        .child(label.into())
}

fn kind(lesson: &Lesson, full: bool) -> &str {
    // Match the native surface's fixture abbreviations; unrecognized API labels
    // are still displayed rather than discarded.
    match lesson.kind.as_str() {
        "лек" => "Лекция",
        "лб" if full => "Лабораторная",
        "лб" => "Лаб.",
        "пр" => "Практика",
        "" => "Занятие",
        other => other,
    }
}

impl Render for Timetable {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let dimensions = (u32::from(viewport.width), u32::from(viewport.height));
        let wide = dimensions.0 >= 1000;
        if self.viewport != dimensions {
            if self.viewport == (0, 0)
                && let Some(update) = &self.update
            {
                self.trace(format_args!("app-update window {}", update.version));
                if update.replacement_blocked {
                    self.trace(format_args!("app-update replacement blocked"));
                }
            }
            self.viewport = dimensions;
            self.reveal_slot = true;
            self.trace(format_args!(
                "render {} {} {}",
                dimensions.0,
                dimensions.1,
                if wide { "wide" } else { "compact" },
            ));
            if dimensions.0 > 0
                && dimensions.1 > 0
                && let Some((trust, stage, restored)) = self.update_startup.take()
            {
                cx.background_executor()
                    .spawn(async move {
                        if let Err(error) = release_install::mark_visible(trust, &stage, restored) {
                            eprintln!("Update startup receipt failed: {}", error.kind());
                        }
                    })
                    .detach();
            }
        }
        let reveal_result = std::mem::take(&mut self.reveal_result);
        let reveal_details = std::mem::take(&mut self.reveal_details) && !wide;
        let reveal = (std::mem::take(&mut self.reveal_slot) && !reveal_details)
            .then_some(self.schedule.selected)
            .flatten()
            .map(|(row, _)| row);
        div()
            .id("timetable")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(BACKGROUND))
            .text_color(rgb(TEXT))
            .child(
                div()
                    .px(px(16.))
                    .h(px(62.))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(rgb(BORDER))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(
                                div()
                                    .text_size(px(19.))
                                    .font_weight(FontWeight::BOLD)
                                    .child("МЭИ Лайт"),
                            )
                            .child(div().text_size(px(11.)).text_color(rgb(MUTED)).child(
                                if self.service.is_some() {
                                    "Расписание МЭИ"
                                } else {
                                    "Эксперимент GPUI · тестовые данные"
                                },
                            )),
                    )
                    .child(self.tab_bar(cx)),
            )
            .children(self.app_update_bar(cx))
            .child(if let Some(subject) = &self.subject_editing {
                self.subject_alias_view(subject, cx)
                    .flex_1()
                    .min_h_0()
                    .into_any_element()
            } else if self.active == 0 && self.search_open {
                self.search_view(reveal_result, cx)
                    .flex_1()
                    .min_h_0()
                    .into_any_element()
            } else if let Some(calendar) = self.calendar {
                self.calendar_view(calendar, cx)
                    .flex_1()
                    .min_h_0()
                    .into_any_element()
            } else {
                div()
                    .id("service-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .when(self.active == 0, |content| {
                        content.track_scroll(&self.scroll)
                    })
                    .p(px(16.))
                    .child(if self.active == 0 {
                        let grid = div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(8.))
                            .child(self.week_bar(cx))
                            .child(
                                div()
                                    .flex()
                                    .justify_between()
                                    .items_center()
                                    .h(px(18.))
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child(format!(
                                        "{} · Московское время",
                                        self.schedule.week().snapshot.target.name
                                    ))
                                    .when_some(self.refresh_bar(cx), |bar, refresh| {
                                        bar.gap(px(8.)).child(refresh)
                                    })
                                    .child(
                                        div()
                                            .flex()
                                            .items_center()
                                            .gap(px(8.))
                                            .children(self.public_refresh_button(cx))
                                            .child(
                                                button("open-search", "Поиск · Ctrl+F", true)
                                                    .h(px(18.))
                                                    .on_click(cx.listener(
                                                        |this, _, window, cx| {
                                                            this.open_search(window, cx)
                                                        },
                                                    )),
                                            ),
                                    ),
                            )
                            .when(self.schedule.outside_fixtures(), |grid| {
                                grid.child(
                                    div()
                                        .text_size(px(13.))
                                        .text_color(rgb(MUTED))
                                        .child("Нет тестовых данных на эту неделю."),
                                )
                            })
                            .children(self.public_week_notice(cx))
                            .child(self.grid(wide, reveal, cx));
                        div()
                            .flex()
                            .gap(px(12.))
                            .when(!wide, |body| body.flex_col())
                            .when(wide, |body| body.items_start())
                            .when(reveal_details, |body| {
                                let scroll = self.scroll.clone();
                                let revision = self.scroll_revision.clone();
                                body.on_children_prepainted(move |children, window, _| {
                                    if let Some(panel) = children.get(1) {
                                        let viewport = scroll.bounds();
                                        // On short windows make room to read the whole panel.
                                        // In taller compact windows keep the grid visible when the
                                        // panel is already readable. For a long list, show its start.
                                        let visible = if viewport.size.height < px(560.) {
                                            viewport.size.height
                                        } else {
                                            px(112.)
                                        };
                                        let height = panel.size.height.min(visible);
                                        reveal_in_scroll(
                                            &scroll,
                                            &revision,
                                            panel.top(),
                                            panel.top() + height,
                                            window,
                                        );
                                    }
                                })
                            })
                            .child(grid)
                            .child(
                                self.details(wide, cx)
                                    .when(wide, |details| details.w(px(255.)).flex_shrink_0()),
                            )
                    } else if self.active == 1 {
                        self.bars_view(window)
                    } else {
                        div().bg(rgb(PANEL)).p(px(16.)).rounded_md().child(format!(
                            "{} · не входит в этот эксперимент",
                            TABS[self.active].1
                        ))
                    })
                    .into_any_element()
            })
    }
}

fn main() {
    let mut args = std::env::args_os().skip(1);
    let option = args.next();
    let mode = option.as_deref().and_then(std::ffi::OsStr::to_str);
    let trust = release_install::Trust::from_build();
    if mode == Some("--mpei-update-worker") {
        let run = || -> std::io::Result<()> {
            let Some(trust) = trust else {
                return Err(std::io::ErrorKind::PermissionDenied.into());
            };
            let program = args
                .next()
                .map(PathBuf::from)
                .ok_or(std::io::ErrorKind::InvalidInput)?;
            let pid = args
                .next()
                .and_then(|arg| arg.to_str()?.parse().ok())
                .ok_or(std::io::ErrorKind::InvalidInput)?;
            let replay = args
                .next()
                .filter(|_| cfg!(feature = "schedule-update-test"))
                .map(PathBuf::from);
            release_install::worker(trust, &program, pid, replay.as_deref())
        };
        let mut run = run;
        if let Err(error) = run() {
            eprintln!("Schedule update did not install: {}", error.kind());
            std::process::exit(1);
        }
        return;
    }
    let (startup, restored_update) = match mode {
        Some("--mpei-update-attest" | "--mpei-update-restored") => (
            args.next().map(PathBuf::from),
            mode == Some("--mpei-update-restored"),
        ),
        _ => (None, false),
    };
    let replay = if cfg!(feature = "schedule-update-test")
        && (mode == Some("--mpei-update-test") || startup.is_some())
    {
        args.next().map(PathBuf::from)
    } else {
        None
    };
    if let (Some(trust), Some(root)) = (trust, replay.as_ref())
        && mode == Some("--mpei-update-attest")
        && root.join(format!("abort-{}", trust.version)).is_file()
    {
        std::process::exit(24);
    }
    let update_startup = trust
        .zip(startup)
        .map(|(trust, path)| (trust, path, restored_update));
    let wire_replay = mode == Some("--schedule-wire-test") || replay.is_some();
    let service = ScheduleService::from_launch(wire_replay);
    let fixture_path = service
        .is_none()
        .then(|| std::env::var_os("MPEI_GPUI_PROFILE_DIR").map(std::path::PathBuf::from))
        .flatten();
    if service.is_none() && mode == Some("--seed-week-cache") {
        refresh::seed(
            fixture_path
                .as_deref()
                .expect("synthetic temp profile required"),
        )
        .expect("seed the disposable week cache");
        return;
    }
    let update = if service.is_none() && mode == Some("--app-update-fixture") {
        let inbox = app_update::Inbox::from_current_install().expect("private Schedule rehearsal");
        let flow = Flow::new(app_update::VERSION, inbox.key);
        let key = inbox.key;
        Some(ScheduleUpdate {
            source: UpdateSource::Fixture(inbox),
            version: app_update::VERSION,
            key,
            flow,
            read_failed: false,
            applying: false,
            apply_failed: false,
            replacement_blocked: std::env::var_os("MPEI_FIXTURE_REPLACEMENT_BLOCKED").is_some(),
        })
    } else if let Some(trust) = trust
        && (!cfg!(feature = "schedule-update-test") || replay.is_some())
    {
        Some(ScheduleUpdate {
            source: UpdateSource::Release {
                trust,
                replay: replay.clone(),
            },
            version: trust.version,
            key: trust.key,
            flow: Flow::new(trust.version, trust.key),
            read_failed: false,
            applying: false,
            apply_failed: false,
            replacement_blocked: restored_update,
        })
    } else {
        None
    };
    if service.is_none()
        && update.is_some()
        && std::env::var_os("MPEI_FIXTURE_ABORT_AT_START").is_some()
    {
        std::process::exit(24);
    }
    let public_storage = service.is_some()
        && (cfg!(feature = "public-schedule")
            || replay.is_some()
            || matches!(service, Some(ScheduleService::WireReplay(_)))
                && std::env::var_os("MPEI_GPUI_WIRE_CACHE_TEST").is_some());
    let public_cache = public_storage
        .then(|| profile::public_path(replay.as_deref()))
        .flatten();
    let (saved, save, profile_worker) = if public_storage {
        profile::start_public(public_cache.clone())
    } else {
        profile::start(fixture_path.clone())
    };
    let search = if service.is_none() {
        search::Search::with_profile(saved)
    } else {
        search::Search {
            profile: saved,
            ..search::Search::default()
        }
    };
    let restored = search.profile.selected().map(Target::key);
    let mut fixtures = if service.is_none() {
        search::timetables()
    } else {
        HashMap::new()
    };
    let mut schedule = if let Some(service) = &service {
        let mut schedule = FixtureSchedule::public(service.now());
        if let Some(target) = search.profile.selected() {
            schedule.select_public(target.clone(), schedule.today());
        }
        schedule
    } else {
        fixtures
            .remove(&restored.unwrap_or_else(|| search::targets()[0].key()))
            .expect("canonical fixture")
    };
    let (refresh, refresh_writer) = match (
        fixture_path.as_deref(),
        std::env::var("MPEI_GPUI_WEEK_SMOKE"),
    ) {
        (Some(path), Ok(mode))
            if restored.is_some() && matches!(mode.as_str(), "ok" | "fail-once") =>
        {
            match refresh::Refresh::load(path, &mut schedule, mode == "fail-once") {
                Ok(Some((refresh, writer))) => (Some(refresh), Some(writer)),
                Ok(None) => (None, None),
                Err(error) => {
                    eprintln!("Synthetic cache disabled: {}", error.kind());
                    (None, None)
                }
            }
        }
        _ => (None, None),
    };
    // Only the harness enables tracing; keep file I/O off the UI thread.
    let trace_path = if cfg!(feature = "public-schedule") && replay.is_none() {
        None
    } else {
        std::env::var_os("MPEI_GPUI_TRACE")
    };
    let (trace, writer) = if let Some(path) = trace_path {
        let mut file = std::fs::File::create(path).expect("open fixture trace");
        let (sender, receiver) = channel::<String>();
        let writer = std::thread::spawn(move || {
            for event in receiver {
                writeln!(file, "{event}").expect("write fixture trace");
            }
        });
        (Some(sender), Some(writer))
    } else {
        (None, None)
    };
    Application::new().run(move |cx: &mut App| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(800.), px(740.)), cx);
        cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(TITLE.into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(680.), px(500.))),
                ..Default::default()
            },
            |window, cx| {
                if let Some(specs) = window.gpu_specs() {
                    eprintln!("GPUI renderer: {specs:?}");
                }
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    let query = cx.new(QueryInput::new);
                    let alias = cx.new(QueryInput::new);
                    if restored.is_some() {
                        focus.focus(window);
                    } else {
                        query.read(cx).focus.focus(window);
                    }
                    cx.observe_in(&query, window, Timetable::query_changed)
                        .detach();
                    let mut app = Timetable {
                        update,
                        update_startup,
                        schedule,
                        service,
                        public_cache,
                        requested_week: None,
                        refresh,
                        fixtures,
                        search,
                        query,
                        alias,
                        editing: None,
                        subject_editing: None,
                        save,
                        search_open: restored.is_none(),
                        related_search: None,
                        ordinary_search: None,
                        calendar: None,
                        debounce: None,
                        focus,
                        room_link_focus: cx.focus_handle(),
                        lecturer_link_focus: cx.focus_handle(),
                        bars_browser_focus: cx.focus_handle(),
                        trace,
                        active: 0,
                        viewport: (0, 0),
                        scroll: ScrollHandle::new(),
                        reveal_slot: false,
                        reveal_details: false,
                        grid_viewport: None,
                        scroll_revision: Rc::new(Cell::new(0)),
                        search_scroll: ScrollHandle::new(),
                        reveal_result: false,
                    };
                    if restored.is_some() {
                        app.trace_state();
                    }
                    app.trace_search();
                    app.trace_profile();
                    app.begin_refresh(cx);
                    app.begin_public_week(false, cx);
                    app.start_timetable_clock(cx);
                    if !restored_update
                        && matches!(
                            app.update.as_ref().map(|u| &u.source),
                            Some(UpdateSource::Release { .. })
                        )
                    {
                        app.check_app_update(cx);
                    }
                    app
                })
            },
        )
        .expect("open GPUI Schedule window");
        cx.activate(true);
    });
    if let Some(worker) = profile_worker {
        worker.join().expect("finish Schedule cache worker");
    }
    if let Some(refresh_writer) = refresh_writer {
        refresh_writer
            .join()
            .expect("finish synthetic week cache writer");
    }
    if let Some(writer) = writer {
        writer.join().expect("finish fixture trace");
    }
}
