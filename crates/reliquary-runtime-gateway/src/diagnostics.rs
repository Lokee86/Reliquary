//! Content-free runtime diagnostics shared by Core and the native hosts.

use reliquary_switchboard::RuntimeEndpointFailure;
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use sha2::{Digest, Sha256};
use std::{cell::Cell, fmt, time::Duration};
use tracing::Level;
use uuid::Uuid;

#[cfg(feature = "profile-diagnostics")]
pub(crate) mod profile_log;
#[cfg(feature = "profile-diagnostics")]
pub use profile_log::{ProfileLogGuard, install_profile_log};

pub const TARGET: &str = "reliquary::diagnostics";

thread_local! {
    static REFERENCE: Cell<Option<OperationReference>> = const { Cell::new(None) };
}

/// Opaque diagnostic correlation, with no authority over the operation.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct OperationReference(Uuid);

impl OperationReference {
    pub fn new() -> Self {
        Self(Uuid::new_v4())
    }

    /// Correlate both sides of a signed exchange without recording its nonce.
    pub fn for_signed_nonce(nonce: &str) -> Self {
        let mut hash = Sha256::new();
        hash.update(b"reliquary-diagnostic-v1\0");
        hash.update(nonce.as_bytes());
        let mut bytes = [0; 16];
        bytes.copy_from_slice(&hash.finalize()[..16]);
        Self(Uuid::from_bytes(bytes))
    }

    pub fn current_or_new() -> Self {
        current_reference().unwrap_or_else(Self::new)
    }
}

impl Default for OperationReference {
    fn default() -> Self {
        Self::new()
    }
}

impl fmt::Display for OperationReference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.simple().fmt(f)
    }
}

impl Serialize for OperationReference {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for OperationReference {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let value = String::deserialize(deserializer)?;
        Uuid::parse_str(&value)
            .map(Self)
            .map_err(serde::de::Error::custom)
    }
}

fn current_reference() -> Option<OperationReference> {
    REFERENCE.get()
}

/// Bind diagnostics for one synchronous operation. Call this inside a
/// blocking task if work crosses an executor boundary.
pub fn with_operation_reference<T>(reference: OperationReference, run: impl FnOnce() -> T) -> T {
    struct Restore(Option<OperationReference>);
    impl Drop for Restore {
        fn drop(&mut self) {
            REFERENCE.set(self.0);
        }
    }

    let _restore = Restore(REFERENCE.replace(Some(reference)));
    run()
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum DiagnosticCode {
    WrongFormat,
    OwnerAdmission,
    AuthorizationDenied,
    AuthorizationRevoked,
    HostUnavailable,
    Unsupported,
    StaleCut,
    Conflict,
    WriterUnavailable,
    ProcessingLeaseBusy,
    PublicationCollision,
    Io,
    Verification,
    InvalidInput,
    TemporalQueryRequired,
    RouteUnconfigured,
    InferenceTransport,
    InferenceConnect,
    InferenceSendTimeout,
    InferenceSend,
    InferenceRead,
    InferenceInvalidEnvelope,
    ProviderRejected,
    InferenceBackpressure,
    LocalInferenceCapacityTimeout,
    InferenceInvalidResponse,
    InsomniaExtractionSchema,
    InsomniaEvidenceValidation,
    InsomniaExtractionUnclassified,
    DeliveryUnconfirmed,
    ProcessingHeld,
    ProcessingRetry,
    AuditCadence,
    EgoVerificationProviderSchema,
    EgoVerificationReplySchema,
    EgoVerificationCheckCount,
    EgoVerificationCheckBinding,
    EgoVerificationCheckValue,
    EgoVerificationReplacement,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Action {
    None,
    Wait,
    Refresh,
    Reconcile,
}

impl Action {
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Wait => "wait",
            Self::Refresh => "refresh",
            Self::Reconcile => "reconcile",
        }
    }
}

