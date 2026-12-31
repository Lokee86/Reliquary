//! Managed Ego audit and publication, bound to an explicitly enrolled PHY.

use super::*;
use crate::{
    diagnostics::{
        self, DiagnosticCode, DiagnosticDetail, OperationReference, with_operation_reference,
    },
    ego_audit_handoff::{EgoAuditRegistration, shared_ego_run_closed},
    instance_owner::RelMount,
    instance_perception::{PerceptionAvailability, PerceptionLifecycle, phy_ego_status},
    live_status::{LiveRoute, LiveStage, LiveWork, LiveWorkflow, ObservedEndpoint},
    owner_workers::{OwnerWorkerDriver, OwnerWorkerPoll},
};
use reliquary_application::{
    ego_pending::{
        AcceptedEgoBatch, EgoBatchKey, EgoPendingError, EgoPendingWork, EgoRun, EgoRunKind,
        RelVerificationCategory, RelVerificationFailure,
    },
    ego_phy::PhySummaryError,
    ego_rel_workflow::RelEgoError,
    perception_workflow::{
        AUDIT_CONTRACT_VERSION as CONTRACT_VERSION, BatchLimits, EgoCandidate, OwnerCut,
    },
};
use reliquary_owner_session::{EgoCompletion, EgoSourceCut, PerceptionAuditProgress};
use reliquary_switchboard::{
    EmbeddingEndpoint, GeneralEndpoint, GeneralEndpointError, GeneralTool, RuntimeEndpointFailure,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::atomic::AtomicUsize,
    time::{Duration, Instant},
};

mod discovery;
mod publication;

type TokenCounter = dyn Fn(&str) -> u64 + Send + Sync;

pub struct EgoRoutes {
    pub general: Arc<dyn GeneralEndpoint>,
    pub embedding: Option<Arc<dyn EmbeddingEndpoint>>,
    pub identity: [u8; 32],
    pub embedding_profile: [u8; 32],
    pub count_tokens: Arc<TokenCounter>,
}

pub struct EgoWorkerHandle {
    coordinator: OwnerWorkerCoordinator,
    running: Arc<AtomicBool>,
    registration: Option<EgoAuditRegistration>,
}

impl EgoWorkerHandle {
    pub fn stop(&mut self) -> Result<(), GatewayError> {
        self.running.store(false, Ordering::Release);
        self.registration.take();
        self.coordinator.stop()
    }
}

impl Drop for EgoWorkerHandle {
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

pub(super) struct EgoWorker {
    instance: Arc<Instance>,
    phy: OwnerId,
    phy_mount: Weak<MountedPhyWriter>,
    source_mounts: BTreeMap<OwnerId, RelMount>,
    shared_perception: Option<PerceptionAvailability>,
    owners: Vec<OwnerId>,
    pending: Mutex<EgoPendingWork>,
    running: Arc<AtomicBool>,
    routes: EgoRoutes,
    ticket: AtomicUsize,
    retry: Mutex<BTreeMap<OwnerId, EgoRetry>>,
    started: Instant,
    status: BTreeMap<OwnerId, LiveWork>,
    reported_phy_hold: Mutex<Option<[u8; 32]>>,
    refresh_phy_below_cadence: bool,
    foreground_import: Option<(OwnerId, String)>,
    admission: Weak<EgoWorker>,
}

struct EgoRetry {
    failures: usize,
    at: Instant,
    parked: bool,
}

impl Gateway {
    /// Reset only the exhausted verification budget for the selected authorized
    /// REL's next sealed run. The caller must drain an existing worker first.
    pub fn retry_held_rel_ego_verification(
        &self,
        instance: &Arc<Instance>,
        phy: OwnerId,
        source: OwnerId,
        profile_dir: &Path,
        route: [u8; 32],
    ) -> Result<usize, GatewayError> {
        if !Arc::ptr_eq(&self.owners, &instance.owners) || !profile_dir.is_dir() {
            return Err(GatewayError::HostAdapter(
                "invalid Ego profile admission".into(),
            ));
        }
        instance.ego_phy_writer_mount(phy)?;
        instance.authorize_rel_access(source)?;
        let unavailable = |_| GatewayError::RetrievalUnavailable("Ego pending work unavailable");
        let mut pending =
            EgoPendingWork::open(&profile_dir.join("ego-pending.sqlite3")).map_err(unavailable)?;
        let Some(run) = pending.ready_run(phy.0, source.0).map_err(unavailable)? else {
            return Ok(0);
        };
        if run.route != route {
            return Ok(0);
        }
        pending
            .retry_held_rel_verification(run)
            .map_err(unavailable)
    }

