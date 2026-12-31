//! Managed Perception work on the same owner lease and mount fences as live work.
mod phy;
pub(crate) use phy::phy_ego_status;
mod poll;
#[cfg(test)]
mod tests;

use super::*;
use crate::diagnostics::{
    self, DiagnosticCode, DiagnosticDetail, OperationReference, with_operation_reference,
};
use crate::instance_owner::RelMount;
use crate::live_status::LiveWork;
use reliquary_owner_session::model::CompatibilityProfileId;
use reliquary_owner_session::observation::ObservationId;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Condvar, Mutex, Weak,
        atomic::{AtomicBool, Ordering},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

pub use phy::PhyPerceptionWorker;
pub use reliquary_application::perception_workflow::PerceptionRoutes;

/// Durable audit state, not a claim about sub-cadence future work.
#[derive(Clone, Copy, Debug, serde::Serialize)]
pub struct PerceptionProgressStatus {
    pub bootstrap_complete: bool,
    pub active_work: bool,
    /// Durable publication clocks, including recurring audit settlements.
    pub observation_version: u64,
    pub settlement_version: u64,
    /// Opaque durable progress identity for local change detection; omitted
    /// from public JSON because it is not a useful work-unit count.
    #[serde(skip)]
    pub checkpoint_fingerprint: Option<[u8; 32]>,
}

impl Default for PerceptionProgressStatus {
    fn default() -> Self {
        Self {
            bootstrap_complete: false,
            active_work: true,
            observation_version: 0,
            settlement_version: 0,
            checkpoint_fingerprint: None,
        }
    }
}

#[derive(Clone, Debug, serde::Serialize)]
pub struct ManagedAuditStatus {
    pub rel_perception: PerceptionProgressStatus,
    pub phy_perception: PerceptionProgressStatus,
    pub rel_ego_revision: Option<u64>,
    pub phy_ego_revision: Option<u64>,
    pub rel_ego_current: bool,
    pub phy_ego_current: bool,
    /// The accepted Ego summary covers the shared audit frontier, and any
    /// newer distinct-memory changes were fully counted below cadence.
    pub phy_ego_shared_idle: bool,
}