impl Serialize for Action {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

impl DiagnosticCode {
    fn fields(self) -> (&'static str, &'static str, Action) {
        use Action::*;
        match self {
            Self::WrongFormat => (
                "wrong_format",
                "The owner file format does not match the operation.",
                None,
            ),
            Self::OwnerAdmission => (
                "owner_admission",
                "The owner file could not be admitted.",
                None,
            ),
            Self::AuthorizationDenied => ("authorization_denied", "Owner access was denied.", None),
            Self::AuthorizationRevoked => {
                ("authorization_revoked", "Owner access was revoked.", None)
            }
            Self::HostUnavailable => (
                "host_unavailable",
                "The operation could not complete through the current host or owner.",
                None,
            ),
            Self::Unsupported => (
                "unsupported",
                "The requested operation is unsupported.",
                None,
            ),
            Self::StaleCut => (
                "stale_cut",
                "Refresh the owner state before repeating this operation.",
                Refresh,
            ),
            Self::Conflict => (
                "conflict",
                "The operation conflicts with current owner state.",
                None,
            ),
            Self::ProcessingLeaseBusy => (
                "processing_lease_busy",
                "The exact REL or destination PHY already has an active processing lease.",
                Wait,
            ),
            Self::WriterUnavailable => (
                "writer_unavailable",
                "The owner writer is unavailable.",
                None,
            ),
            Self::PublicationCollision => (
                "publication_collision",
                "The publication destination already exists.",
                None,
            ),
            Self::Io => ("io", "An I/O operation could not complete.", None),
            Self::Verification => (
                "verification",
                "The operation could not verify its inputs or result.",
                None,
            ),
            Self::InvalidInput => (
                "invalid_input",
                "The operation inputs could not be accepted.",
                None,
            ),
            Self::TemporalQueryRequired => (
                "temporal_query_required",
                "Specify the time range for this operation.",
                None,
            ),
            Self::RouteUnconfigured => (
                "route_unconfigured",
                "The required inference route is missing or invalid.",
                None,
            ),
            Self::InferenceTransport => (
                "inference_transport",
                "The inference request could not reach completion.",
                None,
            ),
            Self::InferenceConnect => (
                "inference_connect",
                "The provider connection could not be established.",
                Wait,
            ),
            Self::InferenceSendTimeout => (
                "inference_send_timeout",
                "The request timed out before an HTTP response was available.",
                Wait,
            ),
            Self::InferenceSend => (
                "inference_send",
                "The provider request failed before an HTTP response was available.",
                Wait,
            ),
            Self::InferenceRead => (
                "inference_read",
                "The provider response body could not be read.",
                Wait,
            ),
            Self::InferenceInvalidEnvelope => (
                "inference_invalid_envelope",
                "The provider response envelope or event stream was invalid.",
                None,
            ),
            Self::ProviderRejected => (
                "provider_rejected",
                "The configured provider rejected the request.",
                None,
            ),
            Self::LocalInferenceCapacityTimeout => (
                "local_inference_capacity_timeout",
                "The local inference capacity wait expired before a provider request.",
                Wait,
            ),
            Self::InferenceBackpressure => (
                "inference_backpressure",
                "The configured provider is limiting requests.",
                Wait,
            ),
            Self::InferenceInvalidResponse => (
                "inference_invalid_response",
                "The inference response failed validation.",
                None,
            ),
            Self::InsomniaExtractionSchema => (
                "insomnia_extraction_schema",
                "The Insomnia extraction failed its required response schema.",
                Wait,
            ),
            Self::InsomniaEvidenceValidation => (
                "insomnia_evidence_validation",
                "Insomnia rejected proposed memories or evidence locally.",
                Wait,
            ),
            Self::InsomniaExtractionUnclassified => (
                "insomnia_extraction_unclassified",
                "Insomnia extraction failed without a classified provider or validator error.",
                Wait,
            ),
            Self::DeliveryUnconfirmed => (
                "delivery_unconfirmed",
                "Delivery is pending confirmation from the host.",
                Reconcile,
            ),
            Self::ProcessingHeld => (
                "processing_held",
                "The existing processing record is held for retry or review.",
                None,
            ),
            Self::ProcessingRetry => (
                "processing_retry",
                "Processing can resume from its saved work after the retry delay.",
                Wait,
            ),
            Self::EgoVerificationProviderSchema => (
                "ego_verification_provider_schema",
                "The provider response failed the structured Ego verification contract.",
                None,
            ),
            Self::EgoVerificationReplySchema => (
                "ego_verification_reply_schema",
                "The Ego verification reply failed native schema decoding.",
                None,
            ),
            Self::EgoVerificationCheckCount => (
                "ego_verification_check_count",
                "The Ego verification reply did not cover the required checks.",
                None,
            ),
            Self::EgoVerificationCheckBinding => (
                "ego_verification_check_binding",
                "The Ego verification checks were duplicated or outside the admitted binding.",
                None,
            ),
            Self::EgoVerificationCheckValue => (
                "ego_verification_check_value",
                "The Ego verification check was internally invalid.",
                None,
            ),
            Self::EgoVerificationReplacement => (
                "ego_verification_replacement",
                "The Ego verification replacement checks did not match the admitted candidates.",
                None,
            ),
            Self::AuditCadence => (
                "audit_cadence",
                "The audit is waiting for enough owner changes.",
                None,
            ),
        }
    }