    pub fn start_ego_worker(
        &self,
        instance: Arc<Instance>,
        phy: OwnerId,
        rels: Vec<OwnerId>,
        profile_dir: &Path,
        routes: EgoRoutes,
    ) -> Result<EgoWorkerHandle, GatewayError> {
        self.start_ego_worker_with_perception(instance, phy, rels, profile_dir, routes, None)
    }

    pub fn start_ego_worker_with_perception(
        &self,
        instance: Arc<Instance>,
        phy: OwnerId,
        rels: Vec<OwnerId>,
        profile_dir: &Path,
        routes: EgoRoutes,
        perception: Option<&PerceptionLifecycle>,
    ) -> Result<EgoWorkerHandle, GatewayError> {
        self.start_ego_worker_with_phy_refresh(
            instance,
            phy,
            rels,
            profile_dir,
            routes,
            perception,
            false,
        )
    }

    /// Explicitly drain REL/PHY refreshes below routine cadence.
    /// Ordinary managed workers retain the existing cadence.
    #[allow(clippy::too_many_arguments)]
    pub fn start_ego_worker_with_phy_refresh(
        &self,
        instance: Arc<Instance>,
        phy: OwnerId,
        rels: Vec<OwnerId>,
        profile_dir: &Path,
        routes: EgoRoutes,
        perception: Option<&PerceptionLifecycle>,
        refresh_phy_below_cadence: bool,
    ) -> Result<EgoWorkerHandle, GatewayError> {
        self.start_ego_worker_scoped(
            instance,
            phy,
            rels,
            profile_dir,
            routes,
            perception,
            refresh_phy_below_cadence,
            None,
            true,
        )
    }

