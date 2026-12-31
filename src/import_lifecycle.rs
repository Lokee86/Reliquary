//! Authenticated, durable host-local import lifecycle. The journal owns
//! orchestration intent and retry deadlines, never Memory or stage receipts.
use crate::{
    ConfiguredRuntime, DiagnosticDetail, Gateway, ImportStage, Instance, ManagedAuditReceipt,
    ManagedAuditStatus, ManagedEgoReceipt, NativeImportState, OwnerGrant, OwnerId, ProcessOptions,
    ProcessingReport, ProcessingState, ProductError, ProductErrorKind, StageState,
};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::{
        Mutex, OnceLock,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
mod managed;
#[cfg(test)]
mod tests;
const MAX_BYTES: u64 = 128 * 1024;
const MAX_RETRIES: u32 = 4;
const VERSION: u8 = 1;

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ImportLifecyclePlan {
    pub perception: bool,
    pub ego: bool,
}

#[derive(Clone, Debug)]
pub struct ImportLifecycleRequest {
    pub owner: OwnerId,
    pub import_id: String,
    pub destination: Option<OwnerId>,
    pub plan: ImportLifecyclePlan,
    /// Only an explicit operator action can release a paused plan.
    pub resume_paused: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, PartialOrd, Ord)]
#[serde(rename_all = "snake_case")]
pub enum ImportLifecyclePhase {
    Native,
    Perception,
    Ego,
    Complete,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ImportLifecycleDisposition {
    Running,
    Deferred,
    Paused,
    Held,
    Failed,
    Complete,
}

/// One owner-bound phase result. Completed means a verified historical
/// publication; deferred/held never mean success for that owner.
#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ManagedOwnerDisposition {
    #[default]
    Pending,
    Complete,
    Held,
    Deferred,
    DependencyDeferred,
    NotRequested,
}
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ManagedOwnerOutcome {
    pub disposition: ManagedOwnerDisposition,
    pub diagnostic_code: Option<String>,
    pub retry_at_unix_ms: Option<u64>,
}
impl ManagedOwnerOutcome {
    fn complete() -> Self {
        Self {
            disposition: ManagedOwnerDisposition::Complete,
            ..Default::default()
        }
    }
    fn held(code: &str) -> Self {
        Self {
            disposition: ManagedOwnerDisposition::Held,
            diagnostic_code: Some(code.into()),
            ..Default::default()
        }
    }
    fn dependency_deferred() -> Self {
        Self {
            disposition: ManagedOwnerDisposition::DependencyDeferred,
            diagnostic_code: Some("perception_dependency_deferred".into()),
            ..Default::default()
        }
    }
    fn not_requested() -> Self {
        Self {
            disposition: ManagedOwnerDisposition::NotRequested,
            ..Default::default()
        }
    }
    fn pending(&self) -> bool {
        self.disposition == ManagedOwnerDisposition::Pending
    }
    fn is_complete(&self) -> bool {
        self.disposition == ManagedOwnerDisposition::Complete
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ForegroundStageReceipt {
    pub stage: String,
    pub completed_unit: String,
    pub completed: usize,
    pub deferred: usize,
    pub held: usize,
    pub skipped: usize,
    pub not_requested: usize,
    /// Number of original source Episodes whose downstream work is not yet
    /// eligible. These cannot be counted as future Memory/mention units.
    pub deferred_source_episodes: usize,
    pub held_source_episodes: usize,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ForegroundImportReceipt {
    pub native_receipt_digest: Option<[u8; 32]>,
    pub completed_with_outstanding: bool,
    pub stages: Vec<ForegroundStageReceipt>,
    pub perception: [ManagedOwnerOutcome; 2],
    pub ego: [ManagedOwnerOutcome; 2],
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct BackgroundTailStatus {
    pub native_import_complete: bool,
    pub disposition: ImportLifecycleDisposition,
    pub phase: ImportLifecyclePhase,
    pub diagnostic_code: Option<String>,
    pub perception: [ManagedOwnerOutcome; 2],
    pub ego: [ManagedOwnerOutcome; 2],
    pub due_episodes: usize,
    pub deferred_episodes: usize,
    pub held_episodes: usize,
    pub managed_outstanding: bool,
    pub next_retry_unix_ms: Option<u64>,
    /// Route-wide or cohort-stage backoff precludes dispatch even if
    /// independent source Episodes are already due.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub dispatch_not_before_unix_ms: Option<u64>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ImportLifecycleStatus {
    pub phase: ImportLifecyclePhase,
    pub disposition: ImportLifecycleDisposition,
    pub retry_counts: BTreeMap<String, u32>,
    pub retry_at_unix_ms: Option<u64>,
    pub diagnostic_code: Option<String>,
    pub stage: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub foreground: Option<ForegroundImportReceipt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub background: Option<BackgroundTailStatus>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct BackgroundCheckpoint {
    last_reconciled_episodes: usize,
    reconciling_episodes: Option<usize>,
    phase: ImportLifecyclePhase,
    disposition: ImportLifecycleDisposition,
    diagnostic_code: Option<String>,
    retry_counts: BTreeMap<String, u32>,
    retry_at_unix_ms: Option<u64>,
    perception_outcomes: [ManagedOwnerOutcome; 2],
    ego_outcomes: [ManagedOwnerOutcome; 2],
    perception_receipt: Option<ManagedAuditReceipt>,
    ego_receipt: Option<ManagedEgoReceipt>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Journal {
    version: u8,
    principal: String,
    owner: OwnerId,
    import_id: String,
    receipt_digest: [u8; 32],
    history: [u8; 32],
    destination: Option<OwnerId>,
    plan: ImportLifecyclePlan,
    status: ImportLifecycleStatus,
    #[serde(default)]
    perception_receipt: Option<ManagedAuditReceipt>,
    #[serde(default)]
    ego_receipt: Option<ManagedEgoReceipt>,
    #[serde(default)]
    native_foreground_digest: Option<[u8; 32]>,
    #[serde(default)]
    native_stages: Vec<ForegroundStageReceipt>,
    #[serde(default)]
    perception_outcomes: [ManagedOwnerOutcome; 2],
    #[serde(default)]
    ego_outcomes: [ManagedOwnerOutcome; 2],
    #[serde(default)]
    background_checkpoint: Option<BackgroundCheckpoint>,
}

pub struct ImportLifecycle {
    profile: PathBuf,
    managed_wait: Duration,
}

struct Lease(PathBuf);
static ACTIVE: OnceLock<Mutex<BTreeSet<PathBuf>>> = OnceLock::new();
impl Drop for Lease {
    fn drop(&mut self) {
        if let Some(active) = ACTIVE.get()
            && let Ok(mut active) = active.lock()
        {
            active.remove(&self.0);
        }
    }
}

enum Attempt {
    Complete,
    NativeRound(Vec<ForegroundStageReceipt>, Option<[u8; 32]>),
    ManagedRound([ManagedOwnerOutcome; 2]),
    ManagedRetry {
        owner: usize,
        outcomes: [ManagedOwnerOutcome; 2],
        detail: DiagnosticDetail,
        delay: Duration,
    },
    Paused,
    WaitForLease,
    WaitElapsed,
    Held(&'static str),
    Failed(&'static str),
    Retry {
        stage: String,
        detail: DiagnosticDetail,
        delay: Duration,
    },
}

impl ImportLifecycle {
    /// Use the same existing private profile directory on every restart.
    pub fn new(profile: impl AsRef<Path>) -> Result<Self, ProductError> {
        let path = profile.as_ref();
        if !path.exists() {
            crate::processing_control::private_directory(path)?;
        }
        let profile = path.canonicalize()?;
        if !profile.is_dir() {
            return Err(invalid("import lifecycle profile must be a directory"));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            if fs::metadata(&profile)?.permissions().mode() & 0o077 != 0 {
                return Err(invalid("import lifecycle profile must be private"));
            }
        }
        Ok(Self {
            profile,
            managed_wait: Duration::from_secs(86400),
        })
    }

    /// Bound how long a single managed invocation may wait without claiming success.
    pub fn with_managed_wait(mut self, wait: Duration) -> Result<Self, ProductError> {
        if !(Duration::from_secs(1)..=Duration::from_secs(86400)).contains(&wait) {
            return Err(invalid("managed lifecycle wait must be 1..86400 seconds"));
        }
        self.managed_wait = wait;
        Ok(self)
    }

    fn path(&self, request: &ImportLifecycleRequest) -> PathBuf {
        self.profile
            .join("import-lifecycle-v1")
            .join(format!("{}-{}.json", request.owner, request.import_id))
    }

    fn prepare(
        &self,
        instance: &Instance,
        request: &ImportLifecycleRequest,
        allow_archive_closed: bool,
    ) -> Result<(Journal, bool), ProductError> {
        instance.require(OwnerGrant::OperateRel(request.owner))?;
        if request.plan.perception {
            instance.require(OwnerGrant::ManageRel(request.owner))?;
        }
        if let Some(destination) = request.destination {
            instance.require(OwnerGrant::OperatePhylactery(destination))?;
        }
        if (request.plan.ego || request.plan.perception) && request.destination.is_none() {
            return Err(invalid(
                "managed import lifecycle requires an authorized PHY",
            ));
        }
        let committed = instance
            .native_import_status(request.owner, &request.import_id)?
            .ok_or_else(|| invalid("import lifecycle requires an accepted import"))?;
        let digest = committed
            .receipt_digest
            .ok_or_else(|| invalid("import lifecycle requires a committed Archive receipt"))?;
        let history = instance.inner.native_import_lifecycle_binding(
            request.owner.into(),
            &request.import_id,
            request.destination.map(Into::into),
        )?;
        let path = self.path(request);
        if let Some(directory) = path.parent() {
            match fs::symlink_metadata(directory) {
                Ok(metadata) if metadata.file_type().is_dir() => (),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => (),
                _ => return Err(invalid("invalid lifecycle journal directory")),
            }
        }
        let existing = match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.file_type().is_file() && metadata.len() <= MAX_BYTES => {
                let mut bytes = Vec::new();
                File::open(&path)?
                    .take(MAX_BYTES + 1)
                    .read_to_end(&mut bytes)?;
                if bytes.len() as u64 > MAX_BYTES {
                    return Err(invalid("import lifecycle journal exceeds its bound"));
                }
                Some(
                    serde_json::from_slice::<Journal>(&bytes)
                        .map_err(|_| invalid("invalid import lifecycle journal"))?,
                )
            }
            Ok(_) => return Err(invalid("invalid import lifecycle journal file")),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => None,
            Err(error) => return Err(error.into()),
        };
        let is_new = existing.is_none();
        if committed.state == NativeImportState::ArchiveClosed
            && !allow_archive_closed
            && existing
                .as_ref()
                .is_none_or(|journal| journal.status.foreground.is_none())
        {
            return Err(invalid(
                "import Archive is explicitly closed; resume it before starting the lifecycle",
            ));
        }
        let journal = existing.unwrap_or_else(|| Journal {
            version: VERSION,
            principal: instance.principal().to_owned(),
            owner: request.owner,
            import_id: request.import_id.clone(),
            receipt_digest: digest,
            history,
            destination: request.destination,
            plan: request.plan,
            perception_receipt: None,
            ego_receipt: None,
            native_foreground_digest: None,
            background_checkpoint: None,
            native_stages: vec![],
            perception_outcomes: std::array::from_fn(|_| {
                if request.plan.perception {
                    ManagedOwnerOutcome::default()
                } else {
                    ManagedOwnerOutcome::not_requested()
                }
            }),
            ego_outcomes: std::array::from_fn(|_| {
                if request.plan.ego {
                    ManagedOwnerOutcome::default()
                } else {
                    ManagedOwnerOutcome::not_requested()
                }
            }),
            status: ImportLifecycleStatus {
                phase: ImportLifecyclePhase::Native,
                disposition: ImportLifecycleDisposition::Running,
                retry_counts: BTreeMap::new(),
                retry_at_unix_ms: None,
                diagnostic_code: None,
                stage: None,
                foreground: None,
                background: None,
            },
        });
        if journal.version != VERSION
            || journal.principal != instance.principal()
            || journal.owner != request.owner
            || journal.import_id != request.import_id
            || journal.receipt_digest != digest
            || journal.history != history
            || journal.destination != request.destination
            || journal.plan != request.plan
            || journal.status.retry_counts.len() > 16
            || journal.status.retry_counts.keys().any(|key| {
                !matches!(
                    key.as_str(),
                    "native"
                        | "perception"
                        | "ego"
                        | "perception_rel"
                        | "perception_phy"
                        | "ego_rel"
                        | "ego_phy"
                        | "entity_extraction"
                        | "entity_resolution"
                        | "dream"
                        | "vectors"
                        | "relationship"
                        | "historical_freshness"
                )
            })
            || journal.status.diagnostic_code.as_ref().is_some_and(|code| {
                code.len() > 80
                    || !code
                        .bytes()
                        .all(|byte| byte.is_ascii_lowercase() || byte == b'_')
            })
            || (journal.status.phase == ImportLifecyclePhase::Complete)
                != (journal.status.disposition == ImportLifecycleDisposition::Complete)
            || journal
                .status
                .retry_counts
                .values()
                .any(|count| *count > MAX_RETRIES)
        {
            return Err(ProductError::new(
                ProductErrorKind::Stale,
                "import lifecycle receipt, owner cut, destination, or selected stages changed",
            ));
        }
        Ok((journal, is_new))
    }

    fn persist(
        &self,
        request: &ImportLifecycleRequest,
        journal: &Journal,
    ) -> Result<(), ProductError> {
        let path = self.path(request);
        let directory = path
            .parent()
            .ok_or_else(|| invalid("invalid lifecycle journal path"))?;
        crate::processing_control::private_directory(directory)?;
        let bytes =
            serde_json::to_vec(journal).map_err(|_| invalid("invalid lifecycle journal"))?;
        if bytes.len() as u64 > MAX_BYTES {
            return Err(invalid("import lifecycle journal exceeds its bound"));
        }
        let temporary = directory.join(format!(".{}.tmp", uuid::Uuid::new_v4()));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temporary)?;
        let write = file.write_all(&bytes).and_then(|_| file.sync_all());
        drop(file);
        if let Err(error) = write.and_then(|_| fs::rename(&temporary, &path)) {
            let _ = fs::remove_file(&temporary);
            return Err(error.into());
        }
        #[cfg(unix)]
        File::open(directory)?.sync_all()?;
        Ok(())
    }

    pub fn status(
        &self,
        instance: &Instance,
        request: &ImportLifecycleRequest,
    ) -> Result<Option<ImportLifecycleStatus>, ProductError> {
        let (mut journal, is_new) = self.prepare(instance, request, true)?;
        if !is_new && journal.status.disposition == ImportLifecycleDisposition::Complete {
            self.confirm_complete(instance, request, &journal)?;
            self.refresh_background(instance, request, &mut journal)?;
        }
        Ok((!is_new).then_some(journal.status))
    }

    /// Run a previously accepted import with a durable, exact stage plan. The
    /// caller supplies an authenticated dedicated Gateway for managed runs.
    /// An interrupted process can call this again without the original import.
    pub fn run(
        &self,
        gateway: &Gateway,
        instance: &Instance,
        runtime: &ConfiguredRuntime,
        request: &ImportLifecycleRequest,
        stop: &AtomicBool,
        mut observe: impl FnMut(
            &ImportLifecycleStatus,
            Option<&ProcessingReport>,
            Option<&ManagedAuditStatus>,
        ),
    ) -> Result<ImportLifecycleStatus, ProductError> {
        if request.plan.perception || request.plan.ego {
            gateway.require_dedicated_import_gateway(
                instance,
                request.owner,
                request
                    .destination
                    .ok_or_else(|| invalid("managed lifecycle requires PHY"))?,
            )?;
        }
        let (mut journal, is_new) = self.prepare(instance, request, request.resume_paused)?;
        let path = self.path(request);
        let active = ACTIVE.get_or_init(|| Mutex::new(BTreeSet::new()));
        if !active
            .lock()
            .map_err(|_| invalid("import lifecycle lease unavailable"))?
            .insert(path.clone())
        {
            return Err(ProductError::new(
                ProductErrorKind::Conflict,
                "import lifecycle is already running",
            ));
        }
        let _lease = Lease(path);
        if is_new {
            self.persist(request, &journal)?;
        }
        if request.resume_paused
            && (journal.status.disposition == ImportLifecycleDisposition::Paused
                || (matches!(
                    journal.status.disposition,
                    ImportLifecycleDisposition::Held | ImportLifecycleDisposition::Failed
                ) && journal.status.diagnostic_code.as_deref()
                    != Some("stage_retry_exhausted")))
        {
            journal.status.disposition = ImportLifecycleDisposition::Running;
            self.persist(request, &journal)?;
        }
        let mut managed_deadline = None;
        loop {
            // Revalidate the bound Archive receipt, grants and history on each
            // dispatch, including after sleeping or reopening a host.
            observe(&journal.status, None, None);
            if matches!(
                journal.status.disposition,
                ImportLifecycleDisposition::Held
                    | ImportLifecycleDisposition::Failed
                    | ImportLifecycleDisposition::Complete
                    | ImportLifecycleDisposition::Paused
            ) {
                if journal.status.disposition == ImportLifecycleDisposition::Complete {
                    self.confirm_complete(instance, request, &journal)?;
                    if journal.native_foreground_digest.is_some() {
                        instance.inner.finish_native_import_foreground(
                            request.owner.into(),
                            &request.import_id,
                        )?;
                    }
                    self.refresh_background(instance, request, &mut journal)?;
                    self.persist(request, &journal)?;
                    observe(&journal.status, None, None);
                }
                return Ok(journal.status);
            }
            if stop.load(Ordering::Acquire) {
                journal.status.disposition = ImportLifecycleDisposition::Paused;
                self.persist(request, &journal)?;
                return Ok(journal.status);
            }
            // One invocation-wide allowance begins when native processing
            // hands off to managed work. Cooling down and changing managed
            // stages consume the same allowance, but worker drain is required.
            let wait_left = if matches!(
                journal.status.phase,
                ImportLifecyclePhase::Perception | ImportLifecyclePhase::Ego
            ) {
                let deadline =
                    *managed_deadline.get_or_insert_with(|| Instant::now() + self.managed_wait);
                let left = deadline.saturating_duration_since(Instant::now());
                if left.is_zero() {
                    journal.status.disposition = ImportLifecycleDisposition::Deferred;
                    if journal.status.retry_at_unix_ms.is_none() {
                        journal.status.diagnostic_code = Some("managed_work_wait_elapsed".into());
                        journal.status.stage = Some(phase_key(journal.status.phase).into());
                    }
                    self.persist(request, &journal)?;
                    observe(&journal.status, None, None);
                    return Ok(journal.status);
                }
                Some(left)
            } else {
                None
            };
            if let Some(deadline) = journal.status.retry_at_unix_ms {
                let remaining = deadline.saturating_sub(now_ms()?);
                if remaining > 0 {
                    std::thread::sleep(
                        Duration::from_millis(remaining.min(100))
                            .min(wait_left.unwrap_or(Duration::MAX)),
                    );
                    continue;
                }
            }
            self.prepare(instance, request, request.resume_paused)?;
            if journal.status.phase != ImportLifecyclePhase::Native {
                let native = instance
                    .native_import_status(request.owner, &request.import_id)?
                    .ok_or_else(|| invalid("accepted import missing"))?;
                if native.state != NativeImportState::Completed
                    && !(journal.native_foreground_digest.is_some()
                        && instance.inner.native_import_managed_ready(
                            request.owner.into(),
                            &request.import_id,
                        )?)
                {
                    return Err(ProductError::new(
                        ProductErrorKind::Stale,
                        "managed lifecycle requires validated native foreground receipt",
                    ));
                }
                if journal.status.phase == ImportLifecyclePhase::Ego && request.plan.perception {
                    let phy = request
                        .destination
                        .ok_or_else(|| invalid("managed lifecycle requires PHY"))?;
                    let selected = std::array::from_fn(|index| {
                        journal.perception_outcomes[index].is_complete()
                    });
                    if selected.iter().any(|value| *value)
                        && !journal
                            .perception_receipt
                            .as_ref()
                            .map(|receipt| {
                                Ok::<_, ProductError>(
                                    receipt.selection() == selected
                                        && instance.verify_managed_audit_receipt(
                                            request.owner,
                                            phy,
                                            receipt,
                                        )?,
                                )
                            })
                            .transpose()?
                            .unwrap_or(false)
                    {
                        return Err(ProductError::new(
                            ProductErrorKind::Stale,
                            "Perception receipt no longer matches the managed lifecycle",
                        ));
                    }
                }
            }
            if journal.status.phase == ImportLifecyclePhase::Ego && request.plan.perception {
                for index in 0..2 {
                    if journal.ego_outcomes[index].pending()
                        && !journal.perception_outcomes[index].is_complete()
                    {
                        journal.ego_outcomes[index] = ManagedOwnerOutcome::dependency_deferred();
                    }
                }
            }
            let selected = match journal.status.phase {
                ImportLifecyclePhase::Perception => {
                    std::array::from_fn(|index| journal.perception_outcomes[index].pending())
                }
                ImportLifecyclePhase::Ego => {
                    std::array::from_fn(|index| journal.ego_outcomes[index].pending())
                }
                _ => [false, false],
            };
            journal.status.disposition = ImportLifecycleDisposition::Running;
            journal.status.retry_at_unix_ms = None;
            self.persist(request, &journal)?;
            let attempt = match journal.status.phase {
                ImportLifecyclePhase::Native => {
                    self.run_native(instance, runtime, request, stop, |report| {
                        observe(&journal.status, Some(report), None)
                    })
                }
                ImportLifecyclePhase::Perception | ImportLifecyclePhase::Ego => managed::run(
                    gateway,
                    instance,
                    runtime,
                    request,
                    &self.profile,
                    journal.status.phase,
                    selected,
                    journal
                        .native_foreground_digest
                        .map(|_| request.import_id.as_str()),
                    stop,
                    managed_deadline
                        .as_mut()
                        .expect("managed deadline established"),
                    |status| observe(&journal.status, None, Some(status)),
                ),
                ImportLifecyclePhase::Complete => Ok(Attempt::Complete),
            };
            let attempt = match attempt {
                Ok(attempt) => attempt,
                Err(error) => {
                    let detail = error.safe_diagnostic();
                    if detail.code() == crate::DiagnosticCode::ProcessingLeaseBusy {
                        Attempt::WaitForLease
                    } else if detail.blocks_provider() {
                        Attempt::Held(detail.code().as_str())
                    } else if detail.is_processing_retry() {
                        Attempt::Retry {
                            stage: phase_key(journal.status.phase).into(),
                            detail,
                            delay: detail.retry_delay().unwrap_or_default(),
                        }
                    } else {
                        Attempt::Failed(detail.code().as_str())
                    }
                }
            };
            match attempt {
                Attempt::NativeRound(stages, digest) => {
                    // Zero accepted Episodes with an outstanding native tail
                    // cannot authorize managed completion from an earlier import's
                    // current audit or Ego proof. Keep both requested owners
                    // dependency-deferred until this import accepts source work.
                    if digest.is_some()
                        && stages.iter().any(|stage| {
                            stage.stage == "insomnia"
                                && stage.completed == 0
                                && stage.deferred + stage.held > 0
                        })
                    {
                        for outcome in journal
                            .perception_outcomes
                            .iter_mut()
                            .chain(journal.ego_outcomes.iter_mut())
                        {
                            if outcome.pending() {
                                *outcome = ManagedOwnerOutcome {
                                    disposition: ManagedOwnerDisposition::DependencyDeferred,
                                    diagnostic_code: Some("native_dependency_deferred".into()),
                                    retry_at_unix_ms: None,
                                };
                            }
                        }
                    }
                    journal.native_stages = stages;
                    journal.native_foreground_digest = digest;
                    self.advance_foreground_phase(request, &mut journal)?;
                }
                Attempt::ManagedRound(outcomes) => {
                    self.record_managed_round(instance, request, &mut journal, outcomes)?;
                    let pending = match journal.status.phase {
                        ImportLifecyclePhase::Perception => journal
                            .perception_outcomes
                            .iter()
                            .any(ManagedOwnerOutcome::pending),
                        ImportLifecyclePhase::Ego => journal
                            .ego_outcomes
                            .iter()
                            .any(ManagedOwnerOutcome::pending),
                        _ => false,
                    };
                    if pending {
                        return Err(invalid("managed round lacked an owner disposition"));
                    }
                    self.advance_foreground_phase(request, &mut journal)?;
                }
                Attempt::ManagedRetry {
                    owner,
                    outcomes,
                    detail,
                    delay,
                } => {
                    self.record_managed_round(instance, request, &mut journal, outcomes)?;
                    let stage = format!(
                        "{}_{}",
                        phase_key(journal.status.phase),
                        if owner == 0 { "rel" } else { "phy" }
                    );
                    let count = journal
                        .status
                        .retry_counts
                        .entry(stage.clone())
                        .or_default();
                    *count = count.saturating_add(1);
                    let delay = delay.max(Duration::from_secs(1u64 << count.saturating_sub(1)));
                    let deadline = now_ms()?
                        .saturating_add(u64::try_from(delay.as_millis()).unwrap_or(u64::MAX));
                    journal.status.stage = Some(stage);
                    journal.status.diagnostic_code = Some(detail.code().as_str().into());
                    if *count >= MAX_RETRIES {
                        let outcomes = if journal.status.phase == ImportLifecyclePhase::Perception {
                            &mut journal.perception_outcomes
                        } else {
                            &mut journal.ego_outcomes
                        };
                        outcomes[owner] = ManagedOwnerOutcome {
                            disposition: ManagedOwnerDisposition::Deferred,
                            diagnostic_code: Some(detail.code().as_str().into()),
                            retry_at_unix_ms: Some(deadline),
                        };
                        journal.status.disposition = ImportLifecycleDisposition::Running;
                        journal.status.retry_at_unix_ms = None;
                    } else {
                        journal.status.disposition = ImportLifecycleDisposition::Deferred;
                        journal.status.retry_at_unix_ms = Some(deadline);
                    }
                }
                Attempt::Complete => {
                    // The phase is terminal only from explicit native/managed
                    // round receipts, never a generic success signal.
                    return Err(invalid("foreground lifecycle lacks a stage receipt"));
                }
                Attempt::WaitElapsed => {
                    journal.status.disposition = ImportLifecycleDisposition::Deferred;
                    journal.status.diagnostic_code = Some("managed_work_wait_elapsed".into());
                    journal.status.stage = Some(phase_key(journal.status.phase).into());
                    self.persist(request, &journal)?;
                    observe(&journal.status, None, None);
                    return Ok(journal.status);
                }
                Attempt::Paused => journal.status.disposition = ImportLifecycleDisposition::Paused,
                Attempt::WaitForLease => {
                    journal.status.disposition = ImportLifecycleDisposition::Deferred;
                    journal.status.stage = Some(phase_key(journal.status.phase).into());
                    journal.status.diagnostic_code = Some("processing_lease_busy".into());
                    journal.status.retry_at_unix_ms = Some(now_ms()?.saturating_add(1000));
                    // Admission contention has done no model work. Do not consume
                    // the bounded failure budget while another owner owns the PHY.
                }
                Attempt::Held(code) => {
                    journal.status.disposition = ImportLifecycleDisposition::Held;
                    journal.status.diagnostic_code = Some(code.into());
                    journal.status.stage = Some(phase_key(journal.status.phase).into());
                }
                Attempt::Failed(code) => {
                    journal.status.disposition = ImportLifecycleDisposition::Failed;
                    journal.status.diagnostic_code = Some(code.into());
                    journal.status.stage = Some(phase_key(journal.status.phase).into());
                }
                Attempt::Retry {
                    stage,
                    detail,
                    delay,
                } => {
                    let count = journal
                        .status
                        .retry_counts
                        .entry(stage.clone())
                        .or_default();
                    *count = count.saturating_add(1);
                    journal.status.stage = Some(stage);
                    journal.status.diagnostic_code = Some(detail.code().as_str().into());
                    if *count >= MAX_RETRIES {
                        journal.status.disposition = ImportLifecycleDisposition::Held;
                        journal.status.diagnostic_code = Some("stage_retry_exhausted".into());
                    } else {
                        journal.status.disposition = ImportLifecycleDisposition::Deferred;
                        let backoff = Duration::from_secs(1u64 << count.saturating_sub(1));
                        let wait = delay.max(backoff);
                        journal.status.retry_at_unix_ms =
                            Some(now_ms()?.saturating_add(
                                u64::try_from(wait.as_millis()).unwrap_or(u64::MAX),
                            ));
                    }
                }
            }
            self.persist(request, &journal)?;
        }
    }

    fn record_managed_round(
        &self,
        instance: &Instance,
        request: &ImportLifecycleRequest,
        journal: &mut Journal,
        outcomes: [ManagedOwnerOutcome; 2],
    ) -> Result<(), ProductError> {
        let phy = request
            .destination
            .ok_or_else(|| invalid("managed lifecycle requires PHY"))?;
        let previous = match journal.status.phase {
            ImportLifecyclePhase::Perception => &journal.perception_outcomes,
            ImportLifecyclePhase::Ego => &journal.ego_outcomes,
            _ => return Err(invalid("managed receipt outside its selected stage")),
        };
        let newly_complete: [bool; 2] =
            std::array::from_fn(|index| previous[index].pending() && outcomes[index].is_complete());
        if newly_complete.iter().any(|value| *value) {
            match journal.status.phase {
                ImportLifecyclePhase::Perception => {
                    let proof = instance
                        .capture_selected_managed_audit_receipt(request.owner, phy, newly_complete)?
                        .ok_or_else(|| {
                            ProductError::new(
                                ProductErrorKind::Stale,
                                "Perception completion changed before receipt",
                            )
                        })?;
                    journal.perception_receipt = Some(
                        journal
                            .perception_receipt
                            .map_or(proof, |prior| prior.merge(proof)),
                    );
                }
                ImportLifecyclePhase::Ego => {
                    let proof = instance
                        .capture_selected_managed_ego_receipt(request.owner, phy, newly_complete)?
                        .ok_or_else(|| {
                            ProductError::new(
                                ProductErrorKind::Stale,
                                "Ego completion changed before receipt",
                            )
                        })?;
                    journal.ego_receipt = Some(
                        journal
                            .ego_receipt
                            .map_or(proof, |prior| prior.merge(proof)),
                    );
                }
                _ => unreachable!(),
            }
        }
        let target = if journal.status.phase == ImportLifecyclePhase::Perception {
            &mut journal.perception_outcomes
        } else {
            &mut journal.ego_outcomes
        };
        for (existing, outcome) in target.iter_mut().zip(outcomes) {
            if existing.pending() && !outcome.pending() {
                *existing = outcome;
            }
        }
        Ok(())
    }

    fn advance_foreground_phase(
        &self,
        request: &ImportLifecycleRequest,
        journal: &mut Journal,
    ) -> Result<(), ProductError> {
        journal.status.phase = match journal.status.phase {
            ImportLifecyclePhase::Native if request.plan.perception => {
                ImportLifecyclePhase::Perception
            }
            ImportLifecyclePhase::Native | ImportLifecyclePhase::Perception if request.plan.ego => {
                ImportLifecyclePhase::Ego
            }
            _ => ImportLifecyclePhase::Complete,
        };
        journal.status.stage = None;
        journal.status.diagnostic_code = None;
        if journal.status.phase == ImportLifecyclePhase::Complete {
            let mut stages = journal.native_stages.clone();
            let (deferred_source, held_source) = stages
                .iter()
                .find(|stage| stage.stage == "insomnia")
                .map_or((0, 0), |stage| (stage.deferred, stage.held));
            for (stage, outcomes, requested) in [
                (
                    "perception",
                    &journal.perception_outcomes,
                    request.plan.perception,
                ),
                ("ego", &journal.ego_outcomes, request.plan.ego),
            ] {
                let mut receipt = managed_stage_receipt(stage, outcomes);
                if requested {
                    receipt.deferred_source_episodes = deferred_source;
                    receipt.held_source_episodes = held_source;
                }
                stages.push(receipt);
            }
            let outstanding = stages.iter().any(|stage| {
                stage.held != 0
                    || stage.deferred != 0
                    || stage.held_source_episodes != 0
                    || stage.deferred_source_episodes != 0
            });
            journal.status.foreground = Some(ForegroundImportReceipt {
                native_receipt_digest: journal.native_foreground_digest,
                completed_with_outstanding: outstanding,
                stages,
                perception: journal.perception_outcomes.clone(),
                ego: journal.ego_outcomes.clone(),
            });
            journal.status.disposition = ImportLifecycleDisposition::Complete;
        }
        Ok(())
    }

    fn refresh_background(
        &self,
        instance: &Instance,
        request: &ImportLifecycleRequest,
        journal: &mut Journal,
    ) -> Result<(), ProductError> {
        let progress = instance.processing_status(request.owner, Some(&request.import_id))?;
        let (perception, ego) = journal.background_checkpoint.as_ref().map_or(
            (&journal.perception_outcomes, &journal.ego_outcomes),
            |checkpoint| (&checkpoint.perception_outcomes, &checkpoint.ego_outcomes),
        );
        let reconciled = journal.background_checkpoint.as_ref().map_or_else(
            || {
                journal
                    .native_stages
                    .iter()
                    .find(|stage| stage.stage == "insomnia")
                    .map_or(0, |stage| stage.completed)
            },
            |checkpoint| checkpoint.last_reconciled_episodes,
        );
        // A crash after late native publication or before a managed receipt
        // cannot make background status appear complete merely because the
        // original foreground owner receipts were all complete.
        let unreconciled_native =
            progress.complete > reconciled && (request.plan.perception || request.plan.ego);
        let managed_outstanding = unreconciled_native
            || perception.iter().chain(ego.iter()).any(|o| {
                matches!(
                    o.disposition,
                    ManagedOwnerDisposition::Pending
                        | ManagedOwnerDisposition::Held
                        | ManagedOwnerDisposition::Deferred
                        | ManagedOwnerDisposition::DependencyDeferred
                )
            });
        let deadlines = progress
            .next_retry_ms
            .map(|delay| now_ms().map(|now| now.saturating_add(delay)))
            .transpose()?
            .into_iter()
            .chain(
                perception
                    .iter()
                    .chain(ego.iter())
                    .filter_map(|o| o.retry_at_unix_ms),
            )
            .chain(
                journal
                    .background_checkpoint
                    .as_ref()
                    .and_then(|c| c.retry_at_unix_ms),
            );
        let next_retry_unix_ms = deadlines
            .min()
            .or_else(|| unreconciled_native.then(|| now_ms().unwrap_or(u64::MAX)));
        let dispatch_not_before_unix_ms = journal
            .background_checkpoint
            .as_ref()
            .and_then(|c| c.retry_at_unix_ms)
            .into_iter()
            .chain(
                progress
                    .provider_pause
                    .map(|pause| now_ms().map(|now| now.saturating_add(pause.retry_ms)))
                    .transpose()?,
            )
            .max();
        let (phase, recorded, diagnostic_code) = journal
            .background_checkpoint
            .as_ref()
            .map_or((ImportLifecyclePhase::Native, None, None), |c| {
                (c.phase, Some(c.disposition), c.diagnostic_code.clone())
            });
        let disposition = if progress.import_complete && !managed_outstanding {
            ImportLifecycleDisposition::Complete
        } else if progress.provider_block.is_some() {
            ImportLifecycleDisposition::Held
        } else if matches!(
            recorded,
            Some(
                ImportLifecycleDisposition::Paused
                    | ImportLifecycleDisposition::Failed
                    | ImportLifecycleDisposition::Held
            )
        ) && diagnostic_code.is_some()
        {
            recorded.unwrap()
        } else if unreconciled_native
            || progress.due != 0
            || next_retry_unix_ms.is_some()
            || journal
                .background_checkpoint
                .as_ref()
                .is_some_and(|c| c.reconciling_episodes.is_some())
        {
            ImportLifecycleDisposition::Deferred
        } else {
            ImportLifecycleDisposition::Held
        };
        journal.status.background = Some(BackgroundTailStatus {
            native_import_complete: progress.import_complete,
            disposition,
            phase,
            diagnostic_code,
            perception: perception.clone(),
            ego: ego.clone(),
            due_episodes: progress.due,
            deferred_episodes: (progress.pending + progress.processing + progress.retrying)
                .saturating_sub(progress.due),
            held_episodes: progress.held + progress.failed,
            managed_outstanding,
            next_retry_unix_ms,
            dispatch_not_before_unix_ms,
        });
        Ok(())
    }

    /// Resume one durable background pass. Foreground receipt remains immutable;
    /// a standalone CLI returns after this bounded pass, while a resident host
    /// may schedule it again at the reported deadline.
    pub fn run_background(
        &self,
        gateway: &Gateway,
        instance: &Instance,
        runtime: &ConfiguredRuntime,
        request: &ImportLifecycleRequest,
        stop: &AtomicBool,
        mut observe: impl FnMut(
            &ImportLifecycleStatus,
            Option<&ProcessingReport>,
            Option<&ManagedAuditStatus>,
        ),
    ) -> Result<ImportLifecycleStatus, ProductError> {
        if request.plan.perception || request.plan.ego {
            gateway.require_dedicated_import_gateway(
                instance,
                request.owner,
                request
                    .destination
                    .ok_or_else(|| invalid("managed lifecycle requires PHY"))?,
            )?;
        }
        let (mut journal, is_new) = self.prepare(instance, request, true)?;
        if is_new || journal.status.disposition != ImportLifecycleDisposition::Complete {
            return Err(invalid(
                "background continuation requires completed foreground receipt",
            ));
        }
        self.confirm_complete(instance, request, &journal)?;
        let path = self.path(request);
        let active = ACTIVE.get_or_init(|| Mutex::new(BTreeSet::new()));
        if !active
            .lock()
            .map_err(|_| invalid("import lifecycle lease unavailable"))?
            .insert(path.clone())
        {
            return Err(ProductError::new(
                ProductErrorKind::Conflict,
                "import lifecycle is already running",
            ));
        }
        let _lease = Lease(path);
        let result = (|| -> Result<ImportLifecycleStatus, ProductError> {
            if journal.native_foreground_digest.is_some() {
                instance
                    .inner
                    .finish_native_import_foreground(request.owner.into(), &request.import_id)?;
            }
            let initial_completed = journal
                .native_stages
                .iter()
                .find(|s| s.stage == "insomnia")
                .map_or(0, |s| s.completed);
            let mut checkpoint =
                journal
                    .background_checkpoint
                    .take()
                    .unwrap_or_else(|| BackgroundCheckpoint {
                        last_reconciled_episodes: initial_completed,
                        reconciling_episodes: None,
                        phase: ImportLifecyclePhase::Native,
                        disposition: ImportLifecycleDisposition::Deferred,
                        diagnostic_code: None,
                        retry_counts: BTreeMap::new(),
                        retry_at_unix_ms: None,
                        perception_outcomes: journal.perception_outcomes.clone(),
                        ego_outcomes: journal.ego_outcomes.clone(),
                        perception_receipt: journal.perception_receipt,
                        ego_receipt: journal.ego_receipt,
                    });
            let publish = |journal: &mut Journal,
                           checkpoint: &BackgroundCheckpoint|
             -> Result<(), ProductError> {
                journal.background_checkpoint = Some(checkpoint.clone());
                self.refresh_background(instance, request, journal)?;
                self.persist(request, journal)
            };
            if matches!(
                checkpoint.disposition,
                ImportLifecycleDisposition::Paused | ImportLifecycleDisposition::Failed
            ) && !request.resume_paused
            {
                publish(&mut journal, &checkpoint)?;
                return Ok(journal.status);
            }
            if stop.load(Ordering::Acquire) {
                checkpoint.disposition = ImportLifecycleDisposition::Paused;
                publish(&mut journal, &checkpoint)?;
                return Ok(journal.status);
            }
            if request.resume_paused {
                checkpoint.retry_at_unix_ms = None;
                checkpoint.retry_counts.clear();
                checkpoint.disposition = ImportLifecycleDisposition::Deferred;
                checkpoint.diagnostic_code = None;
            }
            if checkpoint
                .retry_at_unix_ms
                .is_some_and(|deadline| deadline > now_ms().unwrap_or(u64::MAX))
                && !request.resume_paused
            {
                publish(&mut journal, &checkpoint)?;
                return Ok(journal.status);
            }

            let mut native = instance.processing_status(request.owner, Some(&request.import_id))?;
            let mut cohort_ready = instance
                .inner
                .native_import_managed_ready(request.owner.into(), &request.import_id)?;
            if checkpoint.reconciling_episodes.is_some() && !native.import_complete && !cohort_ready
            {
                instance.inner.resume_native_import_managed_background(
                    request.owner.into(),
                    &request.import_id,
                )?;
                cohort_ready = true;
            }
            if checkpoint.reconciling_episodes.is_none()
                && !native.import_complete
                && !cohort_ready
                && (native.due != 0 || native.complete > checkpoint.last_reconciled_episodes)
            {
                checkpoint.disposition = ImportLifecycleDisposition::Running;
                publish(&mut journal, &checkpoint)?;
                let job = instance.start_import_processing_unattended(
                    request.owner,
                    runtime,
                    ProcessOptions {
                        import_id: Some(request.import_id.clone()),
                        destination: request.destination,
                        ..Default::default()
                    },
                    false,
                )?;
                while !job.is_finished() {
                    if stop.load(Ordering::Acquire) {
                        job.request_stop();
                    }
                    observe(&journal.status, Some(&job.poll()?), None);
                    std::thread::sleep(Duration::from_millis(100));
                }
                let report = job.join()?;
                observe(&journal.status, Some(&report), None);
                native = report.insomnia.clone();
                cohort_ready = matches!(
                    report.state,
                    ProcessingState::BackgroundReady | ProcessingState::Ready
                );
                if !cohort_ready {
                    checkpoint.disposition = match report.state {
                        ProcessingState::Stopped => ImportLifecycleDisposition::Paused,
                        ProcessingState::Held => ImportLifecycleDisposition::Held,
                        ProcessingState::Failed => ImportLifecycleDisposition::Failed,
                        _ => ImportLifecycleDisposition::Deferred,
                    };
                    checkpoint.diagnostic_code = report
                        .blocked
                        .as_ref()
                        .or(report.retry.as_ref())
                        .map(|d| d.code().as_str().to_owned())
                        .or_else(|| match checkpoint.disposition {
                            ImportLifecycleDisposition::Held => Some("processing_held".into()),
                            ImportLifecycleDisposition::Paused => Some("processing_paused".into()),
                            ImportLifecycleDisposition::Failed => Some("processing_failed".into()),
                            _ => None,
                        });
                    checkpoint.retry_at_unix_ms = report
                        .provider_retry_ms
                        .or(report.insomnia.next_retry_ms)
                        .map(|delay| now_ms().map(|now| now.saturating_add(delay)))
                        .transpose()?;
                    // Insomnia owns its durable per-Episode retry budgets.
                    // A later native stage failure needs its separate bounded
                    // cohort retry budget; otherwise unreconciled accepted
                    // outputs would trigger an immediate supervisor loop.
                    if checkpoint.disposition == ImportLifecycleDisposition::Deferred {
                        if let Some(stage) = report.stages.iter().find(|stage| {
                            matches!(
                                stage.state,
                                StageState::Deferred
                                    | StageState::Failed
                                    | StageState::NotConfigured
                            ) && stage.stage != ImportStage::Relationship
                        }) {
                            if let Some(detail) = report
                                .retry
                                .filter(|d| d.is_processing_retry() && !d.blocks_provider())
                            {
                                let key = format!("native_{}", stage_name(stage.stage));
                                let count = checkpoint.retry_counts.entry(key).or_default();
                                *count = count.saturating_add(1);
                                checkpoint.diagnostic_code = Some(detail.code().as_str().into());
                                if *count >= MAX_RETRIES {
                                    checkpoint.disposition = ImportLifecycleDisposition::Held;
                                    checkpoint.retry_at_unix_ms = None;
                                } else {
                                    let fallback_ms = 1000u64 << count.saturating_sub(1);
                                    let requested_ms = detail.retry_delay().map_or(0, |delay| {
                                        u64::try_from(delay.as_millis()).unwrap_or(u64::MAX)
                                    });
                                    let next =
                                        now_ms()?.saturating_add(fallback_ms.max(requested_ms));
                                    checkpoint.retry_at_unix_ms = Some(
                                        checkpoint.retry_at_unix_ms.map_or(next, |at| at.max(next)),
                                    );
                                }
                            } else {
                                checkpoint.disposition = ImportLifecycleDisposition::Held;
                                checkpoint.diagnostic_code = Some("processing_incomplete".into());
                                checkpoint.retry_at_unix_ms = None;
                            }
                        } else if report.insomnia.due == 0 && checkpoint.retry_at_unix_ms.is_none()
                        {
                            checkpoint.disposition = ImportLifecycleDisposition::Held;
                            checkpoint.diagnostic_code = Some("processing_incomplete".into());
                        }
                    }
                    publish(&mut journal, &checkpoint)?;
                    return Ok(journal.status);
                }
            }

            if checkpoint.reconciling_episodes.is_none()
                && (native.complete > checkpoint.last_reconciled_episodes || cohort_ready)
            {
                checkpoint.reconciling_episodes = Some(native.complete);
                checkpoint.phase = if request.plan.perception {
                    ImportLifecyclePhase::Perception
                } else if request.plan.ego {
                    ImportLifecyclePhase::Ego
                } else {
                    ImportLifecyclePhase::Complete
                };
                checkpoint.perception_outcomes = std::array::from_fn(|_| {
                    if request.plan.perception {
                        ManagedOwnerOutcome::default()
                    } else {
                        ManagedOwnerOutcome::not_requested()
                    }
                });
                checkpoint.ego_outcomes = std::array::from_fn(|_| {
                    if request.plan.ego {
                        ManagedOwnerOutcome::default()
                    } else {
                        ManagedOwnerOutcome::not_requested()
                    }
                });
                checkpoint.perception_receipt = None;
                checkpoint.ego_receipt = None;
                checkpoint.retry_counts.clear();
            } else if checkpoint.reconciling_episodes.is_none() {
                // Deferred managed exceptions can resume when due; held work only
                // on explicit operator action. Do not replay the completed owner.
                let now = now_ms()?;
                let eligible = |outcome: &ManagedOwnerOutcome| {
                    (outcome.disposition == ManagedOwnerDisposition::Deferred
                        && outcome.retry_at_unix_ms.is_some_and(|d| d <= now))
                        || (request.resume_paused
                            && outcome.disposition == ManagedOwnerDisposition::Held)
                };
                let reactivated = checkpoint
                    .perception_outcomes
                    .iter()
                    .chain(checkpoint.ego_outcomes.iter())
                    .any(eligible);
                if reactivated {
                    if !native.import_complete && !cohort_ready {
                        instance.inner.resume_native_import_managed_background(
                            request.owner.into(),
                            &request.import_id,
                        )?;
                        cohort_ready = true;
                    }
                    for outcome in checkpoint
                        .perception_outcomes
                        .iter_mut()
                        .chain(checkpoint.ego_outcomes.iter_mut())
                        .filter(|o| eligible(o))
                    {
                        *outcome = ManagedOwnerOutcome::default();
                    }
                }
                if reactivated && (native.import_complete || cohort_ready) {
                    checkpoint.reconciling_episodes = Some(native.complete);
                    checkpoint.phase = if checkpoint
                        .perception_outcomes
                        .iter()
                        .any(ManagedOwnerOutcome::pending)
                    {
                        ImportLifecyclePhase::Perception
                    } else {
                        ImportLifecyclePhase::Ego
                    };
                    checkpoint.retry_counts.clear();
                } else {
                    // A suspended native tail must first acquire its own validated
                    // native cohort marker; never bypass an unrelated open epoch.
                    checkpoint.disposition = ImportLifecycleDisposition::Deferred;
                    publish(&mut journal, &checkpoint)?;
                    return Ok(journal.status);
                }
            }
            checkpoint.disposition = ImportLifecycleDisposition::Running;
            publish(&mut journal, &checkpoint)?;
            let mut deadline = Instant::now() + self.managed_wait;
            while checkpoint.phase != ImportLifecyclePhase::Complete {
                if checkpoint.phase == ImportLifecyclePhase::Ego && request.plan.perception {
                    for index in 0..2 {
                        if checkpoint.perception_outcomes[index].is_complete()
                            && checkpoint.ego_outcomes[index].disposition
                                == ManagedOwnerDisposition::DependencyDeferred
                        {
                            checkpoint.ego_outcomes[index] = ManagedOwnerOutcome::default();
                        }
                        if !checkpoint.perception_outcomes[index].is_complete()
                            && checkpoint.ego_outcomes[index].pending()
                        {
                            checkpoint.ego_outcomes[index] =
                                ManagedOwnerOutcome::dependency_deferred();
                        }
                    }
                }
                let outcomes = if checkpoint.phase == ImportLifecyclePhase::Perception {
                    &checkpoint.perception_outcomes
                } else {
                    &checkpoint.ego_outcomes
                };
                let selected = std::array::from_fn(|index| outcomes[index].pending());
                let scope = (!native.import_complete).then_some(request.import_id.as_str());
                let attempt = managed::run(
                    gateway,
                    instance,
                    runtime,
                    request,
                    &self.profile,
                    checkpoint.phase,
                    selected,
                    scope,
                    stop,
                    &mut deadline,
                    |status| observe(&journal.status, None, Some(status)),
                )?;
                // Reuse exact per-owner proof capture without touching the original
                // immutable foreground outcomes or receipts in the actual journal.
                let mut working = journal.clone();
                working.status.phase = checkpoint.phase;
                working.perception_outcomes = checkpoint.perception_outcomes.clone();
                working.ego_outcomes = checkpoint.ego_outcomes.clone();
                working.perception_receipt = checkpoint.perception_receipt;
                working.ego_receipt = checkpoint.ego_receipt;
                let (outcomes, retry) = match attempt {
                    Attempt::ManagedRound(outcomes) => (outcomes, None),
                    Attempt::ManagedRetry {
                        owner,
                        outcomes,
                        detail,
                        delay,
                    } => (outcomes, Some((owner, detail, delay))),
                    Attempt::Paused => {
                        checkpoint.disposition = ImportLifecycleDisposition::Paused;
                        publish(&mut journal, &checkpoint)?;
                        return Ok(journal.status);
                    }
                    Attempt::WaitElapsed | Attempt::WaitForLease => {
                        checkpoint.disposition = ImportLifecycleDisposition::Deferred;
                        publish(&mut journal, &checkpoint)?;
                        return Ok(journal.status);
                    }
                    Attempt::Held(code) | Attempt::Failed(code) => {
                        checkpoint.disposition = ImportLifecycleDisposition::Held;
                        checkpoint.diagnostic_code = Some(code.into());
                        publish(&mut journal, &checkpoint)?;
                        return Ok(journal.status);
                    }
                    _ => return Err(invalid("unexpected background managed result")),
                };
                self.record_managed_round(instance, request, &mut working, outcomes)?;
                checkpoint.perception_outcomes = working.perception_outcomes;
                checkpoint.ego_outcomes = working.ego_outcomes;
                checkpoint.perception_receipt = working.perception_receipt;
                checkpoint.ego_receipt = working.ego_receipt;
                if let Some((owner, detail, delay)) = retry {
                    let stage = format!(
                        "{}_{}",
                        phase_key(checkpoint.phase),
                        if owner == 0 { "rel" } else { "phy" }
                    );
                    let count = checkpoint.retry_counts.entry(stage).or_default();
                    *count = count.saturating_add(1);
                    checkpoint.diagnostic_code = Some(detail.code().as_str().into());
                    if *count >= MAX_RETRIES {
                        let outcomes = if checkpoint.phase == ImportLifecyclePhase::Perception {
                            &mut checkpoint.perception_outcomes
                        } else {
                            &mut checkpoint.ego_outcomes
                        };
                        outcomes[owner] = ManagedOwnerOutcome::held(detail.code().as_str());
                    } else {
                        checkpoint.disposition = ImportLifecycleDisposition::Deferred;
                        checkpoint.retry_at_unix_ms = Some(
                            now_ms()?.saturating_add(
                                u64::try_from(
                                    delay
                                        .max(Duration::from_secs(1u64 << count.saturating_sub(1)))
                                        .as_millis(),
                                )
                                .unwrap_or(u64::MAX),
                            ),
                        );
                        publish(&mut journal, &checkpoint)?;
                        return Ok(journal.status);
                    }
                }
                let remaining = if checkpoint.phase == ImportLifecyclePhase::Perception {
                    &checkpoint.perception_outcomes
                } else {
                    &checkpoint.ego_outcomes
                };
                if !remaining.iter().any(ManagedOwnerOutcome::pending) {
                    checkpoint.phase = if checkpoint.phase == ImportLifecyclePhase::Perception
                        && request.plan.ego
                    {
                        ImportLifecyclePhase::Ego
                    } else {
                        ImportLifecyclePhase::Complete
                    };
                }
                publish(&mut journal, &checkpoint)?;
            }
            checkpoint.last_reconciled_episodes = checkpoint
                .reconciling_episodes
                .take()
                .unwrap_or(native.complete);
            checkpoint.retry_at_unix_ms = None;
            checkpoint.disposition = ImportLifecycleDisposition::Complete;
            publish(&mut journal, &checkpoint)?;
            if !native.import_complete && cohort_ready {
                instance
                    .inner
                    .finish_native_import_background(request.owner.into(), &request.import_id)?;
            }
            self.refresh_background(instance, request, &mut journal)?;
            self.persist(request, &journal)?;
            observe(&journal.status, None, None);
            Ok(journal.status)
        })();
        if instance
            .inner
            .native_import_background_ready(request.owner.into(), &request.import_id)?
        {
            instance.inner.suspend_native_import_managed_background(
                request.owner.into(),
                &request.import_id,
            )?;
        }
        result
    }

    fn confirm_complete(
        &self,
        instance: &Instance,
        request: &ImportLifecycleRequest,
        journal: &Journal,
    ) -> Result<(), ProductError> {
        let native = instance
            .native_import_status(request.owner, &request.import_id)?
            .ok_or_else(|| invalid("accepted import missing"))?;
        let mut verified = if let Some(expected) = journal.native_foreground_digest {
            instance
                .inner
                .native_import_foreground_receipt(request.owner.into(), &request.import_id)?
                .as_ref()
                .map(native_foreground_digest)
                .transpose()?
                == Some(expected)
        } else {
            native.state == NativeImportState::Completed
        };
        verified &= journal.status.foreground.is_some();
        if let Some(phy) = request.destination
            && (request.plan.perception || request.plan.ego)
        {
            let perception_selected =
                std::array::from_fn(|index| journal.perception_outcomes[index].is_complete());
            let ego_selected =
                std::array::from_fn(|index| journal.ego_outcomes[index].is_complete());
            if request.plan.perception {
                verified &= if perception_selected.iter().any(|value| *value) {
                    journal
                        .perception_receipt
                        .as_ref()
                        .map(|receipt| {
                            Ok::<_, ProductError>(
                                receipt.selection() == perception_selected
                                    && instance.verify_managed_audit_receipt(
                                        request.owner,
                                        phy,
                                        receipt,
                                    )?,
                            )
                        })
                        .transpose()?
                        .unwrap_or(false)
                } else {
                    journal.perception_receipt.is_none()
                };
            }
            if request.plan.ego {
                verified &= if ego_selected.iter().any(|value| *value) {
                    journal
                        .ego_receipt
                        .as_ref()
                        .map(|receipt| {
                            Ok::<_, ProductError>(
                                receipt.selection() == ego_selected
                                    && instance.verify_managed_ego_receipt(
                                        request.owner,
                                        phy,
                                        receipt,
                                    )?,
                            )
                        })
                        .transpose()?
                        .unwrap_or(false)
                } else {
                    journal.ego_receipt.is_none()
                };
            }
        }
        if verified {
            Ok(())
        } else {
            Err(ProductError::new(
                ProductErrorKind::Stale,
                "lifecycle completion does not match durable owner receipts",
            ))
        }
    }

    fn run_native(
        &self,
        instance: &Instance,
        runtime: &ConfiguredRuntime,
        request: &ImportLifecycleRequest,
        stop: &AtomicBool,
        mut observe: impl FnMut(&ProcessingReport),
    ) -> Result<Attempt, ProductError> {
        let job = instance.start_import_foreground(
            request.owner,
            runtime,
            ProcessOptions {
                import_id: Some(request.import_id.clone()),
                destination: request.destination,
                ..Default::default()
            },
        )?;
        while !job.is_finished() {
            if stop.load(Ordering::Acquire) {
                job.request_stop();
            }
            observe(&job.poll()?);
            std::thread::sleep(Duration::from_millis(100));
        }
        let report = job.join()?;
        observe(&report);
        Ok(match report.state {
            ProcessingState::Ready | ProcessingState::ForegroundReady => {
                let native = instance
                    .inner
                    .native_import_foreground_receipt(request.owner.into(), &request.import_id)?;
                if report.state == ProcessingState::ForegroundReady && native.is_none() {
                    return Err(invalid("native foreground receipt missing"));
                }
                let digest = native.as_ref().map(native_foreground_digest).transpose()?;
                Attempt::NativeRound(native_stage_receipts(&report, native.as_ref()), digest)
            }
            ProcessingState::Stopped => Attempt::Paused,
            ProcessingState::Held => Attempt::Held(
                report
                    .blocked
                    .map_or("processing_held", |detail| detail.code().as_str()),
            ),
            ProcessingState::Deferred => {
                if let Some(detail) = report
                    .retry
                    .filter(|detail| detail.is_processing_retry() && !detail.blocks_provider())
                {
                    let stage = report
                        .stages
                        .iter()
                        .find(|stage| {
                            matches!(stage.state, StageState::Deferred | StageState::Failed)
                        })
                        .map(|stage| stage_name(stage.stage))
                        .unwrap_or("native");
                    let delay = report
                        .provider_retry_ms
                        .or(report.insomnia.next_retry_ms)
                        .map(Duration::from_millis)
                        .unwrap_or_default()
                        .max(detail.retry_delay().unwrap_or_default());
                    Attempt::Retry {
                        stage: stage.into(),
                        detail,
                        delay,
                    }
                } else {
                    Attempt::Held("unclassified_deferral")
                }
            }
            ProcessingState::Failed => Attempt::Failed("processing_failed"),
            _ => Attempt::Held("processing_incomplete"),
        })
    }
}

fn native_foreground_digest(
    receipt: &reliquary_owner_session::ImportForegroundNativeReceipt,
) -> Result<[u8; 32], ProductError> {
    let bytes =
        serde_json::to_vec(receipt).map_err(|_| invalid("invalid native foreground receipt"))?;
    Ok(*blake3::hash(&bytes).as_bytes())
}

fn managed_stage_receipt(
    stage: &str,
    outcomes: &[ManagedOwnerOutcome; 2],
) -> ForegroundStageReceipt {
    let count = |disposition| {
        outcomes
            .iter()
            .filter(|o| o.disposition == disposition)
            .count()
    };
    ForegroundStageReceipt {
        stage: stage.into(),
        completed_unit: "owners".into(),
        completed: count(ManagedOwnerDisposition::Complete),
        deferred: count(ManagedOwnerDisposition::Deferred)
            + count(ManagedOwnerDisposition::DependencyDeferred),
        held: count(ManagedOwnerDisposition::Held),
        skipped: 0,
        not_requested: count(ManagedOwnerDisposition::NotRequested),
        deferred_source_episodes: 0,
        held_source_episodes: 0,
    }
}

fn native_stage_receipts(
    report: &ProcessingReport,
    native: Option<&reliquary_owner_session::ImportForegroundNativeReceipt>,
) -> Vec<ForegroundStageReceipt> {
    use reliquary_owner_session::InsomniaWorkState;
    let (done, deferred, held) = if let Some(receipt) = native {
        let held = receipt
            .exceptions
            .iter()
            .filter(|e| {
                matches!(
                    e.state,
                    InsomniaWorkState::Held | InsomniaWorkState::Terminal
                ) || (e.state == InsomniaWorkState::Failed && e.retry_after_ns.is_none())
            })
            .count();
        (
            receipt.insomnia_completed,
            receipt.exceptions.len().saturating_sub(held),
            held,
        )
    } else {
        (
            report.insomnia.complete,
            report.insomnia.pending + report.insomnia.processing + report.insomnia.retrying,
            report.insomnia.held + report.insomnia.failed,
        )
    };
    let mut stages = vec![ForegroundStageReceipt {
        stage: "insomnia".into(),
        completed_unit: "episodes".into(),
        completed: done,
        deferred,
        held,
        skipped: 0,
        not_requested: 0,
        deferred_source_episodes: 0,
        held_source_episodes: 0,
    }];
    for stage in &report.stages {
        let (unit, index) = match stage.stage {
            ImportStage::EntityExtraction => ("memories", Some(0)),
            ImportStage::Vectors => ("vectors", Some(1)),
            ImportStage::Dream => ("memories", Some(2)),
            ImportStage::Entity => ("mentions", Some(3)),
            ImportStage::Relationship => ("relationships", None),
            ImportStage::HistoricalFreshness => ("stage", None),
        };
        let completed = if let (Some(native), Some(index)) = (native, index) {
            native.completed[index]
        } else {
            stage.completed
        };
        let not_requested = usize::from(
            matches!(
                stage.state,
                StageState::NotConfigured | StageState::Unsupported
            ) && !stage.required,
        );
        stages.push(ForegroundStageReceipt {
            stage: stage_name(stage.stage).into(),
            completed_unit: unit.into(),
            completed,
            deferred: usize::from(
                matches!(stage.state, StageState::Deferred | StageState::Pending)
                    && index.is_none(),
            ),
            held: usize::from(matches!(stage.state, StageState::Held | StageState::Failed)),
            skipped: usize::from(matches!(stage.state, StageState::Unsupported) && stage.required),
            not_requested,
            deferred_source_episodes: if not_requested == 0 { deferred } else { 0 },
            held_source_episodes: if not_requested == 0 { held } else { 0 },
        });
    }
    stages
}

fn phase_key(phase: ImportLifecyclePhase) -> &'static str {
    match phase {
        ImportLifecyclePhase::Native => "native",
        ImportLifecyclePhase::Perception => "perception",
        ImportLifecyclePhase::Ego => "ego",
        ImportLifecyclePhase::Complete => "complete",
    }
}
fn stage_name(stage: ImportStage) -> &'static str {
    // Matching the declared stage rather than guessing from a provider substep.
    match stage {
        ImportStage::EntityExtraction => "entity_extraction",
        ImportStage::Entity => "entity_resolution",
        ImportStage::Dream => "dream",
        ImportStage::Vectors => "vectors",
        ImportStage::Relationship => "relationship",
        ImportStage::HistoricalFreshness => "historical_freshness",
    }
}
fn now_ms() -> Result<u64, ProductError> {
    Ok(u64::try_from(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_err(|_| invalid("system clock before epoch"))?
            .as_millis(),
    )
    .unwrap_or(u64::MAX))
}
fn invalid(message: &str) -> ProductError {
    ProductError::new(ProductErrorKind::InvalidInput, message)
}
