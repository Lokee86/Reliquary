//! Shared capacity and operation selection for configured and hosted calls.
use super::*;
#[cfg(test)]
mod tests;
use crate::{
    OwnerId, RuntimePolicy, SystemMode,
    configuration::policy::{BoundContract, Resolved, bad, fingerprint, operation},
};
use reliquary_switchboard::{
    CompletionOptions, EmbeddingMode as Mode, EmbeddingNormalization, GeneralTool,
};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

type Route = Arc<dyn GeneralEndpoint>;
type Error = ConfiguredRuntimeError;
#[derive(Default, serde::Serialize)]
struct Counts {
    generation: u64,
    active: usize,
    background: usize,
    requests: usize,
    rejected: usize,
    peak: usize,
    models: BTreeMap<String, usize>,
}
#[derive(Default)]
struct Capacity {
    state: Mutex<Counts>,
    wake: Condvar,
}
struct Permit<'a> {
    capacity: &'a Capacity,
    model: &'a str,
    background: bool,
}
impl Drop for Permit<'_> {
    fn drop(&mut self) {
        let mut state = self
            .capacity
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        state.active -= 1;
        state.background -= usize::from(self.background);
        *state.models.get_mut(self.model).unwrap() -= 1;
        self.capacity.wake.notify_all();
    }
}
struct Binding {
    effective: Resolved,
    routes: BTreeMap<String, Route>,
    hashes: BTreeMap<String, [u8; 32]>,
}
struct Authority {
    restrictions: crate::HostRestrictions,
    base: RetrievalConfig,
    policy: RuntimePolicy,
    profile: Binding,
    owners: BTreeMap<[u8; 16], Binding>,
    generation: u64,
    capacity: Arc<Capacity>,
}
#[derive(Clone)]
pub(super) struct Scope {
    authority: Arc<Authority>,
    owner: Option<[u8; 16]>,
    manual: Option<String>,
}
#[derive(Debug, PartialEq, Eq)]
enum AdmissionFailure {
    CapacityTimeout,
    Unavailable(&'static str),
}

impl AdmissionFailure {
    fn general(self) -> Failure {
        match self {
            Self::CapacityTimeout => Failure::LocalCapacityTimeout,
            Self::Unavailable(reason) => Failure::InvalidConfiguration(reason),
        }
    }

    fn decision(self) -> DecisionEndpointError {
        match self {
            Self::CapacityTimeout => DecisionEndpointError::LocalCapacityTimeout,
            Self::Unavailable(reason) => DecisionEndpointError::InvalidConfiguration(reason),
        }
    }

    fn embedding(self) -> EmbeddingEndpointError {
        match self {
            Self::CapacityTimeout => EmbeddingEndpointError::LocalCapacityTimeout,
            Self::Unavailable(reason) => EmbeddingEndpointError::InvalidConfiguration(reason),
        }
    }
}

impl Scope {
    fn current(&self) -> Result<(), &'static str> {
        let state = self
            .authority
            .capacity
            .state
            .lock()
            .map_err(|_| "inference coordinator unavailable")?;
        if self.authority.generation == state.generation {
            Ok(())
        } else {
            Err("policy superseded")
        }
    }
    fn binding(&self) -> &Binding {
        self.owner
            .and_then(|id| self.authority.owners.get(&id))
            .unwrap_or(&self.authority.profile)
    }
    pub(super) fn settings(&self) -> &Resolved {
        &self.binding().effective
    }
    fn allowed(&self, system: &str) -> bool {
        if self.current().is_err() {
            return false;
        }
        match self.settings().mode(system) {
            SystemMode::Automatic => true,
            SystemMode::Manual => self.manual.as_deref() == Some(system),
            SystemMode::Off => false,
        }
    }
    fn at(&self, owner: [u8; 16]) -> Self {
        Self {
            owner: Some(owner),
            ..self.clone()
        }
    }
    fn admit<'a>(
        &'a self,
        model: &'a str,
        background: bool,
    ) -> Result<Permit<'a>, AdmissionFailure> {
        let capacity = &self.authority.capacity;
        let limits = &self.authority.policy.limits;
        let max = limits.inference_in_flight.unwrap_or(usize::MAX);
        let bg = limits.background_in_flight.unwrap_or(max);
        let per_model = limits.models.get(model).copied().unwrap_or(max);
        let deadline =
            Instant::now() + Duration::from_millis(limits.wait_timeout_ms.unwrap_or(60000));
        let mut state = capacity
            .state
            .lock()
            .map_err(|_| AdmissionFailure::Unavailable("inference coordinator unavailable"))?;
        loop {
            if reliquary_switchboard::ProviderWave::stopped() {
                state.rejected += 1;
                return Err(AdmissionFailure::CapacityTimeout);
            }
            if state.generation != self.authority.generation {
                state.rejected += 1;
                return Err(AdmissionFailure::Unavailable("policy superseded"));
            }
            if limits
                .max_requests
                .is_some_and(|limit| state.requests >= limit)
            {
                state.rejected += 1;
                return Err(AdmissionFailure::Unavailable(
                    "runtime request budget exhausted",
                ));
            }
            if state.active < max
                && (!background || state.background < bg)
                && state.models.get(model).copied().unwrap_or(0) < per_model
            {
                state.active += 1;
                state.background += usize::from(background);
                state.requests += 1;
                state.peak = state.peak.max(state.active);
                *state.models.entry(model.to_owned()).or_default() += 1;
                return Ok(Permit {
                    capacity,
                    model,
                    background,
                });
            }
            let wait = deadline.saturating_duration_since(Instant::now());
            if wait.is_zero() {
                state.rejected += 1;
                return Err(AdmissionFailure::CapacityTimeout);
            }
            state = capacity
                .wake
                .wait_timeout(state, wait)
                .map_err(|_| AdmissionFailure::Unavailable("inference coordinator unavailable"))?
                .0;
        }
    }
}

