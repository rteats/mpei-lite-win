//! BARS owns one serial worker on the shared runtime. Only HTTP work is
//! interruptible; protected writes and logout finish in FIFO order.
use crate::bars_browser_state::{BrowserCookies, BrowserState};
use crate::bars_journal::BarsJournal;
use crate::bars_private::{PasswordChange, Record, SaveFailure, SavedPassword, Vault};
use DiagnosticKind::{Operation, StorageDelete, StorageRead, StorageWrite};
use DiagnosticStage::{
    CodeConfirmation, Credentials, LoginForm, MaxDelivery, ProtectedStorage, SessionRestoration,
};
use mpei_core::bars::{
    AcademicSnapshot, Auth, Client, DiagnosticKind, DiagnosticStage, Failure, GradeChange,
    GradeChangeTracker, Https, NetworkFailure, Outcome, Trace, Transport, Verified,
};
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
    BrowserImport(Box<AcademicSnapshot>, Option<BrowserCookies>),
    BrowserExpired,
    AcknowledgeGrades(Vec<GradeChange>),
    Cancel,
    Logout,
    Flush,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    BrowserReady,
    BrowserExpired,
    CleanupRequired,
    RestoreUnavailable,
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
    pub grade_changes: Vec<GradeChange>,
    pub browser_cookies: Option<BrowserCookies>,
    pub can_use_password: bool,
    pub storage_warning: bool,
}

pub(crate) enum BarsEvent {
    View {
        generation: u64,
        pending: bool,
        view: Box<View>,
    },
    Flushed {
        cleanup_required: bool,
    },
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
    pub browser_trace: Trace,
    pub runtime: Handle,
}

