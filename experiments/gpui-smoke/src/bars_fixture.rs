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
    SendingCode,
    CodeSent,
    DeliveryLimited,
    DeliveryUnavailable,
    Denied,
    BadPassword,
    Unavailable,
}

impl Phase {
    fn accepts_credentials(self) -> bool {
        matches!(
            self,
            Self::SignIn | Self::Denied | Self::BadPassword | Self::Unavailable
        )
    }
}

#[derive(Default)]
struct Flow {
    phase: Phase,
    generation: u64,
}

impl Flow {
    fn submit(&mut self) -> Option<u64> {
        if !self.phase.accepts_credentials() {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.phase = Phase::Pending;
        Some(self.generation)
    }

    fn start_delivery(&mut self) -> Option<u64> {
        if self.phase != Phase::Code {
            return None;
        }
        self.generation = self.generation.wrapping_add(1);
        self.phase = Phase::SendingCode;
        Some(self.generation)
    }

    fn cancel(&mut self) {
        self.generation = self.generation.wrapping_add(1);
        self.phase = Phase::SignIn;
    }

    fn finish(&mut self, generation: u64, result: Phase) -> bool {
        if !matches!(self.phase, Phase::Pending | Phase::SendingCode)
            || self.generation != generation
        {
            return false;
        }
        self.phase = result;
        true
    }
}

#[derive(Clone, Copy)]
pub enum Scenario {
    Code,
    DeliveryLimited,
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
        let (status, body) = match (self.replies, request.is_post, request.url.path()) {
            (0, false, "/bars_web/") => (200, LOGIN),
            (1, true, "/bars_web/")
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
                    Scenario::Code | Scenario::DeliveryLimited => (200, CODE),
                    Scenario::Denied => (403, ""),
                    Scenario::BadPassword => (200, LOGIN),
                }
            }
            (2, false, "/bars_web/Auth/JSON_SendAF2_Code")
                if request.ajax
                    && request
                        .url
                        .query_pairs()
                        .any(|(k, v)| k == "tid" && v == "3") =>
            {
                match self.scenario {
                    Scenario::Code => (200, r#"{"success":true}"#),
                    Scenario::DeliveryLimited => (429, ""),
                    _ => return Err(Failure::InvalidState),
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
            retry_after: (status == 429).then_some(60),
        })
    }
}

async fn sign_in(scenario: Scenario) -> (Phase, Option<Client<Rehearsal>>) {
    let mut client = Client::new(Rehearsal {
        replies: 0,
        scenario,
    });
    let outcome = match client.open_login().await {
        Ok(()) => client.credentials(ACCOUNT, PASSWORD, false).await,
        Err(failure) => Err(failure),
    };
    match outcome {
        Ok(Auth::NeedsCode) => (Phase::Code, Some(client)),
        Err(Failure::AccessDenied) => (Phase::Denied, None),
        Err(Failure::CredentialsRejected) => (Phase::BadPassword, None),
        _ => (Phase::Unavailable, None),
    }
}

async fn request_delivery(client: &mut Client<Rehearsal>) -> Phase {
    match client.request_code().await {
        Ok(()) => Phase::CodeSent,
        Err(Failure::RateLimited) => Phase::DeliveryLimited,
        Err(_) => Phase::DeliveryUnavailable,
    }
}

pub struct Fixture {
    flow: Flow,
    client: Option<Client<Rehearsal>>,
    surface_focus: FocusHandle,
    account_focus: FocusHandle,
    password_focus: FocusHandle,
    submit_focus: FocusHandle,
    cancel_focus: FocusHandle,
    delivery_focus: FocusHandle,
    account: String,
    password: String,
    scenario: Scenario,
    trace: Option<Sender<String>>,
}

impl Fixture {
    pub fn new(scenario: Scenario, trace: Option<Sender<String>>, cx: &mut Context<Self>) -> Self {
        Self {
            flow: Flow::default(),
            client: None,
            surface_focus: cx.focus_handle(),
            account_focus: cx.focus_handle(),
            password_focus: cx.focus_handle(),
            submit_focus: cx.focus_handle(),
            cancel_focus: cx.focus_handle(),
            delivery_focus: cx.focus_handle(),
            account: String::new(),
            password: String::new(),
            scenario,
            trace,
        }
    }

