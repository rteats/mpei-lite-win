//! A standalone fixture; never loads the production app, feed or install path.
use gpui::{
    App, Application, Bounds, Context, FocusHandle, KeyDownEvent, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};
use mpei_update_verify_proof::consent::{Flow, OfferId, Status};
use std::{sync::Arc, time::Duration};

#[path = "updater/publisher.rs"]
mod publisher;
#[path = "updater/specimen.rs"]
mod specimen;
use publisher::{Bundle, Case};
use specimen::{NEW, OLD, Restart, Trial};

struct Demo {
    focus: FocusHandle,
    bundle: Arc<Bundle>,
    case: Case,
    flow: Option<Flow>,
    trial: Option<Trial>,
    request_count: usize,
    installed: &'static str,
    notice: &'static str,
    help_open: bool,
}

impl Demo {
    fn make_flow(&self) -> Flow {
        Flow::new(self.installed, self.bundle.trusted_key())
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        let Some(flow) = &mut self.flow else { return };
        let request = flow.begin();
        self.request_count += 1;
        let serial = self.request_count;
        let delay = match serial {
            1 => 1500,
            n if n.is_multiple_of(2) => 900,
            _ => 350,
        };
        self.notice = "";
        eprintln!("checking {serial}");
        let installed = self.installed;
        let bundle = self.bundle.clone();
        let executor = cx.background_executor().clone();
        let receipt = executor.clone().spawn(async move {
            executor.timer(Duration::from_millis(delay)).await;
            let offer = if installed == NEW {
                None
            } else {
                bundle.offer()
            };
            request.verify(offer)
        });
        cx.spawn(async move |this, cx| {
            let receipt = receipt.await;
            let _ = this.update(cx, |this, cx| {
                let Some(flow) = &mut this.flow else { return };
                if !flow.complete(receipt) {
                    eprintln!("stale ignored");
                    return;
                }
                match flow.status() {
                    Status::Available(version) => eprintln!("offered {version}"),
                    Status::Rejected(_) => eprintln!("rejected"),
                    Status::Unavailable => eprintln!("unavailable"),
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn later(&mut self, cx: &mut Context<Self>) {
        if let Some(flow) = &mut self.flow
            && flow.available().is_some()
        {
            flow.cancel();
            self.notice = "Установка отложена. Текущая версия не изменилась.";
            eprintln!("declined {}", self.installed);
            cx.notify();
        }
    }

    fn apply(&mut self, id: OfferId, cx: &mut Context<Self>) {
        let Some(mut flow) = self.flow.take() else {
            return;
        };
        if !flow.approve(&id) {
            self.flow = Some(flow);
            return;
        }
        let Some(mut trial) = self.trial.take() else {
            self.flow = Some(flow);
            return;
        };
        let fail = self.case.fail_launch();
        self.notice = "Перезапуск тестовой сборки…";
        let result = cx.background_executor().spawn(async move {
            let restarted = trial.apply(flow, id, fail);
            (trial, restarted)
        });
        cx.spawn(async move |this, cx| {
            let (trial, restarted) = result.await;
            let _ = this.update(cx, |this, cx| {
                match restarted {
                    Ok(Restart::Installed) => {
                        eprintln!("verified fixture {NEW}");
                        this.installed = NEW;
                        this.notice = "Тестовая сборка обновлена и запущена.";
                        eprintln!("installed {NEW}");
                    }
                    Ok(Restart::Restored) => {
                        this.notice = "Новая сборка не запустилась. Восстановлена прежняя версия.";
                        eprintln!("launch failed {OLD}");
                    }
                    Err(error) => {
                        this.notice = "Не удалось перезапустить тестовую сборку.";
                        eprintln!("restart error: {error}");
                    }
                }
                this.trial = Some(trial);
                this.flow = Some(this.make_flow());
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.as_str() {
            "escape" if self.flow.is_some() => window.remove_window(),
            "c" => self.check(cx),
            "h" => {
                self.help_open = !self.help_open;
                eprintln!("responsive");
                cx.notify();
            }
            _ => {}
        }
    }
}

fn button(id: &'static str, label: &'static str, highlighted: bool) -> gpui::Stateful<gpui::Div> {
    div()
        .id(id)
        .cursor_pointer()
        .rounded_md()
        .px(px(15.0))
        .py(px(9.0))
        .bg(rgb(if highlighted { 0x12665e } else { 0x293e5a }))
        .hover(|style| style.bg(rgb(0x397d83)))
        .child(label)
}

impl Render for Demo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let status = match self.flow.as_ref().map(Flow::status) {
            None => self.notice.into(),
            Some(Status::Idle) if !self.notice.is_empty() => self.notice.into(),
            Some(Status::Idle) => "Можно проверить наличие обновления.".into(),
            Some(Status::Checking) => "Проверка подписи тестовой сборки…".into(),
            Some(Status::Unavailable) => "Нет более новой тестовой сборки.".into(),
            Some(Status::Rejected(_)) => {
                "Тестовая сборка отклонена. Проверка подлинности не пройдена.".into()
            }
            Some(Status::Available(version)) => format!("Доступна проверенная версия {version}"),
            Some(Status::Approved(_)) => "Применение тестовой сборки…".into(),
        };
        let offer = self
            .flow
            .as_ref()
            .and_then(Flow::available)
            .map(|(_, id)| id);
        div()
            .size_full()
            .bg(rgb(0x111a2b))
            .text_color(rgb(0xe5edf6))
            .p(px(26.0))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::key))
            .child(div().text_xl().child("Обновление приложения"))
            .child(
                div()
                    .mt(px(9.0))
                    .text_color(rgb(0xa6b8d2))
                    .child("Демонстрация · только временные тестовые файлы"),
            )
            .child(
                div()
                    .mt(px(26.0))
                    .child(format!("Текущая версия: {}", self.installed)),
            )
            .child(div().mt(px(12.0)).child(status))
            .when(self.flow.is_some(), |view| {
                view.child(
                    div()
                        .mt(px(20.0))
                        .flex()
                        .gap(px(12.0))
                        .child(
                            button("check", "Проверить (C)", true)
                                .on_click(cx.listener(|me, _, _, cx| me.check(cx))),
                        )
                        .child(button("help", "Справка (H)", false).on_click(cx.listener(
                            |me, _, _, cx| {
                                me.help_open = !me.help_open;
                                cx.notify();
                            },
                        ))),
                )
            })
            .when_some(offer, |view, id| {
                view.child(
                    div()
                        .mt(px(16.0))
                        .flex()
                        .gap(px(12.0))
                        .child(
                            button("later", "Позже", false)
                                .on_click(cx.listener(|me, _, _, cx| me.later(cx))),
                        )
                        .child(
                            button("apply", "Обновить", true).on_click(
                                cx.listener(move |me, _, _, cx| me.apply(id.clone(), cx)),
                            ),
                        ),
                )
            })
            .when(self.help_open, |view| {
                view.child(
                    div()
                        .mt(px(10.0))
                        .text_sm()
                        .text_color(rgb(0xb4cce1))
                        .child("Подписанные тестовые данные проверяются локально."),
                )
            })
    }
}

fn main() {
    let mut arguments = std::env::args().skip(1);
    let first = arguments.next();
    if first.as_deref() == Some(publisher::CHILD_MODE) {
        let case = arguments.next().as_deref().and_then(Case::parse);
        std::process::exit(match case {
            Some(case) if publisher::publish(case).is_ok() => 0,
            _ => 1,
        });
    }
    let case = match first.as_deref() {
        Some(arg) => match Case::parse(arg) {
            Some(case) => case,
            None => return,
        },
        None => Case::Signed,
    };
    let bundle = Arc::new(Bundle::load(case).expect("start the offline fixture publisher"));
    eprintln!("offline bundle received");
    let trial = Trial::start().expect("launch the embedded old specimen");
    Application::new().run(move |cx: &mut App| {
        cx.on_window_closed(|cx| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();
        let bounds = Bounds::centered(None, size(px(590.0), px(380.0)), cx);
        cx.open_window(
            WindowOptions {
                titlebar: Some(TitlebarOptions {
                    title: Some("MPEI Update Fixture".into()),
                    ..Default::default()
                }),
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(520.0), px(370.0))),
                ..Default::default()
            },
            |window, cx| {
                cx.new(|cx| {
                    let focus = cx.focus_handle();
                    focus.focus(window);
                    let mut demo = Demo {
                        focus,
                        bundle,
                        case,
                        flow: None,
                        trial: Some(trial),
                        request_count: 0,
                        installed: OLD,
                        notice: "",
                        help_open: false,
                    };
                    demo.flow = Some(demo.make_flow());
                    eprintln!("ready {OLD}");
                    demo.check(cx);
                    demo
                })
            },
        )
        .expect("open synthetic update window");
        cx.activate(true);
    });
}