    /// An exact native foreground-ready REL authorizes its selected REL/PHY
    /// Ego work only. The ordinary Ego admission path is unchanged.
    #[allow(clippy::too_many_arguments)]
    pub fn start_ego_worker_for_import_selection(
        &self,
        instance: Arc<Instance>,
        phy: OwnerId,
        rel: OwnerId,
        import_id: Option<&str>,
        include_rel: bool,
        include_phy: bool,
        profile_dir: &Path,
        routes: EgoRoutes,
        perception: Option<&PerceptionLifecycle>,
    ) -> Result<EgoWorkerHandle, GatewayError> {
        if !include_rel && !include_phy {
            return Err(OwnerSessionError::ManagementStale.into());
        }
        if let Some(id) = import_id
            && !instance.native_import_managed_ready(rel, id)?
        {
            return Err(OwnerSessionError::ManagementStale.into());
        }
        self.start_ego_worker_scoped(
            instance,
            phy,
            if include_rel { vec![rel] } else { vec![] },
            profile_dir,
            routes,
            perception,
            true,
            import_id.map(|id| (rel, id.to_owned())),
            include_phy,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn start_ego_worker_scoped(
        &self,
        instance: Arc<Instance>,
        phy: OwnerId,
        mut rels: Vec<OwnerId>,
        profile_dir: &Path,
        routes: EgoRoutes,
        perception: Option<&PerceptionLifecycle>,
        refresh_phy_below_cadence: bool,
        foreground_import: Option<(OwnerId, String)>,
        include_phy_ego: bool,
    ) -> Result<EgoWorkerHandle, GatewayError> {
        if !Arc::ptr_eq(&self.owners, &instance.owners) || !profile_dir.is_dir() {
            return Err(GatewayError::HostAdapter(
                "invalid Ego profile admission".into(),
            ));
        }
        let phy_mount = instance.ego_phy_writer_mount(phy)?;
        rels.sort_unstable();
        rels.dedup();
        let mut source_mounts = BTreeMap::new();
        for &rel in &rels {
            instance.authorize_rel_access(rel)?;
            source_mounts.insert(rel, RelMount::capture(&instance, rel)?);
        }
        let pending_path: PathBuf = profile_dir.join("ego-pending.sqlite3");
        let pending = EgoPendingWork::open(&pending_path)
            .map_err(|_| GatewayError::RetrievalUnavailable("Ego pending work unavailable"))?;
        let running = Arc::new(AtomicBool::new(true));
        let route = routes.identity;
        let driver = Arc::new_cyclic(|admission| {
            let owners: Vec<_> = include_phy_ego
                .then_some(phy)
                .into_iter()
                .chain(rels.iter().copied())
                .collect();
            let status = owners
                .iter()
                .copied()
                .map(|owner| {
                    (
                        owner,
                        watch_ego_work(&instance, admission, owner, owner, owner != phy),
                    )
                })
                .collect();
            EgoWorker {
                instance: instance.clone(),
                phy,
                phy_mount: Arc::downgrade(&phy_mount),
                source_mounts,
                shared_perception: perception.map(PerceptionLifecycle::availability),
                owners,
                pending: Mutex::new(pending),
                running: running.clone(),
                routes,
                ticket: AtomicUsize::new(0),
                retry: Mutex::new(BTreeMap::new()),
                started: Instant::now(),
                status,
                reported_phy_hold: Mutex::new(None),
                refresh_phy_below_cadence,
                foreground_import,
                admission: admission.clone(),
            }
        });
        let registration =
            self.ego_audit_registry
                .admit(&instance, phy, &rels, &pending_path, route)?;
        let coordinator = self.start_owner_workers(
            instance,
            phy,
            [driver as Arc<dyn OwnerWorkerDriver>],
            OwnerWorkerConfig::default(),
        )?;
        Ok(EgoWorkerHandle {
            coordinator,
            running,
            registration: Some(registration),
        })
    }
}

impl OwnerWorkerDriver for EgoWorker {
    fn kind(&self) -> OwnerWorkerKind {
        OwnerWorkerKind::Ego
    }

    fn poll(&self) -> Result<OwnerWorkerPoll, String> {
        if !self.running.load(Ordering::Acquire) {
            return Ok(OwnerWorkerPoll::Idle);
        }
        let index = self.ticket.fetch_add(1, Ordering::Relaxed) % self.owners.len();
        let owner = self.owners[index];
        let failures = {
            let retry = self
                .retry
                .lock()
                .map_err(|_| "Ego retry state unavailable")?;
            if retry
                .get(&owner)
                .is_some_and(|entry| entry.parked || entry.at > Instant::now())
            {
                return Ok(OwnerWorkerPoll::Idle);
            }
            retry.get(&owner).map_or(0, |entry| entry.failures)
        };
        let status = &self.status[&owner];
        let reference = OperationReference::new();
        with_operation_reference(reference, || {
            let started = Instant::now();
            status.begin(
                LiveStage::Check,
                reference,
                Some(failures.saturating_add(1)),
            );
            match self.poll_owner(owner) {
                Ok(changed) => {
                    if let Ok(mut retry) = self.retry.lock() {
                        retry.remove(&owner);
                    }
                    if changed {
                        status.unobserved();
                        Ok(OwnerWorkerPoll::Progress)
                    } else {
                        if status.stage() != Some(LiveStage::Audit) {
                            status.idle();
                        }
                        Ok(OwnerWorkerPoll::Idle)
                    }
                }
                Err(error) => {
                    if let Some(failure) = error.1 {
                        let attempts = failure.attempts as usize;
                        // Reopened work may be held without making a provider
                        // call, so do not rely on the in-memory stage marker.
                        status.begin(LiveStage::Verification, reference, Some(attempts));
                        if failure.held() {
                            if let Ok(mut retry) = self.retry.lock() {
                                retry.insert(
                                    owner,
                                    EgoRetry {
                                        failures: attempts,
                                        at: Instant::now(),
                                        parked: true,
                                    },
                                );
                            }
                            diagnostics::report_deferred(
                                "ego",
                                "verification",
                                &error.0,
                                started.elapsed(),
                                None,
                            );
                            status.held(error.0);
                            return Ok(OwnerWorkerPoll::Idle);
                        }
                    }
                    let failures = error.1.map_or(failures, |failure| {
                        failure.attempts.saturating_sub(1) as usize
                    });
                    const BACKOFF: [u64; 3] = [2, 10, 60];
                    let delay = Duration::from_secs(BACKOFF[failures.min(BACKOFF.len() - 1)]);
                    let at = Instant::now() + delay;
                    if let Ok(mut retry) = self.retry.lock() {
                        retry.insert(
                            owner,
                            EgoRetry {
                                failures: failures.saturating_add(1),
                                at,
                                parked: false,
                            },
                        );
                    }
                    let stage = status.stage().unwrap_or(LiveStage::Check);
                    let phase = match stage {
                        LiveStage::Discovery => "discovery",
                        LiveStage::Synthesis => "synthesis",
                        LiveStage::Verification => "verification",
                        LiveStage::Embedding => "embedding",
                        LiveStage::Publication => "publication",
                        _ => "poll",
                    };
                    diagnostics::report_deferred(
                        "ego",
                        phase,
                        &error.0,
                        started.elapsed(),
                        Some(delay),
                    );
                    let summary = error.0.summary();
                    status.retry(stage, error.0, at);
                    Err(summary.to_owned())
                }
            }
        })
    }
}

fn watch_ego_work(
    instance: &Instance,
    admission: &Weak<EgoWorker>,
    owner: OwnerId,
    source: OwnerId,
    rel: bool,
) -> LiveWork {
    let admission = admission.clone();
    instance.watch_work(owner, rel, LiveWorkflow::Ego, move || {
        admission
            .upgrade()
            .is_some_and(|worker| worker.still_authorized(source).is_ok())
    })
}

impl EgoWorker {
    fn observe_phy_cadence_hold(&self, run: EgoRun) {
        let status = &self.status[&self.phy];
        status.running(LiveStage::Audit);
        if let Ok(mut reported) = self.reported_phy_hold.lock() {
            let id = run.id();
            if *reported != Some(id) {
                let detail = DiagnosticDetail::new(DiagnosticCode::AuditCadence);
                diagnostics::report_deferred("ego", "audit", &detail, Duration::ZERO, None);
                status.held(detail);
                *reported = Some(id);
            }
        }
        status.unobserved();
    }

    fn general_endpoint(&self, owner: OwnerId, stage: LiveStage) -> EgoGeneral<'_> {
        EgoGeneral {
            endpoint: self
                .routes
                .general
                .for_owner(owner.as_bytes())
                .unwrap_or_else(|| self.routes.general.clone()),
            status: &self.status[&owner],
            stage,
        }
    }

    fn still_authorized(&self, owner: OwnerId) -> Result<(), GatewayError> {
        if !self.running.load(Ordering::Acquire)
            || !self.phy_mount.ptr_eq(&Arc::downgrade(
                &self.instance.ego_phy_writer_mount(self.phy)?,
            ))
        {
            return Err(OwnerSessionError::ManagementStale.into());
        }
        if owner != self.phy {
            self.instance.authorize_rel_access(owner)?;
            if self.source_mounts.get(&owner) != Some(&RelMount::capture(&self.instance, owner)?) {
                return Err(OwnerSessionError::ManagementStale.into());
            }
        }
        Ok(())
    }

    fn shared_perception_available(&self, owner: OwnerId) -> bool {
        // Explicit import continuations may run the independent REL walk when
        // the compatible shared audit has reached its durable idle cut.
        // Publication rechecks that exact condition under the REL read lock.
        let settled = self.refresh_phy_below_cadence
            && self
                .instance
                .with_reliquary(owner, rel_audit_settled)
                .unwrap_or(false);
        self.with_shared_perception_status(owner, |available| available && !settled)
    }

    fn with_shared_perception_status<T>(
        &self,
        owner: OwnerId,
        action: impl FnOnce(bool) -> T,
    ) -> T {
        match (&self.shared_perception, self.source_mounts.get(&owner)) {
            (Some(perception), Some(mount)) => {
                perception.with_audit_status(owner, mount, self.routes.identity, action)
            }
            _ => action(false),
        }
    }

    fn foreground_ready(&self) -> Result<(), GatewayError> {
        if let Some((owner, import_id)) = &self.foreground_import
            && !self
                .instance
                .native_import_managed_ready(*owner, import_id)?
        {
            return Err(OwnerSessionError::ManagementStale.into());
        }
        Ok(())
    }

    fn poll_owner(&self, owner: OwnerId) -> Result<bool, EgoPollError> {
        self.still_authorized(owner)?;
        self.foreground_ready()?;
        let mut pending = self
            .pending
            .lock()
            .map_err(|_| "Ego pending work unavailable")?;
        let phy = self.phy.0;
        let source = owner.0;
        if owner != self.phy {
            for run in pending.pending_runs(phy, source)? {
                if matches!(
                    run.kind,
                    EgoRunKind::RelSharedBootstrap | EgoRunKind::RelRecurring
                ) && self
                    .instance
                    .with_reliquary(owner, |rel| shared_ego_run_closed(rel, run))??
                {
                    pending.seal(run)?;
                    self.status[&owner].committed(LiveStage::Audit, None);
                }
            }
        }
        if owner == self.phy {
            return self.poll_phy(&mut pending);
        }
        let ready = pending.ready_run(phy, source)?;

        let current_summary = self.instance.with_ego_phy_writer(self.phy, |writer| {
            Ok(writer
                .ego_rel_summary(source)
                .and_then(|summary| summary.completion.clone()))
        })?;
        let history = self
            .instance
            .with_reliquary(owner, |rel| rel.perception_source_cut().history_generation)?;
        let coverage =
            current_summary.filter(|complete| complete.cut.history_generation == history);
        let ready_initial = ready.is_some_and(|run| run.kind == EgoRunKind::RelBootstrap);
        let open = pending.open_checkpoint_run(phy, source)?;
        let shared = self.shared_perception_available(owner);
        if let Some(run) =
            open.filter(|run| shared && run.kind == EgoRunKind::RelIndependentRecurring)
        {
            pending.discard_stale(run)?;
            return Ok(true);
        }
        if open.is_some_and(|run| run.kind == EgoRunKind::RelBootstrap)
            || (coverage.is_none() && !ready_initial)
        {
            return self.advance_rel_bootstrap(owner, &mut pending);
        }
        if let Some(run) = ready {
            return self.publish_rel(owner, run, &mut pending);
        }
        if !shared && let Some(coverage) = coverage {
            return self.advance_rel_recurring(owner, coverage.cut, &mut pending);
        }
        Ok(false)
    }

    fn poll_phy(&self, pending: &mut EgoPendingWork) -> Result<bool, EgoPollError> {
        let id = self.phy.0;
        let available = self.shared_perception.as_ref().is_some_and(|perception| {
            perception.shares_phy(self.phy, &self.phy_mount, self.routes.identity)
        });
        let open = pending.open_checkpoint_run(id, id)?;
        if let Some(run) = open.filter(|run| {
            matches!(
                run.kind,
                EgoRunKind::PhySharedBootstrap | EgoRunKind::PhySharedRefresh
            )
        }) {
            let (tracked, closed) = self.instance.with_ego_phy_writer(self.phy, |phy| {
                phy_ego_status(phy, self.routes.identity, Some(run), true)
            })?;
            if closed {
                pending.seal(run)?;
                self.status[&self.phy].committed(LiveStage::Audit, None);
                return Ok(true);
            }
            if tracked && run.route == self.routes.identity {
                // A restarting profile admits both workers before resuming an
                // existing shared run. Keep accepted batches during that bind.
                if available || self.started.elapsed() < Duration::from_secs(5) {
                    self.status[&self.phy].waiting_for_audit();
                    return Ok(false);
                }
            }
            pending.discard_stale(run)?;
            return Ok(true);
        }
        if let Some(run) = pending.ready_run(id, id)? {
            return self.publish_phy(run, pending);
        }
        if available
            && self.instance.with_ego_phy_writer(self.phy, |phy| {
                Ok(phy_ego_status(
                    phy,
                    self.routes.identity,
                    None,
                    !self.refresh_phy_below_cadence,
                )?
                .0)
            })?
        {
            if let Some(run) = open
                .filter(|run| matches!(run.kind, EgoRunKind::PhyBootstrap | EgoRunKind::PhyRefresh))
            {
                pending.discard_stale(run)?;
                return Ok(true);
            }
            self.status[&self.phy].waiting_for_audit();
            return Ok(false);
        }
        self.advance_phy(pending)
    }

    fn new_run(
        &self,
        owner: OwnerId,
        generation: [u8; 32],
        memory: u64,
        settled: u64,
        kind: EgoRunKind,
    ) -> EgoRun {
        EgoRun {
            phy: self.phy.0,
            source: OwnerCut {
                owner_id: owner.0,
                history_generation: generation,
                frontier: settled,
            },
            kind,
            memory_version: memory,
            route: self.routes.identity,
            contract: CONTRACT_VERSION,
        }
    }
}

struct EgoGeneral<'a> {
    endpoint: Arc<dyn GeneralEndpoint>,
    status: &'a LiveWork,
    stage: LiveStage,
}

impl EgoGeneral<'_> {
    fn observed(
        &self,
        schema: &str,
    ) -> ObservedEndpoint<&(dyn GeneralEndpoint + 'static), &LiveWork> {
        let stage = match schema {
            "ego_phy_verify" | "reliquary_ego_rel_verify" => LiveStage::Verification,
            _ => self.stage,
        };
        ObservedEndpoint {
            endpoint: self.endpoint.as_ref(),
            work: self.status,
            stage,
            route: LiveRoute::General,
        }
    }
}