/// Content-free historical audit proof bound to one native owner history.
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AuditPublicationRef {
    owner_id: [u8; 16],
    history_generation: [u8; 32],
    publication_version: u64,
    digest: [u8; 32],
}
impl AuditPublicationRef {
    fn capture(
        cut: &reliquary_owner_session::PerceptionSourceCut,
        publication: Option<(u64, [u8; 32])>,
    ) -> Option<Self> {
        let (publication_version, digest) = publication?;
        Some(Self {
            owner_id: cut.owner_id,
            history_generation: cut.history_generation,
            publication_version,
            digest,
        })
    }
    fn matches(
        &self,
        cut: &reliquary_owner_session::PerceptionSourceCut,
        digest: Option<[u8; 32]>,
    ) -> bool {
        self.owner_id == cut.owner_id
            && self.history_generation == cut.history_generation
            && Some(self.digest) == digest
    }
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedAuditReceipt {
    rel: Option<AuditPublicationRef>,
    phy: Option<AuditPublicationRef>,
}
impl ManagedAuditReceipt {
    pub fn selection(&self) -> [bool; 2] {
        [self.rel.is_some(), self.phy.is_some()]
    }
    pub fn merge(self, newer: Self) -> Self {
        Self {
            rel: self.rel.or(newer.rel),
            phy: self.phy.or(newer.phy),
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
struct EgoPublicationRef {
    id: [u8; 32],
    cut: reliquary_owner_session::EgoSourceCut,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ManagedEgoReceipt {
    rel: Option<EgoPublicationRef>,
    phy: Option<EgoPublicationRef>,
}
impl ManagedEgoReceipt {
    pub fn selection(&self) -> [bool; 2] {
        [self.rel.is_some(), self.phy.is_some()]
    }
    pub fn merge(self, newer: Self) -> Self {
        Self {
            rel: self.rel.or(newer.rel),
            phy: self.phy.or(newer.phy),
        }
    }
}
impl EgoPublicationRef {
    fn current(
        completion: Option<&reliquary_owner_session::EgoCompletion>,
        cut: &reliquary_owner_session::PerceptionSourceCut,
    ) -> Option<Self> {
        let completion = completion?;
        (completion.cut.owner_id == cut.owner_id
            && completion.cut.history_generation == cut.history_generation
            && completion.cut.memory_version == cut.memory
            && completion.cut.audit_frontier == cut.settlements)
            .then_some(Self {
                id: completion.id,
                cut: completion.cut,
            })
    }
    fn historical_matches(
        &self,
        completion: Option<&reliquary_owner_session::EgoCompletion>,
        current: &reliquary_owner_session::PerceptionSourceCut,
    ) -> bool {
        self.cut.owner_id == current.owner_id
            && self.cut.history_generation == current.history_generation
            && completion.is_some_and(|value| value.id == self.id && value.cut == self.cut)
    }
}

impl Instance {
    /// Capture both completed owner checkpoints, preserving the original API.
    pub fn capture_managed_audit_receipt(
        &self,
        rel: OwnerId,
        phy: OwnerId,
    ) -> Result<Option<ManagedAuditReceipt>, GatewayError> {
        self.capture_selected_managed_audit_receipt(rel, phy, [true, true])
    }
    /// Capture only selected successful owner checkpoints. Omitted owners
    /// do not become implicitly current or complete.
    pub fn capture_selected_managed_audit_receipt(
        &self,
        rel: OwnerId,
        phy: OwnerId,
        selected: [bool; 2],
    ) -> Result<Option<ManagedAuditReceipt>, GatewayError> {
        use reliquary_owner_session::PerceptionAuditProgress;
        let rel_proof = if selected[0] {
            self.with_reliquary(rel, |session| {
                let progress = session
                    .observation_progress()
                    .map(|row| PerceptionAuditProgress::decode(&row.bytes))
                    .transpose()?;
                Ok::<_, OwnerSessionError>(
                    progress
                        .filter(|p| p.bootstrap_complete() && !p.has_active_work())
                        .and_then(|_| {
                            AuditPublicationRef::capture(
                                &session.perception_source_cut(),
                                session.latest_audit_publication(),
                            )
                        }),
                )
            })??
        } else {
            None
        };
        if selected[0] && rel_proof.is_none() {
            return Ok(None);
        }
        let phy_proof = if selected[1] {
            self.with_ego_phy(phy, |read| {
                macro_rules! capture {
                    ($session:expr) => {{
                        let session = $session;
                        let (progress, _) = phy::progress_status(
                            session.observation_progress(),
                            session.phy_observation_cut(),
                            None,
                        )?;
                        Ok::<_, OwnerSessionError>(
                            (progress.bootstrap_complete && !progress.active_work)
                                .then(|| {
                                    AuditPublicationRef::capture(
                                        &session.perception_source_cut(),
                                        session.latest_audit_publication(),
                                    )
                                })
                                .flatten(),
                        )
                    }};
                }
                match read {
                    PhyRead::Session(s) => capture!(s),
                    PhyRead::Writer(s) => capture!(s),
                }
            })??
        } else {
            None
        };
        if selected[1] && phy_proof.is_none() {
            return Ok(None);
        }
        Ok(Some(ManagedAuditReceipt {
            rel: rel_proof,
            phy: phy_proof,
        }))
    }
    pub fn verify_managed_audit_receipt(
        &self,
        rel: OwnerId,
        phy: OwnerId,
        receipt: &ManagedAuditReceipt,
    ) -> Result<bool, GatewayError> {
        if receipt.selection() == [false; 2] {
            return Ok(false);
        }
        if let Some(proof) = &receipt.rel
            && !self.with_reliquary(rel, |session| {
                proof.matches(
                    &session.perception_source_cut(),
                    session.historical_audit_publication(proof.publication_version),
                )
            })?
        {
            return Ok(false);
        }
        if let Some(proof) = &receipt.phy {
            return self
                .with_ego_phy(phy, |read| {
                    macro_rules! verify {
                        ($session:expr) => {{
                            let session = $session;
                            Ok::<_, OwnerSessionError>(proof.matches(
                                &session.perception_source_cut(),
                                session.historical_audit_publication(proof.publication_version),
                            ))
                        }};
                    }
                    match read {
                        PhyRead::Session(s) => verify!(s),
                        PhyRead::Writer(s) => verify!(s),
                    }
                })?
                .map_err(Into::into);
        }
        Ok(true)
    }
    /// Capture selected exact-current accepted Ego completion references, not
    /// opaque revision counters that could be reused after a restored branch.
    pub fn capture_selected_managed_ego_receipt(
        &self,
        rel: OwnerId,
        phy: OwnerId,
        selected: [bool; 2],
    ) -> Result<Option<ManagedEgoReceipt>, GatewayError> {
        let rel_cut = self.with_reliquary(rel, RelSession::perception_source_cut)?;
        self.with_ego_phy(phy, |read| {
            macro_rules! capture {
                ($session:expr) => {{
                    let session = $session;
                    let rel_proof = selected[0]
                        .then(|| {
                            EgoPublicationRef::current(
                                session
                                    .ego_rel_summary(rel.0)
                                    .and_then(|s| s.completion.as_ref()),
                                &rel_cut,
                            )
                        })
                        .flatten();
                    let phy_proof = selected[1]
                        .then(|| {
                            EgoPublicationRef::current(
                                session.ego_phy_summary().map(|s| &s.completion),
                                &session.perception_source_cut(),
                            )
                        })
                        .flatten();
                    Ok::<_, OwnerSessionError>(
                        ((!selected[0] || rel_proof.is_some())
                            && (!selected[1] || phy_proof.is_some()))
                        .then_some(ManagedEgoReceipt {
                            rel: rel_proof,
                            phy: phy_proof,
                        }),
                    )
                }};
            }
            match read {
                PhyRead::Session(s) => capture!(s),
                PhyRead::Writer(s) => capture!(s),
            }
        })?
        .map_err(Into::into)
    }
    pub fn verify_managed_ego_receipt(
        &self,
        rel: OwnerId,
        phy: OwnerId,
        receipt: &ManagedEgoReceipt,
    ) -> Result<bool, GatewayError> {
        let rel_cut = self.with_reliquary(rel, RelSession::perception_source_cut)?;
        self.with_ego_phy(phy, |read| {
            macro_rules! verify {
                ($session:expr) => {{
                    let session = $session;
                    Ok::<_, OwnerSessionError>(
                        receipt.rel.as_ref().is_none_or(|proof| {
                            proof.historical_matches(session.ego_completion(proof.id), &rel_cut)
                        }) && receipt.phy.as_ref().is_none_or(|proof| {
                            proof.historical_matches(
                                session.ego_completion(proof.id),
                                &session.perception_source_cut(),
                            )
                        }),
                    )
                }};
            }
            match read {
                PhyRead::Session(s) => verify!(s),
                PhyRead::Writer(s) => verify!(s),
            }
        })?
        .map_err(Into::into)
    }

    /// Read durable cursors and accepted completion metadata, never summary bodies.
    pub fn managed_audit_status(
        &self,
        rel: OwnerId,
        phy: OwnerId,
    ) -> Result<ManagedAuditStatus, GatewayError> {
        use reliquary_owner_session::PerceptionAuditProgress;
        let (rel_perception, rel_cut) = self.with_reliquary(rel, |session| {
            let row = session.observation_progress();
            let progress = row
                .map(|row| PerceptionAuditProgress::decode(&row.bytes))
                .transpose()?;
            let cut = session.perception_source_cut();
            let status = PerceptionProgressStatus {
                bootstrap_complete: progress.as_ref().is_some_and(|p| p.bootstrap_complete()),
                active_work: progress.as_ref().is_none_or(|p| p.has_active_work()),
                observation_version: cut.observation,
                settlement_version: cut.settlements,
                checkpoint_fingerprint: row.map(|row| row.fingerprint),
            };
            Ok::<_, OwnerSessionError>((status, cut))
        })??;
        let ego_current =
            |completion: &reliquary_owner_session::EgoCompletion,
             cut: &reliquary_owner_session::PerceptionSourceCut| {
                completion.cut.owner_id == cut.owner_id
                    && completion.cut.history_generation == cut.history_generation
                    && completion.cut.memory_version == cut.memory
                    && completion.cut.audit_frontier == cut.settlements
            };
        self.with_ego_phy(phy, |read| {
            macro_rules! status {
                ($session:expr) => {{
                    let session = $session;
                    let rel_summary = session.ego_rel_summary(rel.0);
                    let phy_summary = session.ego_phy_summary();
                    let (phy_perception, phy_ego_shared_idle) = phy::progress_status(
                        session.observation_progress(),
                        session.phy_observation_cut(),
                        phy_summary.map(|summary| &summary.completion),
                    )?;
                    let phy_cut = session.perception_source_cut();
                    Ok::<_, OwnerSessionError>(ManagedAuditStatus {
                        rel_perception,
                        phy_perception,
                        rel_ego_revision: rel_summary
                            .filter(|summary| {
                                summary.completion.as_ref().is_some_and(|completion| {
                                    completion.cut.owner_id == rel_cut.owner_id
                                        && completion.cut.history_generation
                                            == rel_cut.history_generation
                                })
                            })
                            .map(|summary| summary.revision),
                        phy_ego_revision: phy_summary
                            .filter(|summary| {
                                summary.completion.cut.owner_id == phy_cut.owner_id
                                    && summary.completion.cut.history_generation
                                        == phy_cut.history_generation
                            })
                            .map(|summary| summary.revision),
                        rel_ego_current: rel_summary
                            .and_then(|summary| summary.completion.as_ref())
                            .is_some_and(|completion| ego_current(completion, &rel_cut)),
                        phy_ego_current: phy_summary
                            .is_some_and(|summary| ego_current(&summary.completion, &phy_cut)),
                        phy_ego_shared_idle,
                    })
                }};
            }
            match read {
                PhyRead::Session(session) => status!(session),
                PhyRead::Writer(session) => status!(session),
            }
        })?
        .map_err(Into::into)
    }
}

const POLL_INTERVAL: Duration = Duration::from_millis(250);
const RETRY_INTERVALS: [Duration; 3] = [
    Duration::from_secs(2),
    Duration::from_secs(10),
    Duration::from_secs(60),
];

struct Admission {
    instance: Weak<Instance>,
    managed: Vec<OwnerId>,
}

type OwnerGuard = Arc<dyn Fn(OwnerId) -> bool + Send + Sync>;

struct Control {
    topology: Weak<RwLock<HashMap<OwnerId, MountedOwner>>>,
    leases: Arc<Mutex<BTreeSet<(OwnerId, u8)>>>,
    ego_audit_registry: Arc<crate::ego_audit_handoff::EgoAuditRegistry>,
    routes: RwLock<Option<Arc<PerceptionRoutes>>>,
    foreground_import: RwLock<Option<(OwnerId, String)>>,
    import_rel_enabled: AtomicBool,
    owner_guard: RwLock<Option<OwnerGuard>>,
    admissions: Mutex<Vec<Admission>>,
    active_phy: Mutex<Weak<phy::Admission>>,
    wake: Condvar,
    stopping: AtomicBool,
}

pub struct PerceptionLifecycle {
    control: Arc<Control>,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl Gateway {
    pub fn perception_lifecycle(&self) -> PerceptionLifecycle {
        PerceptionLifecycle {
            control: Arc::new(Control {
                topology: Arc::downgrade(&self.owners),
                leases: self.owner_worker_leases.clone(),
                ego_audit_registry: self.ego_audit_registry.clone(),
                routes: RwLock::new(None),
                foreground_import: RwLock::new(None),
                import_rel_enabled: AtomicBool::new(true),
                owner_guard: RwLock::new(None),
                admissions: Mutex::new(Vec::new()),
                active_phy: Mutex::new(Weak::new()),
                wake: Condvar::new(),
                stopping: AtomicBool::new(false),
            }),
            worker: Mutex::new(None),
        }
    }
}

/// A weak view of the shared audit's ability to produce work for one owner.
pub(crate) struct PerceptionAvailability(Weak<Control>);

impl PerceptionAvailability {
    pub(crate) fn with_audit_status<T>(
        &self,
        owner: OwnerId,
        mount: &RelMount,
        route: [u8; 32],
        action: impl FnOnce(bool) -> T,
    ) -> T {
        let Some(control) = self.0.upgrade() else {
            return action(false);
        };
        if control.stopping.load(Ordering::Acquire) || !matches!(mount, RelMount::Write(_)) {
            return action(false);
        }
        let Ok(routes) = control.routes.read() else {
            return action(false);
        };
        let Ok(admissions) = control.admissions.lock() else {
            return action(false);
        };
        let available = routes
            .as_ref()
            .is_some_and(|current| current.identity == route)
            && control.allows_owner(owner)
            && admissions.iter().any(|admission| {
                admission.managed.contains(&owner)
                    && admission.instance.upgrade().is_some_and(|instance| {
                        instance.authorize_rel_access(owner).is_ok()
                            && RelMount::capture(&instance, owner)
                                .is_ok_and(|current| current == *mount)
                    })
            });
        action(available)
    }
}

impl PerceptionLifecycle {
    /// Opt-in host evidence, retained independently of route replacement.
    pub fn set_owner_guard(&self, guard: OwnerGuard) -> Result<(), GatewayError> {
        // Fence live publication while replacing the policy.
        let _routes = self
            .control
            .routes
            .write()
            .map_err(|_| GatewayError::RegistryPoisoned)?;
        *self
            .control
            .owner_guard
            .write()
            .map_err(|_| GatewayError::RegistryPoisoned)? = Some(guard);
        self.control.wake.notify_one();
        Ok(())
    }

    pub(crate) fn availability(&self) -> PerceptionAvailability {
        PerceptionAvailability(Arc::downgrade(&self.control))
    }

    /// Install or clear a dedicated import-only REL publication scope while
    /// routes are disabled. Never expose the scope to other owner workers.
    pub fn set_foreground_import(
        &self,
        scope: Option<(OwnerId, String)>,
        rel_enabled: bool,
    ) -> Result<(), GatewayError> {
        let routes = self
            .control
            .routes
            .read()
            .map_err(|_| GatewayError::RegistryPoisoned)?;
        if routes.is_some() {
            return Err(OwnerSessionError::ManagementConflict.into());
        }
        *self
            .control
            .foreground_import
            .write()
            .map_err(|_| GatewayError::RegistryPoisoned)? = scope;
        self.control
            .import_rel_enabled
            .store(rel_enabled, Ordering::Release);
        Ok(())
    }

    pub fn set_routes(&self, routes: Option<PerceptionRoutes>) -> Result<(), GatewayError> {
        let mut current = self
            .control
            .routes
            .write()
            .map_err(|_| GatewayError::RegistryPoisoned)?;
        *current = routes.map(Arc::new);
        self.control.wake.notify_one();
        Ok(())
    }

    pub fn admit(
        &self,
        instance: &Arc<Instance>,
        mut managed: Vec<OwnerId>,
    ) -> Result<(), GatewayError> {
        if managed.is_empty() {
            return Ok(());
        }
        if !self
            .control
            .topology
            .ptr_eq(&Arc::downgrade(&instance.owners))
        {
            return Err(GatewayError::HostAdapter(
                "Perception Instance belongs to another Gateway".into(),
            ));
        }
        managed.sort_unstable();
        managed.dedup();
        for &owner in &managed {
            instance.authorize_rel_access(owner)?;
        }
        let mut worker = self
            .worker
            .lock()
            .map_err(|_| GatewayError::RegistryPoisoned)?;
        let mut admissions = self
            .control
            .admissions
            .lock()
            .map_err(|_| GatewayError::RegistryPoisoned)?;
        if worker
            .as_ref()
            .is_none_or(std::thread::JoinHandle::is_finished)
        {
            if let Some(dead) = worker.take() {
                let _ = dead.join();
            }
            let control = self.control.clone();
            let dispatch = tracing::dispatcher::get_default(Clone::clone);
            *worker = Some(
                thread::Builder::new()
                    .name("reliquary-perception".into())
                    .spawn(move || tracing::dispatcher::with_default(&dispatch, || run(&control)))
                    .map_err(|error| GatewayError::HostAdapter(error.to_string()))?,
            );
        }
        let instance = Arc::downgrade(instance);
        if let Some(admission) = admissions.iter_mut().find(|a| a.instance.ptr_eq(&instance)) {
            admission.managed = managed;
        } else {
            admissions.push(Admission { instance, managed });
        }
        self.control.wake.notify_one();
        Ok(())
    }
}

impl Drop for PerceptionLifecycle {
    fn drop(&mut self) {
        {
            let _guard = self.control.admissions.lock();
            self.control.stopping.store(true, Ordering::Release);
            self.control.wake.notify_all();
        }
        if let Ok(worker) = self.worker.get_mut()
            && let Some(worker) = worker.take()
        {
            let _ = worker.join();
        }
    }
}

struct ReviewRetry {
    at: Instant,
    stage: LiveStage,
    detail: DiagnosticDetail,
}

#[derive(Default)]
struct WorkerState {
    recurring_audit_first: bool,
    review_after: Option<ObservationId>,
    review_cut: Option<(u64, u64, u64, u64, u64)>,
    review_exhausted: bool,
    review_deferred: BTreeMap<ObservationId, ReviewRetry>,
    malformed_reviews: BTreeMap<ObservationId, (u64, u64, u64, u64, u64)>,
    malformed_contribution: Option<[u8; 32]>,
    malformed_creation: Option<([u8; 32], u32)>,
    ego_retry: Option<(([u8; 32], u32), Instant)>,
    audit_retry_status: Option<LiveWork>,
    contribution_vectors: reliquary_application::perception_workflow::ContributionEmbeddingCache,
    probed_profiles: BTreeSet<CompatibilityProfileId>,
    memory_profile: Option<CompatibilityProfileId>,
    claim_vectors: poll::claim_vectors::ClaimVectorIndex,
    failures: usize,
    retry_at: Option<Instant>,
    route: Option<Weak<PerceptionRoutes>>,
    mount: Option<RelMount>,
    instance: Weak<Instance>,
    status: Arc<LiveWork>,
    audit: Arc<LiveWork>,
}

fn run(control: &Arc<Control>) {
    let mut states = BTreeMap::<OwnerId, WorkerState>::new();
    while !control.stopping.load(Ordering::Acquire) {
        let routes = control.routes.read().ok().and_then(|routes| routes.clone());
        let mut progress = false;
        if let Some(routes) = routes {
            let admitted = collect_admissions(control);
            states.retain(|id, _| admitted.contains_key(id));
            for (id, candidates) in admitted {
                if control.stopping.load(Ordering::Acquire) {
                    break;
                }
                let Some(instance) = candidates.into_iter().find_map(|candidate| {
                    let instance = candidate.upgrade()?;
                    instance.authorize_rel_access(id).ok()?;
                    Some(instance)
                }) else {
                    continue;
                };
                let Ok(mount @ RelMount::Write(_)) = RelMount::capture(&instance, id) else {
                    continue;
                };
                if !control.allows_owner(id) || !routes.general.enabled_for(id.as_bytes()) {
                    states.remove(&id);
                    continue;
                }
                let state = states.entry(id).or_default();
                if Some(&mount) != state.mount.as_ref()
                    || !state
                        .route
                        .as_ref()
                        .is_some_and(|current| current.ptr_eq(&Arc::downgrade(&routes)))
                {
                    *state = WorkerState {
                        route: Some(Arc::downgrade(&routes)),
                        mount: Some(mount.clone()),
                        ..WorkerState::default()
                    };
                }
                if !state.instance.ptr_eq(&Arc::downgrade(&instance)) {
                    state.instance = Arc::downgrade(&instance);
                    state.status = Arc::new(watch_rel_perception(
                        control,
                        &instance,
                        id,
                        &mount,
                        &routes,
                        LiveWorkflow::Perception,
                    ));
                    state.audit = Arc::new(watch_rel_perception(
                        control,
                        &instance,
                        id,
                        &mount,
                        &routes,
                        LiveWorkflow::Audit,
                    ));
                    state.audit_retry_status = None;
                }
                if state.retry_at.is_some_and(|retry| Instant::now() < retry) {
                    continue;
                }
                let key = (id, OwnerWorkerKind::Perception.lease_id());
                let Some(_lease) = WorkLease::try_acquire(&control.leases, key) else {
                    continue;
                };
                let foreground = match control.foreground_import.read() {
                    Ok(scope) => scope.clone(),
                    Err(_) => continue,
                };
                if foreground.as_ref().is_some_and(|(owner, _)| *owner != id) {
                    continue;
                }
                let status = state.status.clone();
                let audit = state.audit.clone();
                let owner = OwnerWork {
                    foreground_import: foreground.map(|(_, id)| id),
                    instance: &instance,
                    control,
                    id,
                    mount,
                    bound: &routes,
                    routes: &scoped_routes(&routes, id),
                    status: &status,
                    audit: &audit,
                    audit_active: std::cell::Cell::new(false),
                };
                let reference = OperationReference::new();
                with_operation_reference(reference, || {
                    let started = Instant::now();
                    status.begin(
                        LiveStage::Check,
                        reference,
                        Some(state.failures.saturating_add(1)),
                    );
                    match poll::tick(&owner, state) {
                        Ok(changed) => {
                            state.failures = 0;
                            state.retry_at = None;
                            progress |= changed;
                            if !changed {
                                // An exhausted scan may still contain reviews whose
                                // retry deadline has not arrived. Preserve the safe
                                // failure diagnostic until those reviews settle or
                                // their pending standing is no longer current.
                                if let Some(retry) =
                                    state.review_deferred.values().min_by_key(|retry| retry.at)
                                {
                                    status.begin(
                                        retry.stage,
                                        retry.detail.operation_reference(),
                                        None,
                                    );
                                    status.retry(retry.stage, retry.detail, retry.at);
                                } else {
                                    status.idle();
                                }
                            }
                        }
                        Err(error) => {
                            let delay =
                                RETRY_INTERVALS[state.failures.min(RETRY_INTERVALS.len() - 1)];
                            state.failures = state.failures.saturating_add(1);
                            let retry_at = Instant::now() + delay;
                            state.retry_at = Some(retry_at);
                            let (phase, detail) =
                                report_retry("perception", "poll", &error, started, delay);
                            if owner.audit_active.get() {
                                audit.retry(LiveStage::Audit, detail.clone(), retry_at);
                            }
                            status.retry(perception_stage(phase), detail, retry_at);
                        }
                    }
                });
            }
        }
        if !progress
            && let Ok(admissions) = control.admissions.lock()
            && !control.stopping.load(Ordering::Acquire)
        {
            let _guard = control.wake.wait_timeout(admissions, POLL_INTERVAL);
        }
    }
}

fn watch_rel_perception(
    control: &Arc<Control>,
    instance: &Arc<Instance>,
    owner: OwnerId,
    mount: &RelMount,
    routes: &Arc<PerceptionRoutes>,
    workflow: LiveWorkflow,
) -> LiveWork {
    let origin = Arc::downgrade(instance);
    let control = Arc::downgrade(control);
    let routes = Arc::downgrade(routes);
    let mount = mount.clone();
    instance.watch_work(owner, true, workflow, move || {
        let (Some(control), Some(instance)) = (control.upgrade(), origin.upgrade()) else {
            return false;
        };
        !control.stopping.load(Ordering::Acquire)
            && control.routes.read().is_ok_and(|live| {
                live.as_ref()
                    .is_some_and(|live| routes.ptr_eq(&Arc::downgrade(live)))
            })
            && control.admissions.lock().is_ok_and(|admissions| {
                admissions
                    .iter()
                    .any(|a| a.instance.ptr_eq(&origin) && a.managed.contains(&owner))
            })
            && RelMount::capture(&instance, owner).is_ok_and(|current| current == mount)
            && control.allows_owner(owner)
    })
}

fn perception_stage(phase: &str) -> LiveStage {
    match phase {
        "discovery" => LiveStage::Discovery,
        "contribution" => LiveStage::Contribution,
        "verification" | "review" => LiveStage::Verification,
        "synthesis" => LiveStage::Synthesis,
        _ => LiveStage::Check,
    }
}

fn report_retry(
    operation: &'static str,
    phase: &'static str,
    error: &GatewayError,
    started: Instant,
    delay: Duration,
) -> (&'static str, DiagnosticDetail) {
    let (phase, detail) = perception_detail(phase, error);
    diagnostics::report_deferred(operation, phase, &detail, started.elapsed(), Some(delay));
    (phase, detail)
}

fn perception_detail(
    phase: &'static str,
    error: &GatewayError,
) -> (&'static str, DiagnosticDetail) {
    let code = match error {
        GatewayError::PerceptionInference { phase, failure } => {
            return (phase, DiagnosticDetail::inference(*failure));
        }
        GatewayError::StaleRetrieval
        | GatewayError::StaleRelContext
        | GatewayError::OwnerSession(OwnerSessionError::ManagementStale) => {
            DiagnosticCode::StaleCut
        }
        GatewayError::CredentialRevoked => DiagnosticCode::AuthorizationRevoked,
        GatewayError::UnauthorizedRel { .. } | GatewayError::UnauthorizedPhy { .. } => {
            DiagnosticCode::AuthorizationDenied
        }
        GatewayError::WriterUnavailable => DiagnosticCode::WriterUnavailable,
        _ => DiagnosticCode::HostUnavailable,
    };
    (phase, DiagnosticDetail::new(code))
}

fn collect_admissions(control: &Control) -> BTreeMap<OwnerId, Vec<Weak<Instance>>> {
    let Ok(mut admissions) = control.admissions.lock() else {
        return BTreeMap::new();
    };
    admissions.retain(|a| a.instance.strong_count() != 0);
    let mut by_owner = BTreeMap::<_, Vec<_>>::new();
    for admission in admissions.iter() {
        for &owner in &admission.managed {
            by_owner
                .entry(owner)
                .or_default()
                .push(admission.instance.clone());
        }
    }
    by_owner
}

impl Control {
    fn allows_owner(&self, owner: OwnerId) -> bool {
        self.import_rel_enabled.load(Ordering::Acquire)
            && self
                .owner_guard
                .read()
                .is_ok_and(|guard| guard.as_ref().is_none_or(|guard| guard(owner)))
    }
}

#[cfg(test)]
mod owner_guard_tests {
    use super::*;

    #[test]
    fn optional_guard_is_dynamic_owner_scoped_and_retained_without_routes() {
        let gateway = Gateway::new();
        let lifecycle = gateway.perception_lifecycle();
        let owner = OwnerId::from_bytes([1; 16]);
        let other = OwnerId::from_bytes([2; 16]);
        assert!(lifecycle.control.allows_owner(owner));
        let eligible = Arc::new(AtomicBool::new(false));
        let current = Arc::clone(&eligible);
        lifecycle
            .set_owner_guard(Arc::new(move |id| {
                id == owner && current.load(Ordering::Acquire)
            }))
            .unwrap();
        assert!(!lifecycle.control.allows_owner(owner));
        eligible.store(true, Ordering::Release);
        assert!(lifecycle.control.allows_owner(owner));
        assert!(!lifecycle.control.allows_owner(other));
        lifecycle.set_routes(None).unwrap();
        assert!(lifecycle.control.allows_owner(owner));
        assert!(!lifecycle.control.allows_owner(other));
        eligible.store(false, Ordering::Release);
        assert!(!lifecycle.control.allows_owner(owner));
    }
}

struct WorkLease<'a> {
    leases: &'a Mutex<BTreeSet<(OwnerId, u8)>>,
    key: (OwnerId, u8),
}

impl<'a> WorkLease<'a> {
    fn try_acquire(leases: &'a Mutex<BTreeSet<(OwnerId, u8)>>, key: (OwnerId, u8)) -> Option<Self> {
        if !leases.lock().ok()?.insert(key) {
            return None;
        }
        Some(Self { leases, key })
    }
}

impl Drop for WorkLease<'_> {
    fn drop(&mut self) {
        if let Ok(mut leases) = self.leases.lock() {
            leases.remove(&self.key);
        }
    }
}

fn scoped_routes(routes: &Arc<PerceptionRoutes>, owner: OwnerId) -> Arc<PerceptionRoutes> {
    let Some(general) = routes.general.for_owner(owner.as_bytes()) else {
        return routes.clone();
    };
    let mut identity = routes.identity;
    for op in [
        "audit.discover",
        "perception.synthesize",
        "perception.receptors",
    ] {
        if let Some(hash) = general.contract_digest(op) {
            identity = *blake3::Hasher::new()
                .update(&identity)
                .update(&hash)
                .finalize()
                .as_bytes();
        }
    }
    let contribution = routes
        .contribution
        .for_owner(owner.as_bytes())
        .unwrap_or_else(|| routes.contribution.clone());
    let verification = routes
        .verification
        .for_owner(owner.as_bytes())
        .unwrap_or_else(|| routes.verification.clone());
    for hash in [
        contribution.contract_digest(),
        verification.contract_digest(),
    ]
    .into_iter()
    .flatten()
    {
        identity = *blake3::Hasher::new()
            .update(&identity)
            .update(&hash)
            .finalize()
            .as_bytes();
    }
    Arc::new(PerceptionRoutes {
        general,
        identity,
        contribution,
        verification,
        embedding: routes.embedding.clone(),
        embedding_identity: routes.embedding_identity,
    })
}

struct OwnerWork<'a> {
    foreground_import: Option<String>,
    bound: &'a Arc<PerceptionRoutes>,
    instance: &'a Instance,
    control: &'a Arc<Control>,
    id: OwnerId,
    mount: RelMount,
    routes: &'a Arc<PerceptionRoutes>,
    status: &'a LiveWork,
    audit: &'a LiveWork,
    audit_active: std::cell::Cell<bool>,
}

impl OwnerWork<'_> {
    fn read<R>(&self, action: impl FnOnce(&RelSession) -> R) -> Result<R, GatewayError> {
        self.with_writer(|writer| Ok(action(writer.read_session())))
    }

    fn with_writer<R>(
        &self,
        action: impl FnOnce(&mut RelWriter) -> Result<R, GatewayError>,
    ) -> Result<R, GatewayError> {
        let _topology = self
            .instance
            .rel_topology
            .read()
            .map_err(|_| GatewayError::RegistryPoisoned)?;
        if self.mount != RelMount::capture(self.instance, self.id)? {
            return Err(OwnerSessionError::ManagementStale.into());
        }
        self.instance.with_rel_writer(self.id, |writer| {
            let _publication = self
                .instance
                .credential_publication
                .read()
                .map_err(|_| GatewayError::RegistryPoisoned)?;
            self.instance.authorize_rel_access(self.id)?;
            let live = self
                .control
                .routes
                .read()
                .map_err(|_| GatewayError::RegistryPoisoned)?;
            if self.control.stopping.load(Ordering::Acquire)
                || !self.control.allows_owner(self.id)
                || live
                    .as_ref()
                    .is_none_or(|current| !Arc::ptr_eq(current, self.bound))
            {
                return Err(OwnerSessionError::ManagementStale.into());
            }
            let scope = self
                .control
                .foreground_import
                .read()
                .map_err(|_| GatewayError::RegistryPoisoned)?;
            match (scope.as_ref(), self.foreground_import.as_deref()) {
                (None, None) => (),
                (Some((owner, import_id)), Some(bound))
                    if *owner == self.id
                        && import_id == bound
                        && writer.read_session().native_import_managed_ready(bound) =>
                {
                    ()
                }
                _ => return Err(OwnerSessionError::ManagementStale.into()),
            }
            writer.ensure_observation_write_ready(self.foreground_import.as_deref())?;
            action(writer)
        })?
    }
}