fn route(routes: &ConfiguredRoutes, name: &str) -> Option<Route> {
    match name {
        "general" => routes.general_endpoint(),
        "dream" => routes.dream_endpoint(),
        "insomnia" => routes.insomnia_endpoint(),
        "insomnia-metadata" => routes.insomnia_ownership_endpoint(),
        "entity-extraction" => routes
            .entity_extraction_endpoint()
            .or_else(|| routes.insomnia_endpoint()),
        "entity-resolution" => routes.entity_endpoint(),
        "memory-context" => routes.memory_context_endpoint(),
        _ => None,
    }
}
fn default_slot(op: &str) -> &'static str {
    match op.split('.').next().unwrap_or("") {
        "dream" => "dream",
        "insomnia" if op == "insomnia.ownership" => "insomnia-metadata",
        "insomnia" => "insomnia",
        "context" => "memory-context",
        "entity" if op == "entity.extract" => "entity-extraction",
        "entity" | "identity" => "entity-resolution",
        _ => "general",
    }
}
impl Binding {
    fn new(
        policy: &RuntimePolicy,
        resolved: Resolved,
        routes: &ConfiguredRoutes,
    ) -> Result<Self, Error> {
        let mut selected = BTreeMap::new();
        let mut hashes = BTreeMap::new();
        for (op, settings) in &resolved.operations {
            if op.starts_with("decision.") {
                let consumer = match op.as_str() {
                    "decision.retrieval" => DecisionConsumer::MemoryRetrieval,
                    "decision.entity" => DecisionConsumer::EntityResolution,
                    "decision.contribution" => DecisionConsumer::ObservationContribution,
                    "decision.verification" => DecisionConsumer::ObservationVerification,
                    _ => DecisionConsumer::Chronos,
                };
                let endpoint = routes
                    .decision_endpoint(consumer)
                    .ok_or(bad("decision route unavailable"))?;
                let c = settings
                    .contract
                    .as_ref()
                    .and_then(|id| policy.contracts.iter().find(|c| c.key() == *id));
                hashes.insert(
                    op.clone(),
                    *blake3::hash(
                        &serde_json::to_vec(&(op, settings, c, endpoint.model())).unwrap(),
                    )
                    .as_bytes(),
                );
                continue;
            }
            if op.starts_with("embedding.") {
                routes
                    .embedding_endpoint()
                    .ok_or(bad("embedding route unavailable"))?;
                continue;
            }
            let name = settings
                .route
                .as_deref()
                .unwrap_or_else(|| default_slot(op));
            let mut endpoint =
                route(routes, name).ok_or(bad("operation requires an available route"))?;
            let options = CompletionOptions {
                temperature: settings.temperature,
                timeout_ms: settings.timeout_ms,
                max_output_tokens: settings.max_output_tokens,
            };
            if options != CompletionOptions::default() {
                endpoint = endpoint.configured(options).ok_or(bad(
                    "endpoint does not support requested transport controls",
                ))?;
            }
            let contract = settings
                .contract
                .as_ref()
                .and_then(|id| policy.contracts.iter().find(|c| c.key() == *id));
            // Worker, timeout, byte and revision labels do not change a valid
            // answer. Bind the selected route and actual contract content.
            let content = contract.map(|c| {
                (
                    &c.extends,
                    &c.instructions,
                    &c.instructions_append,
                    &c.examples,
                    &c.response_fields,
                )
            });
            if content.is_some()
                || settings.route.is_some()
                || settings.temperature.is_some()
                || settings.max_output_tokens.is_some()
            {
                let digest = fingerprint(&(
                    op,
                    name,
                    content,
                    endpoint.model(),
                    settings.temperature,
                    settings.max_output_tokens,
                ));
                hashes.insert(op.clone(), hex::decode(digest).unwrap().try_into().unwrap());
            }
            selected.insert(op.clone(), endpoint);
        }
        Ok(Self {
            effective: resolved,
            routes: selected,
            hashes,
        })
    }
}

