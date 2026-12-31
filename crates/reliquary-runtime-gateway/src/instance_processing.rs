use crate::{
    Gateway, GatewayError, Instance, LiveCounts, LiveRoute, LiveStage, LiveStatusSnapshot,
    LiveWorkflow, OwnerId,
    diagnostics::{
        self, DiagnosticCode, DiagnosticDetail, OperationReference, with_operation_reference,
    },
    insomnia_worker::{
        SharedEndpoint, now_ns,
        processing::{ClaimOutcome, process_claim},
    },
    live_processing::run_live_stages,
    live_status::{LiveWork, ObservedEndpoint, work_failure},
    processing_stages::{ImportProcessingRoutes, run_import_stages},
};
use reliquary_application::live_processing::{LiveProcessingSelection, LiveStageProgress};
use reliquary_application::processing_plan::{
    ImportProcessingTarget, ImportStage, InsomniaProgress, MAX_PROCESS_EPISODES, StageProgress,
    StageState, import_plan_identity, import_stages, inspect_insomnia_work,
};
use reliquary_owner_session::{ImportControlProgress, ImportRetryTarget, model::EpisodeId};
use reliquary_switchboard::{
    DecisionEndpoint, EmbeddingEndpoint, GeneralEndpoint, ProcessingRouteIdentity,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, Ordering},
};
use std::thread::{self, JoinHandle};

#[derive(Clone, Debug)]
pub struct InsomniaRunOptions {
    pub import_id: Option<String>,
    pub destination: Option<OwnerId>,
    pub max_episodes: usize,
    pub lease_duration_ns: i64,
    pub live_selection: LiveProcessingSelection,
    pub import_target: ImportProcessingTarget,
}

/// Optional independently configured Entity-stage execution settings.
pub struct EntityProcessingOptions {
    pub decision: Option<Arc<dyn DecisionEndpoint>>,
    pub extraction_workers: usize,
    pub resolution_workers: usize,
}

