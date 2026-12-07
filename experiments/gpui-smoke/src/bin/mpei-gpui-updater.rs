//! A standalone fixture; never loads the production app, feed or install path.
use gpui::{
    App, Application, Bounds, Context, FocusHandle, KeyDownEvent, TitlebarOptions, Window,
    WindowBounds, WindowOptions, div, prelude::*, px, rgb, size,
};
use mpei_update_verify_proof::{
    consent::{Flow, OfferId, RawOffer, Status},
    worker,
};
use ring::{
    digest, rand,
    signature::{Ed25519KeyPair, KeyPair},
};
use std::{fmt::Write as _, sync::Arc, time::Duration};

const OLD: &str = "2026.12.07.1";
const NEW: &str = "2026.12.07.2";
const OLD_BYTES: &[u8] = b"synthetic installed build 2026.12.07.1";
const NEW_BYTES: &[u8] = b"synthetic installed build 2026.12.07.2";

#[derive(Clone, Copy)]
enum Scenario {
    Signed,
    Unsigned,
    Unavailable,
}

impl Scenario {
    fn offer(self, key: &Ed25519KeyPair) -> Option<RawOffer> {
        if matches!(self, Self::Unavailable) {
            return None;
        }
        let mut hash = String::new();
        for byte in digest::digest(&digest::SHA256, NEW_BYTES).as_ref() {
            write!(hash, "{byte:02x}").expect("write fixture digest");
        }
        let manifest = format!(
            r#"{{"schema":1,"version":"{NEW}","commit":"0123456789012345678901234567890123456789","asset":"MPEI-Lite-Win.exe","platform":"windows-x64","size":{},"sha256":"{hash}"}}"#,
            NEW_BYTES.len()
        )
        .into_bytes();
        let signature = if matches!(self, Self::Unsigned) {
            Vec::new()
        } else {
            key.sign(&manifest).as_ref().to_vec()
        };
        Some(RawOffer {
            manifest,
            signature,
            payload: NEW_BYTES.to_vec(),
        })
    }
}

/// Validate the bytes on disk; a returned worker status alone is not success.
fn apply_fixture(mut flow: Flow, id: OfferId) -> bool {
    let Ok(fixture) = flow.stage(&id, OLD_BYTES) else {
        return false;
    };
    eprintln!("staged {OLD}");
    worker::resume(fixture.directory(), &fixture.seal(), |_| Ok(())).is_ok()
        && std::fs::read(fixture.directory().join("installed.fixture"))
            .is_ok_and(|bytes| bytes == NEW_BYTES)
}

struct Demo {
    focus: FocusHandle,
    key: Arc<Ed25519KeyPair>,
    scenario: Scenario,
    flow: Option<Flow>,
    request_count: usize,
    installed: &'static str,
    notice: &'static str,
    help_open: bool,
}

impl Demo {
    fn make_flow(&self) -> Flow {
        Flow::new(
            self.installed,
            self.key
                .public_key()
                .as_ref()
                .try_into()
                .expect("Ed25519 key"),
        )
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        let Some(flow) = &mut self.flow else { return };
        let request = flow.begin();
        self.request_count += 1;
        let serial = self.request_count;
        let delay = if serial.is_multiple_of(2) { 900 } else { 350 };
        self.notice = "";
        eprintln!("checking {serial}");
        let scenario = if self.installed == NEW {
            Scenario::Unavailable
        } else {
            self.scenario
        };
        let key = self.key.clone();
        let executor = cx.background_executor().clone();
        let receipt = executor.clone().spawn(async move {
            executor.timer(Duration::from_millis(delay)).await;
            request.verify(scenario.offer(&key))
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
        self.notice = "Применение тестовой сборки…";
        let result = cx
            .background_executor()
            .spawn(async move { apply_fixture(flow, id) });
        cx.spawn(async move |this, cx| {
            let applied = result.await;
            let _ = this.update(cx, |this, cx| {
                if applied {
                    eprintln!("verified fixture {NEW}");
                    this.installed = NEW;
                    this.notice = "Тестовая сборка обновлена.";
                    eprintln!("installed {NEW}");
                } else {
                    this.notice = "Не удалось обновить тестовую сборку.";
                }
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
                "Тестовая сборка отклонена. Подпись не подтверждена.".into()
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
    let scenario = match std::env::args().nth(1).as_deref() {
        Some("--unsigned") => Scenario::Unsigned,
        Some("--none") => Scenario::Unavailable,
        None => Scenario::Signed,
        _ => return,
    };
    let random = rand::SystemRandom::new();
    let fixture_key =
        Ed25519KeyPair::generate_pkcs8(&random).expect("create ephemeral fixture key");
    let key = Arc::new(Ed25519KeyPair::from_pkcs8(fixture_key.as_ref()).expect("open fixture key"));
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
                        key,
                        scenario,
                        flow: None,
                        request_count: 0,
                        installed: OLD,
                        notice: "",
                        help_open: false,
                    };
                    demo.flow = Some(demo.make_flow());
                    eprintln!("ready {OLD}");
                    demo
                })
            },
        )
        .expect("open synthetic update window");
        cx.activate(true);
    });
}