impl ConfiguredRuntime {
    /// Bind one immutable revision. Clones and per-owner views share admission counters.
    pub fn with_policy(self, policy: RuntimePolicy) -> Result<Self, Error> {
        let restrictions = self
            .scope
            .as_ref()
            .map(|s| s.authority.restrictions.clone())
            .unwrap_or_default();
        self.bind_policy(policy, restrictions)
    }
    /// Install trusted ceilings when constructing a hosted runtime.
    pub fn with_host_policy(
        self,
        policy: RuntimePolicy,
        restrictions: crate::HostRestrictions,
    ) -> Result<Self, Error> {
        if self.scope.is_some() {
            return Err(bad(
                "host restrictions must be bound before policy activation",
            ));
        }
        self.bind_policy(policy, restrictions)
    }
    pub fn effective_policy(&self, owner: Option<OwnerId>) -> Result<Value, Error> {
        if let Some(scope) = &self.scope {
            scope
                .authority
                .policy
                .effective(owner, scope.authority.base)
        } else {
            RuntimePolicy::default().effective(owner, self.retrieval)
        }
    }
    fn bind_policy(
        mut self,
        mut policy: RuntimePolicy,
        restrictions: crate::HostRestrictions,
    ) -> Result<Self, Error> {
        if let Some(scope) = self.scope.take() {
            self.retrieval = scope.authority.base;
        }
        policy.validate(self.retrieval)?;
        restrictions.apply(&mut policy)?;
        policy.validate(self.retrieval)?;
        let profile = Binding::new(&policy, policy.resolve(None, self.retrieval)?, &self.routes)?;
        let mut owners = BTreeMap::new();
        for (id, layer) in &policy.owners {
            let id = id.parse::<OwnerId>().map_err(|_| bad("invalid owner"))?;
            owners.insert(
                id.as_bytes(),
                Binding::new(
                    &policy,
                    policy.resolve(Some(layer), self.retrieval)?,
                    &self.routes,
                )?,
            );
        }
        let base = self.retrieval;
        self.retrieval = profile.effective.retrieval;
        self.scope = Some(Scope {
            authority: Arc::new(Authority {
                restrictions,
                base,
                policy,
                profile,
                owners,
                generation: 0,
                capacity: Arc::default(),
            }),
            owner: None,
            manual: None,
        });
        Ok(self)
    }
    /// Validate a new binding, then fence queued and outstanding provider calls
    /// from all clones of this runtime. Existing permits and usage stay charged.
    pub fn replace_policy(&self, policy: RuntimePolicy) -> Result<Self, Error> {
        let mut next = self.clone().with_policy(policy)?;
        let Some(old) = self.scope.as_ref() else {
            return Err(bad("bind a policy before replacing it"));
        };
        let new = next
            .scope
            .as_mut()
            .and_then(|s| Arc::get_mut(&mut s.authority))
            .ok_or(bad("new binding is shared"))?;
        let capacity = &old.authority.capacity;
        let mut state = capacity
            .state
            .lock()
            .map_err(|_| bad("inference coordinator unavailable"))?;
        if state.generation != old.authority.generation {
            return Err(bad("policy superseded"));
        }
        state.generation = state
            .generation
            .checked_add(1)
            .ok_or(bad("too many policy updates"))?;
        new.generation = state.generation;
        new.capacity = capacity.clone();
        capacity.wake.notify_all();
        Ok(next)
    }
    /// Grant this runtime view manual admission for a single subsystem.
    /// Off and all other subsystem checks still apply at the owner.
    pub fn for_manual_run(&self, system: &str) -> Result<Self, Error> {
        if !crate::configuration::policy::SYSTEMS.contains(&system) {
            return Err(bad("unknown system"));
        }
        let mut runtime = self.clone();
        let scope = runtime
            .scope
            .as_mut()
            .ok_or(bad("manual system is not configured"))?;
        if !std::iter::once(&scope.authority.profile)
            .chain(scope.authority.owners.values())
            .any(|b| b.effective.mode(system) == SystemMode::Manual)
        {
            return Err(bad("manual system is not configured"));
        }
        scope.manual = Some(system.to_owned());
        Ok(runtime)
    }
    pub fn inference_status(&self) -> Value {
        self.scope.as_ref().map_or(Value::Null, |scope| {
            let counts = scope
                .authority
                .capacity
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            serde_json::json!({"usage":*counts,"policy":scope.authority.policy.digest()})
        })
    }
    pub(crate) fn scoped(&self, id: OwnerId) -> Self {
        let mut out = self.clone();
        if let Some(scope) = &self.scope {
            let scope = scope.at(id.as_bytes());
            out.retrieval = scope.settings().retrieval;
            out.scope = Some(scope);
        }
        out
    }
    pub(crate) fn archive_layout(&self) -> Option<reliquary_archive::ArchiveLayout> {
        let scope = self.scope.as_ref()?;
        let r = scope.settings();
        let layout = reliquary_archive::ArchiveLayout {
            window: crate::FragmentConfig {
                turns: r.turns,
                overlap: r.overlap,
            },
            passage_bytes: r.passage_bytes,
        };
        let layer = scope
            .owner
            .and_then(|id| scope.authority.policy.owners.get(&hex::encode(id)));
        let explicit = |settings: &crate::ArchiveSettings| {
            settings.turns.is_some()
                || settings.overlap.is_some()
                || settings.passage_bytes.is_some()
        };
        (explicit(&scope.authority.policy.archive) || layer.is_some_and(|v| explicit(&v.archive)))
            .then_some(layout)
    }
    pub(crate) fn allows_management(&self, system: &str) -> bool {
        self.scope
            .as_ref()
            .is_none_or(|s| s.current().is_ok() && s.settings().mode(system) != SystemMode::Off)
    }
    pub(crate) fn permits(&self, system: &str) -> bool {
        self.scope
            .as_ref()
            .is_none_or(|scope| scope.allowed(system))
    }
    pub(crate) fn worker_endpoint(&self, system: &'static str) -> Option<Route> {
        let inner = match system {
            "dream" => self.routes.dream_endpoint(),
            "identity" => self.routes.entity_endpoint(),
            _ => self.routes.general_endpoint(),
        }?;
        let Some(scope) = self.scope.clone() else {
            return Some(inner);
        };
        Some(Arc::new(Completion {
            inner,
            scope,
            system,
        }))
    }
    pub(super) fn general(&self, inner: Option<Route>, system: &'static str) -> Option<Route> {
        let inner = inner?;
        let Some(scope) = self.scope.clone() else {
            return Some(inner);
        };
        if !scope.allowed(system) {
            return None;
        }
        Some(Arc::new(Completion {
            inner,
            scope,
            system,
        }))
    }
    pub(super) fn decision(
        &self,
        inner: Arc<dyn DecisionEndpoint>,
        consumer: DecisionConsumer,
    ) -> Arc<dyn DecisionEndpoint> {
        let Some(scope) = self.scope.clone() else {
            return inner;
        };
        Arc::new(Decision {
            inner,
            scope,
            consumer,
        })
    }
    pub(super) fn embeddings(
        &self,
        inner: Arc<dyn EmbeddingEndpoint>,
    ) -> Arc<dyn EmbeddingEndpoint> {
        let Some(scope) = self.scope.clone() else {
            return inner;
        };
        Arc::new(Embeddings { inner, scope })
    }
}

