//! Isolated, synthetic GPUI timetable. No production service or storage adapter.
#[path = "../schedule/model.rs"]
mod model;

use gpui::{
    App, Application, Bounds, Context, Div, FocusHandle, FontWeight, KeyDownEvent, ScrollHandle,
    Stateful, TitlebarOptions, Window, WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};
use model::{Detail, FixtureSchedule, Slot};
use mpei_core::schedule::{Lesson, ScheduleProfile, TimetableDirection};
use std::io::Write;
use std::sync::mpsc::{Sender, channel};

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
const SELECTED: u32 = 0x245d67;
const TODAY: u32 = 0x264664;

struct Timetable {
    schedule: FixtureSchedule,
    profile: ScheduleProfile,
    focus: FocusHandle,
    trace: Option<Sender<String>>,
    active: usize,
    viewport: (u32, u32),
    scroll: ScrollHandle,
    reveal_slot: bool,
}

impl Timetable {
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

    fn changed(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window);
        self.trace_state();
        cx.notify();
    }

    fn select_tab(&mut self, index: usize) {
        self.reveal_slot |= self.active != index && index == 0;
        self.active = index;
    }

    fn move_selection(&mut self, direction: TimetableDirection) {
        self.schedule.move_slot(direction);
        self.reveal_slot = true;
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let mods = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        if mods.control && !mods.alt && !mods.platform && !mods.function {
            if key == "q" && !mods.shift {
                window.remove_window();
                return;
            }
            let index = match (key, mods.shift) {
                ("1", false) => Some(0),
                ("2", false) => Some(1),
                ("3", false) => Some(2),
                ("tab", false) => Some((self.active + 1) % TABS.len()),
                ("tab", true) => Some((self.active + TABS.len() - 1) % TABS.len()),
                _ => None,
            };
            if let Some(index) = index {
                self.select_tab(index);
                self.changed(window, cx);
                cx.stop_propagation();
            }
            return;
        }
        if mods.modified() || mods.shift {
            return;
        }
        if self.active != 0 {
            return;
        }
        match key {
            "pageup" => self.schedule.step_week(-1),
            "pagedown" => self.schedule.step_week(1),
            "home" => self.schedule.show_week(1),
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
            "enter" => self.schedule.open_selection(),
            "escape" => self.schedule.close_detail(),
            _ => return,
        }
        self.changed(window, cx);
        cx.stop_propagation();
    }

    fn tab_bar(&self, cx: &mut Context<Self>) -> Div {
        div()
            .flex()
            .gap(px(6.))
            .children(TABS.into_iter().enumerate().map(|(index, (id, name))| {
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
            }))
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
        let can_prev = self.schedule.current > 0;
        let can_next = self.schedule.current + 1 < self.schedule.weeks.len();
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap(px(10.))
            .child(
                div()
                    .text_size(px(17.))
                    .font_weight(FontWeight::BOLD)
                    .child(label),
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
                                this.schedule.show_week(1);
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
        let today = self.schedule.clock.day_in(week.snapshot.week);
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
                grid.on_children_prepainted(move |children, window, _| {
                    let Some(row) = children.get(row_index + 1) else {
                        return;
                    };
                    let viewport = scroll.bounds();
                    let delta = if row.top() < viewport.top() {
                        viewport.top() - row.top()
                    } else if row.bottom() > viewport.bottom() {
                        viewport.bottom() - row.bottom()
                    } else {
                        return;
                    };
                    let offset = scroll.offset();
                    let next = (offset.y + delta).clamp(-scroll.max_offset().height, px(0.));
                    if next != offset.y {
                        // Apply after the current frame; this pass has already laid out the
                        // scroll container at its old offset. A reveal is a one-shot request.
                        let scroll = scroll.clone();
                        window.on_next_frame(move |window, _| {
                            scroll.set_offset(gpui::point(offset.x, next));
                            window.refresh();
                        });
                    }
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
                    .children(
                        row.cells
                            .iter()
                            .enumerate()
                            .map(|(day, lessons)| self.cell((row_index, day), lessons, wide, cx)),
                    )
            }))
    }

    fn cell(&self, slot: Slot, lessons: &[Lesson], wide: bool, cx: &mut Context<Self>) -> Div {
        let Some(lesson) = lessons.first() else {
            return column().bg(rgb(BACKGROUND));
        };
        let name = if wide || lesson.name.chars().count() <= 13 {
            lesson.name.clone()
        } else {
            self.profile.compact_subject(&lesson.name)
        };
        let more = lessons.len().saturating_sub(1);
        let selected = self.schedule.selected == Some(slot);
        let fill = if selected { SELECTED } else { OCCUPIED };
        column().overflow_hidden().child(
            div()
                .id(("slot", slot.0 * 7 + slot.1))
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
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.schedule.open_slot(slot);
                    this.changed(window, cx);
                })),
        )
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
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.schedule.close_detail();
                            this.changed(window, cx);
                        })),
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
                            .child(field("Аудитория", &lesson.room).when(!wide, |col| col.flex_1()))
                            .child(
                                field("Преподаватель", &lesson.lecturer)
                                    .when(!wide, |col| col.flex_1()),
                            ),
                    )
                    .child(field("Группы", &lesson.groups.join(", ")))
            }
        }
    }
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
            self.viewport = dimensions;
            self.reveal_slot = true;
            self.trace(format_args!(
                "render {} {} {}",
                dimensions.0,
                dimensions.1,
                if wide { "wide" } else { "compact" },
            ));
        }
        let reveal = std::mem::take(&mut self.reveal_slot)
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
                            .child(
                                div()
                                    .text_size(px(11.))
                                    .text_color(rgb(MUTED))
                                    .child("Эксперимент GPUI · тестовые данные"),
                            ),
                    )
                    .child(self.tab_bar(cx)),
            )
            .child(
                div()
                    .id("service-content")
                    .flex_1()
                    .min_h_0()
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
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
                                    .text_size(px(12.))
                                    .text_color(rgb(MUTED))
                                    .child("ТЕСТ-01 · Московское время"),
                            )
                            .child(self.grid(wide, reveal, cx));
                        div()
                            .flex()
                            .gap(px(12.))
                            .when(!wide, |body| body.flex_col())
                            .when(wide, |body| body.items_start())
                            .child(grid)
                            .child(
                                self.details(wide, cx)
                                    .when(wide, |details| details.w(px(255.)).flex_shrink_0()),
                            )
                    } else {
                        div().bg(rgb(PANEL)).p(px(16.)).rounded_md().child(format!(
                            "{} · не входит в этот эксперимент",
                            TABS[self.active].1
                        ))
                    }),
            )
    }
}

fn main() {
    // Parse the bounded embedded data before starting the GPUI event loop.
    let schedule = FixtureSchedule::load();
    // Only the harness enables tracing; keep file I/O off the UI thread.
    let (trace, writer) = if let Some(path) = std::env::var_os("MPEI_GPUI_TRACE") {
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
                    focus.focus(window);
                    let app = Timetable {
                        schedule,
                        profile: ScheduleProfile::default(),
                        focus,
                        trace,
                        active: 0,
                        viewport: (0, 0),
                        scroll: ScrollHandle::new(),
                        reveal_slot: false,
                    };
                    app.trace_state();
                    app
                })
            },
        )
        .expect("open GPUI Schedule window");
        cx.activate(true);
    });
    if let Some(writer) = writer {
        writer.join().expect("finish fixture trace");
    }
}
