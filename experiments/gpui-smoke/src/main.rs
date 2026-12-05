//! Throwaway GPUI feasibility fixture. No services, user data or app adapters.
use gpui::{
    App, Application, Bounds, Context, FocusHandle, KeyDownEvent, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};
use std::fs::File;
use std::io::Write;

const TITLE: &str = "MPEI GPUI Feasibility";

struct Probe {
    focus: FocusHandle,
    trace: Option<File>,
    clicks: u32,
    typed: String,
    viewport: (u32, u32),
}

impl Probe {
    fn event(&mut self, line: std::fmt::Arguments<'_>) {
        if let Some(trace) = &mut self.trace {
            writeln!(trace, "{line}").expect("write synthetic trace");
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.key == "escape" {
            window.remove_window();
            return;
        }
        let key = event.keystroke.key.as_bytes();
        if key.len() == 1 && key[0].is_ascii_lowercase() && self.typed.len() < 30 {
            self.typed.push(key[0] as char);
            let text = self.typed.clone();
            self.event(format_args!("key {text}"));
            cx.notify();
        }
    }

    fn click(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window);
        self.clicks += 1;
        let count = self.clicks;
        self.event(format_args!("click {count}"));
        cx.notify();
    }
}

impl Render for Probe {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let viewport = window.viewport_size();
        let width = u32::from(viewport.width);
        let height = u32::from(viewport.height);
        if self.viewport != (width, height) {
            self.viewport = (width, height);
            self.event(format_args!("render {width} {height}"));
        }
        let color = if !self.typed.is_empty() {
            0xae5e19
        } else if self.clicks > 0 {
            0x197557
        } else {
            0x4260b8
        };
        let wide = width >= 750;

        div()
            .id("probe")
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Probe::key))
            .relative()
            .size_full()
            .bg(rgb(0x11192b))
            .text_color(rgb(0xefeff4))
            .child(
                div()
                    .absolute()
                    .left(px(28.0))
                    .top(px(27.0))
                    .text_xl()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child("MPEI Lite · GPUI feasibility"),
            )
            .child(
                div()
                    .absolute()
                    .left(px(28.0))
                    .top(px(58.0))
                    .text_sm()
                    .text_color(rgb(0xa6b6d2))
                    .child("Synthetic input and rendering probe"),
            )
            .child(
                div()
                    .id("increment")
                    .absolute()
                    .left(px(28.0))
                    .top(px(89.0))
                    .w(px(180.0))
                    .h(px(50.0))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded_md()
                    .bg(rgb(0x2d4372))
                    .cursor_pointer()
                    .hover(|style| style.bg(rgb(0x3c598d)))
                    .on_click(cx.listener(|this, _, window, cx| this.click(window, cx)))
                    .child("Increment counter"),
            )
            .child(
                div()
                    .absolute()
                    .left(px(28.0))
                    .top(px(159.0))
                    .child(format!("Clicks: {}  |  Keys: {}", self.clicks, self.typed)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(40.0))
                    .top(px(210.0))
                    .w(px(180.0))
                    .h(px(54.0))
                    .bg(rgb(color)),
            )
            .child(
                div()
                    .absolute()
                    .left(px(28.0))
                    .top(px(283.0))
                    .text_sm()
                    .text_color(rgb(0xa6b6d2))
                    .child(format!(
                        "Viewport: {width} × {height} · {} layout",
                        if wide { "wide" } else { "compact" }
                    )),
            )
            .child(
                div()
                    .absolute()
                    .right(px(27.0))
                    .top(px(34.0))
                    .w(px(32.0))
                    .h(px(30.0))
                    .bg(rgb(if wide { 0x76ad64 } else { 0x3b4b6a })),
            )
    }
}

fn main() {
    // All trace values are synthetic: recognized single ASCII keys, click
    // count and viewport size. Nothing from the production app is loaded.
    let trace = std::env::var_os("MPEI_GPUI_TRACE")
        .map(|path| File::create(path).expect("open synthetic trace"));
    Application::new().run(move |cx: &mut App| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(560.0), px(360.0)), cx);
        cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some(TITLE.into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                ..Default::default()
            },
            |window, cx| {
                if let Some(specs) = window.gpu_specs() {
                    eprintln!("GPUI renderer: {specs:?}");
                }
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    focus.focus(window);
                    Probe {
                        focus,
                        trace,
                        clicks: 0,
                        typed: String::new(),
                        viewport: (0, 0),
                    }
                })
            },
        )
        .expect("open GPUI window");
        cx.activate(true);
    });
}