struct Completion {
    inner: Route,
    scope: Scope,
    system: &'static str,
}
type Failure = GeneralEndpointError;
use super::redaction::{Redaction, embedding_text};
use reliquary_switchboard::{CompletionUsageObserver, GeneralToolDefinition, GeneralToolSession};

/// Dynamic tool metadata is usually static schema text. It must never contain
/// private values; fail closed if a host attempts to advertise sensitive data.
struct GuardedToolSession<'a> {
    inner: &'a mut dyn GeneralToolSession,
    privacy: &'a mut Redaction,
}
impl GuardedToolSession<'_> {
    fn check_tools(&mut self) -> Result<(), Failure> {
        if !self.privacy.active() {
            return Ok(());
        }
        for tool in self.inner.tools() {
            if self
                .privacy
                .text(tool.name)
                .map_err(Failure::InvalidConfiguration)?
                != tool.name
                || self
                    .privacy
                    .text(tool.description)
                    .map_err(Failure::InvalidConfiguration)?
                    != tool.description
                || self
                    .privacy
                    .value(tool.schema)
                    .map_err(Failure::InvalidConfiguration)?
                    != *tool.schema
            {
                return Err(Failure::InvalidConfiguration(
                    "sensitive tool metadata cannot be advertised",
                ));
            }
        }
        Ok(())
    }
}
impl GeneralToolSession for GuardedToolSession<'_> {
    fn tools(&self) -> &[GeneralToolDefinition<'_>] {
        self.inner.tools()
    }
    fn requires_tool(&self) -> bool {
        self.inner.requires_tool()
    }
    fn max_results(&self) -> usize {
        self.inner.max_results()
    }
    fn max_input_bytes(&self) -> usize {
        self.inner.max_input_bytes()
    }
    fn accept_response(&mut self) -> Result<(), Failure> {
        self.inner.accept_response()?;
        self.check_tools()
    }
    fn invoke(&mut self, name: &str, arguments: Value) -> Result<Value, Failure> {
        let result = self.inner.invoke(
            name,
            self.privacy
                .restore(arguments)
                .map_err(Failure::InvalidResponse)?,
        )?;
        let private = self
            .privacy
            .value(&result)
            .map_err(Failure::InvalidConfiguration)?;
        self.check_tools()?;
        Ok(private)
    }
}
impl Completion {
    fn call(
        &self,
        prompt: &str,
        input: &str,
        name: &str,
        schema: &Value,
        run: impl FnOnce(
            &dyn GeneralEndpoint,
            &str,
            &str,
            &Value,
            &mut Redaction,
        ) -> Result<Value, Failure>,
    ) -> Result<Value, Failure> {
        if !self.scope.allowed(self.system) {
            return Err(Failure::InvalidConfiguration("processing disabled"));
        }
        let op = operation(name).unwrap_or("");
        let binding = self.scope.binding();
        let target = binding.routes.get(op).unwrap_or(&self.inner);
        let settings = binding.effective.operations.get(op);
        let contract = settings.and_then(|s| s.contract.as_ref()).and_then(|id| {
            self.scope
                .authority
                .policy
                .contracts
                .iter()
                .find(|c| c.key() == *id)
        });
        let bound: Option<BoundContract> = contract
            .map(|c| c.bind(prompt, schema))
            .transpose()
            .map_err(|_| Failure::InvalidConfiguration("contract incompatible with request"))?;
        let (prompt, schema) = bound
            .as_ref()
            .map(|c| (c.system.as_str(), &c.schema))
            .unwrap_or((prompt, schema));
        if settings
            .and_then(|s| s.max_input_bytes)
            .is_some_and(|n| prompt.len() + input.len() > n)
        {
            return Err(Failure::InvalidConfiguration(
                "operation input exceeds limit",
            ));
        }
        let _permit = self
            .scope
            .admit(
                target.model(),
                !matches!(self.system, "memory_context" | "retrieval"),
            )
            .map_err(AdmissionFailure::general)?;
        let mut privacy = Redaction::new(
            binding.effective.redaction(self.system),
            target.recipient_host(),
        );
        privacy
            .prime_text(prompt)
            .map_err(Failure::InvalidConfiguration)?;
        privacy
            .prime_payload(input)
            .map_err(Failure::InvalidConfiguration)?;
        privacy
            .prime(schema)
            .map_err(Failure::InvalidConfiguration)?;
        let prompt = privacy
            .text(prompt)
            .map_err(Failure::InvalidConfiguration)?;
        let input = privacy
            .payload(input)
            .map_err(Failure::InvalidConfiguration)?;
        let schema = privacy
            .value(schema)
            .map_err(Failure::InvalidConfiguration)?;
        if reliquary_switchboard::ProviderWave::stopped() {
            return Err(Failure::LocalCapacityTimeout);
        }
        let answer = run(target.as_ref(), &prompt, &input, &schema, &mut privacy)
            .inspect_err(|error| reliquary_switchboard::ProviderWave::observe(error.into()))?;
        let answer = privacy.restore(answer).map_err(Failure::InvalidResponse)?;
        self.scope
            .current()
            .map_err(Failure::InvalidConfiguration)?;
        if settings
            .and_then(|s| s.max_output_bytes)
            .is_some_and(|n| serde_json::to_vec(&answer).map_or(true, |b| b.len() > n))
        {
            return Err(Failure::InvalidResponse("operation response exceeds limit"));
        }
        match bound {
            Some(b) => b
                .decode(answer)
                .map_err(|_| Failure::InvalidResponse("contract response fields do not match")),
            None => Ok(answer),
        }
    }
}
impl GeneralEndpoint for Completion {
    fn model(&self) -> &str {
        self.inner.model()
    }
    fn operation_model(&self, op: &str) -> &str {
        self.scope
            .binding()
            .routes
            .get(op)
            .unwrap_or(&self.inner)
            .model()
    }
    fn parallelism(&self) -> Option<usize> {
        Some(self.scope.settings().workers(self.system))
    }
    fn dream_quotas(&self) -> (usize, usize) {
        let settings = self.scope.settings().systems.get("dream");
        (
            settings.and_then(|s| s.pool_size).unwrap_or(128),
            settings.and_then(|s| s.candidates_per_source).unwrap_or(12),
        )
    }
    fn maintenance_interval_ms(&self) -> Option<u64> {
        self.scope
            .settings()
            .systems
            .get("dream")?
            .maintenance_interval_ms
    }
    fn contract_digest(&self, op: &str) -> Option<[u8; 32]> {
        self.scope.binding().hashes.get(op).copied()
    }
    fn rejection_digest(&self, op: &str) -> Option<[u8; 32]> {
        let binding = self.scope.binding();
        let target = binding.routes.get(op).unwrap_or(&self.inner);
        // Operational bounds affect rejected responses, not accepted answers.
        let bytes = serde_json::to_vec(&(
            op,
            target.model(),
            target.rejection_digest(op),
            binding.effective.operations.get(op),
            binding.hashes.get(op),
            binding
                .effective
                .redaction(self.system)
                .and_then(|policy| policy.effective(target.recipient_host()))
                .map(|policy| (policy.credentials, policy.pii)),
        ))
        .ok()?;
        Some(*blake3::hash(&bytes).as_bytes())
    }

