//! BARS owns one serial worker on the shared runtime. Only HTTP work is
//! interruptible; protected writes and logout finish in FIFO order.
use crate::bars_private::{PasswordChange, Record, SavedPassword, Vault};
use mpei_core::bars::{AcademicSnapshot, Auth, Client, Failure, Https, Verified};
use std::cell::{Cell, RefCell};
use std::future::Future;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;
use tokio::runtime::Handle;
use tokio::sync::{mpsc, oneshot};
use zeroize::Zeroizing;

pub(crate) enum Action {
    Load,
    Login {
        account: String,
        password: Zeroizing<String>,
        save: bool,
    },
    SavedLogin,
    SendCode,
    Confirm(Zeroizing<String>),
    Refresh,
    Cancel,
    Logout,
    Flush,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    SignIn,
    Code,
    Ready,
    Offline,
    Expired,
}

pub(crate) struct View {
    pub phase: Phase,
    pub status: &'static str,
    pub cached: Option<AcademicSnapshot>,
    pub can_use_password: bool,
    pub storage_warning: bool,
}

pub(crate) enum BarsEvent {
    View {
        generation: u64,
        pending: bool,
        view: Box<View>,
    },
    Flushed,
}

type Sink = Arc<dyn Fn(BarsEvent) + Send + Sync>;

struct Job {
    generation: u64,
    action: Action,
    cancel: oneshot::Receiver<()>,
}

pub(crate) struct BarsWork {
    queue: mpsc::UnboundedSender<Job>,
    cancel: RefCell<Option<oneshot::Sender<()>>>,
    generation: Cell<u64>,
}

impl BarsWork {
    pub fn new(
        runtime: &Handle,
        path: PathBuf,
        sink: impl Fn(BarsEvent) + Send + Sync + 'static,
    ) -> Self {
        let (queue, receiver) = mpsc::unbounded_channel();
        runtime.spawn(run(receiver, Arc::new(Vault(path)), Arc::new(sink)));
        Self {
            queue,
            cancel: RefCell::new(None),
            generation: Cell::new(0),
        }
    }

    pub fn push(&self, action: Action) -> bool {
        if let Some(cancel) = self.cancel.borrow_mut().take() {
            let _ = cancel.send(());
        }
        let (sender, cancel) = oneshot::channel();
        self.cancel.replace(Some(sender));
        let generation = self.generation.get().wrapping_add(1);
        // A flush must not invalidate the final UI state if main-window close is declined.
        if !matches!(action, Action::Flush) {
            self.generation.set(generation);
        }
        self.queue
            .send(Job {
                generation,
                action,
                cancel,
            })
            .is_ok()
    }

    pub fn current(&self, generation: u64) -> bool {
        self.generation.get() == generation
    }
}

struct Pending {
    account: String,
    password: PasswordChange,
}

struct Model {
    client: Option<Client<Https>>,
    record: Option<Record>,
    saved: Option<SavedPassword>,
    pending: Option<Pending>,
    phase: Phase,
    status: &'static str,
    storage_warning: bool,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            client: None,
            record: None,
            saved: None,
            pending: None,
            phase: Phase::SignIn,
            status: "Введите логин и пароль БАРС.",
            storage_warning: false,
        }
    }
}

impl Model {
    fn client(&mut self) -> Result<&mut Client<Https>, Failure> {
        if self.client.is_none() {
            self.client = Some(Client::new(Https::new()?));
        }
        Ok(self.client.as_mut().unwrap())
    }

    fn emit(&self, sink: &Sink, generation: u64, pending: bool) {
        sink(BarsEvent::View {
            generation,
            pending,
            view: Box::new(View {
                phase: self.phase,
                status: self.status,
                cached: self.record.as_ref().map(|record| record.snapshot.clone()),
                can_use_password: self.saved.is_some(),
                storage_warning: self.storage_warning,
            }),
        });
    }

