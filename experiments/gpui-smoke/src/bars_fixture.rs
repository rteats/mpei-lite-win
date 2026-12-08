//! Opt-in BARS rehearsal. This module is excluded from distribution.
use gpui::{Context, FocusHandle, KeyDownEvent, Window, div, prelude::*, px, rgb};
use mpei_core::bars::{Auth, Client, Failure, Request, Response, Transport};
use std::sync::mpsc::Sender;
use std::time::Duration;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum Phase {
    #[default]
    SignIn,
    Pending,
    Code,
    Denied,
    BadPassword,
    Unavailable,
}

#[derive(Default)]
struct Flow {
    phase: Phase,
    generation: u64,
}

impl Flow {
    fn submit(&mut self) -> Option<u64> {
        if matches!(self.phase, Phase::Pending | Phase::Code) {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.phase = Phase::Pending;
        Some(self.generation)
    }

    fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.phase = Phase::SignIn;
    }

    fn finish(&mut self, generation: u64, result: Phase) -> bool {
        if self.phase != Phase::Pending || self.generation != generation {
            return false;
        }
        self.phase = result;
        true
    }
}

#[derive(Clone, Copy)]
pub enum Scenario {
    Code,
    Denied,
    BadPassword,
}

const ACCOUNT: &str = "fixture";
const PASSWORD: &str = "demo-pass";
const LOGIN: &str = r#"<form method="post"><input name="Account"><input name="Password"><input name="__RequestVerificationToken" type="hidden" value="synthetic-login"></form>"#;
const CODE: &str = r#"<form method="post" action="/bars_web/Auth/LoginCode"><input name="AF2_Code"><input name="__RequestVerificationToken" type="hidden" value="synthetic-code"></form>"#;

// No socket, proxy, cookie export, or real credential is available to this adapter.
struct Rehearsal {
    replies: u8,
    scenario: Scenario,
}

impl Transport for Rehearsal {
    async fn send(&mut self, request: Request) -> Result<Response, Failure> {
        if request.url.path() != "/bars_web/" {
            return Err(Failure::InvalidState);
        }
        let (status, body) = match (self.replies, request.is_post) {
            (0, false) => (200, LOGIN),
            (1, true)
                if request
                    .fields
                    .iter()
                    .any(|(k, v)| k == "Account" && v == ACCOUNT)
                    && request
                        .fields
                        .iter()
                        .any(|(k, v)| k == "Password" && v == PASSWORD) =>
            {
                match self.scenario {
                    Scenario::Code => (200, CODE),
                    Scenario::Denied => (403, ""),
                    Scenario::BadPassword => (200, LOGIN),
                }
            }
            _ => return Err(Failure::InvalidState),
        };
        self.replies += 1;
        Ok(Response {
            status,
            body: body.into(),
            location: None,
            set_cookie: Vec::new(),
            retry_after: None,
        })
    }
}

async fn authenticate(scenario: Scenario) -> Phase {
    let mut client = Client::new(Rehearsal {
        replies: 0,
        scenario,
    });
    let outcome = match client.open_login().await {
        Ok(()) => client.credentials(ACCOUNT, PASSWORD, false).await,
        Err(failure) => Err(failure),
    };
    match outcome {
        Ok(Auth::NeedsCode) => Phase::Code,
        Err(Failure::AccessDenied) => Phase::Denied,
        Err(Failure::CredentialsRejected) => Phase::BadPassword,
        _ => Phase::Unavailable,
    }
}

pub struct Fixture {
    flow: Flow,
    surface_focus: FocusHandle,
    account_focus: FocusHandle,
    password_focus: FocusHandle,
    submit_focus: FocusHandle,
    cancel_focus: FocusHandle,
    account: String,
    password: String,
    scenario: Scenario,
    trace: Option<Sender<String>>,
}

impl Fixture {
    pub fn new(scenario: Scenario, trace: Option<Sender<String>>, cx: &mut Context<Self>) -> Self {
        Self {
            flow: Flow::default(),
            surface_focus: cx.focus_handle(),
            account_focus: cx.focus_handle(),
            password_focus: cx.focus_handle(),
            submit_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
            account: String::new(),
            password: String::new(),
            scenario,
            trace,
        }
    }

    pub fn focus(&self, window: &mut Window) {
        if matches!(self.flow.phase, Phase::Pending | Phase::Code) {
            self.surface_focus.focus(window);
        } else {
            self.account_focus.focus(window);
        }
    }

    fn mark(&self, label: &'static str) {
        if let Some(trace) = &self.trace {
            let _ = trace.send(format!("bars-fixture {label}"));
        }
    }

    fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.flow.cancel();
        self.account.clear();
        self.password.clear();
        self.focus(window);
        self.mark("cancelled");
        cx.notify();
    }

    fn submit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.account.is_empty() || self.password.is_empty() {
            return;
        }
        let Some(generation) = self.flow.submit() else {
            return;
        };
        let invented = self.account == ACCOUNT && self.password == PASSWORD;
        self.account.clear();
        self.password.clear();
        self.focus(window);
        self.mark("pending");
        let scenario = self.scenario;
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            executor.timer(Duration::from_millis(850)).await;
            let phase = if invented {
                authenticate(scenario).await
            } else {
                Phase::BadPassword
            };
            let _ = this.update(cx, |this, cx| {
                if this.flow.finish(generation, phase) {
                    this.mark(match phase {
                        Phase::Code => "code",
                        Phase::Denied => "denied",
                        Phase::BadPassword => "bad-password",
                        _ => "unavailable",
                    });
                    cx.notify();
                } else {
                    this.mark("ignored");
                }
            });
        })
        .detach();
        cx.notify();
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let stroke = &event.keystroke;
        if stroke.modifiers.modified() {
            return;
        }
        if stroke.key == "escape" {
            self.cancel(window, cx);
        } else if stroke.key == "tab" {
            let stops: &[&FocusHandle] = if matches!(self.flow.phase, Phase::Pending | Phase::Code)
            {
                &[&self.cancel_focus]
            } else {
                &[
                    &self.account_focus,
                    &self.password_focus,
                    &self.submit_focus,
                ]
            };
            let index = stops
                .iter()
                .position(|f| f.is_focused(window))
                .unwrap_or_default();
            let step = if stroke.modifiers.shift {
                stops.len() - 1
            } else {
                1
            };
            stops[(index + step) % stops.len()].focus(window);
            cx.notify();
        } else {
            let (field, next) = if self.account_focus.is_focused(window) {
                (&mut self.account, &self.password_focus)
            } else if self.password_focus.is_focused(window) {
                (&mut self.password, &self.submit_focus)
            } else {
                return;
            };
            if stroke.key == "enter" {
                next.focus(window);
            } else if stroke.key == "backspace" {
                field.pop();
            } else if let Some(ch) = stroke
                .key_char
                .as_deref()
                .or(Some(stroke.key.as_str()))
                .filter(|s| s.len() == 1 && s.as_bytes()[0].is_ascii_graphic())
            {
                if field.len() < 24 {
                    field.push_str(ch);
                }
            } else {
                return;
            }
            cx.notify();
        }
        cx.stop_propagation();
    }
}

impl Render for Fixture {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let field = |id, label: &'static str, text: &str, focus: &FocusHandle| {
            let target = focus.clone();
            div()
                .id(id)
                .track_focus(focus)
                .h(px(32.))
                .w(px(250.))
                .px(px(8.))
                .flex()
                .items_center()
                .rounded_md()
                .bg(rgb(if focus.is_focused(window) {
                    0x365782
                } else {
                    0x293950
                }))
                .child(if text.is_empty() {
                    label.into()
                } else {
                    "•".repeat(text.len())
                })
                .on_click(move |_, window, _| target.focus(window))
        };
        let editable = !matches!(self.flow.phase, Phase::Pending | Phase::Code);
        let status = match self.flow.phase {
            Phase::SignIn => "Введите тестовый логин и пароль.",
            Phase::Pending => "Проверяем вход…",
            Phase::Code => "Требуется код подтверждения. Код не отправлен.",
            Phase::Denied => "В доступе отказано. Повторный вход не запущен.",
            Phase::BadPassword => "Неверный тестовый логин или пароль.",
            Phase::Unavailable => "Учебный сценарий недоступен.",
        };
        div()
            .id("bars-fixture")
            .track_focus(&self.surface_focus)
            .on_key_down(cx.listener(Self::key))
            .flex()
            .flex_col()
            .items_start()
            .p(px(12.))
            .gap(px(8.))
            .rounded_md()
            .bg(rgb(0x182338))
            .child("БАРС · учебный вход")
            .child("Только вымышленные данные. Соединения с МЭИ нет.")
            .child(div().text_size(px(13.)).child(status))
            .when(editable, |view| {
                view.child(field(
                    "fixture-account",
                    "Учебный логин",
                    &self.account,
                    &self.account_focus,
                ))
                .child(field(
                    "fixture-password",
                    "Учебный пароль",
                    &self.password,
                    &self.password_focus,
                ))
                .child(
                    super::button("fixture-submit", "Войти", true)
                        .track_focus(&self.submit_focus)
                        .when(self.submit_focus.is_focused(window), |b| {
                            b.bg(rgb(0x365782))
                        })
                        .on_click(cx.listener(|this, _, window, cx| this.submit(window, cx))),
                )
            })
            .when(!editable, |view| {
                view.child(
                    super::button("fixture-cancel", "Отмена", true)
                        .track_focus(&self.cancel_focus)
                        .on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))),
                )
            })
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn one_explicit_submit_reaches_code_through_portable_client() {
        let mut flow = Flow::default();
        let request = flow.submit().expect("signed-out permits submit");
        assert!(flow.submit().is_none(), "pending must not submit twice");
        let result = authenticate(Scenario::Code).await;
        assert!(flow.finish(request, result));
        assert_eq!(flow.phase, Phase::Code);
    }

    #[tokio::test]
    async fn cancel_invalidates_a_late_code_challenge() {
        let mut flow = Flow::default();
        let stale = flow.submit().unwrap();
        flow.cancel();
        let current = flow.submit().unwrap();
        assert!(!flow.finish(stale, authenticate(Scenario::Code).await));
        assert_eq!(flow.phase, Phase::Pending);
        assert!(flow.finish(current, authenticate(Scenario::Denied).await));
        assert_eq!(flow.phase, Phase::Denied);
    }

    #[tokio::test]
    async fn denial_and_bad_password_are_distinct() {
        assert_eq!(authenticate(Scenario::Denied).await, Phase::Denied);
        assert_eq!(
            authenticate(Scenario::BadPassword).await,
            Phase::BadPassword
        );
    }
}