impl BarsWork {
    pub fn new(
        runtime: &Handle,
        path: PathBuf,
        journal: Option<Arc<BarsJournal>>,
        sink: impl Fn(BarsEvent) + Send + Sync + 'static,
    ) -> Self {
        let browser_trace = journal
            .as_ref()
            .map(|journal| journal.observer())
            .unwrap_or_default();
        let (queue, receiver) = mpsc::unbounded_channel();
        runtime.spawn(run(
            receiver,
            Arc::new(Vault(path)),
            Arc::new(sink),
            journal,
        ));
        Self {
            queue,
            cancel: RefCell::new(None),
            generation: Cell::new(0),
            browser_trace,
            runtime: runtime.clone(),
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

struct Model<T = Https> {
    client: Option<Client<T>>,
    connect: fn() -> Result<T, Failure>,
    trace: Trace,
    record: Option<Record>,
    saved: Option<SavedPassword>,
    pending: Option<Pending>,
    phase: Phase,
    status: &'static str,
    storage_warning: bool,
}

impl Default for Model {
    fn default() -> Self {
        Self::new(Https::new)
    }
}

impl<T: Transport> Model<T> {
    fn new(connect: fn() -> Result<T, Failure>) -> Self {
        Self {
            client: None,
            connect,
            trace: Trace::default(),
            record: None,
            saved: None,
            pending: None,
            phase: Phase::SignIn,
            status: "Введите логин и пароль БАРС.",
            storage_warning: false,
        }
    }

    fn client(&mut self, stage: DiagnosticStage) -> Result<&mut Client<T>, Failure> {
        if self.client.is_none() {
            let observation = self.trace.measure(stage, Operation, None);
            let transport = match (self.connect)() {
                Ok(transport) => transport,
                Err(error) => {
                    observation.finish(error.into());
                    return Err(error);
                }
            };
            self.client = Some(Client::new(transport).with_trace(self.trace.clone()));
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
                grade_changes: self
                    .record
                    .as_ref()
                    .map_or_else(Vec::new, |record| record.grade_changes.pending().to_vec()),
                browser_cookies: self
                    .record
                    .as_ref()
                    .and_then(|record| record.browser.as_ref())
                    .and_then(BrowserState::refresh_cookies),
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
        let observation = self.trace.measure(ProtectedStorage, StorageWrite, None);
        let result = tokio::task::spawn_blocking(move || vault.write(&record, &change)).await;
        observation.finish(match &result {
            Ok(Ok(())) => Outcome::Ok,
            Ok(Err(SaveFailure::CleanupRequired)) => Outcome::CleanupRequired,
            _ => Outcome::StorageFailure,
        });
        match result {
            Ok(Ok(())) => self.storage_warning = false,
            Ok(Err(SaveFailure::Storage)) => self.storage_warning = true,
            Ok(Err(SaveFailure::CleanupRequired)) | Err(_) => self.quarantine(),
        }
    }

    fn quarantine(&mut self) {
        self.record = None;
        self.saved = None;
        self.pending = None;
        if let Some(client) = &mut self.client {
            client.reset();
        }
        self.phase = Phase::CleanupRequired;
        self.storage_warning = true;
        self.status = "Удаление данных БАРС не завершено. Повторите удаление.";
    }

    async fn logout(&mut self, vault: &Arc<Vault>) -> bool {
        self.quarantine();
        let observation = self.trace.measure(ProtectedStorage, StorageDelete, None);
        let vault = vault.clone();
        let cleared = tokio::task::spawn_blocking(move || vault.clear())
            .await
            .is_ok_and(|r| r.is_ok());
        observation.finish(if cleared {
            Outcome::Ok
        } else {
            Outcome::CleanupRequired
        });
        if cleared {
            self.phase = Phase::SignIn;
            self.storage_warning = false;
            self.status = "Вход в БАРС не выполнен.";
        }
        cleared
    }

    async fn login(
        &mut self,
        vault: &Arc<Vault>,
        account: String,
        password: Zeroizing<String>,
        save: bool,
        cancel: &mut oneshot::Receiver<()>,
    ) -> Result<Auth, &'static str> {
        if self.phase == Phase::CleanupRequired
            || self
                .record
                .as_ref()
                .is_some_and(|record| record.browser.is_some())
        {
            return Err(failure_text(Failure::InvalidState));
        }
        self.pending = None;
        // Never expose or retain a previous user's snapshot during account
        // switching, even when the new account cannot reach the server.
        if self
            .record
            .as_ref()
            .is_some_and(|record| record.account != account)
            && !self.logout(vault).await
        {
            return Err(failure_text(Failure::InvalidState));
        }
        let trace = self.trace.clone();
        let mut denied_before_submission = false;
        let result = observed(cancel, &trace, Credentials, async {
            let client = self.client(LoginForm)?;
            let form = client.open_login().await;
            denied_before_submission = matches!(form, Err(Failure::AccessDenied));
            form?;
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
        result.map_err(|error| {
            if denied_before_submission {
                LOGIN_PAGE_DENIED
            } else {
                failure_text(error)
            }
        })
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
        let grade_changes = self.grade_changes_for(&account, &verified.academics);
        self.record = Some(Record {
            browser: None,
            account,
            snapshot: verified.academics,
            grade_changes,
            session: Some(verified.session),
        });
        self.phase = Phase::Ready;
        self.status = "Данные БАРС обновлены.";
        self.persist(vault, change).await;
    }

    async fn import_browser(
        &mut self,
        vault: &Arc<Vault>,
        snapshot: AcademicSnapshot,
        cookies: Option<BrowserCookies>,
    ) {
        let existing = self.record.as_ref().and_then(|old| old.browser.as_ref());
        if !snapshot.valid()
            || self.saved.is_some()
            || match &self.record {
                Some(old) => old.browser.is_none() || !old.snapshot.same_student(&snapshot),
                None => self.storage_warning,
            }
        {
            self.status = "Другой аккаунт БАРС. Выйдите, чтобы сменить аккаунт.";
            return;
        }
        let browser = BrowserState {
            // A failed cookie export is not proof the previous session ended.
            cookies: match cookies {
                Some(cookies) if cookies.0.is_empty() => None,
                Some(cookies) if cookies.valid() => Some(cookies),
                _ => existing.and_then(BrowserState::refresh_cookies),
            },
        };
        (self.phase, self.status) = browser_status(&browser, true);
        let grade_changes = self.grade_changes_for("webview2", &snapshot);
        self.record = Some(Record {
            browser: Some(browser),
            account: "webview2".into(),
            snapshot,
            grade_changes,
            session: None,
        });
        self.persist(vault, PasswordChange::Keep).await;
    }

    fn grade_changes_for(&self, account: &str, snapshot: &AcademicSnapshot) -> GradeChangeTracker {
        let old = self.record.as_ref().filter(|old| old.account == account);
        let mut changes =
            old.map_or_else(GradeChangeTracker::default, |old| old.grade_changes.clone());
        changes.observe(old.map(|old| &old.snapshot), snapshot);
        changes
    }

    async fn acknowledge_grades(&mut self, vault: &Arc<Vault>, reviewed: &[GradeChange]) {
        let Some(record) = self.record.as_mut() else {
            return;
        };
        let prior = record.grade_changes.clone();
        if !record.grade_changes.acknowledge(reviewed) {
            return;
        }
        self.persist(vault, PasswordChange::Keep).await;
        // Don't show an acknowledgement as complete when its durable write
        // failed; leaving the highlight visible makes a later retry possible.
        if self.storage_warning
            && let Some(record) = self.record.as_mut()
        {
            record.grade_changes = prior;
        }
    }

    async fn expire_browser(&mut self, vault: &Arc<Vault>) {
        if let Some(browser) = self
            .record
            .as_mut()
            .and_then(|record| record.browser.as_mut())
        {
            browser.cookies = None;
            self.phase = Phase::BrowserExpired;
            self.status = "Сессия БАРС истекла. Сохранённые данные доступны; войдите снова.";
            self.persist(vault, PasswordChange::Keep).await;
        }
    }

    async fn load_local(&mut self, vault: &Arc<Vault>) -> bool {
        let observation = self.trace.measure(ProtectedStorage, StorageRead, None);
        let disk = vault.clone();
        let restored = tokio::task::spawn_blocking(move || disk.load()).await;
        observation.finish(match &restored {
            Ok(state) if state.cleanup_required => Outcome::CleanupRequired,
            Ok(state) if state.damaged => Outcome::StorageFailure,
            Ok(state) if state.record.is_some() => Outcome::Ok,
            Ok(_) => Outcome::NotPresent,
            Err(_) => Outcome::StorageFailure,
        });
        let Ok(restored) = restored else {
            self.quarantine();
            return false;
        };
        if restored.cleanup_required {
            self.quarantine();
            return false;
        }
        self.storage_warning = restored.damaged;
        self.saved = restored.password;
        self.record = restored.record;
        if let Some(browser) = self
            .record
            .as_ref()
            .and_then(|record| record.browser.as_ref())
        {
            (self.phase, self.status) = browser_status(browser, false);
            return false; // Never initialize the native transport for a browser account.
        }
        if self
            .record
            .as_ref()
            .is_some_and(|record| record.session.is_some())
        {
            self.phase = Phase::Offline;
            self.status = "Проверяем сохранённую сессию…";
            true
        } else {
            self.trace
                .measure(SessionRestoration, Operation, None)
                .finish(if restored.damaged {
                    Outcome::StorageFailure
                } else {
                    Outcome::NotPresent
                });
            if self.record.is_none() && restored.damaged {
                // A failed vault read does not prove that the account is gone.
                self.phase = Phase::Offline;
                self.status = "Не удалось прочитать данные БАРС. Повторите попытку.";
            } else {
                self.phase = Phase::SignIn;
                self.status = if self.record.is_some() {
                    "Сохранённые данные. Для обновления войдите в БАРС."
                } else {
                    "Введите логин и пароль БАРС."
                };
            }
            false
        }
    }

    async fn refresh(&mut self, vault: &Arc<Vault>, cancel: &mut oneshot::Receiver<()>) {
        let persisted = self
            .record
            .as_ref()
            .and_then(|record| record.session.clone());
        let trace = self.trace.clone();
        let observation = trace.measure(SessionRestoration, Operation, None);
        let result = observed(cancel, &trace, SessionRestoration, async {
            let client = self.client(SessionRestoration)?;
            if !client.has_session() {
                client.restore(persisted.ok_or(Failure::InvalidState)?)?;
            }
            client.refresh().await
        })
        .await;
        observation.result(&result, Outcome::Verified);
        match result {
            Ok(verified) => self.publish(vault, verified).await,
            Err(Failure::SessionExpired) => {
                self.phase = Phase::Expired;
                self.status = "Сессия истекла. Для обновления войдите снова.";
                if let Some(record) = &mut self.record
                    && record.session.take().is_some()
                {
                    self.persist(vault, PasswordChange::Keep).await;
                }
            }
            Err(Failure::InvalidState) => {
                self.phase = Phase::RestoreUnavailable;
                self.status =
                    "Не удалось восстановить сессию. Повторите попытку или войдите снова.";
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

fn browser_status(browser: &BrowserState, fresh: bool) -> (Phase, &'static str) {
    match (browser.refresh_cookies().is_some(), fresh) {
        (true, true) => (Phase::BrowserReady, "Данные БАРС обновлены."),
        (true, false) => (Phase::BrowserReady, "Сохранённые данные БАРС."),
        (false, true) => (
            Phase::BrowserExpired,
            "Данные обновлены. Для следующего обновления может понадобиться вход.",
        ),
        (false, false) => (
            Phase::BrowserExpired,
            "Сохранённые данные доступны. Для обновления войдите в БАРС.",
        ),
    }
}

async fn observed<T>(
    cancel: &mut oneshot::Receiver<()>,
    trace: &Trace,
    stage: DiagnosticStage,
    work: impl Future<Output = Result<T, Failure>>,
) -> Result<T, Failure> {
    let observation = trace.measure(stage, Operation, None);
    tokio::select! {
        biased;
        _ = cancel => {
            observation.finish(Outcome::Cancelled);
            Err(Failure::Cancelled)
        }
        result = tokio::time::timeout(Duration::from_secs(60), work) => match result {
            Ok(result) => result,
            Err(_) => {
                observation.finish_http(Outcome::Network, None, Some(NetworkFailure::Timeout));
                Err(Failure::Network)
            }
        },
    }
}

async fn run(
    mut jobs: mpsc::UnboundedReceiver<Job>,
    vault: Arc<Vault>,
    sink: Sink,
    journal: Option<Arc<BarsJournal>>,
) {
    let mut model = Model::default();
    if let Some(journal) = &journal {
        model.trace = journal.observer();
    }
    while let Some(Job {
        generation,
        action,
        mut cancel,
    }) = jobs.recv().await
    {
        match action {
            Action::Flush => {
                if let Some(journal) = &journal {
                    journal.flush().await;
                }
                sink(BarsEvent::Flushed {
                    cleanup_required: model.phase == Phase::CleanupRequired,
                });
                continue;
            }
            Action::Logout => {
                model.logout(&vault).await;
            }
            Action::Login { .. } | Action::SavedLogin
                if model.record.is_none()
                    && model.storage_warning
                    && model.phase == Phase::Offline => {}
            _ if model.phase == Phase::CleanupRequired => {
                // In particular, queued or repeated login commands must not
                // run while a previous account is still on disk.
            }
            Action::Load => {
                if model.load_local(&vault).await {
                    model.emit(&sink, generation, true);
                    model.refresh(&vault, &mut cancel).await;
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
                        Err(error) if model.phase != Phase::CleanupRequired => {
                            model.phase = Phase::SignIn;
                            model.status = error;
                        }
                        Err(_) => {}
                    }
                }
            }
            Action::SendCode => deliver(&mut model, &mut cancel).await,
            Action::Confirm(code) => {
                let trace = model.trace.clone();
                match observed(&mut cancel, &trace, CodeConfirmation, async {
                    model.client(CodeConfirmation)?.confirm(&code).await
                })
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
            Action::BrowserImport(snapshot, cookies) => {
                model.import_browser(&vault, *snapshot, cookies).await;
            }
            Action::BrowserExpired => model.expire_browser(&vault).await,
            Action::AcknowledgeGrades(reviewed) => {
                model.acknowledge_grades(&vault, &reviewed).await
            }
            Action::Refresh
                if model
                    .record
                    .as_ref()
                    .is_some_and(|record| record.browser.is_some()) => {}
            Action::Refresh => {
                if model.record.is_some() || model.load_local(&vault).await {
                    model.refresh(&vault, &mut cancel).await;
                }
            }
            Action::Cancel => {
                model.pending = None;
                if let Some(client) = &mut model.client
                    && !client.has_session()
                {
                    client.reset();
                    model.phase = if model
                        .record
                        .as_ref()
                        .is_some_and(|record| record.session.is_some())
                    {
                        Phase::Offline
                    } else {
                        Phase::SignIn
                    };
                }
                model.status = "Операция отменена.";
            }
        }
        if let Some(journal) = &journal {
            journal.flush().await;
        }
        model.emit(&sink, generation, false);
    }
}

async fn deliver(model: &mut Model, cancel: &mut oneshot::Receiver<()>) {
    let trace = model.trace.clone();
    model.status = match observed(cancel, &trace, MaxDelivery, async {
        model.client(MaxDelivery)?.request_code().await
    })
    .await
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

const LOGIN_PAGE_DENIED: &str = "БАРС отклонил загрузку страницы входа. Логин и пароль не отправлены. Используйте официальный сайт в браузере.";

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
            None,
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
        assert!(matches!(
            next(),
            BarsEvent::Flushed {
                cleanup_required: false
            }
        ));
    }

    #[test]
    fn browser_slot_survives_restart_expiry_and_rejects_another_student_until_logout() {
        use crate::bars_browser_state::{BrowserCookie, SameSite};
        use crate::bars_private::tests::record;
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_time()
            .build()
            .unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("bars");
        let (send, receive) = completed::channel();
        let new_worker = || {
            let send = send.clone();
            BarsWork::new(runtime.handle(), path.clone(), None, move |event| {
                let _ = send.send(event);
            })
        };
        let next = || match receive.recv_timeout(Duration::from_secs(5)).unwrap() {
            BarsEvent::View {
                view,
                pending: false,
                ..
            } => view,
            _ => panic!("browser cache should start without running a native refresh"),
        };
        let import = |student| {
            Action::BrowserImport(
                Box::new(record("fixture", student).snapshot),
                Some(BrowserCookies(vec![BrowserCookie {
                    name: "test".into(),
                    value: "private-fixture-cookie".into(),
                    domain: "bars.mpei.ru".into(),
                    path: "/bars_web/".into(),
                    expires: None,
                    http_only: true,
                    same_site: SameSite::Strict,
                }])),
            )
        };
        let worker = new_worker();
        assert!(worker.push(Action::Load));
        assert!(next().cached.is_none());
        assert!(worker.push(import("synthetic-student-a")));
        assert!(next().browser_cookies.is_some());
        drop(worker);

        let worker = new_worker();
        assert!(worker.push(Action::Load));
        let cached = next();
        assert!(cached.phase == Phase::BrowserReady && cached.browser_cookies.is_some());
        assert_eq!(cached.cached.unwrap().name, "synthetic-student-a");
        assert!(worker.push(import("synthetic-student-b")));
        assert_eq!(next().cached.unwrap().name, "synthetic-student-a");
        assert!(worker.push(Action::BrowserExpired));
        let expired = next();
        assert!(expired.phase == Phase::BrowserExpired && expired.browser_cookies.is_none());
        assert_eq!(expired.cached.unwrap().name, "synthetic-student-a");
        drop(worker);

        let worker = new_worker();
        assert!(worker.push(Action::Load));
        let expired = next();
        assert!(expired.phase == Phase::BrowserExpired && expired.browser_cookies.is_none());
        assert_eq!(expired.cached.unwrap().name, "synthetic-student-a");
        assert!(worker.push(Action::Logout));
        assert!(next().cached.is_none());
        assert!(worker.push(import("synthetic-student-b")));
        assert_eq!(next().cached.unwrap().name, "synthetic-student-b");
    }

    #[test]
    fn protected_grade_alerts_survive_restart_and_failed_import_then_acknowledge() {
        use crate::bars_private::tests::record;
        use mpei_core::bars::ActivityKind;
        use std::{fs, os::windows::fs::OpenOptionsExt};
        let runtime = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(1)
            .enable_time()
            .build()
            .unwrap();
        let scratch = tempfile::tempdir().unwrap();
        let path = scratch.path().join("bars");
        let (send, receive) = completed::channel();
        let new_worker = || {
            let send = send.clone();
            BarsWork::new(runtime.handle(), path.clone(), None, move |event| {
                let _ = send.send(event);
            })
        };
        let next = || match receive.recv_timeout(Duration::from_secs(5)).unwrap() {
            BarsEvent::View {
                view,
                pending: false,
                ..
            } => view,
            _ => panic!("browser account should not use native HTTP"),
        };
        let import = |student, grade: Option<&str>| {
            let mut snapshot = record("webview2", student).snapshot;
            let activity = &mut snapshot.disciplines[0].activities[0];
            activity.kind = ActivityKind::Assessment;
            activity.mark_and_date = grade.map(str::to_owned);
            Action::BrowserImport(Box::new(snapshot), None)
        };
        let worker = new_worker();
        assert!(worker.push(Action::Load));
        assert!(next().cached.is_none());
        assert!(worker.push(import("synthetic-student-a", Some("3 (01.10)"))));
        assert!(next().grade_changes.is_empty());
        assert!(worker.push(import("synthetic-student-a", Some("4 (11.10)"))));
        assert_eq!(next().grade_changes[0].after, "4");
        let mut incomplete = record("webview2", "synthetic-student-a").snapshot;
        incomplete.semester.clear();
        assert!(worker.push(Action::BrowserImport(Box::new(incomplete), None)));
        let failed = next();
        assert_eq!(failed.grade_changes.len(), 1);
        assert_eq!(
            failed.cached.unwrap().disciplines[0].activities[0]
                .mark_and_date
                .as_deref(),
            Some("4 (11.10)")
        );
        assert!(worker.push(import("synthetic-student-b", Some("5"))));
        assert_eq!(next().cached.unwrap().name, "synthetic-student-a");
        drop(worker);

        let worker = new_worker();
        assert!(worker.push(Action::Load));
        let cached = next();
        assert_eq!(cached.grade_changes[0].before.as_deref(), Some("3"));
        let protected = fs::read_dir(&path)
            .unwrap()
            .filter_map(Result::ok)
            .map(|entry| entry.path().join("records.bin"))
            .find(|candidate| candidate.is_file())
            .unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(protected)
            .unwrap();
        assert!(worker.push(Action::AcknowledgeGrades(cached.grade_changes.clone())));
        let failed_ack = next();
        assert!(failed_ack.storage_warning && failed_ack.grade_changes.len() == 1);
        drop(lock);
        assert!(worker.push(Action::AcknowledgeGrades(cached.grade_changes)));
        assert!(next().grade_changes.is_empty());
        drop(worker);

        let worker = new_worker();
        assert!(worker.push(Action::Load));
        assert!(next().grade_changes.is_empty());
        assert!(worker.push(import("synthetic-student-a", Some("5"))));
        assert_eq!(next().grade_changes.len(), 1);
        assert!(worker.push(Action::Logout));
        let cleared = next();
        assert!(cleared.cached.is_none() && cleared.grade_changes.is_empty());
        assert!(worker.push(import("synthetic-student-b", Some("4"))));
        assert!(next().grade_changes.is_empty());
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
            None,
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
    async fn failed_logout_blocks_repeated_account_changes_and_exit_until_retry() {
        use std::{fs, os::windows::fs::OpenOptionsExt};
        let scratch = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault(scratch.path().join("bars")));
        let previous = crate::bars_private::tests::record("fixture-a", "synthetic-student-a");
        vault.write(&previous, &PasswordChange::Forget).unwrap();
        let lock = fs::OpenOptions::new()
            .read(true)
            .share_mode(3)
            .open(vault.0.join("active.bin"))
            .unwrap();

        let (jobs, receiver) = mpsc::unbounded_channel();
        let (events, mut output) = mpsc::unbounded_channel();
        let worker = tokio::spawn(run(
            receiver,
            vault.clone(),
            Arc::new(move |event| {
                let _ = events.send(event);
            }),
            None,
        ));
        let submit = |generation, action| {
            let (sender, cancel) = oneshot::channel();
            // The account-change check precedes the HTTP cancellable region.
            // These closed tokens prevent accidental network on a regression.
            drop(sender);
            assert!(
                jobs.send(Job {
                    generation,
                    action,
                    cancel
                })
                .is_ok()
            );
        };
        submit(1, Action::Load);
        let BarsEvent::View { view, .. } = output.recv().await.unwrap() else {
            panic!()
        };
        assert!(view.cached.is_some());
        // The first account change attempts deletion and fails. None of the
        // repeated credentials may clear the unresolved state or publish data.
        for generation in 2..=4 {
            submit(
                generation,
                Action::Login {
                    account: "fixture-b".into(),
                    password: Zeroizing::new("synthetic".into()),
                    save: false,
                },
            );
            let BarsEvent::View { view, .. } = output.recv().await.unwrap() else {
                panic!()
            };
            assert!(view.phase == Phase::CleanupRequired && view.cached.is_none());
            assert!(!view.can_use_password);
        }
        submit(5, Action::Flush);
        assert!(matches!(
            output.recv().await,
            Some(BarsEvent::Flushed {
                cleanup_required: true
            })
        ));
        assert!(vault.cleanup_pending());
        assert!(Vault(vault.0.clone()).load().cleanup_required);
        drop(lock);
        submit(6, Action::Logout);
        let BarsEvent::View { view, .. } = output.recv().await.unwrap() else {
            panic!()
        };
        assert!(view.phase == Phase::SignIn && view.cached.is_none());
        submit(7, Action::Flush);
        assert!(matches!(
            output.recv().await,
            Some(BarsEvent::Flushed {
                cleanup_required: false
            })
        ));
        assert!(!vault.cleanup_pending());
        drop(jobs);
        worker.await.unwrap();
    }

    #[tokio::test]
    async fn refresh_reopens_the_saved_session_after_client_initialization_fails() {
        use mpei_core::bars::{Request, Response};
        use std::collections::VecDeque;
        const MAIN: &str = "/bars_web/ST_Study/Main/Main";
        const SUMMARY: &str = "/bars_web/ST_Study/Main/Summary";
        const MARKS: &str = include_str!("../../core/tests/fixtures/bars/marks.html");
        const REPORT: &str = include_str!("../../core/tests/fixtures/bars/summary.html");
        struct Mock(VecDeque<(&'static str, Response)>);
        impl Transport for Mock {
            async fn send(&mut self, req: Request) -> Result<Response, Failure> {
                let (expected, response) = self.0.pop_front().expect("unexpected HTTP call");
                assert_eq!(req.url.path(), expected);
                if matches!(expected, MAIN | SUMMARY) {
                    assert!(req.cookies.contains("ses_bars=synthetic-fixture"));
                    assert!(!req.is_post);
                }
                Ok(response)
            }
        }
        let ok = |body: &str| Response {
            status: 200,
            body: body.to_owned(),
            location: None,
            set_cookie: Vec::new(),
            retry_after: None,
        };
        let mut first = Client::new(Mock(
            [
                (
                    "/bars_web/",
                    ok("<form method='post'><input name='Password'></form>"),
                ),
                (
                    "/bars_web/",
                    Response {
                        status: 302,
                        location: Some(format!("{MAIN}?studentID=synthetic-a")),
                        set_cookie: vec![
                            "ses_bars=synthetic-fixture; Secure; Path=/bars_web/".into(),
                        ],
                        ..ok("")
                    },
                ),
                (MAIN, ok(MARKS)),
                (SUMMARY, ok(REPORT)),
            ]
            .into(),
        ));
        first.open_login().await.unwrap();
        let Auth::Complete(first) = first
            .credentials("fixture", "synthetic", false)
            .await
            .unwrap()
        else {
            panic!()
        };
        let scratch = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault(scratch.path().join("bars")));
        vault
            .write(
                &Record {
                    browser: None,
                    account: "fixture".into(),
                    snapshot: first.academics,
                    grade_changes: GradeChangeTracker::default(),
                    session: Some(first.session),
                },
                &PasswordChange::Keep,
            )
            .unwrap();
        let mut model = Model::<Mock>::new(|| Err(Failure::Network));
        assert!(model.load_local(&vault).await);
        let (_sender, mut token) = oneshot::channel();
        model.refresh(&vault, &mut token).await;
        assert!(model.phase == Phase::Offline);
        assert!(vault.load().record.unwrap().session.is_some());
        model.connect = || {
            let ok = |body: &str| Response {
                status: 200,
                body: body.to_owned(),
                location: None,
                set_cookie: Vec::new(),
                retry_after: None,
            };
            Ok(Mock([(MAIN, ok(MARKS)), (SUMMARY, ok(REPORT))].into()))
        };
        model.refresh(&vault, &mut token).await;
        assert!(model.phase == Phase::Ready && vault.load().record.unwrap().session.is_some());

        let mut record = vault.load().record.unwrap();
        let mut expired_locally = serde_json::to_value(record.session.take().unwrap()).unwrap();
        expired_locally["saved_at"] = 0.into();
        record.session = Some(serde_json::from_value(expired_locally).unwrap());
        vault.write(&record, &PasswordChange::Keep).unwrap();
        model.client = None;
        assert!(model.load_local(&vault).await);
        model.refresh(&vault, &mut token).await;
        assert!(model.phase == Phase::RestoreUnavailable);
        assert!(vault.load().record.unwrap().session.is_some());
    }

    #[tokio::test]
    async fn denied_login_form_says_the_password_was_never_sent() {
        use mpei_core::bars::{Request, Response};
        struct Refused;
        impl Transport for Refused {
            async fn send(&mut self, r: Request) -> Result<Response, Failure> {
                assert!(!r.is_post && r.fields.is_empty() && r.cookies.is_empty());
                Ok(Response {
                    status: 403,
                    body: String::new(),
                    location: None,
                    set_cookie: Vec::new(),
                    retry_after: None,
                })
            }
        }
        let scratch = tempfile::tempdir().unwrap();
        let vault = Arc::new(Vault(scratch.path().join("bars")));
        let mut model = Model::new(|| Ok(Refused));
        let (_sender, mut token) = oneshot::channel();
        let result = model
            .login(
                &vault,
                "fixture".into(),
                Zeroizing::new("synthetic".into()),
                true,
                &mut token,
            )
            .await;
        assert_eq!(result.err(), Some(LOGIN_PAGE_DENIED));
        assert!(model.pending.is_none());
        assert!(!vault.0.exists());
    }

    #[tokio::test]
    async fn cancellation_drops_an_in_flight_future_without_retrying() {
        let (cancel, mut token) = oneshot::channel();
        cancel.send(()).unwrap();
        assert_eq!(
            observed(
                &mut token,
                &Trace::default(),
                Credentials,
                std::future::pending::<Result<(), Failure>>()
            )
            .await,
            Err(Failure::Cancelled),
        );
    }
}