impl Default for EntityProcessingOptions {
    fn default() -> Self {
        Self {
            decision: None,
            extraction_workers: 1,
            resolution_workers: 1,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ProcessingState {
    Running,
    Stopped,
    Incomplete,
    Deferred,
    Held,
    Failed,
    Idle,
    Ready,
    ForegroundReady,
    BackgroundReady,
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct ProcessingReport {
    pub state: ProcessingState,
    pub import_id: Option<String>,
    pub insomnia: InsomniaProgress,
    pub stages: Vec<StageProgress>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry: Option<DiagnosticDetail>,
    /// Remaining selected provider pause, distinct from the earliest queued Episode.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub provider_retry_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub blocked: Option<DiagnosticDetail>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub live_stages: Vec<LiveStageProgress>,
}

pub struct ProcessingJob {
    stop: Arc<AtomicBool>,
    report: Arc<Mutex<ProcessingReport>>,
    worker: Option<JoinHandle<Result<ProcessingReport, GatewayError>>>,
    live: Arc<ProcessingLive>,
    instance: Arc<Instance>,
    owner: OwnerId,
    destination: Option<OwnerId>,
}

impl ProcessingJob {
    pub fn is_finished(&self) -> bool {
        self.worker.as_ref().is_none_or(JoinHandle::is_finished)
    }

    pub fn poll(&self) -> Result<ProcessingReport, GatewayError> {
        let mut report = self
            .report
            .lock()
            .map_err(|_| GatewayError::RegistryPoisoned)?
            .clone();
        self.project_stage_counts(&mut report)?;
        Ok(report)
    }

    fn project_stage_counts(&self, report: &mut ProcessingReport) -> Result<(), GatewayError> {
        self.instance.ensure_credential_active()?;
        if let Some(phy) = self.destination {
            self.instance.authorize_routed_owners(self.owner, phy)?;
        }
        for progress in &mut report.stages {
            if !matches!(
                progress.state,
                StageState::Executed | StageState::Held | StageState::Deferred | StageState::Failed
            ) {
                continue;
            }
            let stage = match progress.stage {
                ImportStage::Dream => LiveStage::Dream,
                ImportStage::EntityExtraction => LiveStage::EntityExtraction,
                ImportStage::Entity => LiveStage::EntityResolution,
                ImportStage::Vectors => LiveStage::Vectors,
                _ => continue,
            };
            // Owner-local coverage is at least the accumulated committed
            // source count. Exact separate denominators live in the snapshots;
            // an owner whose stage has not been observed is not a known zero.
            let rel = self.live.rel.counts_for_stage(stage);
            let phy = self.live.phy.counts_for_stage(stage);
            if rel.is_some() || phy.is_some() {
                progress.completed = rel.map_or(0, |counts| counts.completed)
                    + phy.map_or(0, |counts| counts.completed);
            }
        }
        Ok(())
    }

    pub fn live_status(&self) -> Result<LiveStatusSnapshot, GatewayError> {
        self.live
            .rel
            .snapshot(&self.instance, self.owner, true, self.is_finished())
    }

    pub fn live_destination_status(&self) -> Result<Option<LiveStatusSnapshot>, GatewayError> {
        self.destination
            .map(|destination| {
                self.instance
                    .authorize_routed_owners(self.owner, destination)?;
                self.live
                    .phy
                    .snapshot(&self.instance, destination, false, self.is_finished())
            })
            .transpose()
    }

    pub fn request_stop(&self) {
        self.stop.store(true, Ordering::Release);
    }

    pub fn join(mut self) -> Result<ProcessingReport, GatewayError> {
        let mut report = self
            .worker
            .take()
            .expect("live processing handle")
            .join()
            .map_err(|_| GatewayError::HostAdapter("owner processing worker panicked".into()))??;
        self.project_stage_counts(&mut report)?;
        Ok(report)
    }
}

#[derive(Clone, Copy)]
struct InsomniaProviderStop {
    detail: DiagnosticDetail,
    deadline_ns: Option<i64>,
}

impl InsomniaProviderStop {
    fn priority(self) -> (bool, Option<i64>) {
        (self.detail.blocks_provider(), self.deadline_ns)
    }

    fn remaining(self) -> Option<std::time::Duration> {
        self.deadline_ns.map(|deadline| {
            std::time::Duration::from_nanos(deadline.saturating_sub(now_ns()).max(0) as u64)
        })
    }
}

pub(crate) struct ProcessingLive {
    pub(crate) rel: Arc<LiveWork>,
    pub(crate) phy: Arc<LiveWork>,
    reference: OperationReference,
    insomnia_stop: Mutex<Option<InsomniaProviderStop>>,
}

impl ProcessingLive {
    pub(crate) fn owner(&self, is_source_rel: bool, stage: LiveStage) -> &Arc<LiveWork> {
        if is_source_rel {
            self.phy.unobserved();
            self.rel.running(stage);
            &self.rel
        } else {
            self.phy.begin(stage, self.reference, None);
            &self.phy
        }
    }

    pub(crate) fn general(
        work: &Arc<LiveWork>,
        stage: LiveStage,
        endpoint: Arc<dyn GeneralEndpoint>,
    ) -> Arc<dyn GeneralEndpoint> {
        Arc::new(ObservedEndpoint {
            endpoint,
            work: work.clone(),
            stage,
            route: LiveRoute::General,
        })
    }

    pub(crate) fn decision(
        work: &Arc<LiveWork>,
        stage: LiveStage,
        endpoint: Arc<dyn DecisionEndpoint>,
    ) -> Arc<dyn DecisionEndpoint> {
        Arc::new(ObservedEndpoint {
            endpoint,
            work: work.clone(),
            stage,
            route: LiveRoute::Decision,
        })
    }

    pub(crate) fn embedding(
        work: &Arc<LiveWork>,
        endpoint: Arc<dyn EmbeddingEndpoint>,
    ) -> Arc<dyn EmbeddingEndpoint> {
        Arc::new(ObservedEndpoint {
            endpoint,
            work: work.clone(),
            stage: LiveStage::Vectors,
            route: LiveRoute::Embedding,
        })
    }

    fn provider_diagnostic(&self) -> Option<DiagnosticDetail> {
        self.insomnia_stop
            .lock()
            .ok()
            .and_then(|stop| stop.map(|stop| stop.detail))
            .or_else(|| self.phy.provider_diagnostic())
            .or_else(|| self.rel.provider_diagnostic())
    }

    fn provider_retry_remaining(&self) -> Option<std::time::Duration> {
        self.insomnia_stop
            .lock()
            .ok()
            .and_then(|stop| stop.and_then(InsomniaProviderStop::remaining))
    }

    fn finish_failure(
        &self,
        report: &mut ProcessingReport,
        error: GatewayError,
    ) -> Result<ProcessingReport, GatewayError> {
        let detail = processing_diagnostic(&error, self.provider_diagnostic());
        let state = if detail.is_processing_retry() {
            report.state = ProcessingState::Deferred;
            report.retry = Some(detail);
            StageState::Deferred
        } else if detail.blocks_provider() || detail.code() == DiagnosticCode::ProviderRejected {
            // Preserve the actual nonretryable provider disposition as a
            // successful transport of a non-success processing receipt.
            // The caller can park this scope; accepted owner records remain.
            report.state = ProcessingState::Held;
            report.retry = None;
            report.blocked = Some(detail);
            StageState::Held
        } else {
            report.state = ProcessingState::Failed;
            return Err(error);
        };
        let failing_stage = match detail.stage() {
            Some(LiveStage::EntityExtraction) => Some(ImportStage::EntityExtraction),
            Some(LiveStage::EntityResolution) => Some(ImportStage::Entity),
            Some(LiveStage::Vectors) => Some(ImportStage::Vectors),
            Some(LiveStage::Dream) => Some(ImportStage::Dream),
            _ => None,
        };
        if let Some(stage) = report.stages.iter_mut().find(|stage| {
            failing_stage.map_or(stage.state == StageState::Failed, |name| {
                stage.stage == name
            })
        }) {
            stage.state = state;
            if let Some(counts) = detail.stage_counts() {
                stage.completed = counts.completed;
            }
        }
        // LIVE Dream may fail in the embedding substep. The coordinator
        // already identified the actual failed top-level row; retain its state
        // while preserving the precise substep in the safe diagnostic.
        let live_failed = report
            .live_stages
            .iter()
            .position(|stage| stage.state == StageState::Failed)
            .or_else(|| {
                report
                    .live_stages
                    .iter()
                    .position(|stage| failing_stage == Some(stage.stage))
            });
        if let Some(stage) = live_failed.and_then(|index| report.live_stages.get_mut(index)) {
            stage.state = state;
            if let Some(counts) = detail.stage_counts() {
                stage.completed = counts.completed;
                if let Some(pending) = counts.pending {
                    stage.pending = pending;
                }
            } else {
                stage.pending += stage.failed;
            }
            stage.failed = 0;
        }
        Ok(report.clone())
    }

    fn observe(
        &self,
        previously_completed: usize,
        run: impl FnOnce() -> Result<ProcessingReport, GatewayError>,
    ) -> Result<ProcessingReport, GatewayError> {
        with_operation_reference(self.reference, || {
            let started = std::time::Instant::now();
            self.rel.begin(LiveStage::Check, self.reference, None);
            let mut result = run();
            let provider_diagnostic = self.provider_diagnostic();
            let requested_complete = result.as_ref().is_ok_and(|report| {
                matches!(
                    report.state,
                    ProcessingState::Ready
                        | ProcessingState::ForegroundReady
                        | ProcessingState::BackgroundReady
                        | ProcessingState::Idle
                ) || (report.state == ProcessingState::Incomplete
                    && !report.stages.is_empty()
                    && report.insomnia.unfinished() == 0
                    && report
                        .stages
                        .iter()
                        .filter(|stage| stage.required)
                        .all(|stage| stage.state == StageState::Complete))
            });
            self.phy.hide_destination(requested_complete);
            match &mut result {
                Ok(report) => match report.state {
                    ProcessingState::Ready
                    | ProcessingState::ForegroundReady
                    | ProcessingState::BackgroundReady => self.rel.complete(),
                    ProcessingState::Idle => {
                        if report.insomnia.complete > previously_completed {
                            self.rel.complete();
                        } else {
                            self.rel.idle();
                        }
                    }
                    ProcessingState::Held => {
                        let detail = report.blocked.or(provider_diagnostic).unwrap_or_else(|| {
                            DiagnosticDetail::new(DiagnosticCode::ProcessingHeld)
                        });
                        if detail.blocks_provider()
                            || detail.code() == DiagnosticCode::ProviderRejected
                        {
                            report.blocked = Some(detail);
                        }
                        self.rel.held(detail);
                        diagnostics::report_deferred(
                            "owner_processing",
                            "run",
                            &detail,
                            started.elapsed(),
                            None,
                        );
                    }
                    ProcessingState::Deferred => {
                        let detail = report.retry.or(provider_diagnostic).unwrap_or_else(|| {
                            let delay = std::time::Duration::from_millis(
                                report.insomnia.next_retry_ms.unwrap_or(1000),
                            );
                            DiagnosticDetail::new(DiagnosticCode::ProcessingRetry).delay(delay)
                        });
                        report.retry = Some(detail);
                        let provider_delay = self.provider_retry_remaining();
                        report.provider_retry_ms = provider_delay
                            .map(|delay| u64::try_from(delay.as_millis()).unwrap_or(u64::MAX));
                        let scheduled_delay = provider_delay.or_else(|| {
                            report
                                .insomnia
                                .next_retry_ms
                                .map(std::time::Duration::from_millis)
                        });
                        self.rel.deferred_with_delay(detail, scheduled_delay);
                        diagnostics::report_deferred(
                            "owner_processing",
                            "run",
                            &detail,
                            started.elapsed(),
                            scheduled_delay,
                        );
                    }
                    ProcessingState::Failed => {
                        let detail = provider_diagnostic.unwrap_or_else(|| {
                            DiagnosticDetail::new(DiagnosticCode::HostUnavailable)
                        });
                        self.rel.failed(detail);
                        diagnostics::report_failed_attempt(
                            "owner_processing",
                            "run",
                            &detail,
                            started.elapsed(),
                        );
                    }
                    ProcessingState::Stopped | ProcessingState::Incomplete => {
                        self.rel.hide_destination(requested_complete)
                    }
                    ProcessingState::Running => {}
                },
                Err(error) => {
                    let detail = processing_diagnostic(error, provider_diagnostic);
                    self.rel.failed(detail);
                    diagnostics::report_failure("owner_processing", "run", &detail);
                }
            }
            result
        })
    }
}

pub(super) fn processing_diagnostic(
    error: &GatewayError,
    provider: Option<DiagnosticDetail>,
) -> DiagnosticDetail {
    let boundary = work_failure(error);
    // A pool's sticky failed call must not be displaced by another worker's
    // later success or a different transient LiveWork observation.
    if matches!(error, GatewayError::EntityInference { .. })
        || matches!(
            boundary.code(),
            DiagnosticCode::AuthorizationDenied
                | DiagnosticCode::AuthorizationRevoked
                | DiagnosticCode::Conflict
        )
    {
        boundary
    } else {
        provider.unwrap_or(boundary)
    }
}

impl Drop for ProcessingJob {
    fn drop(&mut self) {
        self.request_stop();
        if let Some(worker) = self.worker.take() {
            let _ = worker.join();
        }
    }
}

pub(super) const PROCESSING_LEASE: u8 = 0;

/// Never dispatch a provider request from the saved-only reconciliation path,
/// even if a future caller changes how the shared claim worker is invoked.
struct SavedOnlyEndpoint(String);
impl GeneralEndpoint for SavedOnlyEndpoint {
    fn model(&self) -> &str {
        &self.0
    }
    fn complete_json(
        &self,
        _: &str,
        _: &str,
        _: &str,
        _: &serde_json::Value,
    ) -> Result<serde_json::Value, reliquary_switchboard::GeneralEndpointError> {
        Err(
            reliquary_switchboard::GeneralEndpointError::InvalidConfiguration(
                "saved-only Insomnia reconciliation cannot call inference",
            ),
        )
    }
}

impl Gateway {
    /// Reconcile just one already-extracted import Episode, without a model
    /// request or any later import stage. The normal scoped owner lease fences
    /// concurrent processing while the exact saved proposal is revalidated.
    pub fn reconcile_saved_import_episode(
        &self,
        instance: &Instance,
        owner: OwnerId,
        destination: Option<OwnerId>,
        import_id: &str,
        episode: EpisodeId,
        configured_model: &str,
        lease_duration_ns: i64,
    ) -> Result<bool, GatewayError> {
        if !Arc::ptr_eq(&self.owners, &instance.owners) || lease_duration_ns <= 0 {
            return Err(GatewayError::HostAdapter(
                "invalid saved Episode processing scope".into(),
            ));
        }
        instance.require_source_processing_destination(owner, destination)?;
        instance.check_import_processing_binding(owner, import_id, destination)?;
        let keys = std::iter::once(owner)
            .chain(destination)
            .map(|owner| (owner, PROCESSING_LEASE))
            .collect::<Vec<_>>();
        let _lease = ProcessingLease::try_acquire(&self.owner_worker_leases, keys)?
            .ok_or_else(|| GatewayError::ProcessingLeaseBusy)?;
        let worker = format!("saved-episode-{}", uuid::Uuid::new_v4());
        let claim = instance.with_rel_writer(owner, |writer| {
            writer.claim_targeted_native_import_episode(
                import_id,
                episode,
                &worker,
                now_ns(),
                lease_duration_ns,
                |rel, snapshot| {
                    let destination = destination.map(OwnerId::as_bytes);
                    let payload = snapshot
                        .work
                        .held_payload
                        .as_deref()
                        .ok_or(crate::OwnerSessionError::ManagementConflict)?;
                    let extraction =
                        reliquary_application::NativeInsomniaExtraction::reopen_import_checkpoint(
                            snapshot,
                            destination,
                            payload,
                        )
                        .map_err(|_| crate::OwnerSessionError::ManagementConflict)?;
                    if extraction.model() != configured_model {
                        return Err(crate::OwnerSessionError::ManagementConflict);
                    }
                    let prepared = extraction
                        .prepare(rel, snapshot)
                        .map_err(|_| crate::OwnerSessionError::ManagementEvidence)?;
                    if !prepared.rejected().is_empty() && prepared.candidates().is_empty() {
                        return Err(crate::OwnerSessionError::ManagementEvidence);
                    }
                    Ok(())
                },
            )
        })??;
        let Some(claim) = claim else { return Ok(true) };
        let endpoint = SharedEndpoint(Arc::new(SavedOnlyEndpoint(configured_model.to_owned())));
        Ok(matches!(
            process_claim(
                instance,
                owner,
                &endpoint,
                destination,
                claim,
                Some(import_id),
                None,
            )?,
            ClaimOutcome::Settled
        ))
    }

    pub fn start_processing(
        &self,
        instance: Arc<Instance>,
        owner: OwnerId,
        endpoint: Option<Arc<dyn GeneralEndpoint>>,
        ownership: Option<Arc<dyn GeneralEndpoint>>,
        dream: Option<Arc<dyn GeneralEndpoint>>,
        entity_extraction: Option<Arc<dyn GeneralEndpoint>>,
        entity: Option<Arc<dyn GeneralEndpoint>>,
        embedding: Option<Arc<dyn EmbeddingEndpoint>>,
        route_identity: ProcessingRouteIdentity,
        retry_episode: Option<EpisodeId>,
        options: InsomniaRunOptions,
        archive_layout: Option<reliquary_owner_session::ArchiveLayout>,
        archive_enabled: bool,
    ) -> Result<ProcessingJob, GatewayError> {
        self.start_processing_with_entities(
            instance,
            owner,
            endpoint,
            ownership,
            dream,
            entity_extraction,
            entity,
            embedding,
            route_identity,
            retry_episode,
            options,
            archive_layout,
            archive_enabled,
            EntityProcessingOptions::default(),
        )
    }

    pub fn start_processing_with_entities(
        &self,
        instance: Arc<Instance>,
        owner: OwnerId,
        endpoint: Option<Arc<dyn GeneralEndpoint>>,
        ownership: Option<Arc<dyn GeneralEndpoint>>,
        dream: Option<Arc<dyn GeneralEndpoint>>,
        entity_extraction: Option<Arc<dyn GeneralEndpoint>>,
        entity: Option<Arc<dyn GeneralEndpoint>>,
        embedding: Option<Arc<dyn EmbeddingEndpoint>>,
        route_identity: ProcessingRouteIdentity,
        retry_episode: Option<EpisodeId>,
        options: InsomniaRunOptions,
        archive_layout: Option<reliquary_owner_session::ArchiveLayout>,
        archive_enabled: bool,
        entity_options: EntityProcessingOptions,
    ) -> Result<ProcessingJob, GatewayError> {
        self.start_processing_with_retry(
            instance,
            owner,
            endpoint,
            ownership,
            dream,
            entity_extraction,
            entity,
            embedding,
            route_identity,
            retry_episode,
            options,
            archive_layout,
            archive_enabled,
            entity_options,
            false,
        )
    }

    pub fn start_processing_with_retry(
        &self,
        instance: Arc<Instance>,
        owner: OwnerId,
        endpoint: Option<Arc<dyn GeneralEndpoint>>,
        ownership: Option<Arc<dyn GeneralEndpoint>>,
        dream: Option<Arc<dyn GeneralEndpoint>>,
        entity_extraction: Option<Arc<dyn GeneralEndpoint>>,
        entity: Option<Arc<dyn GeneralEndpoint>>,
        embedding: Option<Arc<dyn EmbeddingEndpoint>>,
        route_identity: ProcessingRouteIdentity,
        retry_episode: Option<EpisodeId>,
        options: InsomniaRunOptions,
        archive_layout: Option<reliquary_owner_session::ArchiveLayout>,
        archive_enabled: bool,
        entity_options: EntityProcessingOptions,
        unattended: bool,
    ) -> Result<ProcessingJob, GatewayError> {
        self.start_processing_with_mode(
            instance,
            owner,
            endpoint,
            ownership,
            dream,
            entity_extraction,
            entity,
            embedding,
            route_identity,
            retry_episode,
            options,
            archive_layout,
            archive_enabled,
            entity_options,
            unattended,
            false,
        )
    }

    pub fn start_processing_with_mode(
        &self,
        instance: Arc<Instance>,
        owner: OwnerId,
        endpoint: Option<Arc<dyn GeneralEndpoint>>,
        ownership: Option<Arc<dyn GeneralEndpoint>>,
        dream: Option<Arc<dyn GeneralEndpoint>>,
        entity_extraction: Option<Arc<dyn GeneralEndpoint>>,
        entity: Option<Arc<dyn GeneralEndpoint>>,
        embedding: Option<Arc<dyn EmbeddingEndpoint>>,
        route_identity: ProcessingRouteIdentity,
        retry_episode: Option<EpisodeId>,
        options: InsomniaRunOptions,
        archive_layout: Option<reliquary_owner_session::ArchiveLayout>,
        archive_enabled: bool,
        entity_options: EntityProcessingOptions,
        unattended: bool,
        foreground: bool,
    ) -> Result<ProcessingJob, GatewayError> {
        if (unattended || foreground) && (options.import_id.is_none() || retry_episode.is_some()) {
            return Err(GatewayError::HostAdapter(
                "unattended processing requires a native import and no named Episode".into(),
            ));
        }
        if !Arc::ptr_eq(&self.owners, &instance.owners) {
            return Err(GatewayError::HostAdapter(
                "processing Instance belongs to another Gateway".into(),
            ));
        }
        let drains_insomnia =
            options.import_id.is_some() || options.live_selection.drains_insomnia();
        if !(1..=MAX_PROCESS_EPISODES).contains(&options.max_episodes)
            || options.lease_duration_ns <= 0
            || !(1..=16).contains(&entity_options.extraction_workers)
            || !(1..=16).contains(&entity_options.resolution_workers)
        {
            return Err(GatewayError::HostAdapter(
                "invalid processing bounds".into(),
            ));
        }
        let endpoint = if drains_insomnia {
            Some(endpoint.ok_or(GatewayError::RetrievalUnavailable(
                "owner processing requires a configured Insomnia or general route",
            ))?)
        } else {
            None
        };
        instance.with_writable_reliquary(owner, |_| ())?;
        if options.import_id.is_none() {
            instance.validate_live_processing(owner)?;
        }
        if let Some(phy) = options.destination {
            instance.authorize_routed_owners(owner, phy)?;
            instance.with_entity_phy_writer(phy, |_| ())?;
        }
        let late_background = if let Some(id) = options.import_id.as_deref() {
            instance.check_import_processing_binding(owner, id, options.destination)?;
            let (late, busy) = instance.with_writable_reliquary(owner, |session| {
                (
                    session.native_import_foreground_finished(id),
                    session.native_import_background_suspended(id)
                        && session.open_native_import_id().is_some(),
                )
            })?;
            if late && busy {
                return Err(GatewayError::ProcessingLeaseBusy);
            }
            if foreground && late {
                return Err(GatewayError::HostAdapter(
                    "foreground already completed; resume the background lifecycle".into(),
                ));
            }
            late
        } else {
            false
        };
        let keys = std::iter::once(owner)
            .chain(options.destination)
            .map(|owner| (owner, PROCESSING_LEASE))
            .collect::<Vec<_>>();
        let lease = ProcessingLease::try_acquire(&self.owner_worker_leases, keys)?
            .ok_or_else(|| GatewayError::ProcessingLeaseBusy)?;
        if let Some(id) = options.import_id.as_deref() {
            instance.with_rel_writer(owner, |writer| {
                writer.bind_native_import_processing(
                    id,
                    import_plan_identity(route_identity.import),
                    options.destination.map(OwnerId::as_bytes),
                )?;
                Ok::<_, crate::OwnerSessionError>(())
            })??;
        }
        let initial = instance.insomnia_progress(owner, options.import_id.as_deref())?;
        let live = Arc::new(ProcessingLive {
            rel: Arc::new(instance.watch_work(owner, true, LiveWorkflow::Processing, || true)),
            phy: Arc::new(
                options
                    .destination
                    .map_or_else(LiveWork::default, |destination| {
                        instance.watch_work(destination, false, LiveWorkflow::Processing, || true)
                    }),
            ),
            reference: OperationReference::new(),
            insomnia_stop: Mutex::new(None),
        });
        live.rel.queued(live.reference);
        let thread_live = live.clone();
        let job_instance = instance.clone();
        let report = Arc::new(Mutex::new(ProcessingReport {
            state: ProcessingState::Running,
            import_id: options.import_id.clone(),
            insomnia: initial.clone(),
            retry: None,
            provider_retry_ms: None,
            blocked: None,
            stages: options
                .import_id
                .as_ref()
                .map_or_else(Vec::new, |_| import_stages(options.import_target)),
            live_stages: if options.import_id.is_none() {
                options
                    .live_selection
                    .stages()
                    .iter()
                    .copied()
                    .map(LiveStageProgress::new)
                    .collect()
            } else {
                Vec::new()
            },
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let thread_stop = Arc::clone(&stop);
        let thread_report = Arc::clone(&report);
        let destination = options.destination;
        let worker = thread::Builder::new()
            .name("reliquary-processing".into())
            .spawn(move || {
                let _lease = lease;
                thread_live.observe(initial.complete, || {
                    if foreground
                        && let Some(id) = options.import_id.as_deref()
                        && let Some(receipt) =
                            instance.native_import_foreground_receipt(owner, id)?
                    {
                        let mut report = thread_report
                            .lock()
                            .map_err(|_| GatewayError::RegistryPoisoned)?;
                        apply_foreground_receipt(&mut report, &receipt);
                        return Ok(report.clone());
                    }
                    if late_background
                        && let Some(id) = options.import_id.as_deref()
                        && instance.with_writable_reliquary(owner, |session| {
                            session.native_import_background_ready(id)
                        })?
                    {
                        let receipt = instance
                            .native_import_background_receipt(owner, id)?
                            .ok_or(GatewayError::HostStatusUnknown)?;
                        let mut report = thread_report
                            .lock()
                            .map_err(|_| GatewayError::RegistryPoisoned)?;
                        apply_foreground_receipt(&mut report, &receipt);
                        report.state = ProcessingState::BackgroundReady;
                        return Ok(report.clone());
                    }
                    let result = if let Some(endpoint) = endpoint {
                        thread_live.rel.running(LiveStage::Insomnia);
                        let observe = |endpoint| {
                            ProcessingLive::general(&thread_live.rel, LiveStage::Insomnia, endpoint)
                        };
                        let endpoint = observe(endpoint);
                        let ownership = ownership.map(observe);
                        let update_progress = |progress: InsomniaProgress| {
                            if let Ok(mut report) = thread_report.lock() {
                                let counts = LiveCounts {
                                    completed: progress.complete,
                                    pending: Some(progress.unfinished()),
                                    partial: true,
                                };
                                if progress.complete > report.insomnia.complete {
                                    thread_live.rel.committed(LiveStage::Insomnia, Some(counts));
                                } else {
                                    thread_live.rel.set_counts(LiveStage::Insomnia, counts);
                                }
                                report.insomnia = progress;
                            }
                        };
                        update_progress(initial.clone());
                        loop {
                            let result = instance.drain_insomnia_selected(
                                owner,
                                endpoint.clone(),
                                ownership.clone(),
                                &options,
                                &thread_stop,
                                retry_episode,
                                Some(&update_progress),
                                foreground,
                            );
                            let (progress, pause) = match result {
                                Ok(value) => value,
                                Err(error) => break Err(error),
                            };
                            update_progress(progress.clone());
                            if late_background {
                                break Ok((progress, pause));
                            }
                            if foreground {
                                if thread_stop.load(Ordering::Acquire)
                                    || progress.import_complete
                                    || pause.is_some()
                                {
                                    break Ok((progress, pause));
                                }
                                let id = options.import_id.as_deref().expect("foreground import");
                                let pending = instance
                                    .with_writable_reliquary(owner, |rel| {
                                        rel.native_import_foreground_remaining(id, now_ns())
                                    })??;
                                if pending.is_empty() {
                                    instance.with_rel_writer(owner, |writer| {
                                        writer.admit_native_import_foreground(id, now_ns())
                                    })??;
                                    break Ok((progress, pause));
                                }
                                continue;
                            }
                            if !unattended
                                || thread_stop.load(Ordering::Acquire)
                                || progress.import_complete
                                || progress.pending + progress.retrying + progress.processing == 0
                                || pause.is_some_and(|stop| stop.detail.blocks_provider())
                            {
                                break Ok((progress, pause));
                            }
                            // A route-wide pause wins over runnable work. Otherwise
                            // leave lanes free for due independent Episodes and wait
                            // only until the earliest durable next-eligible time.
                            let delay = pause.map_or_else(
                                || {
                                    if progress.due > 0 {
                                        std::time::Duration::ZERO
                                    } else {
                                        std::time::Duration::from_millis(
                                            progress.next_retry_ms.unwrap_or(1000),
                                        )
                                    }
                                },
                                |stop| stop.remaining().unwrap_or_default(),
                            );
                            if !delay.is_zero() {
                                let diagnostic =
                                    pause.map(|stop| stop.detail).unwrap_or_else(|| {
                                        DiagnosticDetail::new(DiagnosticCode::ProcessingRetry)
                                            .delay(delay)
                                    });
                                if let Ok(mut report) = thread_report.lock() {
                                    report.retry = Some(diagnostic);
                                    report.provider_retry_ms = pause
                                        .and_then(InsomniaProviderStop::remaining)
                                        .map(|delay| {
                                            u64::try_from(delay.as_millis()).unwrap_or(u64::MAX)
                                        });
                                }
                                thread_live.rel.deferred_with_delay(diagnostic, Some(delay));
                                let started = std::time::Instant::now();
                                while !thread_stop.load(Ordering::Acquire) {
                                    let remaining = delay.saturating_sub(started.elapsed());
                                    if remaining.is_zero() {
                                        break;
                                    }
                                    thread::sleep(
                                        remaining.min(std::time::Duration::from_millis(100)),
                                    );
                                }
                                if thread_stop.load(Ordering::Acquire) {
                                    break Ok((progress, pause));
                                }
                                if let Ok(mut report) = thread_report.lock() {
                                    report.retry = None;
                                    report.provider_retry_ms = None;
                                }
                                thread_live.rel.running(LiveStage::Insomnia);
                            }
                        }
                    } else {
                        instance
                            .insomnia_progress(owner, None)
                            .map(|progress| (progress, None))
                    };
                    let mut report = thread_report
                        .lock()
                        .map_err(|_| GatewayError::RegistryPoisoned)?;
                    match result {
                        Ok((progress, stop_reason)) => {
                            let counts = LiveCounts {
                                completed: progress.complete,
                                pending: Some(progress.unfinished()),
                                partial: false,
                            };
                            if progress.complete > report.insomnia.complete {
                                thread_live.rel.committed(LiveStage::Insomnia, Some(counts));
                            } else {
                                thread_live.rel.set_counts(LiveStage::Insomnia, counts);
                            }
                            // A successful in-flight call can clear the live provider diagnostic.
                            // Use the diagnostic that actually stopped the drain first.
                            *thread_live
                                .insomnia_stop
                                .lock()
                                .map_err(|_| GatewayError::RegistryPoisoned)? = stop_reason;
                            let provider = thread_live.provider_diagnostic();
                            report.state = if thread_stop.load(Ordering::Acquire) {
                                ProcessingState::Stopped
                            } else if provider.is_some_and(DiagnosticDetail::pauses_provider)
                                && (options.import_id.is_none()
                                    || progress.pending + progress.processing + progress.retrying
                                        > 0)
                            {
                                ProcessingState::Deferred
                            } else if provider.is_some_and(DiagnosticDetail::blocks_provider) {
                                ProcessingState::Held
                            } else if progress.pending > 0 {
                                ProcessingState::Incomplete
                            } else if progress.retrying > 0 || progress.processing > 0 {
                                ProcessingState::Deferred
                            } else if progress.held > 0 {
                                ProcessingState::Held
                            } else if progress.failed > 0 {
                                ProcessingState::Failed
                            } else if options.import_id.is_some() {
                                ProcessingState::Incomplete
                            } else {
                                ProcessingState::Idle
                            };
                            let foreground_admitted = foreground
                                && options.import_id.as_deref().is_some_and(|id| {
                                    instance
                                        .with_writable_reliquary(owner, |rel| {
                                            rel.native_import_foreground_admitted(id)
                                        })
                                        .unwrap_or(false)
                                });
                            let partial_foreground = foreground_admitted
                                && progress.unfinished() > 0
                                && !provider.is_some_and(|detail| {
                                    detail.blocks_provider() || detail.pauses_provider()
                                })
                                && !thread_stop.load(Ordering::Acquire);
                            let late_eligible = late_background
                                && options.import_id.as_deref().is_some_and(|id| {
                                    instance
                                        .with_writable_reliquary(owner, |session| {
                                            progress.complete
                                                > session.native_import_background_covered(id)
                                        })
                                        .unwrap_or(false)
                                })
                                && !provider.is_some_and(|detail| {
                                    detail.blocks_provider() || detail.pauses_provider()
                                })
                                && !thread_stop.load(Ordering::Acquire);
                            let partial_late = late_eligible && progress.unfinished() > 0;
                            let postprocess = (report.state == ProcessingState::Incomplete
                                && progress.unfinished() == 0
                                && options.import_id.is_some())
                                || partial_foreground
                                || partial_late;
                            report.insomnia = progress;
                            if report.state == ProcessingState::Deferred {
                                report.retry = provider;
                            } else if report.state == ProcessingState::Held {
                                report.blocked = provider.filter(|detail| detail.blocks_provider());
                            }
                            if postprocess {
                                report.state = ProcessingState::Running;
                                drop(report);
                                let id =
                                    options.import_id.as_deref().expect("postprocessing import");
                                let state = run_import_stages(
                                    &instance,
                                    owner,
                                    options.destination,
                                    id,
                                    options.import_target,
                                    partial_foreground || partial_late,
                                    late_background,
                                    ImportProcessingRoutes {
                                        dream,
                                        entity_extraction,
                                        entity,
                                        entity_options,
                                        embedding,
                                        dream_policy: route_identity.live_dream,
                                        archive_layout,
                                        archive_enabled,
                                    },
                                    &thread_stop,
                                    &thread_live,
                                    |name, state, completed| {
                                        if let Ok(mut report) = thread_report.lock() {
                                            if let Some(stage) = report
                                                .stages
                                                .iter_mut()
                                                .find(|stage| stage.stage == name)
                                            {
                                                stage.state = state;
                                                stage.completed = completed;
                                            }
                                        }
                                    },
                                );
                                let mut report = thread_report
                                    .lock()
                                    .map_err(|_| GatewayError::RegistryPoisoned)?;
                                match state {
                                    Ok(state) => {
                                        report.state = state;
                                        report.insomnia =
                                            instance.insomnia_progress(owner, Some(id))?;
                                        if state == ProcessingState::BackgroundReady {
                                            let receipt = instance
                                                .native_import_background_receipt(owner, id)?
                                                .ok_or(GatewayError::HostStatusUnknown)?;
                                            apply_foreground_receipt(&mut report, &receipt);
                                            report.state = ProcessingState::BackgroundReady;
                                        } else if late_background
                                            && !matches!(state, ProcessingState::Ready)
                                        {
                                            instance.with_rel_writer(owner, |writer| {
                                                writer.yield_native_import_background(id, false)
                                            })??;
                                        }
                                        if state == ProcessingState::ForegroundReady {
                                            let receipt = instance
                                                .native_import_foreground_receipt(owner, id)?
                                                .ok_or(GatewayError::HostStatusUnknown)?;
                                            apply_foreground_receipt(&mut report, &receipt);
                                        }
                                        return Ok(report.clone());
                                    }
                                    Err(error) => {
                                        if late_background {
                                            instance.with_rel_writer(owner, |writer| {
                                                writer.yield_native_import_background(id, false)
                                            })??;
                                        }
                                        return thread_live.finish_failure(&mut report, error);
                                    }
                                }
                            }
                            if late_background && let Some(id) = options.import_id.as_deref() {
                                instance.with_rel_writer(owner, |writer| {
                                    writer.yield_native_import_background(id, false)
                                })??;
                                if !matches!(
                                    report.state,
                                    ProcessingState::Stopped
                                        | ProcessingState::Held
                                        | ProcessingState::Failed
                                ) {
                                    report.state = if report.insomnia.pending
                                        + report.insomnia.processing
                                        + report.insomnia.retrying
                                        > 0
                                    {
                                        ProcessingState::Deferred
                                    } else {
                                        ProcessingState::Held
                                    };
                                }
                                return Ok(report.clone());
                            }
                            if options.import_id.is_none()
                                && report.state != ProcessingState::Stopped
                                && !provider.is_some_and(|detail| {
                                    detail.pauses_provider() || detail.blocks_provider()
                                })
                                && options.live_selection != LiveProcessingSelection::Insomnia
                            {
                                let insomnia_state = report.state;
                                report.state = ProcessingState::Running;
                                drop(report);
                                let result = run_live_stages(
                                    &instance,
                                    owner,
                                    options.destination,
                                    ImportProcessingRoutes {
                                        dream,
                                        entity_extraction,
                                        entity,
                                        entity_options,
                                        embedding,
                                        dream_policy: route_identity.live_dream,
                                        archive_layout,
                                        archive_enabled,
                                    },
                                    options.live_selection,
                                    options.max_episodes,
                                    &thread_stop,
                                    &thread_live,
                                    |progress| {
                                        if let Ok(mut report) = thread_report.lock() {
                                            if let Some(stage) = report
                                                .live_stages
                                                .iter_mut()
                                                .find(|stage| stage.stage == progress.stage)
                                            {
                                                *stage = progress;
                                            }
                                        }
                                    },
                                );
                                let mut report = thread_report
                                    .lock()
                                    .map_err(|_| GatewayError::RegistryPoisoned)?;
                                report.state = match result {
                                    Ok(state) => {
                                        if drains_insomnia
                                            && insomnia_state != ProcessingState::Idle
                                            && matches!(
                                                state,
                                                ProcessingState::Ready
                                                    | ProcessingState::Idle
                                                    | ProcessingState::Incomplete
                                            )
                                        {
                                            insomnia_state
                                        } else {
                                            state
                                        }
                                    }
                                    Err(error) => {
                                        return thread_live.finish_failure(&mut report, error);
                                    }
                                };
                                return Ok(report.clone());
                            }
                            Ok(report.clone())
                        }
                        Err(error) => {
                            if late_background && let Some(id) = options.import_id.as_deref() {
                                instance.with_rel_writer(owner, |writer| {
                                    writer.yield_native_import_background(id, false)
                                })??;
                            }
                            thread_live.finish_failure(&mut report, error)
                        }
                    }
                })
            });
        match worker {
            Ok(worker) => Ok(ProcessingJob {
                stop,
                report,
                worker: Some(worker),
                live,
                instance: job_instance,
                owner,
                destination,
            }),
            Err(error) => Err(GatewayError::HostAdapter(error.to_string())),
        }
    }
}

pub(super) struct ProcessingLease(
    Arc<Mutex<std::collections::BTreeSet<(OwnerId, u8)>>>,
    Vec<(OwnerId, u8)>,
);

impl ProcessingLease {
    pub(super) fn try_acquire(
        leases: &Arc<Mutex<std::collections::BTreeSet<(OwnerId, u8)>>>,
        keys: Vec<(OwnerId, u8)>,
    ) -> Result<Option<Self>, GatewayError> {
        let mut held = leases.lock().map_err(|_| GatewayError::RegistryPoisoned)?;
        if keys.iter().any(|key| held.contains(key)) {
            return Ok(None);
        }
        held.extend(keys.iter().copied());
        Ok(Some(Self(leases.clone(), keys)))
    }
}

impl Drop for ProcessingLease {
    fn drop(&mut self) {
        if let Ok(mut leases) = self.0.lock() {
            for key in &self.1 {
                leases.remove(key);
            }
        }
    }
}

impl Instance {
    fn check_import_processing_binding(
        &self,
        owner: OwnerId,
        import_id: &str,
        phy: Option<OwnerId>,
    ) -> Result<(), GatewayError> {
        Ok(self.with_writable_reliquary(owner, |rel| {
            let destination = phy.map(OwnerId::as_bytes);
            rel.validate_import_processing_binding(import_id, destination, |payload| {
                reliquary_application::NativeInsomniaExtraction::import_checkpoint_matches(
                    payload,
                    destination,
                )
            })
        })??)
    }

    pub fn insomnia_progress(
        &self,
        owner: OwnerId,
        import_id: Option<&str>,
    ) -> Result<InsomniaProgress, GatewayError> {
        Ok(self.with_reliquary(owner, |rel| {
            inspect_insomnia_work(rel, import_id, now_ns(), 0).map(|(progress, _)| progress)
        })??)
    }

    pub fn retry_held_import_episode(
        &self,
        owner: OwnerId,
        import_id: &str,
        episode: EpisodeId,
    ) -> Result<(), GatewayError> {
        Ok(self.with_rel_writer(owner, |writer| {
            writer.retry_held_import_episode(import_id, episode, now_ns())
        })??)
    }

    /// Authorize the exact accepted import and destination before a host-local
    /// lifecycle journal may resume it. Neither a path nor a journal grants access.
    pub fn native_import_lifecycle_binding(
        &self,
        owner: OwnerId,
        import_id: &str,
        destination: Option<OwnerId>,
    ) -> Result<[u8; 32], GatewayError> {
        self.require_source_processing_destination(owner, destination)?;
        self.check_import_processing_binding(owner, import_id, destination)?;
        Ok(self.with_writable_reliquary(owner, |rel| rel.management_read().history_generation)?)
    }

    pub fn source_processing_binding(
        &self,
        owner: OwnerId,
    ) -> Result<([u8; 32], Option<OwnerId>), GatewayError> {
        Ok(self.with_writable_reliquary(owner, |rel| {
            Ok::<_, crate::OwnerSessionError>((
                rel.management_read().history_generation,
                rel.active_import_processing_destination()?
                    .map(OwnerId::from_bytes),
            ))
        })??)
    }

    pub fn validate_held_import_retry(
        &self,
        owner: OwnerId,
        history: [u8; 32],
        destination: Option<OwnerId>,
        target: &ImportRetryTarget,
        recovering: bool,
    ) -> Result<(), GatewayError> {
        self.with_source_processing_cut(owner, history, destination, |rel| {
            rel.validate_import_retry_cut(
                history,
                destination.map(OwnerId::as_bytes),
                target,
                recovering,
            )
            .map(|_| ())
        })
    }

    pub fn source_processing_progress(
        &self,
        owner: OwnerId,
        history: [u8; 32],
        destination: Option<OwnerId>,
        target_limit: usize,
    ) -> Result<Option<ImportControlProgress>, GatewayError> {
        self.with_source_processing_cut(owner, history, destination, |rel| {
            rel.source_import_control_progress(target_limit)
        })
    }

    pub fn retry_held_import_episode_checked(
        &self,
        owner: OwnerId,
        history: [u8; 32],
        destination: Option<OwnerId>,
        target: &ImportRetryTarget,
    ) -> Result<(), GatewayError> {
        self.require_source_processing_destination(owner, destination)?;
        Ok(self.with_rel_writer(owner, |writer| {
            writer.retry_held_import_episode_checked(
                history,
                destination.map(OwnerId::as_bytes),
                target,
                now_ns(),
            )
        })??)
    }

    fn with_source_processing_cut<T>(
        &self,
        owner: OwnerId,
        history: [u8; 32],
        destination: Option<OwnerId>,
        read: impl FnOnce(&reliquary_owner_session::RelSession) -> Result<T, crate::OwnerSessionError>,
    ) -> Result<T, GatewayError> {
        self.require_source_processing_destination(owner, destination)?;
        Ok(self.with_writable_reliquary(owner, |rel| {
            if rel.management_read().history_generation != history
                || rel.active_import_processing_destination()? != destination.map(OwnerId::as_bytes)
            {
                return Err(crate::OwnerSessionError::ManagementStale);
            }
            read(rel)
        })??)
    }

    pub fn require_source_processing_destination(
        &self,
        owner: OwnerId,
        destination: Option<OwnerId>,
    ) -> Result<(), GatewayError> {
        if let Some(destination) = destination {
            self.authorize_routed_owners(owner, destination)?;
            self.with_entity_phy_writer(destination, |_| ())?;
        }
        Ok(())
    }

    pub fn retry_held_live_episode(
        &self,
        owner: OwnerId,
        episode: EpisodeId,
    ) -> Result<(), GatewayError> {
        Ok(self.with_rel_writer(owner, |writer| {
            writer.retry_held_live_episode(episode, now_ns())
        })??)
    }

    /// Execute a bounded amount of work using the same claim and publication
    /// path as the background worker. No provider call holds an owner lock.
    pub fn drain_insomnia(
        &self,
        owner: OwnerId,
        endpoint: Arc<dyn GeneralEndpoint>,
        ownership: Option<Arc<dyn GeneralEndpoint>>,
        options: &InsomniaRunOptions,
        stop: &AtomicBool,
    ) -> Result<InsomniaProgress, GatewayError> {
        self.drain_insomnia_selected(owner, endpoint, ownership, options, stop, None, None, false)
            .map(|(progress, _)| progress)
    }

    fn drain_insomnia_selected(
        &self,
        owner: OwnerId,
        endpoint: Arc<dyn GeneralEndpoint>,
        ownership: Option<Arc<dyn GeneralEndpoint>>,
        options: &InsomniaRunOptions,
        stop: &AtomicBool,
        target: Option<EpisodeId>,
        on_progress: Option<&(dyn Fn(InsomniaProgress) + Sync)>,
        foreground: bool,
    ) -> Result<(InsomniaProgress, Option<InsomniaProviderStop>), GatewayError> {
        if !(1..=MAX_PROCESS_EPISODES).contains(&options.max_episodes)
            || options.lease_duration_ns <= 0
        {
            return Err(GatewayError::HostAdapter(
                "invalid processing bounds".into(),
            ));
        }
        self.with_writable_reliquary(owner, |_| ())?;
        if let Some(phy) = options.destination {
            self.authorize_routed_owners(owner, phy)?;
            self.with_entity_phy_writer(phy, |_| ())?;
        }
        let import_id = options.import_id.as_deref();
        let endpoint = SharedEndpoint(endpoint);
        let ownership = ownership.map(SharedEndpoint);
        // A fresh process must honor the original route-wide provider deadline,
        // even when another Episode was already due before the throttle.
        if import_id.is_some() {
            let progress = self.insomnia_progress(owner, import_id)?;
            // A route-wide authorization refusal wins over any retryable
            // cooldown. Explicit named recovery remains a separate policy.
            if target.is_none()
                && let Some(detail) = progress
                    .provider_block
                    .and_then(DiagnosticDetail::restored_insomnia_block)
            {
                return Ok((
                    progress,
                    Some(InsomniaProviderStop {
                        detail,
                        deadline_ns: None,
                    }),
                ));
            }
            if let Some(pause) = progress.provider_pause
                && let Some(detail) = DiagnosticDetail::restored_insomnia_pause(pause)
            {
                return Ok((
                    progress,
                    Some(InsomniaProviderStop {
                        detail,
                        deadline_ns: Some(pause.deadline_ns),
                    }),
                ));
            }
        }
        if let Some(target) = target {
            if !stop.load(Ordering::Acquire) {
                let worker = format!("operator-resume-{}", uuid::Uuid::new_v4());
                let claim = self.with_rel_writer(owner, |writer| {
                    if let Some(id) = import_id {
                        writer.claim_targeted_native_import_episode(
                            id,
                            target,
                            &worker,
                            now_ns(),
                            options.lease_duration_ns,
                            |_, _| Ok(()),
                        )
                    } else {
                        writer.claim_targeted_live_episode(
                            target,
                            &worker,
                            now_ns(),
                            options.lease_duration_ns,
                        )
                    }
                })??;
                if let Some(claim) = claim {
                    let stopped = match process_claim(
                        self,
                        owner,
                        &endpoint,
                        options.destination,
                        claim,
                        import_id,
                        ownership.as_ref(),
                    )? {
                        ClaimOutcome::ProviderPaused(deadline_ns, detail) => {
                            Some(InsomniaProviderStop {
                                detail,
                                deadline_ns: Some(deadline_ns),
                            })
                        }
                        ClaimOutcome::ProviderBlocked(detail) => Some(InsomniaProviderStop {
                            detail,
                            deadline_ns: None,
                        }),

                        _ => None,
                    };
                    return Ok((self.insomnia_progress(owner, import_id)?, stopped));
                }
            }
            return Ok((self.insomnia_progress(owner, import_id)?, None));
        }
        let due = if let Some(id) = import_id {
            self.check_import_processing_binding(owner, id, options.destination)?;
            let progress = self.insomnia_progress(owner, import_id)?;
            if progress.import_complete {
                return Ok((progress, None));
            }
            // Persisted refusal survives a host restart; the operator may retry
            // the exact held Episode after repairing authentication or the route.
            if let Some(detail) = progress
                .provider_block
                .and_then(DiagnosticDetail::restored_insomnia_block)
            {
                return Ok((
                    progress,
                    Some(InsomniaProviderStop {
                        detail,
                        deadline_ns: None,
                    }),
                ));
            }
            if foreground
                && self.with_writable_reliquary(owner, |rel| {
                    rel.native_import_foreground_admitted(id)
                })?
            {
                return Ok((progress, None));
            }
            self.with_rel_writer(owner, |writer| {
                writer.normalize_native_insomnia_recovery(id, now_ns(), |snapshot| {
                    snapshot
                        .work
                        .held_payload
                        .as_deref()
                        .is_some_and(|payload| {
                            reliquary_application::NativeInsomniaExtraction::reopen_checkpoint(
                                snapshot,
                                options.destination.map(OwnerId::as_bytes),
                                payload,
                            )
                            .is_ok_and(|extraction| extraction.model() == endpoint.model())
                        })
                })
            })??;
            let due = if foreground {
                self.with_rel_writer(owner, |writer| {
                    writer.begin_native_import_foreground(id, now_ns())
                })??;
                self.with_writable_reliquary(owner, |rel| {
                    rel.native_import_foreground_remaining(id, now_ns())
                })??
                .into_iter()
                .take(options.max_episodes)
                .collect()
            } else {
                self.with_writable_reliquary(owner, |rel| {
                    inspect_insomnia_work(rel, import_id, now_ns(), options.max_episodes)
                })??
                .1
            };
            Some((id, due))
        } else {
            None
        };
        let total = due
            .as_ref()
            .map_or(options.max_episodes, |(_, due)| due.len());
        let next = std::sync::atomic::AtomicUsize::new(0);
        let halt = AtomicBool::new(false);
        let stop_reason = Mutex::new(None::<InsomniaProviderStop>);
        let next_snapshot = Mutex::new(std::time::Instant::now());
        let publish_progress = || -> Result<(), GatewayError> {
            if let Some(on_progress) = on_progress
                && let Ok(mut next) = next_snapshot.try_lock()
                && std::time::Instant::now() >= *next
            {
                on_progress(self.insomnia_progress(owner, import_id)?);
                *next = std::time::Instant::now() + std::time::Duration::from_secs(1);
            }
            Ok(())
        };

        let drain = || -> Result<(), GatewayError> {
            let worker = format!("owner-process-{}", uuid::Uuid::new_v4());
            while !stop.load(Ordering::Acquire) && !halt.load(Ordering::Acquire) {
                let index = next.fetch_add(1, Ordering::Relaxed);
                if index >= total {
                    break;
                }
                let claim = if let Some((id, episodes)) = &due {
                    self.with_rel_writer(owner, |writer| {
                        writer.claim_native_import_episode(
                            id,
                            episodes[index],
                            &worker,
                            now_ns(),
                            options.lease_duration_ns,
                        )
                    })??
                } else {
                    let Some(claim) = self.claim_next_insomnia_input(
                        owner,
                        &worker,
                        now_ns(),
                        options.lease_duration_ns,
                        16,
                    )?
                    else {
                        break;
                    };
                    claim
                };
                publish_progress()?;
                if let Some(id) = import_id
                    && let Some(payload) = claim.work.held_payload.as_deref()
                    && !reliquary_application::NativeInsomniaExtraction::reopen_checkpoint(
                        &claim,
                        options.destination.map(OwnerId::as_bytes),
                        payload,
                    )
                    .is_ok_and(|extraction| extraction.model() == endpoint.model())
                {
                    self.with_rel_writer(owner, |writer| {
                        writer.hold_native_import_claim(
                            id,
                            &claim,
                            now_ns(),
                            "Insomnia automatic recovery checkpoint model or destination changed"
                                .into(),
                            claim.work.held_payload.clone(),
                        )
                    })??;
                    publish_progress()?;
                    continue;
                }
                let outcome = process_claim(
                    self,
                    owner,
                    &endpoint,
                    options.destination,
                    claim,
                    import_id,
                    ownership.as_ref(),
                )?;
                let stopped = match outcome {
                    ClaimOutcome::ProviderPaused(deadline_ns, detail) => {
                        Some(InsomniaProviderStop {
                            detail,
                            deadline_ns: Some(deadline_ns),
                        })
                    }
                    ClaimOutcome::ProviderBlocked(detail) => Some(InsomniaProviderStop {
                        detail,
                        deadline_ns: None,
                    }),
                    _ => None,
                };
                if let Some(stopped) = stopped {
                    halt.store(true, Ordering::Release);
                    let mut reason = stop_reason
                        .lock()
                        .map_err(|_| GatewayError::RegistryPoisoned)?;
                    // A hard provider block wins over a retryable pause. Otherwise,
                    // honor the latest absolute retry deadline from the in-flight claims.
                    if reason.is_none_or(|saved| stopped.priority() > saved.priority()) {
                        *reason = Some(stopped);
                    }
                }
                publish_progress()?;
            }
            Ok(())
        };
        let workers = endpoint.parallelism().unwrap_or(1).clamp(1, 8).min(total);
        if workers <= 1 {
            drain()?
        } else {
            thread::scope(|scope| {
                let mut tasks = Vec::new();
                for _ in 0..workers {
                    tasks.push(scope.spawn(|| {
                        let result = drain();
                        if result.is_err() {
                            halt.store(true, Ordering::Release);
                        }
                        result
                    }));
                }
                for task in tasks {
                    task.join().map_err(|_| {
                        GatewayError::HostAdapter("Insomnia worker panicked".into())
                    })??;
                }
                Ok::<_, GatewayError>(())
            })?
        }
        let stop_reason = stop_reason
            .into_inner()
            .map_err(|_| GatewayError::RegistryPoisoned)?;
        Ok((self.insomnia_progress(owner, import_id)?, stop_reason))
    }
}

#[cfg(test)]
mod entity_pool_diagnostics_tests {
    use super::*;
    use reliquary_switchboard::RuntimeEndpointFailure;
    use std::time::Duration;

    #[test]
    fn entity_pool_preserves_backpressure_after_siblings_drain() {
        let error = GatewayError::EntityInference {
            failure: RuntimeEndpointFailure::Backpressure {
                retry_after: Some(Duration::from_secs(3)),
            },
            stage: LiveStage::EntityResolution,
            route: LiveRoute::Decision,
            counts: None,
        };
        let unrelated = DiagnosticDetail::inference(RuntimeEndpointFailure::InvalidResponse);
        for observed in [None, Some(unrelated)] {
            let diagnostic = processing_diagnostic(&error, observed);
            assert_eq!(diagnostic.code(), DiagnosticCode::InferenceBackpressure);
            assert_eq!(diagnostic.retry_delay(), Some(Duration::from_secs(3)));
        }
    }

    #[test]
    fn entity_pool_defers_local_capacity_without_pausing_provider() {
        let error = GatewayError::EntityInference {
            failure: RuntimeEndpointFailure::LocalCapacityTimeout,
            stage: LiveStage::EntityResolution,
            route: LiveRoute::Decision,
            counts: None,
        };
        let diagnostic = processing_diagnostic(&error, None);
        assert_eq!(
            diagnostic.code(),
            DiagnosticCode::LocalInferenceCapacityTimeout
        );
        assert!(diagnostic.is_processing_retry());
        assert!(!diagnostic.pauses_provider());
        assert!(!diagnostic.blocks_provider());
        assert!(!crate::diagnostics::retry_provider_call(
            RuntimeEndpointFailure::LocalCapacityTimeout
        ));
    }

    #[test]
    fn entity_pool_preserves_hard_provider_block() {
        let error = GatewayError::EntityInference {
            failure: RuntimeEndpointFailure::HttpStatus(403),
            stage: LiveStage::EntityResolution,
            route: LiveRoute::Decision,
            counts: None,
        };
        let unrelated = DiagnosticDetail::inference(RuntimeEndpointFailure::RequestFailed);
        let diagnostic = processing_diagnostic(&error, Some(unrelated));
        assert!(diagnostic.blocks_provider());
        assert!(!diagnostic.is_processing_retry());
    }
}
#[cfg(test)]
#[path = "entity_resolution_parallel_tests.rs"]
mod entity_resolution_parallel_tests;

fn apply_foreground_receipt(
    report: &mut ProcessingReport,
    receipt: &reliquary_owner_session::ImportForegroundNativeReceipt,
) {
    report.state = ProcessingState::ForegroundReady;
    for row in &mut report.stages {
        let count = match row.stage {
            ImportStage::EntityExtraction => Some(receipt.completed[0]),
            ImportStage::Vectors => Some(receipt.completed[1]),
            ImportStage::Dream => Some(receipt.completed[2]),
            ImportStage::Entity => Some(receipt.completed[3]),
            _ => None,
        };
        if let Some(n) = count {
            row.state = StageState::Complete;
            row.completed = n;
        } else if row.stage == ImportStage::HistoricalFreshness {
            row.state = StageState::Deferred;
        } else {
            row.state = StageState::NotConfigured;
        }
    }
}