impl GeneralEndpoint for EgoGeneral<'_> {
    fn contract_digest(&self, operation: &str) -> Option<[u8; 32]> {
        self.endpoint.contract_digest(operation)
    }
    fn rejection_digest(&self, operation: &str) -> Option<[u8; 32]> {
        self.endpoint.rejection_digest(operation)
    }

    fn operation_model(&self, operation: &str) -> &str {
        self.endpoint.operation_model(operation)
    }

    fn model(&self) -> &str {
        self.endpoint.model()
    }

    fn complete_json(
        &self,
        prompt: &str,
        payload: &str,
        name: &str,
        schema: &Value,
    ) -> Result<Value, GeneralEndpointError> {
        self.observed(name)
            .complete_json(prompt, payload, name, schema)
    }

    fn complete_json_with_tool(
        &self,
        prompt: &str,
        payload: &str,
        name: &str,
        schema: &Value,
        tool: GeneralTool<'_>,
        run: &mut dyn FnMut(Value) -> Result<Value, GeneralEndpointError>,
    ) -> Result<Value, GeneralEndpointError> {
        self.observed(name)
            .complete_json_with_tool(prompt, payload, name, schema, tool, run)
    }
}

struct EgoPollError(DiagnosticDetail, Option<RelVerificationFailure>);