    fn for_owner(&self, id: [u8; 16]) -> Option<Route> {
        Some(Arc::new(Self {
            inner: self.inner.clone(),
            system: self.system,
            scope: self.scope.at(id),
        }))
    }
    fn enabled_for(&self, id: [u8; 16]) -> bool {
        self.scope.at(id).allowed(self.system)
    }
    fn complete_json(
        &self,
        p: &str,
        input: &str,
        name: &str,
        schema: &Value,
    ) -> Result<Value, Failure> {
        self.call(p, input, name, schema, |endpoint, p, input, s, _| {
            endpoint.complete_json(p, input, name, s)
        })
    }
    fn complete_json_with_tool(
        &self,
        p: &str,
        input: &str,
        name: &str,
        schema: &Value,
        tool: GeneralTool<'_>,
        run: &mut dyn FnMut(Value) -> Result<Value, Failure>,
    ) -> Result<Value, Failure> {
        self.call(p, input, name, schema, |endpoint, p, input, s, privacy| {
            if privacy
                .text(tool.name)
                .map_err(Failure::InvalidConfiguration)?
                != tool.name
            {
                return Err(Failure::InvalidConfiguration("sensitive tool name"));
            }
            let schema = privacy
                .value(tool.schema)
                .map_err(Failure::InvalidConfiguration)?;
            if schema != *tool.schema {
                return Err(Failure::InvalidConfiguration("sensitive tool schema"));
            }
            let tool = GeneralTool {
                schema: &schema,
                ..tool
            };
            let mut guarded = |arguments| {
                let result = run(privacy
                    .restore(arguments)
                    .map_err(Failure::InvalidResponse)?)?;
                privacy
                    .value(&result)
                    .map_err(Failure::InvalidConfiguration)
            };
            endpoint.complete_json_with_tool(p, input, name, s, tool, &mut guarded)
        })
    }
    fn complete_json_with_required_tool(
        &self,
        p: &str,
        input: &str,
        name: &str,
        schema: &Value,
        tool: GeneralTool<'_>,
        description: &str,
        run: &mut dyn FnMut(Value) -> Result<Value, Failure>,
    ) -> Result<Value, Failure> {
        self.call(p, input, name, schema, |endpoint, p, input, s, privacy| {
            let description = privacy
                .text(description)
                .map_err(Failure::InvalidConfiguration)?;
            let schema = privacy
                .value(tool.schema)
                .map_err(Failure::InvalidConfiguration)?;
            if schema != *tool.schema {
                return Err(Failure::InvalidConfiguration("sensitive tool schema"));
            }
            if privacy
                .text(tool.name)
                .map_err(Failure::InvalidConfiguration)?
                != tool.name
            {
                return Err(Failure::InvalidConfiguration("sensitive tool name"));
            }
            let tool = GeneralTool {
                schema: &schema,
                ..tool
            };
            let mut guarded = |arguments| {
                let result = run(privacy
                    .restore(arguments)
                    .map_err(Failure::InvalidResponse)?)?;
                privacy
                    .value(&result)
                    .map_err(Failure::InvalidConfiguration)
            };
            endpoint.complete_json_with_required_tool(
                p,
                input,
                name,
                s,
                tool,
                &description,
                &mut guarded,
            )
        })
    }
    fn complete_json_with_required_tool_and_usage(
        &self,
        p: &str,
        input: &str,
        name: &str,
        schema: &Value,
        tool: GeneralTool<'_>,
        description: &str,
        run: &mut dyn FnMut(Value) -> Result<Value, Failure>,
        observe: &mut CompletionUsageObserver<'_>,
    ) -> Result<Value, Failure> {
        self.call(p, input, name, schema, |endpoint, p, input, s, privacy| {
            let description = privacy
                .text(description)
                .map_err(Failure::InvalidConfiguration)?;
            let schema = privacy
                .value(tool.schema)
                .map_err(Failure::InvalidConfiguration)?;
            if schema != *tool.schema {
                return Err(Failure::InvalidConfiguration("sensitive tool schema"));
            }
            if privacy
                .text(tool.name)
                .map_err(Failure::InvalidConfiguration)?
                != tool.name
            {
                return Err(Failure::InvalidConfiguration("sensitive tool name"));
            }
            let tool = GeneralTool {
                schema: &schema,
                ..tool
            };
            let mut guarded = |arguments| {
                let result = run(privacy
                    .restore(arguments)
                    .map_err(Failure::InvalidResponse)?)?;
                privacy
                    .value(&result)
                    .map_err(Failure::InvalidConfiguration)
            };
            endpoint.complete_json_with_required_tool_and_usage(
                p,
                input,
                name,
                s,
                tool,
                &description,
                &mut guarded,
                observe,
            )
        })
    }
    fn complete_json_with_tool_session(
        &self,
        p: &str,
        input: &str,
        name: &str,
        schema: &Value,
        session: &mut dyn GeneralToolSession,
        observe: Option<&mut CompletionUsageObserver<'_>>,
    ) -> Result<Value, Failure> {
        self.call(p, input, name, schema, |endpoint, p, input, s, privacy| {
            let mut guarded = GuardedToolSession {
                inner: session,
                privacy,
            };
            guarded.check_tools()?;
            endpoint.complete_json_with_tool_session(p, input, name, s, &mut guarded, observe)
        })
    }
    fn complete_text_with_usage(
        &self,
        p: &str,
        input: &str,
        observe: &mut CompletionUsageObserver<'_>,
    ) -> Result<String, Failure> {
        if !self.scope.allowed(self.system) {
            return Err(Failure::InvalidConfiguration("processing disabled"));
        }
        let _permit = self
            .scope
            .admit(self.inner.model(), false)
            .map_err(AdmissionFailure::general)?;
        let mut privacy = Redaction::new(
            self.scope.settings().redaction(self.system),
            self.inner.recipient_host(),
        );
        privacy
            .prime_text(p)
            .map_err(Failure::InvalidConfiguration)?;
        privacy
            .prime_payload(input)
            .map_err(Failure::InvalidConfiguration)?;
        let prompt = privacy.text(p).map_err(Failure::InvalidConfiguration)?;
        let input = privacy
            .payload(input)
            .map_err(Failure::InvalidConfiguration)?;
        let answer = privacy.restore_text(
            &self
                .inner
                .complete_text_with_usage(&prompt, &input, observe)?,
        );
        self.scope
            .current()
            .map_err(Failure::InvalidConfiguration)?;
        Ok(answer)
    }
    fn complete_text(&self, p: &str, input: &str) -> Result<String, Failure> {
        if !self.scope.allowed(self.system) {
            return Err(Failure::InvalidConfiguration("processing disabled"));
        }
        let _permit = self
            .scope
            .admit(self.inner.model(), false)
            .map_err(AdmissionFailure::general)?;
        let mut privacy = Redaction::new(
            self.scope.settings().redaction(self.system),
            self.inner.recipient_host(),
        );
        privacy
            .prime_text(p)
            .map_err(Failure::InvalidConfiguration)?;
        privacy
            .prime_payload(input)
            .map_err(Failure::InvalidConfiguration)?;
        let prompt = privacy.text(p).map_err(Failure::InvalidConfiguration)?;
        let input = privacy
            .payload(input)
            .map_err(Failure::InvalidConfiguration)?;
        let answer = privacy.restore_text(&self.inner.complete_text(&prompt, &input)?);
        self.scope
            .current()
            .map_err(Failure::InvalidConfiguration)?;
        Ok(answer)
    }
}
struct Decision {
    inner: Arc<dyn DecisionEndpoint>,
    scope: Scope,
    consumer: DecisionConsumer,
}
impl Decision {
    fn operation(&self) -> &'static str {
        match self.consumer {
            DecisionConsumer::EntityResolution => "decision.entity",
            DecisionConsumer::MemoryRetrieval => "decision.retrieval",
            DecisionConsumer::Chronos => "decision.chronos",
            DecisionConsumer::ObservationContribution => "decision.contribution",
            DecisionConsumer::ObservationVerification => "decision.verification",
        }
    }
}
impl DecisionEndpoint for Decision {
    fn for_owner(&self, id: [u8; 16]) -> Option<Arc<dyn DecisionEndpoint>> {
        Some(Arc::new(Decision {
            inner: self.inner.clone(),
            scope: self.scope.at(id),
            consumer: self.consumer,
        }))
    }
    fn contract_digest(&self) -> Option<[u8; 32]> {
        self.scope.binding().hashes.get(self.operation()).copied()
    }
    fn model(&self) -> &str {
        self.inner.model()
    }
    fn evaluate(&self, s: &Value, q: &Value) -> Result<Value, DecisionEndpointError> {
        self.evaluate_bounded(s, q, usize::MAX)
    }
    fn evaluate_bounded(
        &self,
        s: &Value,
        q: &Value,
        max: usize,
    ) -> Result<Value, DecisionEndpointError> {
        if self.consumer == DecisionConsumer::EntityResolution
            && !self.scope.allowed("entity_resolution")
        {
            return Err(DecisionEndpointError::InvalidConfiguration(
                "processing disabled",
            ));
        }
        let settings = self.scope.settings().operations.get(self.operation());
        let max = max.min(
            settings
                .and_then(|o| o.max_output_bytes)
                .unwrap_or(usize::MAX),
        );
        let mut questions;
        let q = if let Some(c) = settings.and_then(|o| o.contract.as_ref()).and_then(|id| {
            self.scope
                .authority
                .policy
                .contracts
                .iter()
                .find(|c| c.key() == *id)
        }) {
            questions = q.clone();
            let update = |field: &mut Value| -> Result<(), DecisionEndpointError> {
                let invalid =
                    DecisionEndpointError::InvalidConfiguration("invalid decision template");
                let text = field.as_str().ok_or(invalid)?;
                *field = Value::String(
                    c.bind(text, &Value::Null)
                        .map_err(|_| {
                            DecisionEndpointError::InvalidConfiguration("invalid decision binding")
                        })?
                        .system,
                );
                Ok(())
            };
            if questions.get("schema").is_some() {
                update(&mut questions["instruction"])?
            } else {
                for definition in questions
                    .as_object_mut()
                    .ok_or(DecisionEndpointError::InvalidConfiguration(
                        "invalid decision questions",
                    ))?
                    .values_mut()
                {
                    if !definition.is_object() {
                        return Err(DecisionEndpointError::InvalidConfiguration(
                            "invalid decision question",
                        ));
                    }
                    update(&mut definition["instructions"])?;
                }
            }
            &questions
        } else {
            q
        };
        if settings
            .and_then(|o| o.max_input_bytes)
            .is_some_and(|n| serde_json::to_vec(&(s, q)).map_or(true, |v| v.len() > n))
        {
            return Err(DecisionEndpointError::InvalidConfiguration(
                "decision input exceeds limit",
            ));
        }
        let background = matches!(
            self.consumer,
            DecisionConsumer::ObservationContribution
                | DecisionConsumer::ObservationVerification
                | DecisionConsumer::EntityResolution
        );
        let _permit = self
            .scope
            .admit(self.model(), background)
            .map_err(AdmissionFailure::decision)?;
        let system = match self.consumer {
            DecisionConsumer::EntityResolution => "entity_resolution",
            DecisionConsumer::ObservationContribution
            | DecisionConsumer::ObservationVerification => "perception",
            DecisionConsumer::MemoryRetrieval | DecisionConsumer::Chronos => "retrieval",
        };
        let recipient = self.inner.recipient_host_for(s, q).map(str::to_owned);
        let mut privacy = Redaction::new(
            self.scope.settings().redaction(system),
            recipient.as_deref(),
        );
        privacy
            .prime(s)
            .map_err(DecisionEndpointError::InvalidConfiguration)?;
        privacy
            .prime(q)
            .map_err(DecisionEndpointError::InvalidConfiguration)?;
        let s = privacy
            .value(s)
            .map_err(DecisionEndpointError::InvalidConfiguration)?;
        let q = privacy
            .value(q)
            .map_err(DecisionEndpointError::InvalidConfiguration)?;
        // Never let privacy substitution change a composite adapter's selected recipient.
        if self.inner.recipient_host_for(&s, &q) != recipient.as_deref() {
            return Err(DecisionEndpointError::InvalidConfiguration(
                "privacy transformation changed Decision recipient",
            ));
        }
        if reliquary_switchboard::ProviderWave::stopped() {
            return Err(DecisionEndpointError::LocalCapacityTimeout);
        }
        let answer = if max == usize::MAX {
            self.inner.evaluate(&s, &q)
        } else {
            self.inner.evaluate_bounded(&s, &q, max)
        }
        .inspect_err(|error| reliquary_switchboard::ProviderWave::observe(error.into()))?;
        let answer = privacy
            .restore(answer)
            .map_err(DecisionEndpointError::InvalidResponse)?;
        self.scope
            .current()
            .map_err(DecisionEndpointError::InvalidConfiguration)?;
        Ok(answer)
    }
}
struct Embeddings {
    inner: Arc<dyn EmbeddingEndpoint>,
    scope: Scope,
}
impl Embeddings {
    fn privacy_flags(&self, system: &str, default: u32) -> u32 {
        match self.scope.settings().redaction(system) {
            None => default,
            Some(p) => p
                .effective(self.inner.recipient_host())
                .map_or(0, |p| u32::from(p.credentials) | (u32::from(p.pii) << 1)),
        }
    }
    fn redact(&self, inputs: &[String]) -> Vec<String> {
        match self
            .scope
            .settings()
            .redaction("vectors")
            .and_then(|p| p.effective(self.inner.recipient_host()))
        {
            Some(policy) => inputs
                .iter()
                .map(|input| embedding_text(&policy, input))
                .collect(),
            None => inputs.to_vec(),
        }
    }
    fn check_input_limit(
        &self,
        mode: Mode,
        inputs: &[String],
    ) -> Result<(), EmbeddingEndpointError> {
        let op = if mode == Mode::Document {
            "embedding.document"
        } else {
            "embedding.query"
        };
        if self
            .scope
            .settings()
            .operations
            .get(op)
            .and_then(|o| o.max_input_bytes)
            .is_some_and(|n| inputs.iter().map(String::len).sum::<usize>() > n)
        {
            return Err(EmbeddingEndpointError::InvalidConfiguration(
                "embedding input exceeds limit",
            ));
        }
        Ok(())
    }
    fn admit(&self, mode: Mode, inputs: &[String]) -> Result<Permit<'_>, EmbeddingEndpointError> {
        self.check_input_limit(mode, inputs)?;
        self.scope
            .admit(self.model().unwrap_or("embedding"), mode == Mode::Document)
            .map_err(AdmissionFailure::embedding)
    }
}
impl EmbeddingEndpoint for Embeddings {
    // Archive strings have been sanitized against the entire original turn before
    // passage slicing. Applying Memory redaction again would change Archive input semantics.
    fn embed_archive_bounded(
        &self,
        mode: Mode,
        inputs: &[String],
        max: usize,
    ) -> Result<Vec<Vec<f32>>, EmbeddingEndpointError> {
        let _permit = self.admit(mode, inputs)?;
        let answer = self.inner.embed_archive_bounded(mode, inputs, max)?;
        self.scope
            .current()
            .map_err(EmbeddingEndpointError::InvalidConfiguration)?;
        Ok(answer)
    }
    fn input_privacy_policy(&self) -> u32 {
        self.privacy_flags("vectors", 0) | ((self.privacy_flags("archive", 3) ^ 3) << 2)
    }
    fn memory_input_privacy_policy(&self) -> u32 {
        self.privacy_flags("vectors", 0)
    }
    fn for_owner(&self, owner: [u8; 16]) -> Option<Arc<dyn EmbeddingEndpoint>> {
        Some(Arc::new(Self {
            inner: self.inner.clone(),
            scope: self.scope.at(owner),
        }))
    }