    pub fn as_str(self) -> &'static str {
        self.fields().0
    }
}

impl Serialize for DiagnosticCode {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

/// Safe to serialize separately from the underlying error or provider response.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct DiagnosticDetail {
    code: DiagnosticCode,
    summary: &'static str,
    action: Action,
    operation_ref: OperationReference,
    #[serde(skip_serializing_if = "Option::is_none")]
    retry_after_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider_status: Option<u16>,
    #[serde(skip_serializing_if = "Option::is_none")]
    verification_attempts: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider_category: Option<reliquary_switchboard::ProviderRejectionCategory>,
    #[serde(skip_serializing_if = "Option::is_none")]
    provider_request_correlation: Option<reliquary_switchboard::ProviderRequestCorrelation>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage: Option<crate::LiveStage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    route: Option<crate::LiveRoute>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stage_counts: Option<crate::LiveCounts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    retryable: Option<bool>,
}

impl DiagnosticDetail {
    pub fn new(code: DiagnosticCode) -> Self {
        let (_, summary, action) = code.fields();
        Self {
            code,
            summary,
            action,
            operation_ref: OperationReference::current_or_new(),
            retry_after_ms: None,
            provider_status: None,
            verification_attempts: None,
            provider_category: None,
            provider_request_correlation: None,
            stage: None,
            route: None,
            stage_counts: None,
            retryable: None,
        }
    }

    pub fn inference(failure: RuntimeEndpointFailure) -> Self {
        use RuntimeEndpointFailure::*;
        match failure {
            LocalCapacityTimeout => Self::new(DiagnosticCode::LocalInferenceCapacityTimeout),
            InvalidConfiguration => Self::new(DiagnosticCode::RouteUnconfigured),
            RequestFailed => Self::new(DiagnosticCode::InferenceTransport),
            GeneralTransport(failure) => {
                use reliquary_switchboard::GeneralTransportStage;
                let code = match failure.stage {
                    GeneralTransportStage::Connect => DiagnosticCode::InferenceConnect,
                    GeneralTransportStage::SendTimeout => DiagnosticCode::InferenceSendTimeout,
                    GeneralTransportStage::Send => DiagnosticCode::InferenceSend,
                    GeneralTransportStage::Read => DiagnosticCode::InferenceRead,
                };
                Self {
                    provider_status: failure.response_status,
                    ..Self::new(code)
                }
            }
            InvalidProviderEnvelope => Self::new(DiagnosticCode::InferenceInvalidEnvelope),
            InvalidResponse => Self::new(DiagnosticCode::InferenceInvalidResponse),
            HttpStatus(status) => {
                let code = if status == 429 {
                    DiagnosticCode::InferenceBackpressure
                } else {
                    DiagnosticCode::ProviderRejected
                };
                Self {
                    provider_status: Some(status),
                    retryable: Some(status == 429 || transient_status(status)),
                    ..Self::new(code)
                }
            }
            ProviderRejected(rejection) => Self {
                provider_status: Some(rejection.status),
                provider_category: Some(rejection.category),
                provider_request_correlation: rejection.request_correlation,
                retryable: Some(transient_status(rejection.status)),
                ..Self::new(DiagnosticCode::ProviderRejected)
            },
            Backpressure { retry_after } => Self {
                retry_after_ms: retry_after.map(milliseconds),
                retryable: Some(true),
                ..Self::new(DiagnosticCode::InferenceBackpressure)
            },
        }
    }

    pub(crate) fn verification_attempts(mut self, attempts: u32) -> Self {
        self.verification_attempts = Some(attempts);
        self
    }