    async fn persist(&mut self, vault: &Arc<Vault>, change: PasswordChange) {
        let Some(record) = self.record.clone() else {
            return;
        };
        match &change {
            PasswordChange::Save(saved) => self.saved = Some(saved.clone()),
            PasswordChange::Forget => self.saved = None,
            PasswordChange::Keep => {}
        }
        let vault = vault.clone();
        let ok = tokio::task::spawn_blocking(move || vault.write(&record, &change))
            .await
            .is_ok_and(|r| r.is_ok());
        if !ok {
            self.storage_warning = true;
        }
    }

    async fn logout(&mut self, vault: &Arc<Vault>) -> bool {
        self.record = None;
        self.saved = None;
        self.pending = None;
        if let Some(client) = &mut self.client {
            client.reset();
        }
        self.phase = Phase::SignIn;
        let vault = vault.clone();
        let cleared = tokio::task::spawn_blocking(move || vault.clear())
            .await
            .is_ok_and(|r| r.is_ok());
        self.storage_warning = !cleared;
        self.status = if cleared {
            "Вход в БАРС не выполнен."
        } else {
            "Не удалось удалить локальные данные. Повторите выход."
        };
        cleared
    }

    async fn login(
        &mut self,
        vault: &Arc<Vault>,
        account: String,
        password: Zeroizing<String>,
        save: bool,
        cancel: &mut oneshot::Receiver<()>,
    ) -> Result<Auth, Failure> {
        self.pending = None;
        // Never expose or retain a previous user's snapshot during account
        // switching, even when the new account cannot reach the server.
        if self
            .record
            .as_ref()
            .is_some_and(|record| record.account != account)
            && !self.logout(vault).await
        {
            return Err(Failure::InvalidState);
        }
        let result = interruptible(cancel, async {
            let client = self.client()?;
            client.open_login().await?;
            // Session and password retention are deliberately independent.
            client.credentials(&account, &password, true).await
        })
        .await;
        if result.is_ok() {
            let change = if save {
                PasswordChange::Save(SavedPassword {
                    account: account.clone(),
                    password: password.to_string(),
                })
            } else {
                PasswordChange::Forget
            };
            self.pending = Some(Pending {
                account,
                password: change,
            });
        }
        result
    }

    async fn publish(&mut self, vault: &Arc<Vault>, verified: Verified) {
        let (account, mut change) = if let Some(pending) = self.pending.take() {
            (pending.account, pending.password)
        } else if let Some(record) = &self.record {
            (record.account.clone(), PasswordChange::Keep)
        } else {
            return;
        };
        if self
            .record
            .as_ref()
            .is_some_and(|old| !old.snapshot.same_student(&verified.academics))
            && matches!(change, PasswordChange::Keep)
        {
            change = PasswordChange::Forget;
        }
        self.record = Some(Record {
            account,
            snapshot: verified.academics,
            session: Some(verified.session),
        });
        self.phase = Phase::Ready;
        self.status = "Данные БАРС обновлены.";
        self.persist(vault, change).await;
    }

    async fn refresh(&mut self, vault: &Arc<Vault>, cancel: &mut oneshot::Receiver<()>) {
        let result = interruptible(cancel, async { self.client()?.refresh().await }).await;
        match result {
            Ok(verified) => self.publish(vault, verified).await,
            Err(Failure::SessionExpired | Failure::InvalidState) => {
                self.phase = Phase::Expired;
                self.status = "Сессия истекла. Для обновления войдите снова.";
                if let Some(record) = &mut self.record
                    && record.session.take().is_some()
                {
                    self.persist(vault, PasswordChange::Keep).await;
                }
            }
            Err(error) => {
                self.phase = Phase::Offline;
                self.status = failure_text(error);
                if let Some(record) = &mut self.record
                    && let Some(renewed) = self.client.as_mut().and_then(Client::take_renewal)
                    && renewed.matches(&record.snapshot)
                    && error != Failure::Cancelled
                {
                    record.session = Some(renewed);
                    self.persist(vault, PasswordChange::Keep).await;
                }
            }
        }
    }
}

async fn interruptible<T>(
    cancel: &mut oneshot::Receiver<()>,
    work: impl Future<Output = Result<T, Failure>>,
) -> Result<T, Failure> {
    tokio::select! {
        biased;
        _ = cancel => Err(Failure::Cancelled),
        result = tokio::time::timeout(Duration::from_secs(60), work) => result.unwrap_or(Err(Failure::Network)),
    }
}