impl EgoPollError {
    fn new(code: DiagnosticCode) -> Self {
        Self(DiagnosticDetail::new(code), None)
    }

    fn inference(failure: Option<RuntimeEndpointFailure>) -> Self {
        match failure {
            Some(failure) => Self(DiagnosticDetail::inference(failure), None),
            None => Self::new(DiagnosticCode::InferenceInvalidResponse),
        }
    }
}

impl From<&'static str> for EgoPollError {
    fn from(_: &'static str) -> Self {
        Self::new(DiagnosticCode::HostUnavailable)
    }
}

impl From<GatewayError> for EgoPollError {
    fn from(error: GatewayError) -> Self {
        match error {
            GatewayError::UnauthorizedRel { .. } | GatewayError::UnauthorizedPhy { .. } => {
                Self::new(DiagnosticCode::AuthorizationDenied)
            }
            GatewayError::OwnerSession(error) => error.into(),
            _ => Self(crate::live_status::work_failure(&error), None),
        }
    }
}

impl From<OwnerSessionError> for EgoPollError {
    fn from(error: OwnerSessionError) -> Self {
        Self::new(match error {
            OwnerSessionError::ManagementStale => DiagnosticCode::StaleCut,
            _ => DiagnosticCode::HostUnavailable,
        })
    }
}