    pub fn focus(&self, window: &mut Window) {
        if !self.flow.phase.accepts_credentials() {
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
        self.client = None;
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
            let (phase, client) = if invented {
                sign_in(scenario).await
            } else {
                (Phase::BadPassword, None)
            };
            let _ = this.update(cx, |this, cx| {
                if this.flow.finish(generation, phase) {
                    this.client = client;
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

    fn deliver(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.client.is_none() {
            return;
        }
        let Some(generation) = self.flow.start_delivery() else {
            return;
        };
        let Some(mut client) = self.client.take() else {
            return;
        };
        self.focus(window);
        self.mark("delivery-pending");
        let executor = cx.background_executor().clone();
        cx.spawn(async move |this, cx| {
            executor.timer(Duration::from_millis(850)).await;
            let phase = request_delivery(&mut client).await;
            let _ = this.update(cx, |this, cx| {
                if this.flow.finish(generation, phase) {
                    if phase == Phase::CodeSent {
                        this.client = Some(client);
                    }
                    this.mark(match phase {
                        Phase::CodeSent => "delivery-sent",
                        Phase::DeliveryLimited => "delivery-limited",
                        _ => "delivery-unavailable",
                    });
                    cx.notify();
                } else {
                    this.mark("delivery-ignored");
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
            let stops: &[&FocusHandle] = if self.flow.phase == Phase::Code {
                &[&self.delivery_focus, &self.cancel_focus]
            } else if self.flow.phase.accepts_credentials() {
                &[
                    &self.account_focus,
                    &self.password_focus,
                    &self.submit_focus,
                ]
            } else {
                &[&self.cancel_focus]
            };
            let index = stops.iter().position(|f| f.is_focused(window));
            let step = if stroke.modifiers.shift {
                stops.len() - 1
            } else {
                1
            };
            stops[index.map_or(0, |i| (i + step) % stops.len())].focus(window);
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
        let editable = self.flow.phase.accepts_credentials();
        let status = match self.flow.phase {
            Phase::SignIn => "Введите тестовый логин и пароль.",
            Phase::Pending => "Проверяем вход…",
            Phase::Code => "Требуется код подтверждения. Код не отправлен.",
            Phase::SendingCode => "Запрашиваем учебный код…",
            Phase::CodeSent => "Учебный код отправлен. Подтверждение пока недоступно.",
            Phase::DeliveryLimited => "Достигнут лимит отправки. Повторный запрос не запущен.",
            Phase::DeliveryUnavailable => "Не удалось запросить учебный код.",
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
            .when(self.flow.phase == Phase::Code, |view| {
                view.child(
                    super::button("fixture-send-code", "Отправить код", true)
                        .track_focus(&self.delivery_focus)
                        .when(self.delivery_focus.is_focused(window), |b| {
                            b.bg(rgb(0x365782))
                        })
                        .on_click(cx.listener(|this, _, window, cx| this.deliver(window, cx))),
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
        let result = sign_in(Scenario::Code).await.0;
        assert!(flow.finish(request, result));
        assert_eq!(flow.phase, Phase::Code);
    }

    #[tokio::test]
    async fn cancel_invalidates_a_late_code_challenge() {
        let mut flow = Flow::default();
        let stale = flow.submit().unwrap();
        flow.cancel();
        let current = flow.submit().unwrap();
        assert!(!flow.finish(stale, sign_in(Scenario::Code).await.0));
        assert_eq!(flow.phase, Phase::Pending);
        assert!(flow.finish(current, sign_in(Scenario::Denied).await.0));
        assert_eq!(flow.phase, Phase::Denied);
    }

    #[tokio::test]
    async fn denial_and_bad_password_are_distinct() {
        assert_eq!(sign_in(Scenario::Denied).await.0, Phase::Denied);
        assert_eq!(sign_in(Scenario::BadPassword).await.0, Phase::BadPassword);
    }
}

#[cfg(test)]
mod delivery_tests {
    use super::*;

    #[tokio::test]
    async fn explicit_delivery_uses_the_same_challenged_client_once() {
        let (phase, client) = sign_in(Scenario::Code).await;
        assert_eq!(phase, Phase::Code);
        let mut flow = Flow::default();
        let login = flow.submit().unwrap();
        assert!(flow.finish(login, phase));
        let send = flow.start_delivery().unwrap();
        assert!(flow.start_delivery().is_none());
        let outcome = request_delivery(&mut client.unwrap()).await;
        assert_eq!(outcome, Phase::CodeSent);
        assert!(flow.finish(send, outcome));
        assert!(flow.start_delivery().is_none());
    }

    #[tokio::test]
    async fn rate_limit_is_terminal_and_cancel_invalidates_late_delivery() {
        let (phase, client) = sign_in(Scenario::DeliveryLimited).await;
        let mut flow = Flow::default();
        let login = flow.submit().unwrap();
        assert!(flow.finish(login, phase));
        let send = flow.start_delivery().unwrap();
        let outcome = request_delivery(&mut client.unwrap()).await;
        assert_eq!(outcome, Phase::DeliveryLimited);
        assert!(flow.finish(send, outcome));
        assert!(flow.start_delivery().is_none());

        flow.cancel();
        let login = flow.submit().unwrap();
        assert!(flow.finish(login, Phase::Code));
        let send = flow.start_delivery().unwrap();
        flow.cancel();
        assert!(!flow.finish(send, Phase::CodeSent));
        assert_eq!(flow.phase, Phase::SignIn);
    }
}
