//! Authenticated, durable host-local import lifecycle. The journal owns
//! orchestration intent and retry deadlines, never Memory or stage receipts.
use crate::{
    ConfiguredRuntime, DiagnosticDetail, Gateway, ImportStage, Instance, ManagedAuditReceipt,
    ManagedAuditStatus, NativeImportState, OwnerGrant, OwnerId, ProcessOptions, ProcessingReport,
    ProcessingState, ProductError, ProductErrorKind, StageState,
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

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct ImportLifecycleStatus {
    pub phase: ImportLifecyclePhase,
    pub disposition: ImportLifecycleDisposition,
    pub retry_counts: BTreeMap<String, u32>,
    pub retry_at_unix_ms: Option<u64>,
    pub diagnostic_code: Option<String>,
    pub stage: Option<String>,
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
    ego_receipt: Option<[u64; 2]>,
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
        // User-closed Archive work must be explicitly resumed before a lifecycle may dispatch it.
        if committed.state == NativeImportState::ArchiveClosed && !allow_archive_closed {
            return Err(invalid(
                "import Archive is explicitly closed; resume it before starting the lifecycle",
            ));
        }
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
            status: ImportLifecycleStatus {
                phase: ImportLifecyclePhase::Native,
                disposition: ImportLifecycleDisposition::Running,
                retry_counts: BTreeMap::new(),
                retry_at_unix_ms: None,
                diagnostic_code: None,
                stage: None,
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
        let (journal, is_new) = self.prepare(instance, request, true)?;
        if !is_new && journal.status.disposition == ImportLifecycleDisposition::Complete {
            self.confirm_complete(instance, request, &journal)?;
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
                if native.state != NativeImportState::Completed {
                    return Err(ProductError::new(
                        ProductErrorKind::Stale,
                        "managed lifecycle requires completed native import receipts",
                    ));
                }
                if journal.status.phase == ImportLifecyclePhase::Ego && request.plan.perception {
                    let phy = request
                        .destination
                        .ok_or_else(|| invalid("managed lifecycle requires PHY"))?;
                    if !journal
                        .perception_receipt
                        .as_ref()
                        .map(|receipt| {
                            instance.verify_managed_audit_receipt(request.owner, phy, receipt)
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
                Attempt::Complete => {
                    if matches!(
                        journal.status.phase,
                        ImportLifecyclePhase::Perception | ImportLifecyclePhase::Ego
                    ) {
                        let phy = request
                            .destination
                            .ok_or_else(|| invalid("managed lifecycle requires PHY"))?;
                        let status = instance.managed_audit_status(request.owner, phy)?;
                        match journal.status.phase {
                            ImportLifecyclePhase::Perception => {
                                if !managed::perception_complete(&status) {
                                    return Err(ProductError::new(
                                        ProductErrorKind::Stale,
                                        "Perception completion changed before recording its receipt",
                                    ));
                                }
                                journal.perception_receipt = Some(
                                    instance
                                        .capture_managed_audit_receipt(request.owner, phy)?
                                        .ok_or_else(|| {
                                            ProductError::new(
                                                ProductErrorKind::Stale,
                                                "Perception durable publication receipt missing",
                                            )
                                        })?,
                                );
                            }
                            ImportLifecyclePhase::Ego => {
                                if !status.rel_ego_current || !status.phy_ego_current {
                                    return Err(ProductError::new(
                                        ProductErrorKind::Stale,
                                        "Ego completion changed before recording its receipt",
                                    ));
                                }
                                journal.ego_receipt =
                                    Some(ego_cut(&status).ok_or_else(|| {
                                        invalid("Ego completion receipt missing")
                                    })?);
                            }
                            _ => {}
                        }
                    }
                    journal.status.phase = match journal.status.phase {
                        ImportLifecyclePhase::Native if request.plan.perception => {
                            ImportLifecyclePhase::Perception
                        }
                        ImportLifecyclePhase::Native | ImportLifecyclePhase::Perception
                            if request.plan.ego =>
                        {
                            ImportLifecyclePhase::Ego
                        }
                        _ => ImportLifecyclePhase::Complete,
                    };
                    journal.status.stage = None;
                    journal.status.diagnostic_code = None;
                    if journal.status.phase == ImportLifecyclePhase::Complete {
                        journal.status.disposition = ImportLifecycleDisposition::Complete;
                    }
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

    fn confirm_complete(
        &self,
        instance: &Instance,
        request: &ImportLifecycleRequest,
        journal: &Journal,
    ) -> Result<(), ProductError> {
        let native = instance
            .native_import_status(request.owner, &request.import_id)?
            .ok_or_else(|| invalid("accepted import missing"))?;
        let mut verified = native.state == NativeImportState::Completed;
        if let Some(phy) = request.destination
            && (request.plan.perception || request.plan.ego)
        {
            let status = instance.managed_audit_status(request.owner, phy)?;
            // The original completion is historical; later valid owner work
            // may advance the frontier but must not invalidate its receipt.
            if request.plan.perception {
                verified &= journal
                    .perception_receipt
                    .as_ref()
                    .map(|receipt| {
                        instance.verify_managed_audit_receipt(request.owner, phy, receipt)
                    })
                    .transpose()?
                    .unwrap_or(false);
            }
            if request.plan.ego {
                verified &= journal.ego_receipt.is_some_and(|receipt| {
                    ego_cut(&status).is_some_and(|actual| {
                        actual
                            .iter()
                            .zip(receipt)
                            .all(|(actual, expected)| *actual >= expected)
                    })
                });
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
            observe(&job.poll()?);
            std::thread::sleep(Duration::from_millis(100));
        }
        let report = job.join()?;
        observe(&report);
        Ok(match report.state {
            ProcessingState::Ready => Attempt::Complete,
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

fn ego_cut(status: &ManagedAuditStatus) -> Option<[u64; 2]> {
    Some([status.rel_ego_revision?, status.phy_ego_revision?])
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