impl From<EgoPendingError> for EgoPollError {
    fn from(error: EgoPendingError) -> Self {
        Self::new(match error {
            EgoPendingError::InvalidBinding => DiagnosticCode::StaleCut,
            _ => DiagnosticCode::HostUnavailable,
        })
    }
}

impl From<RelEgoError> for EgoPollError {
    fn from(error: RelEgoError) -> Self {
        match error {
            RelEgoError::Binding => Self::new(DiagnosticCode::StaleCut),
            RelEgoError::Budget => Self::new(DiagnosticCode::InvalidInput),
            RelEgoError::Owner(error) => error.into(),
            RelEgoError::Pending(error) => error.into(),
            RelEgoError::Embedding(error) => Self::inference(Some((&error).into())),
            RelEgoError::General(error) => Self::inference(Some((&error).into())),
            RelEgoError::Contract(_) => Self::new(DiagnosticCode::InferenceInvalidResponse),
            RelEgoError::Verification(failure) => {
                let code = match failure.category {
                    RelVerificationCategory::ProviderSchema => {
                        DiagnosticCode::EgoVerificationProviderSchema
                    }
                    RelVerificationCategory::ReplySchema => {
                        DiagnosticCode::EgoVerificationReplySchema
                    }
                    RelVerificationCategory::CheckCount => {
                        DiagnosticCode::EgoVerificationCheckCount
                    }
                    RelVerificationCategory::CheckBinding => {
                        DiagnosticCode::EgoVerificationCheckBinding
                    }
                    RelVerificationCategory::CheckValue => {
                        DiagnosticCode::EgoVerificationCheckValue
                    }
                    RelVerificationCategory::Replacement => {
                        DiagnosticCode::EgoVerificationReplacement
                    }
                };
                Self(
                    DiagnosticDetail::new(code).verification_attempts(failure.attempts),
                    Some(failure),
                )
            }
        }
    }
}