    pub fn inference_at(
        failure: RuntimeEndpointFailure,
        stage: crate::LiveStage,
        route: crate::LiveRoute,
        counts: Option<crate::LiveCounts>,
    ) -> Self {
        let mut detail = Self::inference(failure);
        detail.stage = Some(stage);
        detail.route = Some(route);
        detail.stage_counts = counts;
        detail.retryable = Some(detail.is_processing_retry());
        detail
    }

    pub fn stage(&self) -> Option<crate::LiveStage> {
        self.stage
    }
    pub(crate) fn stage_counts(&self) -> Option<crate::LiveCounts> {
        self.stage_counts
    }

    pub fn code(&self) -> DiagnosticCode {
        self.code
    }

    pub fn summary(&self) -> &'static str {
        self.summary
    }

    pub(crate) fn delay(mut self, delay: Duration) -> Self {
        self.retry_after_ms = Some(milliseconds(delay));
        self
    }

    /// Only the stable diagnostic code and numeric response status enter the durable receipt.
    pub(crate) fn restored_insomnia_block(
        block: reliquary_application::processing_plan::InsomniaProviderBlock,
    ) -> Option<Self> {
        let diagnostic = if block.diagnostic_code == "route_unconfigured" {
            Self::new(DiagnosticCode::RouteUnconfigured)
        } else {
            Self::inference(RuntimeEndpointFailure::HttpStatus(block.provider_status?))
        };
        diagnostic.blocks_provider().then_some(diagnostic)
    }

    pub(crate) fn restored_insomnia_pause(
        pause: reliquary_application::processing_plan::InsomniaProviderPause,
    ) -> Option<Self> {
        let code = match pause.diagnostic_code {
            "inference_transport" => DiagnosticCode::InferenceTransport,
            "inference_connect" => DiagnosticCode::InferenceConnect,
            "inference_send_timeout" => DiagnosticCode::InferenceSendTimeout,
            "inference_send" => DiagnosticCode::InferenceSend,
            "inference_read" => DiagnosticCode::InferenceRead,
            "inference_backpressure" => DiagnosticCode::InferenceBackpressure,
            "provider_rejected" => DiagnosticCode::ProviderRejected,
            _ => return None,
        };
        let detail = Self {
            provider_status: pause.provider_status,
            ..Self::new(code)
        };
        // The durable deadline includes local backoff, not necessarily a
        // provider-supplied retry-after hint. Report countdown separately.
        detail.pauses_provider().then_some(detail)
    }

    pub(crate) fn durable_insomnia_reason(self) -> String {
        format!(
            "insomnia_diagnostic:{}:{}",
            self.code.as_str(),
            self.provider_status.unwrap_or(0)
        )
    }

    pub fn retry_delay(self) -> Option<Duration> {
        self.retry_after_ms.map(Duration::from_millis)
    }

    pub fn is_processing_retry(self) -> bool {
        match self.code {
            DiagnosticCode::InferenceTransport
            | DiagnosticCode::InferenceConnect
            | DiagnosticCode::InferenceSendTimeout
            | DiagnosticCode::InferenceSend
            | DiagnosticCode::InferenceRead
            | DiagnosticCode::InferenceInvalidEnvelope
            | DiagnosticCode::InferenceInvalidResponse
            | DiagnosticCode::InsomniaExtractionSchema
            | DiagnosticCode::InsomniaEvidenceValidation
            | DiagnosticCode::InsomniaExtractionUnclassified
            | DiagnosticCode::InferenceBackpressure
            | DiagnosticCode::LocalInferenceCapacityTimeout
            | DiagnosticCode::StaleCut
            | DiagnosticCode::WriterUnavailable
            | DiagnosticCode::ProcessingRetry => true,
            DiagnosticCode::ProviderRejected => self.provider_status.is_some_and(transient_status),
            _ => false,
        }
    }

    pub(crate) fn pauses_provider(self) -> bool {
        self.is_processing_retry()
            && matches!(
                self.code,
                DiagnosticCode::InferenceBackpressure
                    | DiagnosticCode::ProviderRejected
                    | DiagnosticCode::InferenceTransport
                    | DiagnosticCode::InferenceConnect
                    | DiagnosticCode::InferenceSendTimeout
                    | DiagnosticCode::InferenceSend
                    | DiagnosticCode::InferenceRead
            )
    }

    pub fn blocks_provider(self) -> bool {
        self.code == DiagnosticCode::RouteUnconfigured
            || matches!(self.provider_status, Some(401 | 403 | 404 | 405))
    }

    pub fn operation_reference(&self) -> OperationReference {
        self.operation_ref
    }
}