async fn run(mut jobs: mpsc::UnboundedReceiver<Job>, vault: Arc<Vault>, sink: Sink) {
    let mut model = Model::default();
    while let Some(Job {
        generation,
        action,
        mut cancel,
    }) = jobs.recv().await
    {
        match action {
            Action::Flush => {
                sink(BarsEvent::Flushed);
                continue;
            }
            Action::Load => {
                let disk = vault.clone();
                let restored = tokio::task::spawn_blocking(move || disk.load()).await;
                if let Ok(restored) = restored {
                    model.storage_warning = restored.damaged;
                    model.saved = restored.password;
                    model.record = restored.record;
                } else {
                    model.storage_warning = true;
                }
                let session = model
                    .record
                    .as_ref()
                    .and_then(|record| record.session.clone());
                if let Some(session) = session {
                    model.phase = Phase::Offline;
                    model.status = "Проверяем сохранённую сессию…";
                    model.emit(&sink, generation, true);
                    match model.client().and_then(|client| client.restore(session)) {
                        Ok(()) => model.refresh(&vault, &mut cancel).await,
                        Err(Failure::SessionExpired) => {
                            model.phase = Phase::Expired;
                            model.status = "Сессия истекла. Для обновления войдите снова.";
                            if let Some(record) = &mut model.record {
                                record.session = None;
                            }
                            model.persist(&vault, PasswordChange::Keep).await;
                        }
                        Err(error) => model.status = failure_text(error),
                    }
                } else if model.record.is_some() {
                    model.phase = Phase::Expired;
                    model.status = "Сохранённые данные. Для обновления войдите в БАРС.";
                }
            }
            Action::Login { .. } | Action::SavedLogin => {
                let input = match action {
                    Action::Login {
                        account,
                        password,
                        save,
                    } => Some((account, password, save)),
                    Action::SavedLogin => model.saved.as_ref().map(|saved| {
                        (
                            saved.account.clone(),
                            Zeroizing::new(saved.password.clone()),
                            true,
                        )
                    }),
                    _ => unreachable!(),
                };
                if let Some((account, password, save)) = input {
                    match model
                        .login(&vault, account, password, save, &mut cancel)
                        .await
                    {
                        Ok(Auth::NeedsCode) => {
                            model.phase = Phase::Code;
                            model.status = "Отправляем код в MAX…";
                            model.emit(&sink, generation, true);
                            deliver(&mut model, &mut cancel).await;
                        }
                        Ok(Auth::Complete(verified)) => model.publish(&vault, *verified).await,
                        Err(error) => {
                            model.phase = Phase::SignIn;
                            model.status = failure_text(error);
                        }
                    }
                }
            }
            Action::SendCode => deliver(&mut model, &mut cancel).await,
            Action::Confirm(code) => {
                match interruptible(&mut cancel, async { model.client()?.confirm(&code).await })
                    .await
                {
                    Ok(verified) => model.publish(&vault, verified).await,
                    Err(error) => {
                        if !model.client.as_ref().is_some_and(Client::has_challenge) {
                            model.pending = None;
                            model.phase = Phase::SignIn;
                        }
                        model.status = failure_text(error);
                    }
                }
            }
            Action::Refresh => model.refresh(&vault, &mut cancel).await,
            Action::Cancel => {
                model.pending = None;
                if let Some(client) = &mut model.client
                    && !client.has_session()
                {
                    client.reset();
                    model.phase = if model.record.is_some() {
                        Phase::Expired
                    } else {
                        Phase::SignIn
                    };
                }
                model.status = "Операция отменена.";
            }
            Action::Logout => {
                model.logout(&vault).await;
            }
        }
        model.emit(&sink, generation, false);
    }
}

async fn deliver(model: &mut Model, cancel: &mut oneshot::Receiver<()>) {
    model.status = match interruptible(cancel, async { model.client()?.request_code().await }).await
    {
        Ok(()) => "Код отправлен в MAX. Введите его ниже.",
        Err(Failure::SessionExpired) => {
            model.phase = Phase::SignIn;
            model.pending = None;
            "Проверочная сессия истекла. Войдите снова."
        }
        Err(error) => failure_text(error),
    };
}

