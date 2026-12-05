//! The BARS journal boundary accepts no strings, URLs or error objects.
use super::Failure;
use serde::{Deserialize, Serialize};
use std::sync::Arc;
use std::time::Instant;

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticStage {
    SessionRestoration,
    LoginForm,
    Credentials,
    MaxDelivery,
    CodeConfirmation,
    StudentRoute,
    MainExtraction,
    SummaryExtraction,
    ProtectedStorage,
    BrowserSta,
    BrowserProfile,
    BrowserWindow,
    BrowserRuntime,
    BrowserEnvironmentRequest,
    BrowserEnvironmentCallback,
    BrowserControllerOptions,
    BrowserControllerRequest,
    BrowserControllerCallback,
    BrowserConfigure,
    BrowserPolicy,
    BrowserBounds,
    BrowserInitialNavigate,
    BrowserProcess,
    BrowserClose,
    BrowserCleanup,
    BrowserNavigation,
    BrowserExtraction,
    BrowserSessionRead,
    BrowserSessionRestore,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DiagnosticKind {
    Operation,
    Http,
    Verification,
    StorageRead,
    StorageWrite,
    StorageDelete,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Route {
    Login,
    Auth,
    MaxDelivery,
    CodeConfirmation,
    AccountLanding,
    RoleMenu,
    StudentList,
    StudentEntry,
    Main,
    Summary,
    Untrusted,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkFailure {
    Dns,
    Tls,
    Timeout,
    Connection,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Outcome {
    Started,
    TimedOut,
    Ok,
    Verified,
    EmptyPeriod,
    CodeRequired,
    Redirect,
    NotPresent,
    Network,
    AccessDenied,
    HttpFailure,
    RateLimited,
    UntrustedRoute,
    BadRedirect,
    UnexpectedResponse,
    Oversize,
    CredentialsRejected,
    CodeRejected,
    DeliveryRejected,
    SessionExpired,
    StudentUnavailable,
    StudentMismatch,
    AmbiguousStudent,
    MalformedRecords,
    InvalidState,
    Cancelled,
    StorageFailure,
    CleanupRequired,
}

impl From<Failure> for Outcome {
    fn from(error: Failure) -> Self {
        match error {
            Failure::Network => Self::Network,
            Failure::AccessDenied => Self::AccessDenied,
            Failure::Http(_) => Self::HttpFailure,
            Failure::RateLimited => Self::RateLimited,
            Failure::UntrustedRoute => Self::UntrustedRoute,
            Failure::BadRedirect => Self::BadRedirect,
            Failure::UnexpectedResponse => Self::UnexpectedResponse,
            Failure::Oversize => Self::Oversize,
            Failure::CredentialsRejected => Self::CredentialsRejected,
            Failure::CodeRejected => Self::CodeRejected,
            Failure::DeliveryRejected => Self::DeliveryRejected,
            Failure::SessionExpired => Self::SessionExpired,
            Failure::StudentUnavailable => Self::StudentUnavailable,
            Failure::StudentMismatch => Self::StudentMismatch,
            Failure::AmbiguousStudent => Self::AmbiguousStudent,
            Failure::MalformedRecords => Self::MalformedRecords,
            Failure::InvalidState => Self::InvalidState,
            Failure::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Deserialize, Serialize)]
pub enum HttpProtocol {
    #[serde(rename = "http_1_0")]
    Http10,
    #[serde(rename = "http_1_1")]
    Http11,
    #[serde(rename = "http_2")]
    Http2,
    #[serde(rename = "http_3")]
    Http3,
    #[serde(rename = "other")]
    Other,
}

/// Opt-in diagnostic configurations. No user-provided strings are exported.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum HttpProfile {
    #[default]
    Baseline,
    Accept,
    UserAgent,
    Gzip,
    Http2,
    Standard,
}

/// Configuration presence is not proof that a proxy handled the response.
#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HttpContext {
    #[serde(default)]
    pub profile: HttpProfile,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub protocol: Option<HttpProtocol>,
    pub https_proxy_env_present: bool,
    pub no_proxy_env_present: bool,
}

/// No document content, identifiers, selector strings or grade values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExtractionShape {
    pub semester_selectors: u8,
    pub selected_options: u8,
    pub semester_labels: u8,
    pub semester: SemesterCheck,
    pub marks_containers: u8,
    pub discipline_blocks: u8,
    pub discipline_headings: u8,
    /// Direct data cells per activity row: one, two, three, four, five-plus.
    pub activity_widths: [u8; 5],
    pub spanned_rows: u8,
    pub nested_rows: u8,
    pub ignored_rows: u8,
    pub grades_tables: u8,
    pub attendance_tables: u8,
    pub grades_rows: u8,
    pub attendance_rows: u8,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SemesterCheck {
    #[default]
    Missing,
    NotConcrete,
    Label,
    SelectedOption,
    Agree,
    Conflict,
    ReportMismatch,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ExtractionProblem {
    ScriptFailed,
    UnexpectedScriptResult,
    DocumentLoading,
    DocumentTooLarge,
    AuthenticationDocument,
    SemesterMissing,
    SemesterNotConcrete,
    SemesterConflict,
    ReportSemesterMismatch,
    MarksContainerMissing,
    MarksContainerAmbiguous,
    DisciplineBlocksMissing,
    DisciplineHeadingMissing,
    ActivitiesMissing,
    GradesTableMissing,
    AttendanceTableMissing,
    ReportTableAmbiguous,
    GradesTableIncomplete,
    AttendanceTableIncomplete,
    ReportRowInvalid,
    SnapshotInvalid,
}

impl ExtractionProblem {
    pub(super) fn may_be_loading(self) -> bool {
        matches!(
            self,
            Self::DocumentLoading
                | Self::SemesterMissing
                | Self::SemesterNotConcrete
                | Self::MarksContainerMissing
                | Self::DisciplineBlocksMissing
                | Self::DisciplineHeadingMissing
                | Self::ActivitiesMissing
                | Self::GradesTableMissing
                | Self::AttendanceTableMissing
                | Self::GradesTableIncomplete
                | Self::AttendanceTableIncomplete
        )
    }
}

#[derive(Clone, Copy, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ExtractionDetail {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<ExtractionProblem>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structure: Option<ExtractionShape>,
    pub retrying: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DiagnosticEvent {
    pub stage: DiagnosticStage,
    pub kind: DiagnosticKind,
    pub outcome: Outcome,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub route: Option<Route>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub http_status: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<NetworkFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub transport: Option<HttpContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hresult: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub extraction: Option<ExtractionDetail>,
    pub elapsed_ms: u64,
}

#[derive(Clone, Default)]
pub struct Trace(Option<Arc<dyn Fn(DiagnosticEvent) + Send + Sync>>);

impl Trace {
    pub fn new(report: impl Fn(DiagnosticEvent) + Send + Sync + 'static) -> Self {
        Self(Some(Arc::new(report)))
    }

    pub fn report_stage(&self, stage: DiagnosticStage, outcome: Outcome, started: Instant) {
        self.report_browser_stage(stage, outcome, started, None);
    }

    pub fn report_browser_stage(
        &self,
        stage: DiagnosticStage,
        outcome: Outcome,
        started: Instant,
        hresult: Option<i32>,
    ) {
        if let Some(report) = &self.0 {
            report(DiagnosticEvent {
                stage,
                kind: DiagnosticKind::Operation,
                outcome,
                route: None,
                http_status: None,
                network: None,
                transport: None,
                hresult,
                extraction: None,
                elapsed_ms: crate::millis(started.elapsed()),
            });
        }
    }

    pub fn measure(
        &self,
        stage: DiagnosticStage,
        kind: DiagnosticKind,
        route: Option<Route>,
    ) -> Measurement {
        Measurement {
            trace: self.clone(),
            started: Instant::now(),
            stage,
            kind,
            route,
        }
    }
}

pub struct Measurement {
    trace: Trace,
    started: Instant,
    stage: DiagnosticStage,
    kind: DiagnosticKind,
    route: Option<Route>,
}

impl Measurement {
    pub fn finish(self, outcome: Outcome) {
        self.finish_http(outcome, None, None);
    }

    pub fn result<T>(self, result: &Result<T, Failure>, success: Outcome) {
        self.finish(
            result
                .as_ref()
                .map_or_else(|error| (*error).into(), |_| success),
        );
    }

    pub fn finish_http(
        self,
        outcome: Outcome,
        http_status: Option<u16>,
        network: Option<NetworkFailure>,
    ) {
        self.finish_response(outcome, http_status, network, None);
    }

    pub(super) fn finish_response(
        self,
        outcome: Outcome,
        http_status: Option<u16>,
        network: Option<NetworkFailure>,
        transport: Option<HttpContext>,
    ) {
        self.emit(outcome, http_status, network, transport, None);
    }

    pub(super) fn extraction(self, outcome: Outcome, detail: ExtractionDetail) {
        self.emit(outcome, None, None, None, Some(detail));
    }

    fn emit(
        self,
        outcome: Outcome,
        http_status: Option<u16>,
        network: Option<NetworkFailure>,
        transport: Option<HttpContext>,
        extraction: Option<ExtractionDetail>,
    ) {
        if let Some(report) = self.trace.0 {
            report(DiagnosticEvent {
                stage: self.stage,
                kind: self.kind,
                outcome,
                route: self.route,
                http_status: http_status.filter(|code| (100..=599).contains(code)),
                network,
                transport,
                hresult: None,
                extraction,
                elapsed_ms: crate::millis(self.started.elapsed()),
            });
        }
    }
}
