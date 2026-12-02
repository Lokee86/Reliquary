use crate::diagnostics::OperationReference;
use crate::{GatewayError, Instance, OwnerId, diagnostics::DiagnosticDetail};
use reliquary_switchboard::{
    DecisionEndpoint, DecisionEndpointError, GeneralEndpoint, GeneralEndpointError, GeneralTool,
};
use serde::Serialize;
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{Arc, Mutex, MutexGuard, Weak},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};
use uuid::Uuid;

const MAX_ITEMS: usize = 32;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveWorkflow {
    Perception,
    Audit,
    Ego,
    Import,
    Processing,
    Recall,
    MemoryContext,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveState {
    Idle,
    Queued,
    Running,
    Waiting,
    Retrying,
    Held,
    Failed,
    Complete,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveStage {
    Check,
    Discovery,
    Synthesis,
    Verification,
    Contribution,
    Embedding,
    Publication,
    Audit,
    Import,
    Insomnia,
    Dream,
    EntityResolution,
    Vectors,
    Recall,
    MemoryContext,
    Delivery,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveRoute {
    General,
    Decision,
    Embedding,
    MemoryContext,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum LiveWaitReason {
    Provider,
    Delivery,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
pub struct LiveCounts {
    pub completed: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pending: Option<usize>,
    pub partial: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct LiveStatusItem {
    pub workflow: LiveWorkflow,
    pub state: LiveState,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage: Option<LiveStage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operation_ref: Option<OperationReference>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attempt: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub route: Option<LiveRoute>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub waiting_on: Option<LiveWaitReason>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub queued_for_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stage_elapsed_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last_progress_at_ms: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub counts: Option<LiveCounts>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub diagnostic: Option<DiagnosticDetail>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub retry_in_ms: Option<u64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct LiveStatusSnapshot {
    pub schema_version: u8,
    pub observed_at_ms: u64,
    pub owner_kind: &'static str,
    pub owner_id: String,
    pub workflows: Vec<LiveWorkflow>,
    pub items: Vec<LiveStatusItem>,
    pub truncated: bool,
}

type Binding = Arc<dyn Fn() -> bool + Send + Sync>;

#[derive(Clone)]
struct Entry {
    binding: Binding,
    item: LiveStatusItem,
    observed: bool,
    since: Option<Instant>,
    retry_at: Option<Instant>,
}

impl Entry {
    fn item_at(mut self, now: Instant) -> LiveStatusItem {
        if let Some(start) = self.since {
            let elapsed = milliseconds(now.saturating_duration_since(start));
            match self.item.state {
                LiveState::Queued => self.item.queued_for_ms = Some(elapsed),
                LiveState::Running | LiveState::Waiting => {
                    self.item.stage_elapsed_ms = Some(elapsed)
                }
                _ => {}
            }
        }
        self.item.retry_in_ms = self.retry_at.map(|at| {
            let remaining = at.saturating_duration_since(now);
            if remaining.is_zero() {
                0
            } else {
                milliseconds(remaining).max(1)
            }
        });
        self.item
    }

    fn transition(&mut self, state: LiveState, stage: Option<LiveStage>) {
        self.observed = true;
        self.since = Some(Instant::now());
        self.retry_at = None;
        self.item.state = state;
        self.item.stage = stage;
        self.item.route = None;
        self.item.waiting_on = None;
        self.item.diagnostic = None;
    }
}

#[derive(Default)]
pub(crate) struct LiveRegistry(Mutex<BTreeMap<OwnerId, Arc<LiveOwner>>>);

impl LiveRegistry {
    pub(crate) fn mount(&self, owner: OwnerId) {
        lock(&self.0).insert(owner, Arc::new(LiveOwner::default()));
    }

    pub(crate) fn unmount(&self, owner: OwnerId) {
        lock(&self.0).remove(&owner);
    }
}

#[derive(Default)]
struct Rows {
    active: BTreeMap<Uuid, Entry>,
    recent: BTreeMap<LiveWorkflow, Entry>,
}

#[derive(Default)]
pub(crate) struct LiveOwner(Mutex<Rows>);

impl LiveOwner {
    fn observe(&self, owner: OwnerId, rel: bool) -> LiveStatusSnapshot {
        // Binding checks can inspect scheduler state. They run after releasing the projection lock.
        let entries = {
            let rows = lock(&self.0);
            rows.active
                .values()
                .chain(rows.recent.values())
                .cloned()
                .collect::<Vec<_>>()
        };
        let now = Instant::now();
        let mut workflows = BTreeSet::new();
        let mut items = Vec::new();
        let mut truncated = false;
        for entry in entries.into_iter().filter(|entry| (entry.binding)()) {
            workflows.insert(entry.item.workflow);
            if entry.observed {
                if items.len() == MAX_ITEMS {
                    truncated = true;
                } else {
                    items.push(entry.item_at(now));
                }
            }
        }
        LiveStatusSnapshot {
            schema_version: 1,
            observed_at_ms: wall_time(),
            owner_kind: if rel { "rel" } else { "phylactery" },
            owner_id: crate::hex(&owner.as_bytes()),
            workflows: workflows.into_iter().collect(),
            items,
            truncated,
        }
    }
}

impl Instance {
    fn live_owner(&self, owner: OwnerId, rel: bool) -> Result<Arc<LiveOwner>, GatewayError> {
        self.ensure_credential_active()?;
        if rel {
            self.authorize_rel_access(owner)?;
        } else if !self.phy_grants.contains(&owner) {
            return Err(GatewayError::UnauthorizedPhy {
                principal: self.principal().to_owned(),
                owner,
            });
        }
        let owners = self
            .owners
            .read()
            .map_err(|_| GatewayError::RegistryPoisoned)?;
        let mounted = owners
            .get(&owner)
            .ok_or(GatewayError::UnknownOwner(owner))?;
        if mounted.is_rel() != rel {
            return Err(GatewayError::WrongOwnerKind(owner));
        }
        lock(&self.live_status.0)
            .get(&owner)
            .cloned()
            .ok_or(GatewayError::UnknownOwner(owner))
    }

    /// Read cached status for an already-mounted owner.
    pub fn live_status(
        &self,
        owner: OwnerId,
        rel: bool,
    ) -> Result<LiveStatusSnapshot, GatewayError> {
        let mounted = self.live_owner(owner, rel)?;
        let snapshot = mounted.observe(owner, rel);
        if !Arc::ptr_eq(&mounted, &self.live_owner(owner, rel)?) {
            return Err(GatewayError::StaleRelContext);
        }
        Ok(snapshot)
    }

    pub(crate) fn watch_work(
        &self,
        owner: OwnerId,
        rel: bool,
        workflow: LiveWorkflow,
        is_current: impl Fn() -> bool + Send + Sync + 'static,
    ) -> LiveWork {
        let mut work = LiveWork::default();
        if let Ok(mount) = self.live_owner(owner, rel) {
            let credential = self.credential_active.as_ref().map(Arc::downgrade);
            let binding = Arc::new(move || {
                credential.as_ref().is_none_or(|active| {
                    active
                        .upgrade()
                        .is_some_and(|active| active.load(std::sync::atomic::Ordering::Acquire))
                }) && is_current()
            });
            let id = Uuid::new_v4();
            lock(&mount.0).active.insert(
                id,
                Entry {
                    binding,
                    observed: false,
                    since: None,
                    retry_at: None,
                    item: LiveStatusItem {
                        workflow,
                        state: LiveState::Idle,
                        stage: None,
                        operation_ref: None,
                        attempt: None,
                        route: None,
                        waiting_on: None,
                        queued_for_ms: None,
                        stage_elapsed_ms: None,
                        last_progress_at_ms: None,
                        counts: None,
                        diagnostic: None,
                        retry_in_ms: None,
                    },
                },
            );
            work.registration = Some((Arc::downgrade(&mount), id));
        }
        work
    }
}

#[derive(Default)]
pub(crate) struct LiveWork {
    registration: Option<(Weak<LiveOwner>, Uuid)>,
}

impl LiveWork {
    fn update(&self, f: impl FnOnce(&mut Entry)) {
        if let Some((mount, id)) = &self.registration
            && let Some(mount) = mount.upgrade()
            && let Some(entry) = lock(&mount.0).active.get_mut(id)
        {
            f(entry);
        }
    }

    pub(crate) fn begin(
        &self,
        stage: LiveStage,
        reference: OperationReference,
        attempt: Option<usize>,
    ) {
        self.update(|entry| {
            entry.transition(LiveState::Running, Some(stage));
            entry.item.operation_ref = Some(reference);
            entry.item.attempt = attempt;
        });
    }

    pub(crate) fn idle(&self) {
        self.update(|entry| {
            entry.transition(LiveState::Idle, None);
            entry.item.operation_ref = None;
            entry.item.attempt = None;
        });
    }

    pub(crate) fn running(&self, stage: LiveStage) {
        self.update(|entry| entry.transition(LiveState::Running, Some(stage)));
    }

    pub(crate) fn provider(&self, stage: LiveStage, route: LiveRoute) -> ProviderWait<'_> {
        self.waiting(stage, route);
        ProviderWait { work: self, stage }
    }

    fn waiting(&self, stage: LiveStage, route: LiveRoute) {
        self.update(|entry| {
            entry.transition(LiveState::Waiting, Some(stage));
            entry.item.route = Some(route);
            entry.item.waiting_on = Some(LiveWaitReason::Provider);
        });
    }

    pub(crate) fn retry(&self, stage: LiveStage, detail: DiagnosticDetail, at: Instant) {
        self.update(|entry| {
            entry.transition(LiveState::Retrying, Some(stage));
            entry.item.diagnostic = Some(detail);
            entry.retry_at = Some(at);
        });
    }

    /// Call only after the workflow receives a committed result.
    pub(crate) fn committed(&self, stage: LiveStage, counts: Option<LiveCounts>) {
        if let Some((mount, id)) = &self.registration
            && let Some(mount) = mount.upgrade()
        {
            let mut rows = lock(&mount.0);
            if let Some(entry) = rows.active.get_mut(id) {
                entry.item.last_progress_at_ms = Some(wall_time());
                entry.item.counts = counts;
                let mut outcome = entry.clone();
                outcome.transition(LiveState::Complete, Some(stage));
                rows.recent.insert(outcome.item.workflow, outcome);
            }
        }
    }
}

impl Drop for LiveWork {
    fn drop(&mut self) {
        if let Some((mount, id)) = &self.registration
            && let Some(mount) = mount.upgrade()
        {
            lock(&mount.0).active.remove(id);
        }
    }
}

pub(crate) struct ProviderWait<'a> {
    work: &'a LiveWork,
    stage: LiveStage,
}

impl Drop for ProviderWait<'_> {
    fn drop(&mut self) {
        self.work.running(self.stage);
    }
}

/// Report the wait at the endpoint call, including consumers inside Application.
pub(crate) struct ObservedEndpoint<'a, E: ?Sized> {
    pub(crate) endpoint: &'a E,
    pub(crate) work: &'a LiveWork,
    pub(crate) stage: LiveStage,
    pub(crate) route: LiveRoute,
}

impl GeneralEndpoint for ObservedEndpoint<'_, dyn GeneralEndpoint + '_> {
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
        let _wait = self.work.provider(self.stage, self.route);
        self.endpoint.complete_json(prompt, payload, name, schema)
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
        let _wait = self.work.provider(self.stage, self.route);
        self.endpoint
            .complete_json_with_tool(prompt, payload, name, schema, tool, &mut |request| {
                self.work.running(self.stage);
                let result = run(request);
                self.work.waiting(self.stage, self.route);
                result
            })
    }
}

impl DecisionEndpoint for ObservedEndpoint<'_, dyn DecisionEndpoint + '_> {
    fn model(&self) -> &str {
        self.endpoint.model()
    }

    fn evaluate(&self, state: &Value, questions: &Value) -> Result<Value, DecisionEndpointError> {
        let _wait = self.work.provider(self.stage, self.route);
        self.endpoint.evaluate(state, questions)
    }

    fn evaluate_bounded(
        &self,
        state: &Value,
        questions: &Value,
        max_response_bytes: usize,
    ) -> Result<Value, DecisionEndpointError> {
        let _wait = self.work.provider(self.stage, self.route);
        self.endpoint
            .evaluate_bounded(state, questions, max_response_bytes)
    }
}

fn milliseconds(duration: Duration) -> u64 {
    u64::try_from(duration.as_millis()).unwrap_or(u64::MAX)
}

fn wall_time() -> u64 {
    milliseconds(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default(),
    )
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}