pub(crate) fn transient_status(status: u16) -> bool {
    matches!(status, 408 | 425 | 500 | 502 | 503 | 504)
}

pub(crate) fn retry_provider_call(failure: RuntimeEndpointFailure) -> bool {
    matches!(
        failure,
        RuntimeEndpointFailure::RequestFailed
            | RuntimeEndpointFailure::GeneralTransport(_)
            | RuntimeEndpointFailure::InvalidProviderEnvelope
            | RuntimeEndpointFailure::InvalidResponse
    ) || matches!(failure, RuntimeEndpointFailure::HttpStatus(status) if transient_status(status))
}

impl fmt::Display for DiagnosticDetail {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.summary)
    }
}

impl std::error::Error for DiagnosticDetail {}

fn milliseconds(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

pub(super) fn report_insomnia_validation(
    operation: &'static str,
    phase: &'static str,
    reason: &'static str,
    count: usize,
) {
    if tracing::enabled!(target: TARGET, Level::WARN) {
        let reference = OperationReference::current_or_new().to_string();
        tracing::warn!(
            target: TARGET,
            operation, phase, outcome = "rejected", operation_ref = reference.as_str(),
            reason, count,
        );
    }
}

pub fn report_failure(operation: &'static str, phase: &'static str, detail: &DiagnosticDetail) {
    report_problem(operation, phase, "failed", detail, None, None);
}

pub fn report_failed_attempt(
    operation: &'static str,
    phase: &'static str,
    detail: &DiagnosticDetail,
    elapsed: Duration,
) {
    report_problem(operation, phase, "failed", detail, Some(elapsed), None);
}

pub fn report_deferred(
    operation: &'static str,
    phase: &'static str,
    detail: &DiagnosticDetail,
    elapsed: Duration,
    delay: Option<Duration>,
) {
    report_problem(operation, phase, "deferred", detail, Some(elapsed), delay);
}

fn report_problem(
    operation: &'static str,
    phase: &'static str,
    outcome: &'static str,
    detail: &DiagnosticDetail,
    elapsed: Option<Duration>,
    delay: Option<Duration>,
) {
    if tracing::enabled!(target: TARGET, Level::WARN) {
        let reference = detail.operation_ref.to_string();
        let correlation = detail.provider_request_correlation.map(|id| id.hex());
        let stage = detail.stage.and_then(|stage| match stage {
            crate::LiveStage::EntityExtraction => Some("entity_extraction"),
            crate::LiveStage::EntityResolution => Some("entity_resolution"),
            crate::LiveStage::Vectors => Some("vectors"),
            crate::LiveStage::Dream => Some("dream"),
            _ => None,
        });
        let route = detail.route.map(|route| match route {
            crate::LiveRoute::General => "general",
            crate::LiveRoute::Decision => "decision",
            crate::LiveRoute::Embedding => "embedding",
            crate::LiveRoute::MemoryContext => "memory_context",
        });
        tracing::warn!(
            target: TARGET,
            operation, phase, outcome, operation_ref = reference.as_str(),
            elapsed_ms = elapsed.map(milliseconds), code = detail.code.as_str(),
            action = detail.action.as_str(), retry_after_ms = detail.retry_after_ms,
            provider_status = detail.provider_status.map(u64::from),
            verification_attempts = detail.verification_attempts.map(u64::from),
            provider_category = detail.provider_category.map(|category| category.as_str()),
            provider_request_correlation = correlation.as_deref(),
            stage, route, retryable = detail.retryable,
            completed = detail.stage_counts.map(|counts| counts.completed as u64),
            pending = detail.stage_counts.and_then(|counts| counts.pending.map(|value| value as u64)),
            scheduled_delay_ms = delay.map(milliseconds),
        );
    }
}

pub fn report_completed(operation: &'static str, phase: &'static str, elapsed: Duration) {
    if tracing::enabled!(target: TARGET, Level::INFO) {
        let reference = OperationReference::current_or_new().to_string();
        tracing::info!(
            target: TARGET,
            operation, phase, outcome = "completed", operation_ref = reference.as_str(),
            elapsed_ms = milliseconds(elapsed),
        );
    }
}