impl From<PhySummaryError> for EgoPollError {
    fn from(error: PhySummaryError) -> Self {
        match error {
            PhySummaryError::Owner(error) => error.into(),
            PhySummaryError::Endpoint(error) => Self::inference(Some((&error).into())),
            PhySummaryError::Policy(_) => Self::new(DiagnosticCode::InferenceInvalidResponse),
            PhySummaryError::Pending => Self::new(DiagnosticCode::HostUnavailable),
            PhySummaryError::InvalidCapture => Self::new(DiagnosticCode::StaleCut),
            PhySummaryError::InputLimit => Self::new(DiagnosticCode::InvalidInput),
        }
    }
}

fn limits() -> BatchLimits {
    BatchLimits::default()
}

fn collect_batches(
    pending: &EgoPendingWork,
    run: EgoRun,
) -> Result<Vec<AcceptedEgoBatch>, EgoPollError> {
    let mut after = 0;
    let mut batches = Vec::new();
    while let Some(batch) = pending.next_batch(run, after)? {
        after = batch.sequence;
        batches.push(batch);
    }
    Ok(batches)
}

fn completion(run: EgoRun, accepted: &[AcceptedEgoBatch]) -> EgoCompletion {
    EgoCompletion {
        id: run.id(),
        cut: EgoSourceCut {
            owner_id: run.source.owner_id,
            history_generation: run.source.history_generation,
            memory_version: run.memory_version,
            audit_frontier: run.source.frontier,
        },
        batch_ids: accepted.iter().map(|batch| batch.id).collect(),
    }
}

/// A compatible but idle Perception worker has no active shared batch to
/// compete with an explicit import drain. Undecodable/absent state is not idle.
fn rel_audit_settled(rel: &RelSession) -> bool {
    rel.observation_progress()
        .and_then(|row| PerceptionAuditProgress::decode(&row.bytes).ok())
        .is_some_and(|progress| progress.bootstrap_complete() && !progress.has_active_work())
}