fn failure_text(error: Failure) -> &'static str {
    match error {
        Failure::Network => "Нет связи с БАРС. Сохранённые данные не изменены.",
        Failure::RateLimited => "БАРС ограничил число запросов. Повторите попытку позже.",
        Failure::CredentialsRejected => "БАРС не принял логин или пароль.",
        Failure::CodeRejected => "БАРС не принял код. Проверьте его и повторите попытку.",
        Failure::DeliveryRejected => "БАРС не отправил код в MAX. Попробуйте позже.",
        Failure::AccessDenied => "Доступ отклонён. Сохранённые данные не изменены.",
        Failure::SessionExpired => "Сессия БАРС истекла. Войдите снова.",
        Failure::StudentUnavailable | Failure::StudentMismatch | Failure::AmbiguousStudent => {
            "Не удалось подтвердить, что данные принадлежат вам."
        }
        Failure::MalformedRecords => {
            "Не удалось прочитать данные БАРС. Сохранённые данные не изменены."
        }
        Failure::Cancelled => "Операция отменена.",
        _ => "Не удалось завершить операцию БАРС. Попробуйте снова.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc as completed;

    #[test]
    fn cancellation_and_logout_supersede_the_old_view_and_flush_in_order() {
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_time()
            .build()
            .unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let (send, receive) = completed::channel();
        let work = BarsWork::new(
            runtime.handle(),
            scratch.path().join("bars"),
            move |event| {
                let _ = send.send(event);
            },
        );
        assert!(work.push(Action::Load));
        assert!(work.push(Action::Cancel));
        assert!(work.push(Action::Logout));
        assert!(work.push(Action::Flush));
        let next = || receive.recv_timeout(Duration::from_secs(3)).unwrap();
        for expected in [1, 2, 3] {
            let BarsEvent::View {
                generation,
                pending: false,
                view,
            } = next()
            else {
                panic!("unexpected view")
            };
            assert_eq!(generation, expected);
            assert_eq!(work.current(generation), expected == 3);
            assert!(view.cached.is_none());
        }
        assert!(matches!(next(), BarsEvent::Flushed));
    }

    #[tokio::test]
    async fn a_cancelled_new_account_cannot_expose_the_previous_students_snapshot() {
        let scratch = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault(scratch.path().join("bars")));
        let previous = crate::bars_private::tests::record("fixture-a", "synthetic-student-a");
        vault.write(&previous, &PasswordChange::Forget).unwrap();
        let (jobs, receiver) = mpsc::unbounded_channel();
        let (events, mut output) = mpsc::unbounded_channel();
        let disk = vault.clone();
        let runtime = tokio::spawn(run(
            receiver,
            disk,
            Arc::new(move |event| {
                let _ = events.send(event);
            }),
        ));
        let (_, load) = oneshot::channel();
        jobs.send(Job {
            generation: 1,
            action: Action::Load,
            cancel: load,
        })
        .ok()
        .unwrap();
        let BarsEvent::View { view, .. } = output.recv().await.unwrap() else {
            panic!()
        };
        assert_eq!(view.cached.unwrap().name, "synthetic-student-a");
        let (cancel, login) = oneshot::channel();
        cancel.send(()).unwrap();
        jobs.send(Job {
            generation: 2,
            action: Action::Login {
                account: "fixture-b".to_owned(),
                password: Zeroizing::new("synthetic".to_owned()),
                save: false,
            },
            cancel: login,
        })
        .ok()
        .unwrap();
        let BarsEvent::View { view, .. } = output.recv().await.unwrap() else {
            panic!()
        };
        assert!(view.cached.is_none());
        assert!(vault.load().record.is_none());
        drop(jobs);
        runtime.await.unwrap();
    }

    #[tokio::test]
    async fn cancellation_drops_an_in_flight_future_without_retrying() {
        let (cancel, mut token) = oneshot::channel();
        cancel.send(()).unwrap();
        assert_eq!(
            interruptible(&mut token, std::future::pending::<Result<(), Failure>>()).await,
            Err(Failure::Cancelled),
        );
    }
}