    fn model(&self) -> Option<&str> {
        self.inner.model()
    }
    fn dimensions(&self) -> u32 {
        self.inner.dimensions()
    }
    fn normalization(&self) -> EmbeddingNormalization {
        self.inner.normalization()
    }
    fn supports_bounded_embedding(&self) -> bool {
        self.inner.supports_bounded_embedding()
    }
    fn embed(
        &self,
        mode: Mode,
        inputs: &[String],
    ) -> Result<Vec<Vec<f32>>, EmbeddingEndpointError> {
        self.check_input_limit(mode, inputs)?;
        let redacted = self.redact(inputs);
        self.check_input_limit(mode, &redacted)?;
        let _permit = self.admit(mode, inputs)?;
        let answer = self.inner.embed(mode, &redacted)?;
        self.scope
            .current()
            .map_err(EmbeddingEndpointError::InvalidConfiguration)?;
        Ok(answer)
    }
    fn embed_bounded(
        &self,
        mode: Mode,
        inputs: &[String],
        max: usize,
    ) -> Result<Vec<Vec<f32>>, EmbeddingEndpointError> {
        self.check_input_limit(mode, inputs)?;
        let redacted = self.redact(inputs);
        self.check_input_limit(mode, &redacted)?;
        let _permit = self.admit(mode, inputs)?;
        let answer = self.inner.embed_bounded(mode, &redacted, max)?;
        self.scope
            .current()
            .map_err(EmbeddingEndpointError::InvalidConfiguration)?;
        Ok(answer)
    }
}
